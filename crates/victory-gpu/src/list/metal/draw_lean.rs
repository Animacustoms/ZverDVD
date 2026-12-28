//! mac: `VICTORY_DRAW_LEAN=1|check` (off by default): the open render pass is not compared with the targets again for every
//! draw.
//!
//! A draw asks whether the open pass is the one its targets need, and built the key of all eight colour targets and the
//! depth target for that, some 440 bytes, though the title had changed none of them since the draw before. With the switch
//! the list remembers that the two agreed ([`Stands`]) until the title sets targets or, for a pass without any, viewports or
//! scissors, or the pass ends ([`Recording::end_pass_only`]); a Reset begins a new list. What is recorded is the same.
//!
//! `1` compares one such draw in [`PROBE`] all the same, `check` every one: how many differed is on the line, and must be 0.
//!
//! After HybridMac's `WINMAC_DRAW_LEAN` (`crates/winmac-gpu/src/list/lean.rs`, GPL-3.0-or-later), by its first half. The
//! second, the places of root views kept with the list, is `VICTORY_METAL_ROOT_KEEP` here.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::{PassKey, Recording, RtvRecord};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    On,
    Check,
}

fn mode_of(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::On,
        Some("check") => Mode::Check,
        _ => Mode::Off,
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static FORCED: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

#[inline]
fn mode() -> Mode {
    #[cfg(test)]
    if let Some(mode) = FORCED.get() {
        return mode;
    }
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_DRAW_LEAN").ok();
        let mode = mode_of(value.as_deref());
        match mode {
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => tracing::warn!(?value, "VICTORY_DRAW_LEAN is 1 or check: it does nothing"),
            Mode::Off => {}
            Mode::On => tracing::info!("VICTORY_DRAW_LEAN=1: a draw whose targets and pass stand since the draw before does not compare them again"),
            Mode::Check => tracing::info!("VICTORY_DRAW_LEAN=check: such a draw compares them all the same, and the line counts those that differ"),
        }
        mode
    })
}

/// One pass said to stand in this many is compared all the same.
const PROBE: u32 = 256;

const STOOD: usize = 0;
const COMPARED: usize = 1;
const PROBED: usize = 2;
const WRONG: usize = 3;
static TOTAL: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Of a list: whether its open pass is the one its targets need, and what the switch did since a segment closed.
#[derive(Default)]
pub(super) struct Stands {
    yes: bool,
    met: u32,
    counts: [u32; 4],
}

impl Stands {
    /// The open pass, if there is one, may be another than the targets need.
    #[inline]
    pub(super) fn no_more(&mut self) {
        self.yes = false;
    }

    /// A segment closes: its counts go to the line's.
    pub(super) fn flush(&mut self) {
        for (total, n) in TOTAL.iter().zip(std::mem::take(&mut self.counts)) {
            if n != 0 {
                total.fetch_add(n.into(), Relaxed);
            }
        }
    }
}

impl Recording {
    /// The title's targets.
    pub(super) fn set_targets(&mut self, colors: Vec<Option<RtvRecord>>, depth: Option<RtvRecord>) {
        self.colors = colors;
        self.depth = depth;
        self.stands.no_more();
    }

    /// The title changed the viewports or the scissors: a pass without targets has their size.
    #[inline]
    pub(super) fn area_changed(&mut self) {
        if self.depth.is_none() && self.colors.iter().all(Option::is_none) {
            self.stands.no_more();
        }
    }

    /// Opens the render pass the targets need, unless it is open.
    pub(super) fn pass(&mut self) -> bool {
        // (Log only, one load without them: they see every draw.)
        self.pass_seen();
        let mode = mode();
        if mode == Mode::Off {
            return self.pass_compared();
        }
        if self.stands.yes {
            self.stands.counts[STOOD] += 1;
            self.stands.met = self.stands.met.wrapping_add(1);
            if mode == Mode::On && !self.stands.met.is_multiple_of(PROBE) {
                return true;
            }
            self.stands.counts[PROBED] += 1;
            let key: PassKey = self.pass_key();
            if self.pass == Some(key) {
                return true;
            }
            self.stood_wrongly();
        }
        self.stands.counts[COMPARED] += 1;
        let open = self.pass_compared();
        self.stands.yes = open;
        open
    }

    #[cold]
    #[inline(never)]
    fn stood_wrongly(&mut self) {
        self.stands.counts[WRONG] += 1;
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Relaxed) < 20 {
            tracing::warn!("VICTORY_DRAW_LEAN: the open pass was said to stand and is not the one the targets need; the right one is opened");
        }
    }
}

