//! mac: `VICTORY_WRITING_SHARED=1` (off by default): a write the guards do not see ([`super::Writing`]: DirectStorage's reads
//! into title memory, the title's kernel reads) takes the guard lock shared with others that look, not alone, where there is
//! nothing of ours on its pages; and at its end, where nothing happened since it began.
//!
//! Every such write took the lock alone twice, some 200 of them a frame, and the title's write faults and the threads that
//! make lists wait for the same lock. What it needs of the lock is that no page of it is guarded while it is under way. That
//! is said here, in places of its own that need no lock, **before** the write looks at its pages:
//!
//! - Whoever adds a tracker, guards a page or links two holds the lock alone, and looks at the writes under way in that hold
//!   ([`has`], through `Kept::busy`). If its hold is before the write's look, the write finds the tracker, the guard or the
//!   link and goes the way it always went. If it is after, the write's place is seen and the page is not guarded.
//! - A write that found a tracker, a guarded block or a link marks and opens under the lock alone, as ever.
//! - At the end the place is given up first, then the three counts are read under the lock (`since_opening`). A take that
//!   found all its pages busy steps no count, and need not: it leaves them changed and unguarded. One that took others of the
//!   write's pages, a new tracker and a new link have stepped theirs: then the pages are marked once more, alone, as ever.
//!   A hold after it finds the page's bytes all written. Only with `VICTORY_GUARD_WRITING_LEAN=1`, whose rule that
//!   is; without it every end marks once more.
//!
//! A write with no free place goes the old way whole. `VICTORY_METAL_AB=writing`: the writes begun in every other 64 frames;
//! a write ends the way it began.
//!
//! After the review of 17 December 2026 (its point C10); the code is ours.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::Release, Ordering::SeqCst};

/// Writes under way at once that have a place; there are some twenty threads that make them.
const PLACES: usize = 32;
/// A place: the first page above, how many pages in the low bits; 0 is free.
static UNDER_WAY: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
/// One past the highest place ever taken: no more are looked at, and without the switch none.
static HIGHEST: AtomicUsize = AtomicUsize::new(0);
const COUNT_BITS: u32 = 28;

/// Since the last [`line`]: writes with a place, those with nothing of ours on their pages, those ended under the shared
/// hold, writes that found no place.
pub(super) static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
pub(super) const PLACED: usize = 0;
pub(super) const QUIET: usize = 1;
pub(super) const ENDED: usize = 2;
const NO_PLACE: usize = 3;

pub(super) fn count(what: usize) {
    COUNTS[what].fetch_add(1, Relaxed);
    #[cfg(test)]
    OF_THREAD.with(|n| n.set(std::array::from_fn(|i| n.get()[i] + u64::from(i == what))));
}

/// (on, in half B of `VICTORY_METAL_AB=writing` alone).
fn setting() -> (bool, bool) {
    static SET: OnceLock<(bool, bool)> = OnceLock::new();
    *SET.get_or_init(|| {
        let on = crate::switch::on("VICTORY_WRITING_SHARED");
        let halves = std::env::var("VICTORY_METAL_AB").is_ok_and(|ab| ab.trim() == "writing");
        if on {
            tracing::info!(halves, "VICTORY_WRITING_SHARED=1: a write the guards do not see takes their lock shared where nothing of ours is on its pages");
        } else if halves {
            tracing::warn!("VICTORY_METAL_AB=writing does nothing: its switch (VICTORY_WRITING_SHARED=1) is off");
        }
        (on, on && halves)
    })
}

#[cfg(test)]
thread_local! {
    pub(super) static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// [`COUNTS`] of this thread's writes alone.
    pub(super) static OF_THREAD: std::cell::Cell<[u64; 4]> = const { std::cell::Cell::new([0; 4]) };
}

/// Whether a write that begins now goes this way.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = FORCED.with(std::cell::Cell::get) {
        return on;
    }
    let (on, halves) = setting();
    on && (!halves || crate::frame::half_b(crate::frame::current()))
}

/// A write over the pages `[first, last)` is under way from here on: its place, `None` where there is none for it.
pub(super) fn begin(first: usize, last: usize) -> Option<usize> {
    let pages = last.saturating_sub(first) as u64;
    if pages == 0 || pages >> COUNT_BITS != 0 || first as u64 >> (64 - COUNT_BITS) != 0 {
        return None;
    }
    let word = (first as u64) << COUNT_BITS | pages;
    let place = UNDER_WAY.iter().position(|p| p.load(Relaxed) == 0 && p.compare_exchange(0, word, SeqCst, Relaxed).is_ok());
    // (Seen by whoever takes the guard lock alone after this write's look, by that lock, as the place is.)
    HIGHEST.fetch_max(place.map_or(0, |i| i + 1), SeqCst);
    count(if place.is_some() { PLACED } else { NO_PLACE });
    place
}

/// The write at `place` is over: all its bytes are written.
pub(super) fn end(place: usize) {
    UNDER_WAY[place].store(0, Release);
}

/// Whether a write with a place is under way over `page`.
#[inline]
pub(super) fn has(page: usize) -> bool {
    UNDER_WAY[..HIGHEST.load(Relaxed)].iter().any(|p| {
        let word = p.load(Acquire);
        (page as u64).wrapping_sub(word >> COUNT_BITS) < word & ((1 << COUNT_BITS) - 1)
    })
}

/// The words for the line after the frame summary; `None` without the switch.
pub(crate) fn line(frames: f64) -> Option<String> {
    let (on, halves) = setting();
    let [placed, quiet, ended, none] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed) as f64 / frames.max(1.0));
    on.then(|| {
        format!(
            "VICTORY_WRITING_SHARED=1, a frame{}: {placed:.1} writes; {quiet:.1} begun with the guard lock shared, {ended:.1} ended so; {none:.1} more had no place and went the old way",
            if halves { " (of both halves; only B has any)" } else { "" }
        )
    })
}
