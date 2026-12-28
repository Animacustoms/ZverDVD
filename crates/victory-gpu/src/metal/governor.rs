//! mac: `VICTORY_METAL_GOVERNOR=1|count` (off by default, in no profile;
//! after WinMac's `WINMAC_METAL_GOVERNOR`, `metal/governor.rs`,
//! github.com/sahib453/WinMac, GPL-3.0): what the Metal device has allocated
//! is looked at once a frame, against a target.
//!
//! The target is the working set macOS recommends for the device, less a
//! sixteenth of it (at least 256 MiB). macOS does not refuse what goes past
//! the working set: WinMac tells of two sessions on a Mac of 24 GB that froze
//! in GPU address faults at 17.7 and 17.9 of 17.8 GiB.
//!
//! - `=count` lets nothing go. Two lines a minute: the use against the target,
//!   with what there was to let go in one round of
//!   [`super::texture::evict_unused`] under its own marks; and the longest
//!   frames.
//! - `=1`: past the target that round lets textures no slot shows go though
//!   they are under its marks, the longest unused first, until what went covers
//!   the excess. The rounds come as often as without it (every
//!   [`super::texture::SWEEP`] frames), a texture has to be unused as long
//!   (`VICTORY_TEX_EVICT_MIN_AGE`), and they go a portion a frame, as with
//!   `VICTORY_METAL_LET_GO_SPREAD`.
//!
//! `VICTORY_METAL_GOVERNOR_GB=<GiB>` names a lower budget for a run that is to
//! behave as a Mac with less memory.
//!
//! What it can give is little: the marks already leave no more than 256 MiB
//! unused (64 with the zverdvd_eco list). And it has a price: the room of a
//! texture goes back to its heap, and the device's use falls only once a whole
//! heap is empty. Where something else holds the use past the target (WinMac
//! tells of a whole session so) the textures go for nothing, and those that
//! come back are uploaded again, which slows streaming. So each letting go is
//! judged ([`Judge`]).
//!
//! Of WinMac's governor left out: rounds every 5 frames past the target (each
//! looks through all textures on the submitting thread); the title's stream
//! budget and the kept mip levels, less of which slows streaming; giving empty
//! heaps back at once, which `VICTORY_METAL_BUDGET_GB` does; render targets
//! looked for in the same rounds (`VICTORY_METAL_TARGET_EVICT` has its own);
//! counting the textures made between two looks; and the refusal of a settings
//! change that makes the title reset its frame.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The least margin between the budget and the target.
const MARGIN_LEAST: u64 = 256 << 20;
const LINE_EVERY: Duration = Duration::from_secs(60);
/// The longest frames a line names.
const LONGEST: usize = 4;
/// Up to so many frames after a letting go the line of long frames says so:
/// Metal's objects go once the GPU is done with them
/// (`super::memory::reap`), later still with `VICTORY_METAL_REAP_MAX`.
const AFTER: u64 = 120;
/// Frames from a letting go to the look at what it gave.
const JUDGE_AFTER: u64 = 90;
/// Frames without another after one that gave little.
const HOLD: u64 = 1800;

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

/// GiB (`"12.5"`) in bytes; `None` for what is no number above zero.
fn gib_of(value: &str) -> Option<u64> {
    let n = value.trim().parse::<f64>().ok()?;
    (n.is_finite() && n > 0.0).then_some((n * f64::from(1u32 << 30)) as u64)
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_METAL_GOVERNOR").ok();
        let mode = parse(value.as_deref()).unwrap_or_else(|| {
            tracing::warn!("VICTORY_METAL_GOVERNOR={}: not understood (1 or count), off", value.as_deref().unwrap_or(""));
            Mode::Off
        });
        let does = match mode {
            Mode::Off => return mode,
            Mode::Count => "counted alone, nothing is let go for it",
            Mode::On => "past the target textures no slot shows go before their marks are reached",
        };
        tracing::info!("VICTORY_METAL_GOVERNOR: the device's memory is looked at once a frame: {does}");
        mode
    })
}

/// Whether textures go for the target (`=1`).
pub(crate) fn lets_go() -> bool {
    mode() == Mode::On
}

/// The budget named for the run, in bytes; 0: the system's.
fn asked() -> u64 {
    static ASKED: OnceLock<u64> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let Ok(value) = std::env::var("VICTORY_METAL_GOVERNOR_GB") else { return 0 };
        gib_of(&value).unwrap_or_else(|| {
            tracing::warn!("VICTORY_METAL_GOVERNOR_GB={value}: no number of GiB (a point, no comma), the system's budget holds");
            0
        })
    })
}

