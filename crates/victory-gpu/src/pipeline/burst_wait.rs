//! mac: `VICTORY_COMPUTE_WAIT_BURST=1|count` (off by default, in no profile): a shorter wait for compute pipelines
//! while many are being made at once.
//!
//! A frame waits up to `VICTORY_COMPUTE_WAIT_MS` (100) for compute pipelines still being made. While a first start
//! makes hundreds of them, frame after frame waits all of it: in a run of 25 December with an empty cache 136 frames
//! did. With `=1` a frame waits [`SHORT`] while more than [`BURST`] pipelines are queued, from the title's
//! [`FIRST`]th frame on; the workers make them behind the frames.
//!
//! From WinMac's `WINMAC_LIVE_BUDGET` (`pipeline/make.rs`, github.com/sahib453/WinMac, GPL-3.0): the numbers and the
//! rule are its. Not taken: its 80 and 12 ms for graphics pipelines, where we wait 5 with the profile's
//! `VICTORY_PIPELINE_WAIT_MS`; and its short wait for a pipeline's later frames, as ours is waited for one allowance
//! in all.
//!
//! The price: a dispatch whose pipeline is not there in time is left out, and what it feeds is missing. Skinning and
//! the faces' blend shapes come again each frame, so heads and faces are missing until the pipelines are made (seen
//! with 5 ms, and why the wait is 100). What the title dispatches once is missing for good.
//!
//! `=count` waits as before, and says how many frames were held longer than that, for how long, and how many waits
//! would have ended without their pipeline. The time is the most `=1` could save: a pipeline not made in [`SHORT`] is
//! waited for again once the burst is over, for what is left of its 100 ms. Both say how many dispatches were left out:
//! by that number the two compare, not by the waits, as with `=1` one that finds the 20 ms used up does not wait.
//!
//! And both name the programs that were late or left out and that the title has asked for in fewer than half of the
//! frames since ([`Bursts::seldom`]). Of those asked for once or twice the dispatch would be lost for good; those of
//! more frames may work for another object each time. It is a hint alone: a program run in every frame, for new objects
//! among others, is not named. Not for runs that measure speed: with the switch every dispatch takes a lock.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The waiting a frame is allowed in a burst.
const SHORT: Duration = Duration::from_millis(20);
/// More pipelines than this queued and not made: a burst.
const BURST: u64 = 8;
/// The title's frames before this one wait as without the switch.
const FIRST: u64 = 300;
const LINE_EVERY: Duration = Duration::from_secs(10);
/// How often a program is asked for is looked at so many frames after its first dispatch was late.
const LATER: u64 = 600;
/// The programs a line names; the next line goes on.
const NAMED: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    On,
}

/// The switch's value; `None`: not understood.
fn parse(value: Option<&str>) -> Option<Mode> {
    match value.map_or("", str::trim) {
        "" | "0" => Some(Mode::Off),
        "count" => Some(Mode::Count),
        "1" => Some(Mode::On),
        _ => None,
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_COMPUTE_WAIT_BURST").ok();
        let mode = parse(value.as_deref()).unwrap_or_else(|| {
            tracing::warn!(
                "VICTORY_COMPUTE_WAIT_BURST={}: not understood (1 or count), off",
                value.as_deref().unwrap_or("")
            );
            Mode::Off
        });
        let does = match mode {
            Mode::Off => return mode,
            Mode::Count => "counted alone, waited for as before",
            Mode::On => "past it a dispatch is left out",
        };
        tracing::info!(
            "VICTORY_COMPUTE_WAIT_BURST: {} ms a frame for compute pipelines while more than {BURST} are queued: {does}",
            SHORT.as_millis()
        );
        mode
    })
}

/// The waiting frame `frame` is allowed for a compute pipeline, where it is `allowed` without the switch and
/// `queued` pipelines are not made yet; and whether that is a burst, to be told to [`waited`] afterwards.
pub(super) fn allowance(frame: u64, queued: u64, allowed: Duration) -> (Duration, bool) {
    allowance_with(mode(), frame, queued, allowed)
}

fn allowance_with(mode: Mode, frame: u64, queued: u64, allowed: Duration) -> (Duration, bool) {
    let burst = mode != Mode::Off && frame >= FIRST && queued > BURST && allowed > SHORT;
    (if burst && mode == Mode::On { SHORT } else { allowed }, burst)
}

/// How often the title asks for a program a dispatch was late or left out for.
#[derive(Debug)]
struct Asked {
    /// The frame it was late in first, and the last one it was asked for in.
    first: u64,
    last: u64,
    /// The frames it was asked for in, from the first on.
    frames: u32,
    /// A dispatch was left out, not late alone.
    left_out: bool,
    /// Looked at ([`Bursts::seldom`]).
    seen: bool,
}

