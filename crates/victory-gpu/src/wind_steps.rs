//! mac: fewer steps for the title's wind (`VICTORY_WIND_STEPS=<n>`; off by default).
//!
//! The title works out how air moves round the player, on two grids of cells (64 x 64 x 32 and
//! 64 x 64 x 64). One part of it, `CS_ProjectionIteration`, runs ten times in a row: each run carries the
//! pressure one cell further, reading one texture and writing the other, in turn. With `n` only the first
//! `n` runs of a row are recorded.
//!
//! What it changes: no time goes into these runs (they read the pressure and a cell's size), and the
//! pressure begins anew before each row, so the wind is as fast as before and nothing adds up over frames.
//! But the pressure is what leads the air round things, and it then reaches `n` cells and not ten: near
//! walls and behind cars the wind goes round them less. Not the same picture to the last bit.
//!
//! The runs left out are always an even number, so the last one recorded writes the texture the title
//! reads next. How many runs the title makes is known from the row before: the first row after the start is
//! whole. A row of another length than the one before may end on the wrong texture, once.
//!
//! The line every 5 s counts the runs asked for and those left out, a present.
//!
//! After WinMac's `wind_steps.rs` (98853f52, sahib453, GPL-3.0-or-later): the program, the rule of the even
//! number and the row before. The count, and that the row is the list's own, are ours. Plain std, so its
//! tests run everywhere.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// `CS_ProjectionIteration` (the first 16 digits of its container's hash).
pub(crate) const PROGRAM: &str = "a25ed0e3d4d521ba";

/// The runs of the last whole row.
static LAST: AtomicU32 = AtomicU32::new(0);

/// Runs the title asked for, and those of them left out, since the last line.
static ASKED: AtomicU64 = AtomicU64::new(0);
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

/// How many runs of a row are recorded; `None`: all.
pub(crate) fn keep() -> Option<u32> {
    static KEEP: OnceLock<Option<u32>> = OnceLock::new();
    *KEEP.get_or_init(|| {
        let raw = std::env::var("VICTORY_WIND_STEPS").unwrap_or_default();
        let keep = parse(&raw);
        match keep {
            Some(n) => tracing::info!("VICTORY_WIND_STEPS={n}: the title's wind pressure takes {n} steps a row"),
            None if matches!(raw.trim(), "" | "0") => {}
            None => tracing::warn!(value = %raw, "VICTORY_WIND_STEPS: not an even number of 2 or more; off"),
        }
        keep
    })
}

fn parse(value: &str) -> Option<u32> {
    value.trim().parse().ok().filter(|n| *n >= 2 && n % 2 == 0)
}

/// Where a command list is in a row of runs; a list begins outside one.
#[derive(Default)]
pub(crate) struct Row(u32);

impl Row {
    /// Whether the list's next dispatch is left out; `step`: it is a run of [`PROGRAM`].
    pub(crate) fn leaves_out(&mut self, step: bool, keep: u32) -> bool {
        let out = self.next(step, keep, &LAST);
        if step {
            ASKED.fetch_add(1, Ordering::Relaxed);
            LEFT_OUT.fetch_add(u64::from(out), Ordering::Relaxed);
        }
        out
    }

    fn next(&mut self, step: bool, keep: u32, last: &AtomicU32) -> bool {
        if !step {
            if self.0 > 0 {
                last.store(std::mem::take(&mut self.0), Ordering::Relaxed);
            }
            return false;
        }
        let at = self.0;
        self.0 += 1;
        let row = last.load(Ordering::Relaxed);
        row % 2 == 0 && (keep..row).contains(&at)
    }
}

/// A frame was presented: every 5 s, the line. Nothing while the switch is off.
pub(crate) fn presented() {
    if keep().is_none() {
        return;
    }
    static WINDOW: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let mut window = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let (since, presents) = window.get_or_insert_with(|| (Instant::now(), 0));
    *presents += 1;
    if since.elapsed() < Duration::from_secs(5) {
        return;
    }
    let presents = *presents;
    *window = None;
    drop(window);
    let (asked, out) = (ASKED.swap(0, Ordering::Relaxed), LEFT_OUT.swap(0, Ordering::Relaxed));
    tracing::info!("{}", line(presents, asked, out, LAST.load(Ordering::Relaxed)));
}

fn line(presents: u64, asked: u64, out: u64, row: u32) -> String {
    let a = |n: u64| n as f64 / presents.max(1) as f64;
    format!(
        "VICTORY_WIND_STEPS (5 s, {presents} presents): the title's runs {asked} ({:.1} a present), left out {out} ({:.1}), \
         recorded {} ({:.1}); the last row was {row} runs",
        a(asked),
        a(out),
        asked - out.min(asked),
        a(asked - out.min(asked)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The runs recorded in a row of `runs`, and the row's length as kept.
    fn row(runs: u32, keep: u32, last: &AtomicU32) -> [u32; 2] {
        let mut r = Row::default();
        let done = (0..runs).filter(|_| !r.next(true, keep, last)).count() as u32;
        assert!(!r.next(false, keep, last), "another program is never left out");
        [done, last.load(Ordering::Relaxed)]
    }

    #[test]
    fn the_first_row_is_whole_and_later_ones_are_short() {
        let last = AtomicU32::new(0);
        assert_eq!(row(10, 4, &last), [10, 10]);
        assert_eq!(row(10, 4, &last), [4, 10]);
        assert_eq!(row(10, 6, &last), [6, 10]);
    }

    /// Whatever the row's length, an even number is left out once the length is known.
    #[test]
    fn an_even_number_is_left_out() {
        for runs in 1..=20 {
            for keep in [2, 4, 6, 8, 10] {
                let last = AtomicU32::new(0);
                row(runs, keep, &last);
                let done = row(runs, keep, &last)[0];
                assert_eq!((runs - done) % 2, 0, "{runs} runs, {keep} kept");
                assert!(done >= runs.min(keep));
            }
        }
        // A longer row than the one before still ends on the right texture.
        for more in [11, 12, 13] {
            let last = AtomicU32::new(10);
            assert_eq!((more - row(more, 4, &last)[0]) % 2, 0);
        }
    }

    /// The two grids' rows, one after the other in one list with other programs between, are each short.
    #[test]
    fn two_rows_of_a_list_are_counted_apart() {
        let last = AtomicU32::new(10);
        let mut r = Row::default();
        for _ in 0..2 {
            assert_eq!((0..10).filter(|_| !r.next(true, 4, &last)).count(), 4);
            assert!(!r.next(false, 4, &last));
        }
    }

    #[test]
    fn the_switch_takes_even_numbers_only() {
        assert_eq!(parse("4"), Some(4));
        assert_eq!(parse(" 6 "), Some(6));
        for bad in ["", "0", "1", "5", "-2", "x"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_line_says_what_was_and_what_is_left() {
        let l = line(100, 960, 576, 10);
        assert!(l.contains("960 (9.6 a present)") && l.contains("left out 576 (5.8)") && l.contains("recorded 384 (3.8)"), "{l}");
        assert!(line(0, 0, 0, 0).contains("(0.0 a present)"));
    }
}