/// The switch's line with the frame summary; nothing without it.
pub(crate) fn log(frames: f64) {
    let mode = mode();
    if mode != Mode::Off {
        tracing::info!("{}", line(mode, TOTAL.each_ref().map(|n| n.swap(0, Relaxed)), frames));
    }
}

fn line(mode: Mode, counts: [u64; 4], frames: f64) -> String {
    let a_frame = |n: usize| counts[n] as f64 / frames.max(1.0);
    format!(
        "metal draws whose pass stood (VICTORY_DRAW_LEAN={}): a frame {:.0}, and {:.0} whose pass was compared or opened; {:.0} of those that stood compared all the same, {} differed (must be 0)",
        if mode == Mode::Check { "check" } else { "1" },
        a_frame(STOOD),
        a_frame(COMPARED),
        a_frame(PROBED),
        counts[WRONG],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::metal::ClearWhy;

    #[test]
    fn the_switch_is_one_or_check() {
        assert_eq!([None, Some(""), Some("0"), Some("2"), Some("on")].map(mode_of), [Mode::Off; 5]);
        assert_eq!([Some("1"), Some(" 1 "), Some("check")].map(mode_of), [Mode::On, Mode::On, Mode::Check]);
    }

    #[test]
    fn the_line_says_what_was_left_out() {
        let line = line(Mode::On, [20_000, 1_000, 80, 0], 10.0);
        assert!(line.contains("VICTORY_DRAW_LEAN=1): a frame 2000, and 100 whose") && line.ends_with("8 of those that stood compared all the same, 0 differed (must be 0)"), "{line}");
    }

    /// Lists of random calls record the same with the switch, with its check and without; none that stood differs. And one
    /// whose targets are changed behind the switch's back is found by the check.
    #[test]
    fn a_pass_that_stands_is_the_one_the_targets_need() {
        if crate::metal::metal().is_none() {
            println!("SKIPPED a_pass_that_stands_is_the_one_the_targets_need: no Metal bridge");
            return;
        }
        let whole = |res| Some(RtvRecord::whole(res));
        let colors = [(); 3].map(|()| whole(crate::resource::test_target(64, 64, 28)));
        let depth = whole(crate::resource::test_texture_depth(64, 64));
        let play = |mode: Mode, seed: u64| {
            FORCED.set(Some(mode));
            let mut x = seed | 1;
            let mut below = |n: u64| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x % n
            };
            let mut r = Recording::default();
            r.viewports = vec![[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]];
            let mut opened = 0;
            for n in 0..200 {
                match below(12) {
                    0 => {
                        let set = (0..below(3)).map(|_| colors[below(3) as usize]).collect();
                        r.set_targets(set, if below(2) == 0 { depth } else { None });
                    }
                    1 => {
                        let side = [16.0, 32.0, 64.0][below(3) as usize];
                        r.viewports = vec![[0.0, 0.0, side, side, 0.0, 1.0]];
                        r.area_changed();
                    }
                    2 => r.end_pass(),
                    3 => r.barrier_recorded(true, true, &[], Vec::new()),
                    4 => {
                        if let Some(target) = colors[below(3) as usize] {
                            r.clear_target(&target, [n as f32, 0.0, 0.0, 1.0], &[]);
                        }
                    }
                    _ => {
                        if r.pass() {
                            opened += 1;
                            r.current.stream.stencil_ref(n, 0);
                        }
                    }
                }
            }
            r.flush_pending_clears(ClearWhy::Close);
            r.end_pass();
            FORCED.set(None);
            (r.current.stream.words().to_vec(), opened, r.stands.counts)
        };
        let mut stood = 0;
        for seed in (1..40u64).map(|n| n.wrapping_mul(0x9E37_79B9_7F4A_7C15)) {
            let [off, on, check] = [Mode::Off, Mode::On, Mode::Check].map(|mode| play(mode, seed));
            assert_eq!(off.2, [0; 4], "off");
            assert!(on.0 == off.0 && check.0 == off.0 && (on.1, check.1) == (off.1, off.1), "seed {seed:#x}: another recording");
            assert_eq!((on.2[WRONG], check.2[WRONG]), (0, 0), "seed {seed:#x}");
            assert_eq!(check.2[PROBED], check.2[STOOD]);
            stood += on.2[STOOD];
        }
        println!("draws whose pass stood: {stood}");
        assert!(stood > 1000, "too few to say anything");

        FORCED.set(Some(Mode::Check));
        let mut r = Recording::default();
        r.set_targets(vec![colors[0]], None);
        assert!(r.pass() && r.pass());
        r.colors = vec![colors[1]];
        assert!(r.pass());
        assert_eq!(r.stands.counts, [2, 2, 2, 1], "a change nobody told of");
        FORCED.set(None);
        r.end_pass();
    }
}
