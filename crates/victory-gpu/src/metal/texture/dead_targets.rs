//! mac: `VICTORY_METAL_TARGET_EVICT=1|count` (off by default; after WinMac's
//! `WINMAC_METAL_TARGET_EVICT` and `_ANY`, 3b1ecba and d662b0c,
//! GPL-3.0-or-later): the render targets the title has done with are let go.
//!
//! A target ([`MetalTexture::target`]) is otherwise kept for good:
//! [`super::forget_at`] keeps it and [`super::evict_unused`] skips it. In five
//! drives of 24 December the targets grew by 4 to 229 MiB in half an hour
//! ("metal textures held", `kept for good`): little beside 32 GB, a part of
//! what is missing on a 16 GB Mac.
//!
//! One goes when all of this holds:
//! - the title released a texture resource of its size at its memory, and
//!   nothing looked the target up later than [`GRACE`] frames after that was
//!   seen (it is in use again then, and waits for its next release);
//! - nothing looked it up for [`AGE`] frames;
//! - no texture of the title's of its size stands at its memory
//!   (`crate::resource::texture_stands_at`);
//! - nothing but the table holds it. A heap slot holds the texture it names
//!   (`crate::descriptor::metal`, `SlotMeta::texture`), a target's only with
//!   this switch, `=count` too: the title may release a resource and leave
//!   its view in a slot, which then names the Metal texture still;
//! - it has memory of its own: one placed in the render targets' pool
//!   (`VICTORY_METAL_ALIAS_SHARE`) would give none back.
//!
//! What cannot be known from outside is whether the title means to read such
//! a target's picture again through a new resource. D3D12 does not promise it
//! that, but a picture lost so would not come back. So `=count` lets nothing
//! go and says what would have gone, and with either value the line counts
//! those of them that were looked up at the same place again. (That alone is
//! no loss: the title may clear it first.) With `=count` one target counts
//! again each time the title gives it up.
//!
//! In a frame after a release the look goes through every map at once: not
//! for runs that judge the evenness of the frames.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

use super::{BY_MEMORY, MetalTexture, TEXTURES, texture_shard};
use crate::resource::MemoryKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    /// Log only.
    Count,
    On,
}

fn parse(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::On,
        Some("count") => Mode::Count,
        _ => Mode::Off,
    }
}

/// The switch, read and said once.
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = parse(std::env::var("VICTORY_METAL_TARGET_EVICT").ok().as_deref());
        match mode {
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_METAL_TARGET_EVICT=count: the render targets the title has done with are counted (log only)"),
            Mode::On => tracing::info!("VICTORY_METAL_TARGET_EVICT=1: the render targets the title has done with are let go"),
        }
        mode
    })
}

/// Whether targets are let go or counted, and so held by the heap slots that name them.
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED.get() {
        return on;
    }
    mode() != Mode::Off
}

