//! mac (`VICTORY_POOL_QUEUE=1` beside `VICTORY_POOL_WAIT=1`, off by default;
//! log only): how long the jobs of the title's pool stand in its queue.
//!
//! `pool_wait` sees a job begin, not since when it could have. So of the time
//! between two jobs one of which waits for the other it cannot tell what
//! stood in the queue behind other jobs from what the title had not put there
//! yet. Every job goes into the queue at one place ([`PUT`], found by Lada:
//! `rcx` the queue, `rdx` the job); its first two instructions are moved into
//! a thunk that notes the job's address and the time first. (The code its end
//! jumps to is entered from +0x2ba92e4 too: with another queue, of no jobs.)
//! When the pool calls the job, the note is taken out again. A job with no
//! note did not stand in the queue: the thread that released it went on to it.
//!
//! On the title's threads no lock is taken and no memory asked for: a table of
//! fixed size ([`Table`]), two places for an address. What it could not keep is counted
//! ([`Table::lost`]): with many of those no number here is to be believed.
//! Its own price is taken too, of one call in [`PRICED`].

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};

#[cfg(windows)]
use crate::hook_set::Hashed;

pub const SWITCH: &str = "VICTORY_POOL_QUEUE";
/// The title's putting of a job into the queue, from the image's base.
#[cfg(windows)]
const PUT: usize = 0x4da41a0;
/// The whole of the function (by its hash, as `pool_wait`'s).
#[cfg(windows)]
const PUT_BYTES: Hashed = Hashed::new(19, "eed22cded97db341");
/// Its first two instructions: what a jump takes the place of.
#[cfg(windows)]
const PUT_MOVED: usize = 11;

const PLACES: usize = 1 << 14;
/// Being written or taken.
const BUSY: usize = 1;
/// One call in this many has its price taken, and another the threads with no job counted.
const PRICED: u64 = 16;

/// The kinds of jobs told apart: nodes of the graphs, then by the weight the title gives them.
pub const KINDS: [&str; 4] = ["nodes", "weight 16", "weight 5", "other weights"];
/// The times in the queue told apart: under so many microseconds, and the rest.
pub const UNDER_US: [u64; 3] = [20, 100, 500];

/// The kind of a job.
pub fn kind(node: bool, weight: u8) -> usize {
    match weight {
        _ if node => 0,
        16 => 1,
        5 => 2,
        _ => 3,
    }
}

/// A job in the queue: its address (0: none), since when, and what its thread ran that put it there (`Slot::runs`; 0: no thread of the pool).
struct Place {
    job: AtomicUsize,
    at: AtomicU64,
    by: AtomicU64,
}

/// The jobs in the queue, by their addresses.
pub struct Table {
    places: [Place; PLACES],
    /// Jobs whose note was written over before they began, or not written.
    lost: AtomicU64,
}

impl Table {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Table {
        Table {
            places: [const { Place { job: AtomicUsize::new(0), at: AtomicU64::new(0), by: AtomicU64::new(0) } }; PLACES],
            lost: AtomicU64::new(0),
        }
    }

    fn places(&self, job: usize) -> [&Place; 2] {
        let i = ((job as u64 >> 3).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - PLACES.ilog2())) as usize;
        [&self.places[i], &self.places[i ^ 1]]
    }

    /// `job` is put into the queue at `at`, on a thread that runs `by`.
    pub fn put(&self, job: usize, at: u64, by: u64) {
        let write = |place: &Place| {
            place.at.store(at, Relaxed);
            place.by.store(by, Relaxed);
            place.job.store(job, Release);
        };
        let places = self.places(job);
        // (Its own note, not taken: its beginning was not seen.)
        for (from, lost) in [(job, 1), (0, 0)] {
            if let Some(place) = places.iter().find(|p| p.job.compare_exchange(from, BUSY, Acquire, Relaxed).is_ok()) {
                self.lost.fetch_add(lost, Relaxed);
                return write(place);
            }
        }
        // Both have others' notes: one is written over, or, if another thread is at it just then, this one is not kept.
        self.lost.fetch_add(1, Relaxed);
        if places[0].job.swap(BUSY, Acquire) != BUSY {
            write(places[0]);
        }
    }

    /// `job` begins: since when it stood in the queue, and what put it there.
    pub fn take(&self, job: usize) -> Option<(u64, u64)> {
        let place = self.places(job).into_iter().find(|p| p.job.load(Relaxed) == job && p.job.compare_exchange(job, BUSY, Acquire, Relaxed).is_ok())?;
        let note = (place.at.load(Relaxed), place.by.load(Relaxed));
        place.job.store(0, Release);
        Some(note)
    }

    pub fn lost(&self) -> u64 {
        self.lost.load(Relaxed)
    }
}