/// What the layer aims to stay under, of a working set of `system` bytes and
/// a budget of `asked` named for the run (0: none).
fn target(system: u64, asked: u64) -> u64 {
    let budget = if asked == 0 { system } else { system.min(asked) };
    budget.saturating_sub((budget / 16).max(MARGIN_LEAST))
}

/// The bytes the device's use was past the target by at the last look.
static OVER: AtomicU64 = AtomicU64::new(0);

/// Whether letting textures go brings the device's use down. Roughly: what
/// went under the usual marks brings it down too, so a letting go may look
/// better than it was, and textures made meanwhile hide some of it. The idea is
/// Florida Driving Sim's (v0.10.2, `pager.rs`, `CutJudge`, GPL-3.0), which
/// judges the cuts of the title's stream budget so.
#[derive(Clone, Debug, Default)]
struct Judge {
    /// Bytes let go since the last judgement, and the use before the first.
    went: u64,
    before: u64,
    /// The frame to judge them in.
    at: Option<u64>,
    /// Nothing goes before this frame.
    hold_until: u64,
}

impl Judge {
    /// `bytes` went in `frame`, with the use at `used`.
    fn went(&mut self, frame: u64, used: u64, bytes: u64) {
        if self.went == 0 {
            self.before = used;
        }
        self.went += bytes;
        self.at = Some(frame + JUDGE_AFTER);
    }

    /// In `frame`, with the use at `used`: once what went is due, its bytes and
    /// those the use fell by. Less than a quarter: nothing goes for [`HOLD`].
    fn look(&mut self, frame: u64, used: u64) -> Option<(u64, u64)> {
        self.at.take_if(|at| frame >= *at)?;
        let (went, fell) = (std::mem::take(&mut self.went), self.before.saturating_sub(used));
        if fell < went / 4 {
            self.hold_until = frame + HOLD;
        }
        Some((went, fell))
    }

    /// Whether textures may go in `frame`: not while the last wait for their
    /// judgement, nor in a hold.
    fn may(&self, frame: u64) -> bool {
        self.at.is_none() && frame >= self.hold_until
    }
}

/// Since the last line.
#[derive(Clone, Debug, Default)]
struct Since {
    looks: u64,
    over: u64,
    peak: u64,
    /// `=1`: textures and bytes gone that the marks would have kept.
    gone: (u64, u64),
    /// Of what was judged: the bytes that went, those the use fell by, and
    /// how many times that was too little.
    judged: (u64, u64, u64),
    /// `=count`: the most textures, bytes one round had to let go so.
    would: (u64, u64),
    /// The longest frames: microseconds, number, and the last frame something
    /// was let go for the target in.
    longest: Vec<(u64, u64, Option<u64>)>,
}

impl Since {
    fn frame(&mut self, us: u64, frame: u64, acted: Option<u64>) {
        let at = self.longest.partition_point(|&(other, ..)| other >= us);
        if at < LONGEST {
            self.longest.insert(at, (us, frame, acted));
            self.longest.truncate(LONGEST);
        }
    }
}

struct State {
    since: Since,
    judge: Judge,
    said: Option<Instant>,
    /// The last look: when, its frame, and the use it saw.
    last: Option<(Instant, u64, u64)>,
    /// The last frame something was let go for the target in.
    acted: Option<u64>,
}

static STATE: Mutex<State> = Mutex::new(State {
    since: Since { looks: 0, over: 0, peak: 0, gone: (0, 0), judged: (0, 0, 0), would: (0, 0), longest: Vec::new() },
    judge: Judge { went: 0, before: 0, at: None, hold_until: 0 },
    said: None,
    last: None,
    acted: None,
});