/// Since the start, in bursts.
#[derive(Debug, Default)]
struct Bursts {
    /// The frame under way and how long it was held so far.
    frame: u64,
    held: Duration,
    /// Frames over: held at all, held longer than [`SHORT`], and by how much.
    frames: u64,
    longer: u64,
    past: Duration,
    /// Waits that ended without the pipeline, or (`=count`) with the frame held longer than [`SHORT`].
    late: u64,
    said: Option<Instant>,
    changed: bool,
    /// The programs a dispatch was late or left out for, by hash.
    asked: BTreeMap<String, Asked>,
}

impl Bursts {
    const fn new() -> Self {
        Self {
            asked: BTreeMap::new(),
            frame: 0,
            held: Duration::ZERO,
            frames: 0,
            longer: 0,
            past: Duration::ZERO,
            late: 0,
            said: None,
            changed: false,
        }
    }

    /// Frames held, those held longer than [`SHORT`] and by how much, with the one under way.
    fn totals(&self) -> (u64, u64, Duration) {
        (
            self.frames + u64::from(!self.held.is_zero()),
            self.longer + u64::from(self.held > SHORT),
            self.past + self.held.saturating_sub(SHORT),
        )
    }

    /// A wait of `frame` ended, the frame held `held` for compute pipelines so far. (A thread's wait may end when a
    /// later frame's have: that one is under way still.)
    fn waited(&mut self, frame: u64, held: Duration, late: bool) {
        if frame > self.frame {
            (self.frames, self.longer, self.past) = self.totals();
            (self.frame, self.held) = (frame, Duration::ZERO);
        }
        if frame == self.frame {
            self.held = self.held.max(held);
        }
        self.late += u64::from(late);
        self.changed = true;
    }

    /// A dispatch of program `hash` was late in `frame`, or `left_out`.
    fn late_for(&mut self, hash: &str, frame: u64, left_out: bool) {
        if let Some(a) = self.asked.get_mut(hash) {
            a.left_out |= left_out;
        } else {
            self.asked.insert(hash.to_owned(), Asked { first: frame, last: frame, frames: 1, left_out, seen: false });
        }
    }

    /// The title asks for program `hash` in `frame`.
    fn asked(&mut self, hash: &str, frame: u64) {
        if let Some(a) = self.asked.get_mut(hash)
            && frame > a.last
        {
            (a.last, a.frames) = (frame, a.frames.saturating_add(1));
        }
    }

    /// Looks once at each program of [`Bursts::asked`], [`LATER`] frames or more after it was late, and names those the
    /// title asked for in fewer than half of the frames since; `None` if there is none new.
    fn seldom(&mut self, frame: u64) -> Option<String> {
        let mut names = Vec::new();
        for (hash, a) in self.asked.iter_mut().filter(|(_, a)| !a.seen && frame >= a.first + LATER) {
            if names.len() == NAMED {
                break;
            }
            a.seen = true;
            let since = frame - a.first + 1;
            if u64::from(a.frames) * 2 < since {
                names.push(format!("{hash} {} of {since}{}", a.frames, if a.left_out { " left out" } else { "" }));
            }
        }
        if names.is_empty() {
            return None;
        }
        Some(format!(
            "compute programs late or left out, in how many of the frames since the title asked for them, where fewer than half \
             (VICTORY_COMPUTE_WAIT_BURST): {}",
            names.join(", ")
        ))
    }

    fn line(&self, mode: Mode, left_out: u64) -> String {
        let (frames, longer, past) = self.totals();
        format!(
            "waits for compute pipelines with more than {BURST} queued (VICTORY_COMPUTE_WAIT_BURST), since the start: {} frames held; {} of them longer \
             than {} ms, by {} ms in all; waits {} {}; dispatches left out, their pipeline not made yet, bursts or not: {left_out}",
            frames,
            longer,
            SHORT.as_millis(),
            past.as_millis(),
            if mode == Mode::On { "that ended without the pipeline:" } else { "that would have ended without the pipeline, about:" },
            self.late,
        )
    }
}

static BURSTS: Mutex<Bursts> = Mutex::new(Bursts::new());
static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

/// A wait of `waited` for program `hash` ended in a burst in `frame`, which was held `held` for compute pipelines so
/// far; `made`: the pipeline is there.
pub(super) fn waited(hash: &str, frame: u64, waited: Duration, held: Duration, made: bool) {
    // (A frame that is over says it was held for nothing; the wait itself is known.)
    let longest = held.max(waited);
    // (`=count`: with the frame held longer than it would be, the pipeline would not have been there.)
    let late = !made || mode() == Mode::Count && longest > SHORT;
    let mut b = BURSTS.lock().unwrap_or_else(|e| e.into_inner());
    b.waited(frame, longest, late);
    if late {
        b.late_for(hash, frame, false);
    }
}

/// A dispatch of program `hash` was left out, its pipeline not made yet. One load without the switch.
pub(super) fn left_out(hash: &str) {
    if mode() != Mode::Off {
        LEFT_OUT.fetch_add(1, Relaxed);
        BURSTS.lock().unwrap_or_else(|e| e.into_inner()).late_for(hash, crate::frame::current(), true);
    }
}

