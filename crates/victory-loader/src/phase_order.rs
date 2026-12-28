//! mac: which render phase a recording thread takes next, and when the
//! recording threads are woken. Two switches, both off by default:
//!
//! - `VICTORY_PHASE_ORDER=1`: the phases that took long lately stand first in
//!   the queue of the recording threads; `=count` reckons and logs the same
//!   and changes nothing.
//! - `VICTORY_PHASE_WAKE=1`: the recording threads are woken once the whole
//!   batch is in the queue, not at its first phase.
//!
//! The render thread puts the phases that can be recorded beside each other
//! into a ring of 128 one after another, wakes the threads at the first, and
//! at the next phase that is not such a one ends the batch: it takes the
//! queue's lock, once for each thread, and puts a zero behind the jobs. Then
//! it waits for the jobs **in their own order** and submits what they
//! recorded. That order is not the ring's and is not touched, so the GPU gets
//! the same lists in the same order. What changes is which thread records
//! what, and when: a long phase that stands last in a batch begins when the
//! others are nearly done, and the render thread waits for it alone.
//!
//! In place of the first of those locks ours takes the lock, sorts what is in
//! the ring up to the first zero, and wakes the threads if their waking was
//! held. Without `VICTORY_PHASE_WAKE` they have already taken what they
//! could, and what is left is sorted.
//!
//! What goes first: phases whose mean time (7/8 of the old, 1/8 of the new)
//! is [`HEAVY_US`] or more, the longest first; at most [`MOST`], and at most
//! the number of threads less two, so that two threads always take the rest
//! as it stood. That matters: a phase may wait inside for another of its
//! batch, and one that stood before it still has a thread to run on. A phase
//! that waits for a semaphore not yet given is not moved forward.
//!
//! What it does not know: a phase that needs another's work with no semaphore
//! would have been safe by its late place alone. The title hands such phases
//! to several threads at once, so none is known; it is why the switch is off.
//!
//! The waking held costs what the render thread takes to fill the queue; the
//! line says how long that is, also where it is not held. A list that ended
//! with phases in the queue and none behind them would never wake the threads
//! (the title would wake them and submit nothing): none is known. They would
//! be woken with the next batch, whose threads are then counted by the
//! title's own word and not by the wakings of both.
//!
//! The title leaves out what finds the queue full, a batch's end too, and
//! then waits for a thread that was never told of it. With the threads awake
//! the queue empties as it fills; with the waking held nobody empties it. So
//! once a batch has put more phases in it than half of what it holds the
//! waking is held no more. The line says how many the longest batch put
//! there, counted by the place the title writes at, so also with the threads
//! awake; no batch near that is known.
//!
//! From vodka-macos (GPL-3.0-or-later, apps/larp/src/subrender.rs,
//! `LARP_SUBRENDER_LPT`, there after larp-frontier): the places, the bounds
//! and the rule for semaphores. Not taken: the split of the lighting phases,
//! the threads' own choice at each phase they take, and the raised priority
//! of single phases. Only offsets are stored, no code of the title's.

// (Placed on Windows alone; the order itself is tested natively as well.)
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};

pub const ORDER: &str = "VICTORY_PHASE_ORDER";
pub const WAKE: &str = "VICTORY_PHASE_WAKE";

/// The ring's length.
const RING: usize = 128;
/// From what mean time on a phase is moved to the front.
const HEAVY_US: u32 = 1_200;
/// How many are, at most.
const MOST: usize = 6;
/// A single time is taken for this at most (a hitch is not a phase's weight).
const LONGEST_US: u32 = 50_000;
/// Phases told apart by their number; what lies past them shares the last.
const PHASES: usize = 256;
const LINE_EVERY_NS: u64 = 5_000_000_000;

/// The phases' mean times, in microseconds (0: not recorded yet).
static MEANS: [AtomicU32; PHASES] = [const { AtomicU32::new(0) }; PHASES];

fn mean(old: u32, us: u32) -> u32 {
    let us = us.min(LONGEST_US);
    if old == 0 { us } else { ((u64::from(old) * 7 + u64::from(us)) / 8) as u32 }
}