/// Once a frame, at its present (`super::memory::reap`), before the round of
/// [`super::texture::evict_unused`]. One load without the switch.
pub(crate) fn look(frame: u64) {
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    let Some(m) = super::metal() else { return };
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = &mut *state;
    let now = Instant::now();
    let due = state.said.is_none_or(|at| now.duration_since(at) >= LINE_EVERY);
    let (used, system, resident) = m.device_memory(due);
    if system == 0 {
        return;
    }
    let target = target(system, asked());
    let over = used.saturating_sub(target);
    OVER.store(over, Relaxed);
    if let Some((at, of, _)) = state.last.replace((now, frame, used)) {
        state.since.frame(now.duration_since(at).as_micros() as u64, of, state.acted);
    }
    if let Some((went, fell)) = state.judge.look(frame, used) {
        let judged = &mut state.since.judged;
        *judged = (judged.0 + went, judged.1 + fell, judged.2 + u64::from(!state.judge.may(frame)));
    }
    state.since.looks += 1;
    state.since.over += u64::from(over > 0);
    state.since.peak = state.since.peak.max(used);
    if due && state.said.replace(now).is_some() {
        let since = std::mem::take(&mut state.since);
        let figures = Figures { used, target, system, asked: asked(), resident };
        tracing::info!("{}", line(mode, figures, &since));
        tracing::info!("{}", frames_line(&since));
    }
}

/// From a round of [`super::texture::evict_unused`] in `frame`: the bytes it is
/// to let go of for the target whatever its marks say; 0 with `=count`, without
/// the switch, and while [`Judge`] says no. `usual`: the marks let textures go
/// in this round. `cold`: how many may go, and their bytes. One load without
/// the switch.
pub(crate) fn wanted(frame: u64, usual: bool, cold: impl FnOnce() -> (u64, u64)) -> u64 {
    let over = OVER.load(Relaxed);
    if over == 0 {
        return 0;
    }
    let mode = mode();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if mode == Mode::On {
        return if state.judge.may(frame) { over } else { 0 };
    }
    if !usual {
        let cold = cold();
        if cold.1 > state.since.would.1 {
            state.since.would = cold;
        }
    }
    0
}

/// `n` textures of `bytes` went in `frame` for the target that the marks would
/// have kept.
pub(crate) fn gone(frame: u64, n: u64, bytes: u64) {
    if n == 0 {
        return;
    }
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = &mut *state;
    state.acted = Some(frame);
    state.since.gone = (state.since.gone.0 + n, state.since.gone.1 + bytes);
    let used = state.last.map_or(0, |(_, _, used)| used);
    state.judge.went(frame, used, bytes);
}

/// The device's memory at a look, in bytes.
#[derive(Clone, Copy)]
struct Figures {
    used: u64,
    target: u64,
    system: u64,
    asked: u64,
    /// The residency set's size.
    resident: u64,
}

fn line(mode: Mode, f: Figures, since: &Since) -> String {
    let gib = |b: u64| b as f64 / f64::from(1u32 << 30);
    let mib = |b: u64| b >> 20;
    format!(
        "metal memory governor: the device's use {:.2} GiB ({:.2} of it outside the residency set), {} MiB {} the target of {:.2} ({}); \
         in the last minute at most {:.2} GiB, past the target in {} of {} frames; unused textures {}",
        gib(f.used),
        gib(f.used.saturating_sub(f.resident)),
        mib(f.used.abs_diff(f.target)),
        if f.used > f.target { "past" } else { "under" },
        gib(f.target),
        if f.asked != 0 && f.asked < f.system {
            format!("of VICTORY_METAL_GOVERNOR_GB, the system's working set {:.2}", gib(f.system))
        } else {
            format!("of the working set {:.2}", gib(f.system))
        },
        gib(since.peak),
        since.over,
        since.looks,
        if mode == Mode::On {
            format!(
                "let go for it: {} ({} MiB); looked at {JUDGE_AFTER} frames later: {} MiB gone, the use down by {} MiB, too little {} times (then none for {HOLD} frames)",
                since.gone.0,
                mib(since.gone.1),
                mib(since.judged.0),
                mib(since.judged.1),
                since.judged.2
            )
        } else {
            format!("under the marks one round had at most {} ({} MiB) to let go for it; nothing was (count)", since.would.0, mib(since.would.1))
        }
    )
}

