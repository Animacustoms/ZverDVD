//! mac: `VICTORY_MIP_SLOTS_SWEEP=1|count` (off by default): the slots noted at
//! a mip handle that the title has since written with something else are
//! forgotten.
//!
//! A handle's list ([`super::Entry::slots`]) takes a slot each time one is
//! made at it, and loses it only when the handle's texture changes or the
//! handle is released. A handle that stays as it is while the title moves its
//! views from slot to slot keeps every slot it was ever in, at 129 bytes a
//! place: in a drive of 40 minutes (29 December 2026) the blocks of 4 MiB or
//! more grew by 122 MiB, some 81 of them in the steps such a list grew by (it
//! was one table then).
//!
//! **What goes.** A slot whose heap says it is made from another record than
//! the one it was noted from, or from none. That is what
//! [`crate::descriptor::metal::remake_mip`] asks before it writes a slot
//! again, so nothing goes that an exchange of the texture would have written.
//! Kept all the same: a slot whose wrap went (its record is not known until it
//! is made again), and one of a heap that is gone.
//!
//! **Why no slot in use can go.** A slot is noted at its handle before its
//! heap says its new record, both under the lock of its stripe
//! (`MetalHeap::write_view_in_stripe`). The sweep looks at a slot and forgets
//! it under one hold of that same lock: it cannot see the one without the
//! other, and the title cannot write the slot with the same record again in
//! between. The order of the locks is the making's: the stripe, then the
//! registry.
//!
//! **What it costs.** A thread of its own, asleep until a list is [`FIRST`]
//! long, and then until it is twice what the last sweep left. It goes through
//! the slots of the heaps, 256 at a time, and looks at those the list has of
//! them, so that no lock is held for more; every [`RUNS`] such it sleeps for a
//! millisecond. The list gives the memory of what is forgotten back by itself,
//! a few KB at a time ([`super::runs`]).
//!
//! `=count` forgets nothing and says what would have gone, and what all the
//! lists take, after each sweep and once a minute without one (many short
//! lists are never swept). For that it goes over the handles under the
//! registry's lock; the line says for how long.

use std::collections::VecDeque;
use std::sync::atomic::Ordering::Acquire;
use std::sync::{Condvar, Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use super::{runs, with_registry};
use crate::descriptor::metal::{names_another, slot_records};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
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
        let mode = parse(std::env::var("VICTORY_MIP_SLOTS_SWEEP").ok().as_deref());
        match mode {
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_MIP_SLOTS_SWEEP=count: the slots a mip handle shows no longer are counted (log only)"),
            Mode::On => tracing::info!("VICTORY_MIP_SLOTS_SWEEP=1: the slots a mip handle shows no longer are forgotten"),
        }
        mode
    })
}

/// The length at which a list is swept first.
const FIRST: usize = 1 << 13;
/// Runs of 256 slots between two sleeps.
const RUNS: u32 = 4;
/// With `=count`: how long without a line of what all the lists take.
const SAID_EVERY: Duration = Duration::from_secs(60);

static WANTED: Mutex<VecDeque<u64>> = Mutex::new(VecDeque::new());
static CAME: Condvar = Condvar::new();

/// Whether a list of `len` slots is to be swept, its [`super::Entry::sweep_at`] being `at`.
fn due(len: usize, at: usize) -> bool {
    len >= at.max(FIRST)
}

/// A slot was noted at `handle`, whose list is `len` long now (under the
/// registry's lock): asks for a sweep if it is due, once until it is done.
#[inline]
pub(super) fn noted(handle: u64, len: usize, at: &mut usize) {
    if due(len, *at) && mode() != Mode::Off {
        *at = usize::MAX;
        WANTED.lock().unwrap_or_else(|e| e.into_inner()).push_back(handle);
        CAME.notify_one();
    }
}

