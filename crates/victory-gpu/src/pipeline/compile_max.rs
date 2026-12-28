//! mac (`VICTORY_METAL_COMPILE_MAX=1`, off by default): Metal may compile on
//! every core while the pipelines of the start are made.
//!
//! Metal runs only so many compilations at once unless the device's
//! `shouldMaximizeConcurrentCompilation` is set; the workers past that number
//! wait. Set, the compiler takes the cores the title's frames want, so it is
//! set only here: while pipelines started early (`super::make::early`, those an
//! earlier run drew with) wait, [`LEAST`] of them or more, until none does;
//! and never again from the world's first frame on ([`WORLD_DRAWS`]). What a
//! draw in the world waits for is compiled as without the switch.
//!
//! It does something where the pipelines are compiled anew: the run after an
//! update, whose list of early ones is the last run's. A player's very first
//! run has no such list, and a later run finds the pipelines in the archive.
//!
//! `=count` sets nothing and writes the same lines, to compare with: how many
//! compilations Metal allows, and how long the early pipelines took.
//!
//! The property, and what it gives (12 of 16 workers stood waiting without
//! it, on an M4 Max under D3DMetal), are from larp-macos
//! (`tools/macos/metal-compile.m`, GPL-3.0-or-later), where it is set for the
//! whole run; when to set it is ours.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// So many pipelines waiting are a start's queue: fewer are made at once by
/// the workers there are.
const LEAST: u64 = 32;

/// A presented frame of so many of the title's draws is the world's (as
/// `crate::ab` has it: the loading and the menus have some hundred).
const WORLD_DRAWS: u64 = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    On,
}

fn parse(v: Option<&str>) -> Mode {
    match v.map(str::trim) {
        Some("1") => Mode::On,
        Some("count") => Mode::Count,
        _ => Mode::Off,
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let v = std::env::var("VICTORY_METAL_COMPILE_MAX").ok();
        let mode = if crate::metal::on() { parse(v.as_deref()) } else { Mode::Off };
        match (mode, v.as_deref().map(str::trim)) {
            (Mode::On, _) => tracing::info!("VICTORY_METAL_COMPILE_MAX=1: Metal compiles on every core while the start's pipelines are made, until the world's first frame"),
            (Mode::Count, _) => tracing::info!("VICTORY_METAL_COMPILE_MAX=count: how long the start's pipelines take; nothing is set"),
            (Mode::Off, None | Some("" | "0")) => {}
            (Mode::Off, Some(v)) => tracing::warn!("VICTORY_METAL_COMPILE_MAX={v}: neither 1 nor count, or not on Metal: off"),
        }
        mode
    })
}

/// The stage of the start: whether its queue is being made now, and whether
/// the world has begun.
#[derive(Debug, Default)]
struct Stage {
    /// Since when, and how many early starts there had been.
    since: Option<(Instant, u64)>,
    over: bool,
    /// The time with a queue so far, and its early starts.
    spent: Duration,
    made: u64,
}

impl Stage {
    /// `waiting` pipelines wait, `early` were started early so far: whether
    /// the queue begins here.
    fn queued(&mut self, waiting: u64, early: u64, now: Instant) -> bool {
        let begins = !self.over && self.since.is_none() && waiting >= LEAST;
        if begins {
            self.since = Some((now, early.saturating_sub(waiting)));
        }
        begins
    }

    /// The queue is empty, or the world's first frame came (`world`): whether
    /// one ends here.
    fn ends(&mut self, early: u64, now: Instant, world: bool) -> bool {
        self.over |= world;
        let Some((since, before)) = self.since.take() else { return false };
        self.spent += now.saturating_duration_since(since);
        self.made += early.saturating_sub(before);
        true
    }
}

static STAGE: Mutex<Stage> = Mutex::new(Stage { since: None, over: false, spent: Duration::ZERO, made: 0 });
/// [`Stage::over`] and whether [`Stage::since`] is set, read without the lock.
static OVER: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

fn early() -> u64 {
    super::library::EARLY.load(Ordering::Relaxed)
}

/// Asks Metal for every core (`on`), or for what it does by itself; in
/// [`Mode::Count`] only what it allows now. (Compilations at once before,
/// after.)
fn set(on: bool) -> [u64; 2] {
    crate::metal::metal().map_or([0; 2], |m| m.compile_max((mode() == Mode::On).then_some(on)))
}