fn frames_line(since: &Since) -> String {
    let named: Vec<String> = since
        .longest
        .iter()
        .map(|&(us, frame, acted)| {
            let after = match acted.and_then(|at| frame.checked_sub(at)) {
                Some(0) => ", textures let go in it".to_owned(),
                Some(n) if n <= AFTER => format!(", {n} after a letting go"),
                _ => String::new(),
            };
            format!("{:.0} ms (frame {frame}{after})", us as f64 / 1000.0)
        })
        .collect();
    format!("metal memory governor, the longest frames of the last minute: {}", named.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;

    #[test]
    fn the_switch_and_the_budget_as_written() {
        for (value, want) in [
            (None, Some(Mode::Off)),
            (Some(""), Some(Mode::Off)),
            (Some("0"), Some(Mode::Off)),
            (Some(" 1 "), Some(Mode::On)),
            (Some("count"), Some(Mode::Count)),
            (Some("yes"), None),
        ] {
            assert_eq!(parse(value), want, "{value:?}");
        }
        assert_eq!(gib_of(" 12.5 "), Some(12 * GIB + 512 * MIB));
        for bad in ["", "0", "-3", "12,5", "NaN", "inf"] {
            assert_eq!(gib_of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_target_is_the_budget_less_a_sixteenth_and_at_least_256_mib() {
        assert_eq!(target(16 * GIB, 0), 15 * GIB);
        assert_eq!(target(2 * GIB, 0), 2 * GIB - 256 * MIB);
        assert_eq!(target(100 * MIB, 0), 0);
        // One named for the run holds only where it is lower.
        assert_eq!(target(16 * GIB, 8 * GIB), 8 * GIB - 512 * MIB);
        assert_eq!(target(16 * GIB, 20 * GIB), 15 * GIB);
    }

    /// Nothing more goes until what went is judged, [`JUDGE_AFTER`] frames after the last of it; and none for [`HOLD`]
    /// where the use fell by less than a quarter.
    #[test]
    fn a_letting_go_that_gives_little_holds_the_next() {
        let mut j = Judge::default();
        assert!(j.may(1) && j.look(1, GIB).is_none());
        j.went(10, GIB, 30 * MIB);
        j.went(11, GIB - MIB, 10 * MIB);
        assert!(!j.may(12) && j.look(11 + JUDGE_AFTER - 1, 0).is_none());
        // A quarter is enough.
        let at = 11 + JUDGE_AFTER;
        assert_eq!(j.look(at, GIB - 10 * MIB), Some((40 * MIB, 10 * MIB)));
        assert!(j.may(at));
        // Less is not; the use may have grown.
        j.went(at, GIB, 40 * MIB);
        let at = at + JUDGE_AFTER;
        assert_eq!(j.look(at, 2 * GIB), Some((40 * MIB, 0)));
        assert!(!j.may(at) && !j.may(at + HOLD - 1) && j.may(at + HOLD));
        assert!(j.look(at + HOLD, 0).is_none());
    }

    #[test]
    fn the_longest_frames_are_kept_in_order() {
        let mut since = Since::default();
        for (us, frame, acted) in [
            (50_000, 1, None),
            (900_000, 7, Some(2)),
            (40_000, 8, Some(2)),
            (60_000, 500, Some(9)),
            (70_000, 510, Some(510)),
            (10_000, 511, Some(510)),
        ] {
            since.frame(us, frame, acted);
        }
        let line = frames_line(&since);
        assert!(
            line.ends_with(": 900 ms (frame 7, 5 after a letting go), 70 ms (frame 510, textures let go in it), 60 ms (frame 500), 50 ms (frame 1)"),
            "{line}"
        );
    }

    #[test]
    fn the_line_says_what_went_or_would_have() {
        let since = Since {
            looks: 1200,
            over: 40,
            peak: 12 * GIB,
            gone: (12, 48 * MIB),
            judged: (48 * MIB, 5 * MIB, 1),
            would: (3, 9 * MIB),
            ..Since::default()
        };
        let f = Figures { used: 11 * GIB + 512 * MIB, target: 11 * GIB, system: 24 * GIB, asked: 0, resident: 8 * GIB };
        let on = line(Mode::On, f, &since);
        assert!(on.contains("use 11.50 GiB (3.50 of it outside the residency set), 512 MiB past the target of 11.00 (of the working set 24.00)"), "{on}");
        assert!(on.contains("at most 12.00 GiB, past the target in 40 of 1200 frames"), "{on}");
        assert!(on.contains("let go for it: 12 (48 MiB); looked at 90 frames later: 48 MiB gone, the use down by 5 MiB, too little 1 times"), "{on}");
        let counted = line(Mode::Count, Figures { used: 10 * GIB, asked: 12 * GIB, ..f }, &since);
        assert!(counted.contains("1024 MiB under the target of 11.00 (of VICTORY_METAL_GOVERNOR_GB, the system's working set 24.00)"), "{counted}");
        assert!(counted.ends_with("one round had at most 3 (9 MiB) to let go for it; nothing was (count)"), "{counted}");
    }
}
