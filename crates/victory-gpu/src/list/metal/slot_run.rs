//! mac: `VICTORY_SLOT_RUN=ahead|count` (off by default): the slots a stage's tables name are asked for from memory together,
//! before the first of them is looked at.
//!
//! The title goes round a ring of over a million slots, so what is kept for one (its record in the title's heap, and the
//! key and the entry of ours) has left the caches when it comes round again. A stage looks at some eight slots, one after
//! the other, and waits for the memory of each. `ahead` asks for the lines of all of them first: a hint to the processor,
//! which nothing but time depends on.
//!
//! `VICTORY_SLOT_LATE=close` makes most changed slots elsewhere, and a draw then only looks at their records and keys.
//! Whether this still gains anything beside it is what the line is for: of one stage in [`TIMED`] it has the time of the
//! looking and of the making, a slot, over all threads. `count` has the line alone. `VICTORY_METAL_AB=slot_run` with
//! `ahead`: in every other 64 frames, and the line has both halves.
//!
//! Only where a stage's arguments are made by its plan (`VICTORY_ARGS_PLAN=1`).
//!
//! After HybridMac's `WINMAC_SLOT_RUN` (`crates/winmac-gpu/src/descriptor/run.rs`, GPL-3.0-or-later), of which this is the
//! asking ahead alone. Not taken: its writing of a stage's changed slots under locks taken once, which its slots of buffer
//! views, its locks by thread and its kept texture entries go with.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    Count,
    Ahead,
    /// [`Mode::Ahead`] in half B of `VICTORY_METAL_AB=slot_run`.
    Halves,
}

fn mode_of(value: Option<&str>, ab: Option<&str>) -> Mode {
    match (value.map(str::trim), ab.map(str::trim)) {
        (Some("count"), _) => Mode::Count,
        (Some("ahead"), Some("slot_run")) => Mode::Halves,
        (Some("ahead"), _) => Mode::Ahead,
        _ => Mode::Off,
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static FORCED: Cell<Option<Mode>> = const { Cell::new(None) };
}

fn mode() -> Mode {
    #[cfg(test)]
    if let Some(mode) = FORCED.get() {
        return mode;
    }
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let (value, ab) = (std::env::var("VICTORY_SLOT_RUN").ok(), std::env::var("VICTORY_METAL_AB").ok());
        let mode = mode_of(value.as_deref(), ab.as_deref());
        match mode {
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => tracing::warn!(?value, "VICTORY_SLOT_RUN is ahead or count: it does nothing"),
            Mode::Off if ab.is_some_and(|ab| ab.trim() == "slot_run") => tracing::warn!("VICTORY_METAL_AB=slot_run does nothing: its switch (VICTORY_SLOT_RUN=ahead) is off"),
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_SLOT_RUN=count: the time a stage takes to look at its slots and to make the changed ones is sampled; nothing else changes"),
            Mode::Ahead | Mode::Halves => tracing::info!(halves = mode == Mode::Halves, "VICTORY_SLOT_RUN=ahead: the slots of a stage are asked for from memory together before they are looked at"),
        }
        mode
    })
}

/// One stage in this many is timed, on each thread.
const TIMED: u32 = 64;

const STAGES: usize = 0;
const SLOTS: usize = 1;
const LEFT: usize = 2;
const MADE: usize = 3;
const LOOK_NS: usize = 4;
const MAKE_NS: usize = 5;
const COUNTERS: usize = 6;
/// Of the stages timed, by the half: without the asking ahead and with it.
static COUNTS: [[AtomicU64; COUNTERS]; 2] = [const { [const { AtomicU64::new(0) }; COUNTERS] }; 2];

/// One stage's going through its slots.
pub(super) struct Stage {
    ahead: bool,
    /// The clock at its beginning, then at the end of the looking.
    timed: Option<Instant>,
}

/// A stage begins with its slots; `None` without the switch.
#[inline]
pub(super) fn begin() -> Option<Stage> {
    match mode() {
        Mode::Off => None,
        mode => Some(Stage::new(mode)),
    }
}

impl Stage {
    fn new(mode: Mode) -> Stage {
        thread_local! {
            static MET: Cell<u32> = const { Cell::new(0) };
        }
        let met = MET.get();
        MET.set(met.wrapping_add(1));
        Stage {
            ahead: match mode {
                Mode::Ahead => true,
                Mode::Halves => crate::frame::half_b(crate::frame::current()),
                _ => false,
            },
            timed: met.is_multiple_of(TIMED).then(Instant::now),
        }
    }

    /// Whether the stage's slots are to be asked for first.
    #[inline]
    pub(super) fn asks(&self) -> bool {
        self.ahead
    }

    fn add(&self, what: usize, n: u64) {
        COUNTS[usize::from(self.ahead)][what].fetch_add(n, Relaxed);
    }