/// How many numbers [`Counts`] holds.
pub const COUNTS: usize = 6 + 2 * KINDS.len() * (UNDER_US.len() + 1);

/// What a thread adds up.
pub struct Counts([AtomicU64; COUNTS]);

/// The same read, or added up over the threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read(pub [u64; COUNTS]);

impl Default for Read {
    fn default() -> Read {
        Read([0; COUNTS])
    }
}

impl Read {
    /// Jobs put into the queue.
    pub fn puts(&self) -> u64 {
        self.0[0]
    }
    /// Jobs begun with no note.
    pub fn straight(&self) -> u64 {
        self.0[1]
    }
    /// The pool's threads with no job as one was put, and how often they were counted.
    pub fn idle(&self) -> [u64; 2] {
        [self.0[2], self.0[3]]
    }
    /// Ticks the notes took: of the calls priced (one in [`PRICED`]) times
    /// that, and of the counts of threads.
    pub fn price(&self) -> u64 {
        self.0[4] * PRICED + self.0[5]
    }
    /// Jobs of a kind that stood in the queue for a time told apart, and the ticks of it.
    pub fn stood(&self, kind: usize, time: usize) -> [u64; 2] {
        let i = 6 + 2 * (kind * (UNDER_US.len() + 1) + time);
        [self.0[i], self.0[i + 1]]
    }
}

impl Counts {
    pub const fn new() -> Counts {
        Counts([const { AtomicU64::new(0) }; COUNTS])
    }

    pub fn read(&self) -> Read {
        Read(self.0.each_ref().map(|n| n.load(Relaxed)))
    }

    fn add(&self, i: usize, n: u64) -> u64 {
        self.0[i].fetch_add(n, Relaxed)
    }

    /// A job was put; `idle` counts the threads with no job (asked now and then).
    pub fn puts(&self, from: u64, now: impl Fn() -> u64, idle: impl FnOnce() -> u64) {
        match self.add(0, 1) % PRICED {
            0 => {
                self.add(2, idle());
                self.add(3, 1);
                self.add(5, now().saturating_sub(from));
            }
            8 => _ = self.add(4, now().saturating_sub(from)),
            _ => {}
        }
    }

    /// A job of `kind` begins, its note asked for at `from`; `stood`: ticks in
    /// the queue (`None`: no note).
    pub fn begins(&self, kind: usize, stood: Option<u64>, from: u64, now: impl Fn() -> u64) {
        let Some(ticks) = stood else {
            self.add(1, 1);
            return;
        };
        let us = ticks / TICKS_IN_US.load(Relaxed).max(1);
        let time = UNDER_US.iter().position(|&under| us < under).unwrap_or(UNDER_US.len());
        let i = 6 + 2 * (kind * (UNDER_US.len() + 1) + time);
        self.add(i + 1, ticks);
        if self.add(i, 1) % PRICED == 8 {
            self.add(4, now().saturating_sub(from));
        }
    }
}

/// Of `pool_wait::now`, by both clocks once they have run together.
static TICKS_IN_US: AtomicU64 = AtomicU64::new(1000);

pub fn set_ticks_in_us(ticks: u64) {
    TICKS_IN_US.store(ticks.max(1), Relaxed);
}

/// (Some 400 KiB; untouched, it takes no memory.)
pub static TABLE: Table = Table::new();
static ARMED: AtomicBool = AtomicBool::new(false);
/// Of the threads that have no slot of the pool.
pub static OTHERS: Counts = Counts::new();