/// The title dispatches with program `hash`: counted for those that were late, and the lines are said from here, so
/// that the last of a burst are too. One load without the switch.
pub(super) fn asked(hash: &str) {
    if mode() != Mode::Off {
        let frame = crate::frame::current();
        BURSTS.lock().unwrap_or_else(|e| e.into_inner()).asked(hash, frame);
        say(false);
    }
}

/// The lines, where something changed: at most every [`LINE_EVERY`], or at once with `now` (the workers have run out
/// of work, so the burst is over). One load without the switch.
pub(super) fn say(now: bool) {
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    let (line, seldom) = {
        let mut b = BURSTS.lock().unwrap_or_else(|e| e.into_inner());
        if b.asked.is_empty() && !b.changed || !now && b.said.is_some_and(|at| at.elapsed() < LINE_EVERY) {
            return;
        }
        b.said = Some(Instant::now());
        let changed = std::mem::take(&mut b.changed);
        (changed.then(|| b.line(mode, LEFT_OUT.load(Relaxed))), b.seldom(crate::frame::current()))
    };
    for line in [line, seldom].into_iter().flatten() {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn the_switch_as_written() {
        for (value, want) in [
            (None, Some(Mode::Off)),
            (Some("0"), Some(Mode::Off)),
            (Some("count"), Some(Mode::Count)),
            (Some(" 1 "), Some(Mode::On)),
            (Some("20"), None),
        ] {
            assert_eq!(parse(value), want, "{value:?}");
        }
    }

    /// Short only with the switch, past the first frames, with many queued, and never longer than without it.
    #[test]
    fn the_wait_is_short_in_a_burst_alone() {
        let of = |mode, frame, queued, ms: u32| allowance_with(mode, frame, queued, ms * MS);
        assert_eq!(of(Mode::On, FIRST, BURST + 1, 100), (SHORT, true));
        assert_eq!(of(Mode::Count, FIRST, BURST + 1, 100), (100 * MS, true));
        assert_eq!(of(Mode::Off, FIRST, BURST + 1, 100), (100 * MS, false));
        assert_eq!(of(Mode::On, FIRST - 1, BURST + 1, 100), (100 * MS, false));
        assert_eq!(of(Mode::On, FIRST, BURST, 100), (100 * MS, false));
        assert_eq!(of(Mode::On, FIRST, BURST + 1, 10), (10 * MS, false));
    }

    /// Of the programs that were late those asked for in fewer than half of the frames are named, once each,
    /// [`LATER`] frames on.
    #[test]
    fn a_late_program_seldom_asked_for_is_named() {
        let mut b = Bursts::new();
        b.asked("never late", 400);
        for hash in ["often", "once", "twice"] {
            b.late_for(hash, 400, false);
            b.asked(hash, 400);
        }
        b.late_for("twice", 401, true);
        b.asked("twice", 401);
        b.asked("twice", 401);
        for frame in 401..800 {
            b.asked("often", frame);
        }
        b.late_for("later", 500, false);
        assert_eq!(b.seldom(399 + LATER), None, "too early to say");
        let line = b.seldom(400 + LATER).unwrap();
        assert!(line.ends_with("): once 1 of 601, twice 2 of 601 left out"), "{line}");
        assert_eq!(b.seldom(499 + LATER), None, "said once");
        let line = b.seldom(500 + LATER).unwrap();
        assert!(line.ends_with("): later 1 of 601"), "{line}");
    }

    /// A line names [`NAMED`] at most, and the next one the others.
    #[test]
    fn no_seldom_program_is_passed_over() {
        let mut b = Bursts::new();
        for n in 0..NAMED + 2 {
            b.late_for(&format!("{n:03}"), 400, false);
        }
        let named = |line: Option<String>| line.map(|l| l.matches(" 1 of ").count());
        assert_eq!(named(b.seldom(400 + LATER)), Some(NAMED));
        assert_eq!(named(b.seldom(401 + LATER)), Some(2));
        assert_eq!(named(b.seldom(402 + LATER)), None);
    }

    /// A frame counts once, by the longest it was held, however many of its threads waited.
    #[test]
    fn a_frame_is_counted_once_by_what_it_was_held() {
        let mut b = Bursts::new();
        b.waited(400, 15 * MS, false);
        b.waited(400, 90 * MS, true);
        b.waited(400, 100 * MS, true);
        b.waited(401, 12 * MS, false);
        assert_eq!((b.totals(), b.late), ((2, 1, 80 * MS), 2));
        // A thread of the frame before comes late, and the frame under way goes on.
        b.waited(400, Duration::ZERO, false);
        b.waited(401, 14 * MS, false);
        assert_eq!(b.totals(), (2, 1, 80 * MS));
        let line = b.line(Mode::Count, 7);
        assert!(line.contains("2 frames held; 1 of them longer than 20 ms, by 80 ms in all; waits that would have ended without the pipeline, about: 2;"), "{line}");
        assert!(line.ends_with("bursts or not: 7"), "{line}");
    }
}