/// Once a submission: starts the thread.
pub(super) fn tick() {
    static STARTED: Once = Once::new();
    if mode() == Mode::Off {
        return;
    }
    STARTED.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("victory-mipslots".into()).spawn(run) {
            tracing::warn!(%e, "VICTORY_MIP_SLOTS_SWEEP: no thread for it");
        }
    });
}

/// The next handle asked for; None if `until` comes first.
fn next(until: Option<Instant>) -> Option<u64> {
    let mut wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(handle) = wanted.pop_front() {
            return Some(handle);
        }
        wanted = match until {
            None => CAME.wait(wanted).unwrap_or_else(|e| e.into_inner()),
            Some(until) => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return None;
                }
                CAME.wait_timeout(wanted, left).unwrap_or_else(|e| e.into_inner()).0
            }
        };
    }
}

fn run() {
    let forget = mode() == Mode::On;
    let mut said = Instant::now();
    loop {
        if let Some(handle) = next((!forget).then(|| said + SAID_EVERY)) {
            let began = Instant::now();
            let Some(found) = sweep(handle, forget, || std::thread::sleep(Duration::from_millis(1))) else { continue };
            tracing::info!("{}", line(handle, &found, forget, began.elapsed()));
        }
        if !forget {
            tracing::info!("{}", all_lists());
            said = Instant::now();
        }
    }
}

/// What a sweep of one handle's list found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Found {
    /// Slots made from the record they were noted from.
    live: usize,
    /// Slots whose wrap went.
    unknown: usize,
    /// Slots made from something else since, or empty.
    stale: usize,
    /// The list after it, and the bytes it takes.
    left: usize,
    bytes: usize,
    /// The longest hold of a stripe and the registry together.
    longest: Duration,
}

/// Goes through the slots of every view heap for those noted at `handle`,
/// and with `forget` drops the stale ones; `pause` is called with no lock
/// held. None: the handle was released.
fn sweep(handle: u64, forget: bool, mut pause: impl FnMut()) -> Option<Found> {
    let mut found = Found::default();
    let mut looks = 0u32;
    let mut there = true;
    slot_records(
        |heap, first, records| {
            let began = Instant::now();
            there = with_registry(|r| {
                let Some(e) = r.get_mut(&handle) else { return false };
                // (`slot_records` goes by the runs the list is in.)
                debug_assert!(first as usize % runs::RUN == 0 && records.len() <= runs::RUN);
                e.slots.retain(runs::run_of((heap, first)), |place, slot| {
                    // (Past the heap's end: noted at one that was at this address before.)
                    let Some(record) = records.get(place) else { return true };
                    let now = record.load(Acquire);
                    if now == slot.0 {
                        found.live += 1;
                    } else if !names_another(now, slot.0) {
                        found.unknown += 1;
                    } else {
                        found.stale += 1;
                        return !forget;
                    }
                    true
                });
                true
            });
            found.longest = found.longest.max(began.elapsed());
            there
        },
        || {
            looks += 1;
            if looks.is_multiple_of(RUNS) {
                pause();
            }
        },
    );
    if !there {
        return None;
    }
    with_registry(|r| {
        let e = r.get_mut(&handle)?;
        (found.left, found.bytes) = (e.slots.len(), e.slots.bytes());
        e.sweep_at = found.left.saturating_mul(2);
        Some(found)
    })
}

fn line(handle: u64, f: &Found, forgot: bool, took: Duration) -> String {
    let elsewhere = (f.left + if forgot { f.stale } else { 0 }).saturating_sub(f.live + f.unknown + f.stale);
    format!(
        "mip handle slots, the sweep of handle {handle:#x}: {} show it, {} were written with something else since ({}), {} wait to be made again, \
         {elsewhere} in heaps that are gone or noted meanwhile; {} noted now, {:.1} MiB (took {:.0} ms, the locks for {:.0} us at most)",
        f.live,
        f.stale,
        if forgot { "forgotten" } else { "kept, only counted" },
        f.unknown,
        f.left,
        f.bytes as f64 / 1048576.0,
        took.as_secs_f64() * 1e3,
        f.longest.as_secs_f64() * 1e6,
    )
}