/// Whether the queue is noted.
pub fn armed() -> bool {
    ARMED.load(Relaxed)
}

/// The switch at the title's start, after `pool_wait`'s: the line to print.
///
/// # Safety
/// The image is mapped at `base`, `size` bytes of it, and no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(build: &str, base: usize, size: u32) -> String {
    if !crate::pool_wait::armed() {
        return format!("{SWITCH}=1: NOT placed: it does nothing without {}=1", crate::pool_wait::SWITCH);
    }
    if !build.eq_ignore_ascii_case(crate::pool_wait::KNOWN) || size as usize <= PUT + PUT_BYTES.len() {
        return format!("{SWITCH}=1: NOT placed, nothing written: its place is of another build of the title");
    }
    // SAFETY: the caller's promise; inside the image, just checked.
    match unsafe { put_hook(base + PUT, PUT_BYTES) } {
        Ok(()) => {
            ARMED.store(true, Relaxed);
            format!("{SWITCH}=1: placed (+{PUT:#x}): a job put into the pool's queue is noted first; log only (the lines \"pool wait, the queue\")")
        }
        Err(why) => format!("{SWITCH}=1: NOT placed, nothing written: {why:#}"),
    }
}

/// Has the function at `at` say when it begins, if all of it is `expected`.
///
/// # Safety
/// Mapped code of at least that length that no thread runs; no code jumps into
/// its first [`PUT_MOVED`] bytes past their first, and those are whole
/// instructions that run anywhere.
#[cfg(windows)]
unsafe fn put_hook(at: usize, expected: Hashed) -> anyhow::Result<()> {
    // SAFETY: the caller's mapped code.
    let found = unsafe { std::slice::from_raw_parts(at as *const u8, expected.len()) }.to_vec();
    // (Not what is there: that would be the title's code in the log.)
    anyhow::ensure!(expected.is(&found), "the {} bytes at {at:#x} are not the ones expected", found.len());
    // SAFETY: the caller's promise.
    unsafe { crate::callhook::hook_entry(at, &found[..PUT_MOVED], puts) }
}

/// Code of a test's own noted as the title's is ([`put_hook`]), and the queue taken for noted.
///
/// # Safety
/// As [`put_hook`].
#[cfg(all(test, windows))]
pub(crate) unsafe fn note_ours(at: usize, code: &[u8]) {
    // SAFETY: the caller's promise.
    unsafe { put_hook(at, Hashed::of(code)) }.unwrap();
    ARMED.store(true, Relaxed);
}

/// The routine of the thunk: `rdx` is the job.
#[cfg(windows)]
unsafe extern "C" fn puts(regs: *mut crate::callhook::Regs) {
    use crate::pool_wait::{mine, now, pool};
    let Some(pool) = pool() else { return };
    let slot = mine().map(|i| (i, &pool.slots()[i]));
    let at = now();
    // SAFETY: the thunk's registers.
    TABLE.put(unsafe { (*regs).rdx } as usize, at, slot.map_or(0, |(i, slot)| slot.runs(i)));
    let idle = || pool.slots().iter().filter(|slot| slot.has_no_job()).count() as u64;
    slot.map_or(&OTHERS, |(_, slot)| &slot.queue).puts(at, now, idle);
}

#[cfg(test)]
mod tests {
    use super::*;

    static OURS: Table = Table::new();

    #[test]
    fn a_job_is_found_once_with_its_time_and_what_put_it() {
        assert_eq!(OURS.take(0x1000), None);
        OURS.put(0x1000, 5, 0x77);
        assert_eq!((OURS.take(0x1000), OURS.take(0x1000)), (Some((5, 0x77)), None));
        assert_eq!(OURS.lost(), 0);
    }