/// Phase `number` was recorded in `ns`.
pub(crate) fn took(number: u32, ns: u64) {
    let of = &MEANS[(number as usize).min(PHASES - 1)];
    // (Two threads at one number may lose a time: it is a mean.)
    of.store(mean(of.load(Relaxed), (ns / 1000).min(u64::from(u32::MAX)) as u32), Relaxed);
}

fn mean_of(number: u32) -> u32 {
    MEANS[(number as usize).min(PHASES - 1)].load(Relaxed)
}

/// The phases of a batch whose first and last stand at these places of the
/// ring.
fn batch(first: u32, last: u32) -> usize {
    last.wrapping_sub(first) as usize % RING + 1
}

/// How many phases may go first with this many threads.
fn room(threads: usize) -> usize {
    threads.saturating_sub(2).min(MOST)
}

/// The order of phases that weigh `weights` (0: may not be moved forward), as
/// places in it: the heaviest `room` of the heavy ones, equal ones as they
/// stood, then the others as they stood. How many went first.
fn order(weights: &[u32], room: usize, out: &mut [u8; RING]) -> usize {
    let n = weights.len().min(RING);
    let mut first = [false; RING];
    let mut put = 0;
    while put < room {
        let next = (0..n).filter(|&j| !first[j] && weights[j] >= HEAVY_US).max_by_key(|&j| (weights[j], std::cmp::Reverse(j)));
        let Some(j) = next else { break };
        first[j] = true;
        out[put] = j as u8;
        put += 1;
    }
    let mut at = put;
    for j in (0..n).filter(|&j| !first[j]) {
        out[at] = j as u8;
        at += 1;
    }
    put
}

/// Sums since the last line; the render thread alone writes them.
struct Counts {
    batches: AtomicU64,
    phases: AtomicU64,
    /// Batches whose order changed, and the phases that went forward.
    changed: AtomicU64,
    forward: AtomicU64,
    /// Heavy phases that waited for a semaphore.
    not_ready: AtomicU64,
    /// From the first phase in the queue to the batch's end.
    filling: AtomicU64,
    longest_filling: AtomicU64,
    /// The most phases of a batch, whether or not a thread took some before
    /// its end.
    most: AtomicU64,
    said: AtomicU64,
}

static COUNTS: Counts = Counts::new();

/// A batch filled more than half of the queue: the waking is held no more
/// (the module notes).
static CROWDED: AtomicBool = AtomicBool::new(false);

/// `cell += n`, for a cell one thread alone writes.
fn add(cell: &AtomicU64, n: u64) {
    cell.store(cell.load(Relaxed) + n, Relaxed);
}

impl Counts {
    const fn new() -> Self {
        const fn zero() -> AtomicU64 {
            AtomicU64::new(0)
        }
        Self {
            batches: zero(),
            phases: zero(),
            changed: zero(),
            forward: zero(),
            not_ready: zero(),
            filling: zero(),
            longest_filling: zero(),
            most: zero(),
            said: zero(),
        }
    }

    /// A batch of `queued` phases ended `ns` after its first.
    fn filled(&self, ns: u64, queued: usize) {
        add(&self.batches, 1);
        self.most.store(self.most.load(Relaxed).max(queued as u64), Relaxed);
        add(&self.filling, ns);
        self.longest_filling.store(self.longest_filling.load(Relaxed).max(ns), Relaxed);
    }

    /// `places`: the batch's order, the first `first` of it put (or to be
    /// put) at the front.
    fn ordered(&self, places: &[u8], first: usize, not_ready: u64) {
        add(&self.phases, places.len() as u64);
        add(&self.not_ready, not_ready);
        let forward = places[..first].iter().enumerate().filter(|&(to, &from)| usize::from(from) > to).count();
        if forward != 0 {
            add(&self.changed, 1);
            add(&self.forward, forward as u64);
        }
    }

