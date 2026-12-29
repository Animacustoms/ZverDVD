//! mac: the sun's shadow at every pixel (`VICTORY_SUN_EVERY_PIXEL=1`; off by default).
//!
//! The title works the sun's shadow out in tiles of 16 x 16 pixels. In most of them it does every other
//! pixel, a checkerboard that changes sides from frame to frame, and gives the pixel between the same
//! shadow where the two are about as deep. At the corner of a post they are, but one face looks at the sun
//! and the other does not: the edge gets teeth, and a soft shadow dots. The title has each of these six
//! programs a second time for every pixel (groups of 16 x 16 threads in place of 8 x 16, one group a tile
//! in both, with the same bindings). With the switch a dispatch of the first runs the second.
//!
//! The title makes the second ones itself; until one is made, and where it is refused, the title's own
//! choice runs. No translation changes. A dispatch that counts threads and not groups is left alone: its
//! numbers are for the smaller group. (The list keeps the second program until the title sets one again,
//! so a further dispatch of the same is at every pixel too, and not counted.)
//!
//! The line every 5 s has, for each of the six, the dispatches asked for and those that ran at every pixel.
//!
//! After WinMac's `WINMAC_FULL_SUN_SHADOWS` (308c9bd1, sahib453, GPL-3.0-or-later): the idea and the pairs.
//! That nothing waits for the second program, and the count, are ours.

use std::fmt::Write;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The programs for every other pixel, each with its own for every pixel.
const PAIRS: [(&str, &str); 6] = [
    ("be6ce5d849d51127", "191ecaed66eea3b1"), // CS_ShadowRenderTiledCascadesCB
    ("20b78ee12ecdb57d", "ce79e9eba7ae0348"), // CS_ShadowRenderTiledCascadesCBPPPC
    ("922e1d0ee1e19a85", "ab5455fc6abb804f"), // CS_ShadowRenderTiledCascadesAlphaCB
    ("f133e35efed2a48a", "d7db57731ada919b"), // CS_ShadowRenderTiledCascadesAlphaCBPPPC
    ("804b342cb4b9d1e9", "65de113e23fa4fdd"), // CS_ShadowRenderTiledMiscCB
    ("56f3bf2d9388e5a7", "466ec41d3f9d24c0"), // CS_ShadowRenderTiledMiscCBPPPC
];

/// The title's pipelines of the programs for every pixel (an address; 0: not made yet).
static EVERY: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];

/// Dispatches of the programs for every other pixel since the last line, and those that ran at every pixel.
static ASKED: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
static RAN: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let raw = std::env::var("VICTORY_SUN_EVERY_PIXEL").unwrap_or_default();
        match raw.trim() {
            "1" => {
                tracing::info!("VICTORY_SUN_EVERY_PIXEL=1: the sun's shadow is worked out at every pixel");
                true
            }
            "" | "0" => false,
            _ => {
                tracing::warn!(value = %raw, "VICTORY_SUN_EVERY_PIXEL is neither 0 nor 1: off");
                false
            }
        }
    })
}

/// What a pipeline of compute program `hash` is tagged with: 1 to 6 if it does every other pixel, else 0
/// (always while the switch is off).
pub(crate) fn tag(hash: &str) -> u8 {
    if on() { half(hash) } else { 0 }
}

fn half(hash: &str) -> u8 {
    PAIRS.iter().position(|(h, _)| *h == hash).map_or(0, |i| i as u8 + 1)
}

/// Remembers `pipeline`, just made by the title of compute program `hash`, if it is the first one that does
/// every pixel; whether it was. The caller then keeps a reference to it for good.
pub(crate) fn note(hash: &str, pipeline: usize) -> bool {
    on() && keep(hash, pipeline, &EVERY)
}

fn keep(hash: &str, pipeline: usize, every: &[AtomicUsize; 6]) -> bool {
    PAIRS.iter().position(|(_, h)| *h == hash).is_some_and(|i| {
        every[i].compare_exchange(0, pipeline, Ordering::AcqRel, Ordering::Acquire).is_ok()
    })
}

/// The pipeline to run in place of one tagged `tag`, if the title has made it and `ready` says it can run.
/// Counts the dispatch.
pub(crate) fn instead(tag: u8, ready: impl FnOnce(usize) -> bool) -> Option<usize> {
    let i = usize::from(tag).checked_sub(1).filter(|&i| i < PAIRS.len())?;
    ASKED[i].fetch_add(1, Ordering::Relaxed);
    let p = Some(EVERY[i].load(Ordering::Acquire)).filter(|&p| p != 0 && ready(p))?;
    RAN[i].fetch_add(1, Ordering::Relaxed);
    Some(p)
}

/// A frame was presented: every 5 s, the line. Nothing while the switch is off.
pub(crate) fn presented() {
    if !on() {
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
    let take = |of: &[AtomicU64; 6]| of.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
    tracing::info!("{}", line(presents, take(&ASKED), take(&RAN)));
}

fn line(presents: u64, asked: [u64; 6], ran: [u64; 6]) -> String {
    let mut text = format!("VICTORY_SUN_EVERY_PIXEL (5 s, {presents} presents): dispatches at every other pixel asked for, and run at every pixel:");
    for (((h, _), asked), ran) in PAIRS.iter().zip(asked).zip(ran) {
        let _ = write!(text, " {} {asked}/{ran};", &h[..4]);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_in_one_pair_alone() {
        for (i, (a, b)) in PAIRS.iter().enumerate() {
            assert_eq!((half(a), half(b)), (i as u8 + 1, 0));
            for h in [a, b] {
                assert!(h.len() == 16 && h.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')), "{h}");
                assert_eq!(PAIRS.iter().filter(|p| p.0 == *h || p.1 == *h).count(), 1, "{h}");
            }
        }
        assert_eq!(half("0000000000000000"), 0);
    }

    #[test]
    fn the_first_pipeline_of_a_program_for_every_pixel_is_kept() {
        let every = [const { AtomicUsize::new(0) }; 6];
        assert!(!keep(PAIRS[2].0, 7, &every), "one for every other pixel is not");
        assert!(keep(PAIRS[2].1, 8, &every) && !keep(PAIRS[2].1, 9, &every));
        assert_eq!(every.map(|p| p.into_inner()), [0, 0, 8, 0, 0, 0]);
    }

    /// One test of the shared table: nothing before the title made it, nothing while it cannot run.
    #[test]
    fn the_titles_own_choice_runs_until_the_other_can() {
        assert_eq!(instead(0, |_| true), None);
        assert_eq!(instead(7, |_| true), None);
        assert_eq!(instead(4, |_| true), None);
        EVERY[3].store(16, Ordering::Release);
        assert_eq!(instead(4, |_| false), None);
        assert_eq!(instead(4, |p| p == 16), Some(16));
        assert_eq!((ASKED[3].load(Ordering::Relaxed), RAN[3].load(Ordering::Relaxed)), (3, 1));
    }

    #[test]
    fn the_line_names_each_program() {
        let l = line(90, [90, 0, 180, 0, 0, 1], [90, 0, 170, 0, 0, 0]);
        assert!(l.contains("be6c 90/90;") && l.contains("922e 180/170;") && l.ends_with("56f3 1/0;"), "{l}");
    }
}
