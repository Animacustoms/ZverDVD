//! mac: `VICTORY_METAL_FOLLOW_MIPS=1` (off by default): a texture's uploads from title memory begin at the finest level a
//! descriptor slot shows **now**, not at the finest any view of it was ever made of.
//!
//! A title that streams textures puts the levels it has at a texture's address and says so with the view it writes; when it
//! lets the fine levels go it writes a coarser view, and their memory may soon hold something else. Without the switch the
//! level uploads begin at only goes down (`MetalTexture::min_viewed_mip`): whatever is written there later is taken for a
//! change of a level nothing shows, and uploaded.
//!
//! The rule: each slot that names the texture counts at the level its view begins with ([`Follow::enter`],
//! [`Follow::leave`]). A look that finds changes uploads from the finest level counted ([`Follow::look`]). A finer level
//! whose memory changed is marked behind (`texture::BEHIND`) and not uploaded; the slot that shows it again asks for a look
//! before the next submission, as the first view of a finer level always did, and that look uploads what is behind, whole.
//! Nothing is let go: the texture and its views are as without the switch, and the write watch covers all of its memory.
//!
//! - One lock holds the counts and the level the last look began at. A slot either counts before a look asks, and is served
//!   by it, or after, and finds the level it left out.
//! - A level not known counts as 0. The rule never uploads more than without it: not below the finest level ever viewed.
//! - A texture no slot names is uploaded as without the switch, and so is a copy's source: every level.
//! - Not for what the GPU writes, mip handles' textures, memory with no write watch (whole each time, as before) or
//!   layouts whose levels' places are not known.
//! - A texture the GPU begins to write (a copy into it) gets no uploads from then on. The levels left out are uploaded
//!   before that copy (`MetalTexture::catch_up`); any left out still is counted ("GPU-written with levels behind"; should
//!   be 0).
//!
//! After Florida Driving Sim's `follow_mip` (crates/fds-gpu/src/follow_mip.rs, GPL-3.0-or-later; there after `srt`
//! c9f07c07c by Stefan2142, #271): the counts by level and the rule are its. Not taken: the write watch narrowed to the
//! levels shown, and textures no slot names left out of the uploads.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};

const SWITCH: &str = "VICTORY_METAL_FOLLOW_MIPS";
/// No level: a slot that shows none, or no look yet.
pub(crate) const NONE: u8 = u8::MAX;
/// Levels counted apart; views that begin further down count with the last.
const LEVELS: usize = 16;

#[cfg(test)]
thread_local! {
    /// Tests: the textures and heaps this thread makes follow without the switch.
    static FORCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: what `f` makes on this thread is made as with the switch.
#[cfg(test)]
pub(crate) fn following<T>(f: impl FnOnce() -> T) -> T {
    FORCED.set(true);
    let made = f();
    FORCED.set(false);
    made
}

/// Whether the switch is on (read once; said once).
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if FORCED.get() {
        return true;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(SWITCH);
        if on {
            tracing::info!("{SWITCH}=1: a texture's uploads begin at the finest level a slot shows now");
        }
        on
    })
}

/// What a texture that follows its slots keeps.
pub(crate) struct Follow(Mutex<Slots>);

struct Slots {
    /// How many slots show a view that begins with each level.
    counts: [u32; LEVELS],
    /// The level the last look began at: finer ones may be behind ([`NONE`]: no look yet).
    held: u8,
}

fn at(level: u8) -> usize {
    usize::from(level).min(LEVELS - 1)
}

impl Follow {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(Slots { counts: [0; LEVELS], held: NONE }))
    }

    fn slots(&self) -> MutexGuard<'_, Slots> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A slot shows a view that begins with `level` from now on. True: the last look left that level out, and the texture
    /// needs another before the slot is read.
    pub(crate) fn enter(&self, level: u8) -> bool {
        let mut s = self.slots();
        s.counts[at(level)] += 1;
        let asks = s.held != NONE && level < s.held;
        COUNTS.asked.fetch_add(u64::from(asks), Relaxed);
        asks
    }

    /// A slot that counted at `level` shows it no more.
    pub(crate) fn leave(&self, level: u8) {
        let n = &mut self.slots().counts[at(level)];
        *n = n.saturating_sub(1);
    }

    /// The level a look uploads from, which it is held to have done from here on: every one for a copy (`all`), else the
    /// finest a slot shows, never finer than the finest ever viewed (`viewed`).
    pub(crate) fn look(&self, viewed: u32, all: bool) -> u32 {
        let mut s = self.slots();
        let shown = s.counts.iter().position(|&n| n > 0).map_or(viewed, |l| (l as u32).max(viewed));
        let from = if all { 0 } else { shown };
        s.held = from.min(u32::from(NONE) - 1) as u8;
        from
    }

    /// Every level was uploaded, or is as its memory.
    pub(crate) fn whole(&self) {
        self.slots().held = 0;
    }

    /// Whether the last look left levels out (or there was none).
    pub(crate) fn left_out(&self) -> bool {
        self.slots().held != 0
    }
}