/// A pipeline was started early and `waiting` wait now.
pub(super) fn queued(waiting: u64) {
    if waiting < LEAST || BUSY.load(Ordering::Relaxed) || OVER.load(Ordering::Relaxed) || mode() == Mode::Off {
        return;
    }
    let mut stage = STAGE.lock().unwrap_or_else(|e| e.into_inner());
    if stage.queued(waiting, early(), Instant::now()) {
        BUSY.store(true, Ordering::Relaxed);
        // (Under the lock, so that no end overtakes it.)
        let [before, after] = set(true);
        tracing::info!(waiting, "VICTORY_METAL_COMPILE_MAX: the start's pipelines begin; compilations Metal runs at once: {before}, now {after}");
        drop(stage);
        // The workers may have run out since `waiting` was read, and seen no queue to end: then it ends here. (Later
        // they see it: the lock's release and their count's step are both whole barriers.)
        if super::make::waiting() == 0 {
            end(false);
        }
    }
}

/// No pipeline waits any more.
pub(super) fn drained() {
    if BUSY.load(Ordering::Relaxed) {
        end(false);
    }
}

/// The title presented a frame of `draws` draws.
pub(crate) fn presented(draws: u64) {
    if draws >= WORLD_DRAWS && !OVER.load(Ordering::Relaxed) && mode() != Mode::Off {
        end(true);
    }
}

fn end(world: bool) {
    let mut stage = STAGE.lock().unwrap_or_else(|e| e.into_inner());
    let ended = stage.ends(early(), Instant::now(), world);
    OVER.store(stage.over, Ordering::Relaxed);
    BUSY.store(false, Ordering::Relaxed);
    // (At the world's first frame also where no queue was: what is said then is the start's sum.)
    let now = if ended { set(false)[1] } else { 0 };
    if ended || world {
        tracing::info!(
            waiting = super::make::waiting(),
            "VICTORY_METAL_COMPILE_MAX: {}; {} early pipelines in {:.1} s of the start so far{}",
            if world { "the world's first frame" } else { "none waits" },
            stage.made,
            stage.spent.as_secs_f64(),
            if ended { format!("; compilations Metal runs at once: {now}") } else { String::new() }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_read() {
        for off in [None, Some(""), Some("0"), Some("on"), Some("2")] {
            assert_eq!(parse(off), Mode::Off, "{off:?}");
        }
        assert_eq!(parse(Some(" 1 ")), Mode::On);
        assert_eq!(parse(Some("count")), Mode::Count);
    }

    /// Only a queue of the start is made on every core: not a few pipelines,
    /// and nothing once the world was there.
    #[test]
    fn only_the_starts_queue_is_made_on_every_core() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut stage = Stage::default();
        assert!(!stage.queued(LEAST - 1, 40, at(0)));
        assert!(!stage.ends(40, at(1), false), "none began");
        assert!(stage.queued(LEAST, 50, at(2)));
        assert!(!stage.queued(900, 950, at(3)), "it is on");
        assert!(stage.ends(1000, at(12), false));
        assert_eq!((stage.spent.as_secs(), stage.made), (10, 1000 - (50 - LEAST)));
        // The loading's next queue; the world comes before it is empty.
        assert!(stage.queued(2000, 3000, at(20)));
        assert!(stage.ends(3000, at(25), true));
        assert_eq!((stage.spent.as_secs(), stage.made), (15, 1000 - (50 - LEAST) + 2000));
        assert!(!stage.queued(2000, 5000, at(30)), "in the world as without the switch");
        assert!(!stage.ends(5000, at(31), false));
    }

    /// The library sets the property and takes it back, and only asks when
    /// told nothing.
    #[test]
    fn metal_compiles_on_more_threads_while_asked() {
        let Some(m) = crate::metal::metal() else {
            println!("SKIPPED metal_compiles_on_more_threads_while_asked: no Metal bridge");
            return;
        };
        let [_, usual] = m.compile_max(None);
        let [before, most] = m.compile_max(Some(true));
        let [still, _] = m.compile_max(None);
        let [_, after] = m.compile_max(Some(false));
        println!("compilations at once: {usual}, at most {most}");
        assert!(usual > 0 && most >= usual, "{usual}, {most}");
        assert_eq!((before, still, after), (usual, most, usual));
    }
}