#[cfg(test)]
thread_local! {
    /// Tests: what [`on`] says on this thread, whatever the environment has.
    pub(crate) static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Frames without a look-up before a target may go.
pub(crate) const AGE: u64 = 300;
/// Frames after a release was seen in which a look-up is one of the lists
/// still on their way.
const GRACE: u64 = 30;
/// Releases kept until the next look. A longer queue loses its oldest: those targets stay.
const RELEASES: usize = 16384;
/// Those gone that are watched for a new look-up.
const WATCHED: usize = 4096;
/// Milliseconds between two lines.
const LINE_MS: u128 = 30_000;

type Key = (MemoryKey, u64);
/// Memory, width, height.
type Place = (usize, u32, u32);

/// The places where the title released a texture since the last look.
static RELEASED: Mutex<VecDeque<Place>> = Mutex::new(VecDeque::new());

/// A texture resource of the title's of `width` x `height` at `memory` was
/// released (`crate::resource`). One load without the switch.
pub(crate) fn released(memory: u64, width: u64, height: u32) {
    if mode() == Mode::Off {
        return;
    }
    let mut released = RELEASED.lock().unwrap_or_else(|e| e.into_inner());
    if released.len() >= RELEASES {
        released.pop_front();
    }
    released.push_back((memory as usize, width as u32, height));
}

/// What the looks have found.
#[derive(Default)]
pub(crate) struct State {
    /// Targets at a place of a release, with the frame it was seen in.
    given_up: HashMap<Key, (usize, u64)>,
    /// Those that went (or, counting, would have), with the frame.
    gone: VecDeque<(Key, usize, u64)>,
    /// For the line, since the start: targets and bytes gone, and those looked up there again.
    targets: u64,
    bytes: u64,
    again: u64,
    said: (u64, u64),
    line: Option<std::time::Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Once a round of [`super::evict_unused`]; nothing without the switch.
pub(super) fn look(frame: u64) {
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    let released: HashSet<Place> = RELEASED.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = state.get_or_insert_with(State::default);
    let evicted = state.look(frame, &released, mode == Mode::On, crate::resource::texture_stands_at);
    // (Dropped with no map's lock held: each buries its handles.)
    drop(evicted);
    state.say(frame, mode);
}

fn find(key: &Key, memory: usize) -> Option<Arc<MetalTexture>> {
    texture_shard(memory).read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(key).cloned())
}

impl State {
    /// One look: what goes now (nothing if not `go`), taken out of the table. `stands`: whether a texture of the
    /// title's of that width and height stands at that memory.
    pub(crate) fn look(
        &mut self,
        frame: u64,
        released: &HashSet<Place>,
        go: bool,
        stands: impl Fn(u64, u32, u32) -> bool,
    ) -> Vec<Arc<MetalTexture>> {
        if !released.is_empty() {
            for shard in &TEXTURES {
                let map = shard.read().unwrap_or_else(|e| e.into_inner());
                let Some(m) = map.as_ref() else { continue };
                for (&key, t) in m.iter().filter(|(_, t)| t.target && t.pool.is_none()) {
                    if released.contains(&(t.memory, t.width, t.height)) {
                        self.given_up.insert(key, (t.memory, frame));
                    }
                }
            }
        }
        self.gone.retain(|(key, memory, since)| {
            let back = find(key, *memory).is_some_and(|t| t.last_used.load(Ordering::Relaxed) > *since);
            self.again += u64::from(back);
            !back
        });
        // Those in use again, or let go of by another way, are out.
        let mut old: Vec<(Key, usize, u32, u32)> = Vec::new();
        self.given_up.retain(|key, &mut (memory, since)| {
            let Some(t) = find(key, memory) else { return false };
            let used = t.last_used.load(Ordering::Relaxed);
            if used > since + GRACE {
                return false;
            }
            if frame.saturating_sub(used.max(since)) >= AGE {
                old.push((*key, memory, t.width, t.height));
            }
            true
        });
        let mut evicted = Vec::new();
        for (key, memory, width, height) in old {
            // (Asked with no map's lock held; one made there since is looked up in this frame, and stays by its age.)
            if stands(memory as u64, width, height) {
                continue;
            }
            let mut map = texture_shard(memory).write().unwrap_or_else(|e| e.into_inner());
            let Some(m) = map.as_mut() else { continue };
            // Under this lock nothing takes a new hold of it.
            let free = |t: &Arc<MetalTexture>| {
                Arc::strong_count(t) == 1
                    && t.live_slots.load(Ordering::Acquire) == 0
                    && frame.saturating_sub(t.last_used.load(Ordering::Relaxed)) >= AGE
            };
            let Some(t) = m.get(&key).filter(|t| free(t)) else { continue };
            let bytes = t.bytes_guess();
            if go {
                if !t.leave(frame, AGE) {
                    continue;
                }
                evicted.extend(m.remove(&key));
            }
            drop(map);
            if go {
                let mut by = BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(by) = by.as_mut()
                    && let Some(keys) = by.get_mut(&memory)
                {
                    keys.retain(|k| *k != key);
                    if keys.is_empty() {
                        by.remove(&memory);
                    }
                }
            }
            self.given_up.remove(&key);
            self.targets += 1;
            self.bytes += bytes;
            if self.gone.len() >= WATCHED {
                self.gone.pop_front();
            }
            self.gone.push_back((key, memory, frame));
        }
        evicted
    }

    /// Tests: what is known of the textures at `memory`: why one has not gone.
    #[cfg(test)]
    pub(crate) fn why(&self, memory: usize) -> String {
        let map = texture_shard(memory).read().unwrap_or_else(|e| e.into_inner());
        let there: Vec<_> = (map.iter().flat_map(|m| m.iter()).filter(|(_, t)| t.memory == memory))
            .map(|(key, t)| {
                let holders = Arc::strong_count(t) - 1;
                let slots = t.live_slots.load(Ordering::Acquire);
                let used = t.last_used.load(Ordering::Relaxed);
                format!(
                    "{}x{}, target {}, pooled {}, holders {holders}, slots {slots}, used in frame {used}, given up {:?}",
                    t.width,
                    t.height,
                    t.target,
                    t.pool.is_some(),
                    self.given_up.get(key)
                )
            })
            .collect();
        format!("given up {}, gone {}, there {there:?}", self.given_up.len(), self.targets)
    }

    fn say(&mut self, frame: u64, mode: Mode) {
        if self.said == (self.targets, self.again) || self.line.is_some_and(|at| at.elapsed().as_millis() < LINE_MS) {
            return;
        }
        self.said = (self.targets, self.again);
        self.line = Some(std::time::Instant::now());
        tracing::info!(
            "metal: render targets the title has done with (frame {frame}, VICTORY_METAL_TARGET_EVICT): since the start {} {}, {:.0} MiB; \
             looked up at the same place again after that {}; given up and waiting {}",
            self.targets,
            if mode == Mode::On { "let go" } else { "would have been let go" },
            self.bytes as f64 / 1048576.0,
            self.again,
            self.given_up.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_but_for_its_two_values() {
        assert_eq!([None, Some(""), Some("0"), Some("yes")].map(parse), [Mode::Off; 4]);
        assert_eq!([Some("1"), Some(" count ")].map(parse), [Mode::On, Mode::Count]);
    }

    /// Of eight targets, one goes: the others were not released, are in use
    /// again, too young, held by someone, named by a heap slot, under a new
    /// texture of the title's, or no target.
    #[test]
    fn only_a_target_nothing_needs_goes() {
        const BASE: usize = 0x7d_0000_0000;
        const SEEN: u64 = 1000;
        let (_, desc) = crate::resource::texture_memory(crate::resource::test_texture(4, 4, 28, 0)).expect("desc");
        let at = |i: usize| BASE + (i << 16);
        let keys: Vec<Key> = (0..8).map(|i| (crate::resource::memory_key(at(i) as u64, &desc).expect("a key"), 0)).collect();
        let put = |i: usize| {
            let t = super::super::tests::bare_target(at(i), i != 7);
            t.last_used.store(SEEN - 1, Ordering::Relaxed);
            texture_shard(at(i)).write().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(keys[i], t);
            BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(at(i)).or_default().push(keys[i]);
        };
        (0..8).for_each(put);
        let there = || -> Vec<usize> { (0..8).filter(|&i| find(&keys[i], at(i)).is_some()).collect() };
        let known = |i: usize| BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|b| b.contains_key(&at(i)));
        // All but 1 released; 6 has a new texture of the title's.
        let released: HashSet<Place> = (0..8).filter(|&i| i != 1).map(|i| (at(i), 4, 4)).collect();
        let stands = |memory: u64, _: u32, _: u32| memory == at(6) as u64;
        let set = |i: usize, frame: u64| find(&keys[i], at(i)).expect("there").last_used.store(frame, Ordering::Relaxed);
        let mut state = State::default();
        assert!(state.look(SEEN, &released, true, stands).is_empty(), "too soon");
        // 0: a list still on its way. 2: in use again. 3: looked up lately enough by the look below.
        set(0, SEEN + GRACE);
        set(2, SEEN + GRACE + 1);
        set(3, SEEN + 10);
        // (5's holder stands for a heap slot; a real one is in `descriptor::metal::textures`' tests.)
        let held = (find(&keys[4], at(4)).expect("there"), find(&keys[5], at(5)).expect("there"));
        let none = HashSet::new();
        assert!(state.look(SEEN + AGE - 1, &none, true, stands).is_empty());
        // Counting takes nothing out.
        let mut counting = State { given_up: state.given_up.clone(), ..State::default() };
        assert!(counting.look(SEEN + GRACE + AGE, &none, false, stands).is_empty());
        assert_eq!((counting.targets, there().len()), (2, 8));
        assert_eq!(state.look(SEEN + GRACE + AGE, &none, true, stands).len(), 2);
        // (3's time had come as well: ten frames after the release, it was a list on its way.)
        assert_eq!((there(), state.targets, known(0), known(3)), (vec![1, 2, 4, 5, 6, 7], 2, false, false));
        // Nobody holds 4 and 5 any more.
        drop(held);
        assert_eq!(state.look(SEEN + GRACE + AGE + 1, &none, true, |_, _, _| false).len(), 3);
        assert_eq!((there(), state.again), (vec![1, 2, 7], 0));
        // Made again at the same place and looked up: counted, once.
        put(0);
        set(0, SEEN + 2 * AGE);
        for _ in 0..2 {
            state.look(SEEN + 2 * AGE, &none, true, stands);
            assert_eq!(state.again, 1);
        }
        for i in 0..8 {
            if let Some(m) = texture_shard(at(i)).write().unwrap_or_else(|e| e.into_inner()).as_mut() {
                m.remove(&keys[i]);
            }
            if let Some(b) = BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                b.remove(&at(i));
            }
        }
    }
}