    /// The line, where one is due at `now`.
    fn due(&self, now: u64, how: How) -> Option<String> {
        let said = self.said.load(Relaxed);
        if said == 0 {
            self.said.store(now.max(1), Relaxed);
            return None;
        }
        if now.saturating_sub(said) < LINE_EVERY_NS {
            return None;
        }
        self.said.store(now, Relaxed);
        Some(self.line(how))
    }

    /// What was counted since the last line, which begins the count again.
    fn line(&self, how: How) -> String {
        let take = |cell: &AtomicU64| cell.swap(0, Relaxed);
        let batches = take(&self.batches);
        let per = |n: u64| n as f64 / batches.max(1) as f64;
        let mut line = format!(
            "render phases, 5 s: {batches} batches; filling the queue takes {:.3} ms of a batch, {:.3} at most; the longest batch put {} phases in it, of {RING} it holds",
            per(take(&self.filling)) / 1e6,
            take(&self.longest_filling) as f64 / 1e6,
            take(&self.most),
        );
        line += match how.wake {
            false => "; the threads woken before it",
            true if CROWDED.load(Relaxed) => "; the threads woken before it again: a batch filled more than half of the queue (VICTORY_PHASE_WAKE=1)",
            true => "; the threads woken after it (VICTORY_PHASE_WAKE=1)",
        };
        let [phases, changed, forward, not_ready] = [&self.phases, &self.changed, &self.forward, &self.not_ready].map(take);
        if how.order != Order::Off {
            let on = how.order == Order::On;
            line += &format!(
                "; {:.1} phases of a batch in the queue at its end, {} {forward} heavy ones forward in {changed} batches, {not_ready} heavy ones waited for a semaphore ({ORDER}={})",
                per(phases),
                if on { "put" } else { "would put" },
                if on { "1" } else { "count" },
            );
        }
        line
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    Off,
    Count,
    On,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct How {
    order: Order,
    wake: bool,
}

/// What the two switches ask for.
fn asked(order: Option<&str>, wake: Option<&str>) -> Result<How, String> {
    let order = match order.map(str::trim) {
        None | Some("" | "0") => Order::Off,
        Some("1") => Order::On,
        Some("count") => Order::Count,
        Some(other) => return Err(format!("{ORDER}={other} is not 0, 1 or count")),
    };
    let wake = match wake.map(str::trim) {
        None | Some("" | "0") => false,
        Some("1") => true,
        Some(other) => return Err(format!("{WAKE}={other} is not 0 or 1")),
    };
    Ok(How { order, wake })
}

#[cfg(windows)]
mod place {
    use super::*;
    use crate::detour::call_site;
    use crate::phase_count::{BUILD, phase};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicI32, AtomicUsize};
    use std::time::Instant;

    /// The queue: the ring of jobs (a job's first word is its phase), the
    /// place last read, and how many are in it. The next is one past the
    /// place last read. All of it is the lock's.
    const QUEUE: usize = 0x9c3_ba30;
    const READ: usize = 0x9c3_be4c;
    /// The place last written, by the render thread alone.
    const WRITTEN: usize = 0x9c3_be48;
    const COUNT: usize = 0x9c3_be50;
    /// How many recording threads the title wakes for a batch, which it
    /// writes just before it does.
    const WOKEN: usize = 0x9c3_d7dc;

    /// The calls, as where they are and what they call: the waking of a
    /// thread at a batch's first phase, the lock at a batch's end, a
    /// recording thread's run of a job.
    pub(super) const WAKES: (usize, usize) = (0x43c_407a, 0x5930);
    pub(super) const LOCKS: (usize, usize) = (0x43c_3b41, 0x4e9_b640);
    pub(super) const RUNS: (usize, usize) = (0x43c_430f, 0x43c_4370);

    /// The five bytes of a direct call at `from` of `to`.
    pub(super) fn call((from, to): (usize, usize)) -> [u8; 5] {
        let [a, b, c, d] = (to.wrapping_sub(from + 5) as u32).to_le_bytes();
        [0xe8, a, b, c, d]
    }

    /// The image, from before the calls are ours; and what is done, once
    /// all of them are (until then ours only pass on).
    static BASE: AtomicUsize = AtomicUsize::new(0);
    static HOW: OnceLock<How> = OnceLock::new();

    /// The threads whose waking is held, how many the batch under way has
    /// woken or held, and when it began. The render thread's alone.
    static HELD: [AtomicUsize; 16] = [const { AtomicUsize::new(0) }; 16];
    static THREADS: AtomicUsize = AtomicUsize::new(0);
    static BEGAN: AtomicU64 = AtomicU64::new(0);
    /// The place of its first phase in the ring.
    static FIRST: AtomicU32 = AtomicU32::new(0);

    fn now() -> u64 {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
    }

    type Function = extern "system" fn(usize, usize, usize, usize) -> u64;

    fn title(function: usize) -> Function {
        // SAFETY: the title's own function that the replaced call names; it
        // takes four arguments of a word at most.
        unsafe { std::mem::transmute::<usize, Function>(BASE.load(Relaxed) + function) }
    }

    /// In place of the waking of one recording thread.
    extern "system" fn wake(event: usize, b: usize, c: usize, d: usize) -> u64 {
        let Some(&how) = HOW.get() else { return title(WAKES.1)(event, b, c, d) };
        let k = THREADS.load(Relaxed);
        if k == 0 {
            let now = now();
            // (Before the batch, with no lock held; its time is not the filling's.)
            if let Some(line) = COUNTS.due(now, how) {
                tracing::info!("{line}");
            }
            // SAFETY: the title's own word, which this thread alone writes;
            // the batch's first phase is in the ring.
            FIRST.store(unsafe { *((BASE.load(Relaxed) + WRITTEN) as *const u32) }, Relaxed);
            BEGAN.store(self::now(), Relaxed);
        }
        THREADS.store(k + 1, Relaxed);
        if how.wake
            && !CROWDED.load(Relaxed)
            && let Some(held) = HELD.get(k)
        {
            held.store(event, Relaxed);
            return 1;
        }
        title(WAKES.1)(event, b, c, d)
    }

    /// In place of the queue's lock at a batch's end, which is taken once for
    /// each thread: at the first, the order and the held wakings.
    extern "system" fn lock(mutex: usize, b: usize, c: usize, d: usize) -> u64 {
        let result = title(LOCKS.1)(mutex, b, c, d);
        let Some(&how) = HOW.get() else { return result };
        let threads = THREADS.swap(0, Relaxed);
        if threads == 0 {
            return result;
        }
        let base = BASE.load(Relaxed);
        // SAFETY: the title's own words, which the render thread alone, which
        // is here, writes; the batch's end is not in the ring yet.
        let (written, woken) = unsafe { (*((base + WRITTEN) as *const u32), *((base + WOKEN) as *const u32) as usize) };
        let queued = batch(FIRST.load(Relaxed), written);
        COUNTS.filled(now().saturating_sub(BEGAN.load(Relaxed)), queued);
        if how.wake && queued > RING / 2 {
            CROWDED.store(true, Relaxed);
        }
        if how.order != Order::Off {
            // SAFETY: the queue's lock is held.
            unsafe { sort(base, room(threads.min(woken)), how.order == Order::On) };
        }
        for held in &HELD[..threads.min(HELD.len())] {
            let event = held.swap(0, Relaxed);
            if event != 0 {
                title(WAKES.1)(event, 0, 0, 0);
            }
        }
        result
    }

    /// Sorts what is in the queue up to the first zero, or only counts it.
    ///
    /// # Safety
    /// `base` is the image's, and the queue's lock is held.
    unsafe fn sort(base: usize, room: usize, write: bool) {
        // SAFETY: the title's own words, which nobody changes under the lock.
        let (read, count) = unsafe { (*((base + READ) as *const u32) as usize, *((base + COUNT) as *const u32) as usize) };
        if count > RING {
            return;
        }
        let slot = |j: usize| (base + QUEUE + ((read + 1 + j) % RING) * 8) as *mut usize;
        let (mut jobs, mut weights) = ([0usize; RING], [0u32; RING]);
        let (mut n, mut not_ready) = (0, 0);
        while n < count {
            // SAFETY: inside the ring, under the lock.
            let job = unsafe { slot(n).read() };
            if job == 0 {
                break;
            }
            // SAFETY: a job in the queue and its phase live until the render
            // thread, which is here, has waited for the job. A phase's first
            // word is its semaphore or zero.
            let (semaphore, number) = unsafe {
                let of = *(job as *const usize);
                (*(of as *const usize), *((of + phase::NUMBER) as *const u32))
            };
            jobs[n] = job;
            weights[n] = mean_of(number);
            // Given and not taken yet is below zero: whoever takes it adds
            // one and waits if that is above zero.
            // SAFETY: the semaphore of a phase that lives, as above.
            if semaphore != 0 && unsafe { &*(semaphore as *const AtomicI32) }.load(Acquire) >= 0 {
                not_ready += u64::from(weights[n] >= HEAVY_US);
                weights[n] = 0;
            }
            n += 1;
        }
        let mut places = [0; RING];
        let first = order(&weights[..n], room, &mut places);
        COUNTS.ordered(&places[..n], first, not_ready);
        if write && first != 0 {
            for (to, &from) in places[..n].iter().enumerate() {
                // SAFETY: as where they were read.
                unsafe { slot(to).write(jobs[usize::from(from)]) };
            }
        }
    }

    /// In place of a recording thread's run of a job, for the phase's time.
    extern "system" fn run(at: usize, b: usize, c: usize, d: usize) -> u64 {
        // SAFETY: the job the title is about to run; its phase lives until
        // the render thread has waited for the job, which ends after this.
        let number = unsafe { *((*(at as *const usize) + phase::NUMBER) as *const u32) };
        let from = now();
        let result = title(RUNS.1)(at, b, c, d);
        took(number, now() - from);
        result
    }

    /// Makes the calls ours, or says why it is not done.
    ///
    /// # Safety
    /// As [`at_start`].
    unsafe fn put(base: usize, how: How, timed: bool) -> Result<(), String> {
        let ours: [((usize, usize), Function); 3] = [(WAKES, wake as Function), (LOCKS, lock as Function), (RUNS, run as Function)];
        // (The times are needed for the order alone, and may be told to us.)
        let ours = if how.order != Order::Off && !timed { &ours[..] } else { &ours[..2] };
        for &(place, _) in ours {
            // SAFETY: inside the mapped image, by contract.
            if unsafe { std::slice::from_raw_parts((base + place.0) as *const u8, 5) } != call(place) {
                return Err(format!("the call at +{:#x} is another one", place.0));
            }
        }
        now(); // (the clock's start is made here, not in a phase)
        BASE.store(base, Relaxed);
        for (k, &(place, hook)) in ours.iter().enumerate() {
            // SAFETY: a direct call, its bytes just compared; ours passes the
            // arguments on to the function it named and gives its result.
            if let Err(e) = unsafe { call_site(base + place.0, &call(place), hook as usize) } {
                // (`HOW` is not set: the ones placed pass on.)
                return Err(format!("the call at +{:#x} was not replaced, {k} before it pass on: {e}", place.0));
            }
        }
        let _ = HOW.set(how);
        Ok(())
    }

    /// Places it in the image of `size` bytes mapped at `base`, whose
    /// original's BLAKE3 (hex) is `build`, as the two switches ask. `timed`:
    /// `VICTORY_PHASE_COUNT` has the recording threads' call and tells
    /// [`took`]. The start-up line, if anything is asked for.
    ///
    /// # Safety
    /// The title's image is mapped at `base` for `size` bytes and stays so;
    /// no thread runs its code yet.
    pub unsafe fn at_start(order: Option<&str>, wake: Option<&str>, build: &str, base: usize, size: u32, timed: bool) -> Option<String> {
        let how = match asked(order, wake) {
            Ok(How { order: Order::Off, wake: false }) => return None,
            Ok(how) => how,
            Err(why) => return Some(format!("as the title has them: {why}")),
        };
        let known = build.get(..BUILD.len()).is_some_and(|start| start.eq_ignore_ascii_case(BUILD));
        let done = if known && WOKEN + 4 <= size as usize {
            // SAFETY: the caller's promise; every place is inside the image.
            unsafe { put(base, how, timed) }
        } else {
            Err("not the build it was written for".into())
        };
        Some(match done {
            Ok(()) => {
                let order = match how.order {
                    Order::Off => "in the title's order",
                    Order::Count => "in the title's order, another one is counted (VICTORY_PHASE_ORDER=count)",
                    Order::On => "the long ones first (VICTORY_PHASE_ORDER=1)",
                };
                let wake = if how.wake { "once the queue is filled (VICTORY_PHASE_WAKE=1)" } else { "at the first phase, as the title does" };
                format!("taken by the recording threads {order}; the threads are woken {wake}")
            }
            Err(why) => format!("as the title has them ({ORDER}, {WAKE}): {why}"),
        })
    }
}

#[cfg(windows)]
pub use place::at_start;

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(weights: &[u32], room: usize) -> (Vec<u8>, usize) {
        let mut out = [0; RING];
        let first = order(weights, room, &mut out);
        (out[..weights.len()].to_vec(), first)
    }