/// Since the last line: how many, and their bytes in title memory.
struct Counts {
    /// Levels left out of a texture's first upload.
    first: [AtomicU64; 2],
    /// Levels whose memory changed and that were left out.
    again: [AtomicU64; 2],
    /// Levels behind that were uploaded after all.
    brought: [AtomicU64; 2],
    asked: AtomicU64,
    gpu_written: AtomicU64,
}

static COUNTS: Counts = Counts {
    first: [const { AtomicU64::new(0) }; 2],
    again: [const { AtomicU64::new(0) }; 2],
    brought: [const { AtomicU64::new(0) }; 2],
    asked: AtomicU64::new(0),
    gpu_written: AtomicU64::new(0),
};

fn add([n, bytes]: &[AtomicU64; 2], b: usize) {
    n.fetch_add(1, Relaxed);
    bytes.fetch_add(b as u64, Relaxed);
}

/// A look left a level of `bytes` out that it would have uploaded: the texture's `first`, or one whose memory changed.
pub(crate) fn left(first: bool, bytes: usize) {
    add(if first { &COUNTS.first } else { &COUNTS.again }, bytes);
}

/// A look uploads a level of `bytes` that was behind.
pub(crate) fn brought(bytes: usize) {
    add(&COUNTS.brought, bytes);
}

/// The GPU writes a texture that has levels behind.
pub(crate) fn gpu_written() {
    COUNTS.gpu_written.fetch_add(1, Relaxed);
}

/// With the frame line (every 5 s), with the switch only.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let take = |n: &AtomicU64| n.swap(0, Relaxed);
    let text = |c: &[AtomicU64; 2]| format!("{} ({:.2} MB)", take(&c[0]), take(&c[1]) as f64 / 1e6);
    tracing::info!(
        "metal follow mips ({SWITCH}=1, {frames:.0} frames): levels no slot shows left out of first uploads {}, of later ones \
         {} at most; shown again and uploaded {}; looks asked for {}; GPU-written with levels behind {}",
        text(&COUNTS.first),
        text(&COUNTS.again),
        text(&COUNTS.brought),
        take(&COUNTS.asked),
        take(&COUNTS.gpu_written),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_begins_at_the_finest_level_a_slot_shows() {
        let f = Follow::new();
        assert_eq!(f.look(3, false), 3, "no slot: as without the switch");
        assert!(!f.enter(4), "a coarser level than held");
        assert_eq!(f.look(1, false), 4);
        assert!(f.enter(1), "finer than the last look went");
        assert_eq!(f.look(1, false), 1);
        assert!(!f.enter(1), "held already");
        f.leave(1);
        assert_eq!(f.look(1, false), 1, "another slot shows it still");
        f.leave(1);
        assert_eq!(f.look(1, false), 4);
        assert!(f.enter(3));
    }

    /// A slot whose level is not known counts as 0, but uploads never begin finer than the finest view ever made.
    #[test]
    fn never_finer_than_ever_viewed() {
        let f = Follow::new();
        f.enter(0);
        assert_eq!(f.look(2, false), 2);
    }

    #[test]
    fn a_copy_takes_every_level_and_the_next_look_does_not() {
        let f = Follow::new();
        assert!(f.left_out());
        f.enter(2);
        assert_eq!(f.look(0, true), 0);
        assert!(!f.left_out() && !f.enter(1), "all is there");
        f.leave(1);
        assert_eq!(f.look(0, false), 2);
        assert!(f.left_out());
        f.whole();
        assert!(!f.enter(0));
    }

    /// However a slot's coming and a look fall together, the slot's level is uploaded by the look or asked for.
    #[test]
    fn a_slot_beside_a_look_is_served_or_asks() {
        for _ in 0..500 {
            let f = Follow::new();
            f.enter(3);
            f.look(0, false);
            let (from, asks) = std::thread::scope(|s| {
                let look = s.spawn(|| f.look(0, false));
                let slot = s.spawn(|| f.enter(1));
                (look.join().unwrap(), slot.join().unwrap())
            });
            assert!(from <= 1 || asks, "look from {from}, not asked");
        }
    }
}
