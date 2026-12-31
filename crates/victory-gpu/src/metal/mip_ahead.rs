//! mac (`VICTORY_MIPS_BURST_AHEAD=1`, off unless set; with `VICTORY_MIPS_ON_CARD`): the Metal textures of a burst of
//! streamed levels are made by a thread of ours before the drain that needs them.
//!
//! A read's texture is made by the drain (`super::mipcard::record`), on the submitting thread. When the title is silent
//! for a tenth of a second and its reads go on landing, one drain finds all of them: 1399 textures in a frame of 176 ms
//! after an explosion (28 December). To leave a part of a drain to the next frame (WinMac's `WINMAC_MIPS_DRAIN_MS`) is no
//! way here: most of what a drain brings is a handle's first texture, the title takes its reads for done, and a view of
//! it would show nothing for that frame. So nothing is put off: every operation is recorded by the drain that would have
//! recorded it, in the same order, and finds its texture made.
//!
//! `VICTORY_MIPS_TEXTURE_EARLY` has every storage worker make its read's texture, in every frame, and cost 2 ms a frame
//! (18 December). Here the workers only name the texture, and nothing is made ahead until [`BURST`] of them wait: a usual
//! frame's drain is as it was. The thread takes the last named first and a drain begins with the first, so the two meet
//! once at most; the drain then waits for that one texture (`mipcard::take_met_making` counts it).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};

use super::mipcard::Hosted;

/// Uploads that wait for a drain, from which on their textures are made ahead of it (a usual drain brings some fifty).
/// Uploads and not textures: one read each, and several may be of one texture.
const BURST: usize = 128;

/// Whether the switch is on (read once); its thread is started here.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if std::env::var("VICTORY_MIPS_BURST_AHEAD").is_ok_and(|v| v.trim() == "1") {
            let spawned = std::thread::Builder::new().name("victory-mip-ahead".into()).spawn(|| {
                // A drain may wait for the texture in its hands.
                // SAFETY: a plain call on our own thread.
                unsafe {
                    use windows::Win32::System::Threading::*;
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
                }
                loop {
                    ALL.work();
                }
            });
            match &spawned {
                Ok(_) => tracing::info!("VICTORY_MIPS_BURST_AHEAD=1: where {BURST} streamed textures wait for a submission, a thread of ours makes them ahead of it"),
                Err(e) => tracing::warn!(error = %e, "VICTORY_MIPS_BURST_AHEAD=1 stays off: no thread"),
            }
            spawned.is_ok()
        } else {
            false
        }
    })
}

static ALL: Ahead = Ahead::new();
/// Textures made ahead since the last line.
static MADE: AtomicU64 = AtomicU64::new(0);

/// An upload into `texture` was queued for the next drain.
pub(crate) fn queued(texture: &Arc<Hosted>) {
    if on() {
        ALL.name(texture);
    }
}

/// A drain has recorded what it took.
pub(crate) fn drained() {
    if on() {
        ALL.settle();
    }
}

/// Textures made ahead since the last call.
pub(crate) fn take_made() -> u64 {
    MADE.swap(0, Relaxed)
}

#[derive(Default)]
struct Named {
    /// Textures uploads were queued for, in that order. Not held: the operation holds its texture.
    waiting: Vec<Weak<Hosted>>,
    /// Whether the thread is to make them.
    burst: bool,
}

struct Ahead {
    named: Mutex<Named>,
    more: Condvar,
}

impl Ahead {
    const fn new() -> Ahead {
        Ahead { named: Mutex::new(Named { waiting: Vec::new(), burst: false }), more: Condvar::new() }
    }

    fn named(&self) -> MutexGuard<'_, Named> {
        self.named.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn name(&self, texture: &Arc<Hosted>) {
        let mut n = self.named();
        n.waiting.push(Arc::downgrade(texture));
        if !n.burst && n.waiting.len() >= BURST {
            n.burst = true;
            drop(n);
            self.more.notify_one();
        }
    }

    /// Forgets those made, or gone, since they were named.
    fn settle(&self) {
        let mut n = self.named();
        n.waiting.retain(|t| t.upgrade().is_some_and(|t| !t.asked()));
        n.burst = n.waiting.len() >= BURST;
    }

    /// The thread's round: waits for a burst and makes one texture of it, the last named.
    fn work(&self) {
        let mut n = self.named();
        while !n.burst {
            n = self.more.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        let Some(last) = n.waiting.pop() else {
            n.burst = false;
            return;
        };
        drop(n);
        if let Some(texture) = last.upgrade()
            && !texture.asked()
        {
            let _ = texture.texture();
            MADE.fetch_add(1, Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A level set of a small texture, not made yet.
    fn hosted() -> Arc<Hosted> {
        let mut desc = [0u32; 14];
        desc[0] = 3;
        (desc[4], desc[6], desc[7]) = (64, 64, 1 | 7 << 16);
        (desc[8], desc[9]) = (71, 1);
        let shape = super::super::mipcard::handle_shape(&desc, 0).expect("the layout library knows BC1");
        Hosted::for_handle(&shape).expect("a texture to make")
    }

    /// Nothing is made ahead while fewer than a burst wait; then the last named is made first, and a drain in between
    /// leaves only what it did not make.
    #[test]
    fn a_burst_is_made_from_its_end_and_a_usual_drain_is_let_alone() {
        if super::super::metal().is_none() {
            println!("SKIPPED a_burst_is_made_from_its_end_and_a_usual_drain_is_let_alone: no bridge");
            return;
        }
        // (Those tests count the handles' textures.)
        let _one = crate::mips::gpu_tests::ONE.lock().unwrap_or_else(|e| e.into_inner());
        let ahead = Ahead::new();
        let mut all: Vec<Arc<Hosted>> = (0..BURST - 1).map(|_| hosted()).collect();
        all.iter().for_each(|t| ahead.name(t));
        assert!(!ahead.named().burst, "a usual frame's textures are the drain's");
        all.push(hosted());
        ahead.name(&all[BURST - 1]);
        assert!(ahead.named().burst);
        ahead.work();
        ahead.work();
        let made = |all: &[Arc<Hosted>]| all.iter().map(|t| t.asked()).collect::<Vec<_>>();
        assert_eq!(made(&all).iter().filter(|m| **m).count(), 2);
        assert_eq!(made(&all)[BURST - 2..], [true, true]);
        // A drain made the first ten, and one change was released.
        for t in &all[..10] {
            let _ = t.texture();
        }
        drop(all.remove(10));
        ahead.settle();
        let left = ahead.named().waiting.len();
        assert_eq!((left, ahead.named().burst), (BURST - 13, false), "less than a burst is left");
        // The next one goes to its end, and the round after it waits for another.
        let more: Vec<Arc<Hosted>> = (0..13).map(|_| hosted()).collect();
        more.iter().for_each(|t| ahead.name(t));
        while ahead.named().burst {
            ahead.work();
        }
        assert!(made(&all).iter().chain(&made(&more)).all(|m| *m));
        assert!(ahead.named().waiting.is_empty());
    }
}