    #[test]
    fn the_long_ones_go_first_and_the_rest_stays() {
        assert_eq!(sorted(&[100, 1200, 0, 5000, 1199, 3000], 4), (vec![3, 5, 1, 0, 2, 4], 3));
        // Equal ones as they stood; no more than there is room for.
        assert_eq!(sorted(&[10, 2000, 2000, 2000], 2), (vec![1, 2, 0, 3], 2));
        for (weights, room) in [(&[9000, 100, 8000][..], 0), (&[100, 200, 300][..], 4), (&[][..], 4)] {
            assert_eq!(sorted(weights, room), ((0..weights.len() as u8).collect(), 0));
        }
    }

    /// Whatever the weights, each phase is in the queue once.
    #[test]
    fn a_full_queue_keeps_every_phase() {
        let weights: Vec<u32> = (0..RING as u32).map(|j| j * 7919 % 6000).collect();
        for room in [0, 1, 4, 6, RING] {
            let (mut places, first) = sorted(&weights, room);
            assert!(first <= room);
            places.sort_unstable();
            assert_eq!(places, (0..RING as u8).collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_batch_is_counted_round_the_ring() {
        assert_eq!([(5, 5), (5, 34), (120, 3), (1, 0)].map(|(first, last)| batch(first, last)), [1, 30, 12, 128]);
    }

    #[test]
    fn two_threads_take_the_rest() {
        assert_eq!([0, 1, 2, 3, 5, 6, 8, 16].map(room), [0, 0, 0, 1, 3, 4, 6, 6]);
    }

    #[test]
    fn a_mean_begins_at_the_first_time_and_a_hitch_is_cut() {
        assert_eq!(mean(0, 800), 800);
        assert_eq!(mean(800, 1600), 900);
        assert_eq!(mean(0, 900_000), LONGEST_US);
        took(77, 2_000_000);
        assert_eq!(mean_of(77), 2000);
        // Past the table: one place for all of them.
        took(9999, 3_000_000);
        assert_eq!(mean_of(PHASES as u32 - 1), 3000);
    }

    #[test]
    fn the_switches() {
        let off = How { order: Order::Off, wake: false };
        for value in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert_eq!(asked(value, value), Ok(off));
        }
        assert_eq!(asked(Some("1"), None), Ok(How { order: Order::On, ..off }));
        assert_eq!(asked(Some("count"), Some("1")), Ok(How { order: Order::Count, wake: true }));
        assert!(asked(Some("2"), None).unwrap_err().contains(ORDER));
        assert!(asked(None, Some("count")).unwrap_err().contains(WAKE));
    }

    #[test]
    fn a_line_comes_every_five_seconds_and_begins_again() {
        let counts = Counts::new();
        let how = How { order: Order::Count, wake: false };
        assert_eq!(counts.due(1, how), None);
        counts.filled(2_000_000, 30);
        counts.filled(1_000_000, 12);
        counts.ordered(&[2, 0, 1], 1, 1);
        // A long one that stood first already is not forward.
        counts.ordered(&[0, 1, 2], 1, 0);
        assert_eq!(counts.due(LINE_EVERY_NS, how), None);
        let line = counts.due(1 + LINE_EVERY_NS, how).unwrap();
        for part in [
            "2 batches",
            "1.500 ms of a batch, 2.000 at most",
            "put 30 phases in it, of 128",
            "woken before",
            "3.0 phases of a batch",
            "would put 1 heavy ones forward in 1 batches",
            "1 heavy ones waited",
            "=count",
        ] {
            assert!(line.contains(part), "{part}: {line}");
        }
        let line = counts.line(How { order: Order::Off, wake: true });
        assert!(line.contains(" 0 batches") && line.contains("woken after") && !line.contains(ORDER), "{line}");
    }

    #[cfg(windows)]
    #[test]
    fn another_build_is_left_alone() {
        // SAFETY: nothing is read: the switches or the build are refused first.
        let said = |order, wake, build| unsafe { at_start(order, wake, build, 0x1000, u32::MAX, false) };
        assert_eq!(said(None, Some("0"), "b99f876b74d4a77f"), None);
        assert!(said(Some("1"), None, "c99f876b74d4a77f").unwrap().contains("not the build"));
        assert!(said(None, Some("x"), "b99f876b74d4a77f").unwrap().contains(WAKE));
    }

    /// An image of ours with other bytes at the calls: refused, and not a
    /// byte of it changes.
    #[cfg(windows)]
    #[test]
    fn other_bytes_at_a_call_are_refused() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        const SIZE: usize = 0xa00_0000;
        const PAGE: usize = 0x1000;
        // SAFETY: a reservation of ours, of which the calls' page alone is
        // committed; let go below.
        let base = unsafe { VirtualAlloc(std::ptr::null(), SIZE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        let (from, to) = (place::LOCKS.0 / PAGE * PAGE, (place::RUNS.0 / PAGE + 1) * PAGE);
        // SAFETY: inside the reservation above.
        assert!(!unsafe { VirtualAlloc((base + from) as *const _, to - from, MEM_COMMIT, PAGE_READWRITE) }.is_null());
        // SAFETY: the pages just committed, ours alone.
        let code = unsafe { std::slice::from_raw_parts_mut((base + from) as *mut u8, to - from) };
        // Right but for the last byte of one of them.
        for place in [place::WAKES, place::LOCKS, place::RUNS] {
            code[place.0 - from..place.0 - from + 5].copy_from_slice(&place::call(place));
        }
        code[place::LOCKS.0 - from + 4] ^= 1;
        let before = code.to_vec();
        // SAFETY: an image of ours, of which only the calls' bytes are read
        // before it is refused.
        let said = unsafe { at_start(Some("1"), Some("1"), "b99f876b74d4a77f", base, SIZE as u32, false) }.unwrap();
        assert!(said.contains("is another one"), "{said}");
        assert!(code == &before[..], "the refused image was changed");
        // SAFETY: the reservation above, no longer used.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// The three calls in the user's own copy of the image.
    #[cfg(windows)]
    #[test]
    fn the_calls_are_in_the_titles_image() {
        let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty()) else {
            println!("SKIPPED the_calls_are_in_the_titles_image: VICTORY_TEST_TITLE_IMAGE names no image");
            return;
        };
        let file = std::fs::read(path).expect("the image");
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let sections = word(pe + 6) & 0xffff;
        let table = pe + 24 + (word(pe + 20) & 0xffff);
        let in_file = |rva: usize| {
            (0..sections).map(|i| table + 40 * i).find(|&s| (word(s + 12)..word(s + 12) + word(s + 16)).contains(&rva)).map(|s| rva - word(s + 12) + word(s + 20)).expect("a section")
        };
        for place in [place::WAKES, place::LOCKS, place::RUNS] {
            let at = in_file(place.0);
            assert_eq!(file[at..at + 5], place::call(place), "+{:#x}", place.0);
        }
    }
}