/// Lists by their length: how many there are and the slots in them.
#[derive(Default)]
struct ByLength {
    of: [(usize, usize); 5],
    longest: usize,
}

impl ByLength {
    /// The most slots of a list of each kind but the last. The first three are the sizes a table is full at: up to which
    /// one a list is to stay a table ([`runs::FEW`]) is what the numbers are for.
    const UP_TO: [usize; 4] = [runs::FEW, 2 * runs::FEW, 4 * runs::FEW, FIRST - 1];

    fn add(&mut self, len: usize) {
        let of = &mut self.of[Self::UP_TO.partition_point(|&most| most < len)];
        *of = (of.0 + 1, of.1 + len);
        self.longest = self.longest.max(len);
    }
}

impl std::fmt::Display for ByLength {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        for (most, (lists, slots)) in Self::UP_TO.iter().zip(self.of) {
            write!(f, "up to {most}: {lists} ({slots}), ")?;
        }
        write!(f, "more: {} ({}); the longest {}", self.of[4].0, self.of[4].1, self.longest)
    }
}

/// What all the handles' lists take.
fn all_lists() -> String {
    let (mut handles, mut slots, mut pieces, mut bytes, mut long, mut long_bytes) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut by_length = ByLength::default();
    let held = with_registry(|r| {
        let began = Instant::now();
        for e in r.values() {
            let b = e.slots.bytes();
            handles += 1;
            slots += e.slots.len();
            pieces += e.slots.pieces();
            bytes += b;
            by_length.add(e.slots.len());
            if e.slots.len() >= FIRST {
                long += 1;
                long_bytes += b;
            }
        }
        began.elapsed()
    });
    let mib = |b: usize| b as f64 / 1048576.0;
    format!(
        "mip handle slots, all lists: {handles} handles, {slots} slots noted, {:.1} MiB, those of more than {} slots in {pieces} pieces; of them {long} handles with {FIRST} slots or more, {:.1} MiB (counted \
         under the lock in {:.0} us); lists by length (slots in them): {by_length}",
        mib(bytes),
        runs::FEW,
        mib(long_bytes),
        held.as_secs_f64() * 1e6
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    use super::super::{handle_made, handle_released, slot_made};
    use super::*;
    use crate::descriptor::metal::MetalHeap;

    /// The slots noted at `handle` and their records, in order.
    fn noted_at(handle: u64) -> Vec<((usize, u32), u64)> {
        with_registry(|r| r[&handle].slots.all().iter().map(|(at, slot)| (*at, slot.0)).collect())
    }

    fn note(handle: u64, heap: usize, index: u32, key: u64) {
        slot_made(handle, heap, index, key, &[0; 14], &[0; 16]);
    }

    fn heap(name: &str) -> Option<Arc<MetalHeap>> {
        let heap = MetalHeap::new(false, 600);
        if heap.is_none() {
            println!("SKIPPED {name}: no Metal bridge");
        }
        heap
    }

    #[test]
    fn the_switch_has_three_values() {
        assert_eq!([None, Some("0"), Some(""), Some("yes")].map(parse), [Mode::Off; 4]);
        assert_eq!([Some("1"), Some("count"), Some(" 1 ")].map(parse), [Mode::On, Mode::Count, Mode::On]);
    }

    #[test]
    fn lists_are_counted_by_their_length() {
        let mut by = ByLength::default();
        [0, 1, 896, 897, 1792, 1793, 2000, 3584, 3585, 8191, 8192, 229_377].into_iter().for_each(|len| by.add(len));
        assert_eq!(
            by.to_string(),
            "up to 896: 3 (897), up to 1792: 2 (2689), up to 3584: 3 (7377), up to 8191: 2 (11776), more: 2 (237569); the longest 229377"
        );
    }

    #[test]
    fn a_list_is_swept_when_long_and_then_at_twice_what_was_left() {
        assert!(!due(FIRST - 1, 0) && due(FIRST, 0));
        assert!(!due(FIRST, 2 * FIRST) && due(2 * FIRST, 2 * FIRST));
        assert!(due(FIRST, 20), "few left: at the first length again");
        assert!(!due(1 << 30, usize::MAX), "asked for already");
    }

    #[test]
    fn the_wait_for_a_handle_ends_in_time() {
        let began = Instant::now();
        // (Another test's handle may come first: none here has a list long enough to ask.)
        assert_eq!(next(Some(began + Duration::from_millis(20))), None);
        assert!(began.elapsed() >= Duration::from_millis(20));
    }

    /// A slot the title wrote for another handle goes from the first's list and stays in the other's; one it
    /// emptied goes; one in use, one whose wrap went and one of a heap that is gone stay. Counted, nothing goes.
    #[test]
    fn only_slots_made_from_something_else_are_forgotten() {
        let Some(heap) = heap("only_slots_made_from_something_else_are_forgotten") else { return };
        let at = Arc::as_ptr(&heap) as usize;
        for long in [false, true] {
            let (a, b) = (0x7_1000_0011_u64, 0x7_1000_0012_u64);
            handle_made(a, 0);
            handle_made(b, 0);
            if long {
                with_registry(|r| r.get_mut(&a).unwrap().slots.go_over());
            }
            // (Its record as noted at `a`, and what the heap's slot is made from.)
            for (index, key, now) in [(5, 11, 11), (6, 12, 22), (7, 13, MetalHeap::FORGOTTEN_FOR_TEST), (300, 14, 0), (599, 15, 15)] {
                note(a, at, index, key);
                heap.make_for_test(index, |set| set(now));
            }
            note(b, at, 6, 22);
            note(a, 1, 9, 16);
            let before = noted_at(a);
            let mut pauses = 0;
            let counted = sweep(a, false, || pauses += 1).expect("known");
            assert_eq!((counted.live, counted.unknown, counted.stale, counted.left), (2, 1, 2, 6));
            assert_eq!(noted_at(a), before, "counted only");
            let found = sweep(a, true, || ()).expect("known");
            assert_eq!((found.live, found.unknown, found.stale, found.left), (2, 1, 2, 4));
            assert_eq!(noted_at(a), [((1, 9), 16), ((at, 5), 11), ((at, 7), 13), ((at, 599), 15)]);
            assert_eq!(noted_at(b), [((at, 6), 22)]);
            assert_eq!(with_registry(|r| r[&a].sweep_at), 8);
            assert!(line(a, &found, true, Duration::ZERO).contains(": 2 show it, 2 were written with something else since (forgotten), 1 wait to be made again, 1 in heaps"));
            handle_released(a);
            assert_eq!(sweep(a, true, || ()), None, "released");
            assert_eq!(noted_at(b), [((at, 6), 22)]);
            handle_released(b);
        }
    }

    /// A slot noted at the handle whose heap does not say its record yet: the sweep waits for it to be made.
    #[test]
    fn a_slot_being_made_is_not_forgotten() {
        let Some(heap) = heap("a_slot_being_made_is_not_forgotten") else { return };
        let at = Arc::as_ptr(&heap) as usize;
        let handle = 0x7_1000_0013_u64;
        handle_made(handle, 0);
        heap.make_for_test(5, |set| set(99));
        let swept = AtomicBool::new(false);
        std::thread::scope(|s| {
            let sweeping = heap.make_for_test(5, |set| {
                note(handle, at, 5, 11);
                let sweeping = s.spawn(|| {
                    let found = sweep(handle, true, || ());
                    swept.store(true, Relaxed);
                    found
                });
                std::thread::sleep(Duration::from_millis(50));
                assert!(!swept.load(Relaxed), "it looked at a slot being made");
                set(11);
                sweeping
            });
            let found = sweeping.join().unwrap().expect("known");
            assert_eq!((found.live, found.stale), (1, 0));
        });
        assert_eq!(noted_at(handle), [((at, 5), 11)]);
        handle_released(handle);
    }
}