    #[test]
    fn what_was_written_over_is_counted() {
        static FULL: Table = Table::new();
        let i = |job| FULL.places(job).map(|p| std::ptr::from_ref(p) as usize).into_iter().min();
        let alike: Vec<usize> = (1..).map(|n| n * 16).filter(|&job| i(job) == i(16)).take(3).collect();
        FULL.put(alike[0], 1, 0);
        FULL.put(alike[0], 2, 0);
        assert_eq!(FULL.lost(), 1, "put again with no beginning seen");
        FULL.put(alike[1], 3, 0);
        assert_eq!(FULL.lost(), 1);
        FULL.put(alike[2], 4, 0);
        assert_eq!(FULL.lost(), 2, "no place for a third");
        let kept: Vec<_> = alike.iter().filter_map(|&job| FULL.take(job)).collect();
        assert!(kept.len() == 2 && kept.contains(&(4, 0)), "{kept:?}");
    }

    /// Jobs handed from thread to thread, many at once: each is found with its own time or counted as lost.
    #[test]
    fn no_job_gets_another_ones_time() {
        static SHARED: Table = Table::new();
        let kept: u64 = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..4u64)
                .map(|t| {
                    scope.spawn(move || {
                        let mut kept = 0;
                        for round in 0..200 {
                            let job = |n: u64| ((t * 1_000_000 + n) * 16 + 16) as usize;
                            (0..500).for_each(|n| SHARED.put(job(n), round * 1000 + n, job(n) as u64));
                            for n in 0..500 {
                                if let Some(note) = SHARED.take(job(n)) {
                                    assert_eq!(note, (round * 1000 + n, job(n) as u64));
                                    kept += 1;
                                }
                            }
                        }
                        kept
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).sum()
        });
        assert!(kept + SHARED.lost() >= 400_000 && kept > 380_000, "{kept} kept, {} lost", SHARED.lost());
    }

    #[test]
    fn times_are_told_apart_by_kind_and_length() {
        let counts = Counts::new();
        for (kind, stood) in [(0, Some(19_999)), (0, Some(20_000)), (1, Some(499_000)), (2, Some(500_000)), (2, Some(700_000)), (3, None)] {
            counts.begins(kind, stood, 0, || 0);
        }
        let read = counts.read();
        assert_eq!((read.stood(0, 0), read.stood(0, 1), read.stood(1, 2)), ([1, 19_999], [1, 20_000], [1, 499_000]));
        assert_eq!((read.stood(2, 3), read.straight()), ([2, 1_200_000], 1));
        (0..32).for_each(|_| counts.puts(10, || 14, || 7));
        let read = counts.read();
        assert_eq!((read.puts(), read.idle(), read.price()), (32, [14, 2], 2 * 4 * PRICED + 2 * 4));
        (0..16).for_each(|_| counts.begins(3, Some(1), 10, || 13));
        assert_eq!(counts.read().price() - read.price(), 3 * PRICED);
        assert_eq!([kind(true, 5), kind(false, 16), kind(false, 5), kind(false, 0)], [0, 1, 2, 3]);
    }

    /// Code of ours in the place of the title's: the job is noted and the function gives what it gave.
    #[cfg(windows)]
    #[test]
    fn code_that_puts_a_job_runs_as_before() {
        // Of our own: mov eax, [rdx + 4]; lea rax, [rax + rax * 2 + 7]; add rax, rcx; ret; four of nothing.
        let code = [0x8B, 0x42, 0x04, 0x48, 0x8D, 0x84, 0x40, 7, 0, 0, 0, 0x48, 0x01, 0xC8, 0xC3, 0x0F, 0x1F, 0x40, 0];
        assert_eq!(code.len(), PUT_BYTES.len());
        let at = crate::callhook::place(put_hook as *const () as usize, &code).unwrap();
        // SAFETY: the code above.
        let run: unsafe extern "C" fn(usize, *const u8) -> usize = unsafe { std::mem::transmute(at) };
        let mut job = [0u8; 16];
        job[4] = 2;
        // SAFETY: code and a job of ours; no other thread runs the code.
        unsafe {
            assert!(put_hook(at, PUT_BYTES).is_err(), "these are not the title's bytes");
            assert_eq!(run(5, job.as_ptr()), 5 + 2 * 3 + 7);
            put_hook(at, Hashed::of(&code)).unwrap();
            assert_eq!(run(5, job.as_ptr()), 5 + 2 * 3 + 7);
            assert!(put_hook(at, Hashed::of(&code)).is_err(), "it is there already");
        }
    }
}