    /// Its `slots` are looked at: `left` changed ones are left to others, `made` are to be made.
    #[inline]
    pub(super) fn looked(&mut self, slots: usize, left: usize, made: usize) {
        if let Some(from) = self.timed {
            let now = Instant::now();
            self.timed = Some(now);
            for (what, n) in [(STAGES, 1), (SLOTS, slots as u64), (LEFT, left as u64), (MADE, made as u64), (LOOK_NS, now.duration_since(from).as_nanos() as u64)] {
                self.add(what, n);
            }
        }
    }

    /// They are made.
    #[inline]
    pub(super) fn done(self) {
        if let Some(from) = self.timed {
            self.add(MAKE_NS, from.elapsed().as_nanos() as u64);
        }
    }
}

/// Asks for the cache line at `at`.
#[inline(always)]
pub(crate) fn ask(at: *const u8) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: a hint; an address that is not mapped is let be.
    unsafe {
        std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(at.cast());
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = at;
}

/// The line with the frame summary; nothing without the switch.
pub(crate) fn log(frames: f64) {
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    let counts = COUNTS.each_ref().map(|half| half.each_ref().map(|n| n.swap(0, Relaxed)));
    let frames = if mode == Mode::Halves { frames / 2.0 } else { frames }.max(1.0);
    tracing::info!("{}", line(mode, counts, frames));
}

/// `frames`: of each half.
fn line(mode: Mode, counts: [[u64; COUNTERS]; 2], frames: f64) -> String {
    let half = |n: [u64; COUNTERS]| {
        let a_frame = |what: usize| n[what] as f64 * f64::from(TIMED) / frames;
        let each = |ns: usize, of: usize| n[ns] as f64 / n[of].max(1) as f64;
        format!(
            "{:.0} stages with {:.1} slots each, looking {:.0} ns a slot, {:.3} ms; {:.0} changed slots left to the closing of lists, {:.0} made, {:.0} ns each, {:.3} ms",
            a_frame(STAGES),
            each(SLOTS, STAGES),
            each(LOOK_NS, SLOTS),
            a_frame(LOOK_NS) / 1e6,
            a_frame(LEFT),
            a_frame(MADE),
            each(MAKE_NS, MADE),
            a_frame(MAKE_NS) / 1e6
        )
    };
    let (what, said) = match mode {
        Mode::Halves => ("ahead (half the frames)", format!("without it {}; with it {}", half(counts[0]), half(counts[1]))),
        Mode::Ahead => ("ahead", half(counts[1])),
        _ => ("count", half(counts[0])),
    };
    format!("VICTORY_SLOT_RUN={what} per frame, all threads, one stage in {TIMED} timed: {said}")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn the_switch_takes_ahead_and_count_and_its_halves() {
        assert_eq!([None, Some("0"), Some("1"), Some("count"), Some(" ahead ")].map(|v| mode_of(v, None)), [Mode::Off, Mode::Off, Mode::Off, Mode::Count, Mode::Ahead]);
        assert_eq!([None, Some("count"), Some("ahead")].map(|v| mode_of(v, Some("slot_run"))), [Mode::Off, Mode::Count, Mode::Halves]);
    }

    #[test]
    fn the_line_has_both_halves() {
        // Of 10 frames: 2 stages timed of 16 slots, 3 left, 4 made, 1,600 ns looking and 2,000 ns making; the other half none.
        let n = [2, 16, 3, 4, 1600, 2000];
        let said = line(Mode::Halves, [[0; COUNTERS], n], 10.0);
        assert!(said.contains("without it 0 stages") && said.contains("with it 13 stages with 8.0 slots each, looking 100 ns a slot, 0.010 ms; 19 changed slots left to the closing of lists, 26 made, 500 ns each, 0.013 ms"), "{said}");
        assert!(line(Mode::Count, [n, [0; COUNTERS]], 10.0).contains("13 stages"));
    }

    /// One stage in [`TIMED`] of a thread is counted, the first among them, and nothing where the switch is off.
    #[test]
    fn a_stage_in_sixty_four_is_timed() {
        std::thread::spawn(|| {
            FORCED.set(Some(Mode::Off));
            assert!(begin().is_none());
            FORCED.set(Some(Mode::Ahead));
            let timed: Vec<bool> = (0..2 * TIMED).map(|_| begin().is_some_and(|s| s.asks() && s.timed.is_some())).collect();
            assert_eq!(timed.iter().filter(|&&t| t).count(), 2);
            assert!(timed[0] && timed[TIMED as usize]);
            FORCED.set(Some(Mode::Count));
            assert!(begin().is_some_and(|s| !s.asks()));
        })
        .join()
        .unwrap();
    }
}
