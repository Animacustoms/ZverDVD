//! mac: `VICTORY_METAL_EMPTY_LEVELS=1|count` (off by default): fine levels of a texture whose memory was empty when it was
//! first looked at, filled while only coarser levels were viewed.
//!
//! The first look at a texture with nothing mapped at its memory marks every level as uploaded and all zeros. If the title
//! then fills the memory and views only a coarse level, the next look takes the change of the finer ones as seen and leaves
//! them out, still marked as uploaded. A view of a fine level made later asks for a look, which finds nothing changed: the
//! level keeps what the texture was made with (nothing was ever uploaded there) until its memory is written again.
//!
//! - `count`: changes nothing. Says how many levels were passed over so, and how many of them a view showed after.
//! - `1`: such a level counts as never uploaded, so the look that a finer view asks for uploads it whole. Counted too.
//!
//! A texture that follows its slots (`VICTORY_METAL_FOLLOW_MIPS=1`, `super::follow_mips`) marks such levels itself: neither
//! done nor counted here.
//!
//! Found by reading (27 December 2026); how often the title does this, or whether it does, is what `count` is for.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const SWITCH: &str = "VICTORY_METAL_EMPTY_LEVELS";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    Count,
    On,
}

#[cfg(test)]
thread_local! {
    /// Tests: the mode of the looks this thread makes, over the environment's.
    pub(crate) static FORCED: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

/// What a value of the switch asks for; none for one that is not known.
fn mode_of(value: Option<&str>) -> Option<Mode> {
    match value {
        None | Some("" | "0") => Some(Mode::Off),
        Some("count") => Some(Mode::Count),
        Some("1") => Some(Mode::On),
        Some(_) => None,
    }
}

/// The mode asked for (read once; said once).
pub(crate) fn mode() -> Mode {
    #[cfg(test)]
    if let Some(mode) = FORCED.get() {
        return mode;
    }
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var(SWITCH).ok();
        let mode = mode_of(value.as_deref()).unwrap_or_else(|| {
            tracing::warn!("{SWITCH}: 1 or count, not {value:?}: off");
            Mode::Off
        });
        match mode {
            Mode::Off => {}
            Mode::Count => tracing::info!("{SWITCH}=count: fine levels filled after an empty first look counted (log only)"),
            Mode::On => tracing::info!("{SWITCH}=1: fine levels filled after an empty first look are uploaded when viewed"),
        }
        mode
    })
}

/// Since the start: levels passed over with their memory filled, and of those the ones viewed later; their bytes.
static PASSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static VIEWED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn add([n, sum]: &[AtomicU64; 2], bytes: usize) {
    n.fetch_add(1, Relaxed);
    sum.fetch_add(bytes as u64, Relaxed);
}

/// A look left out a level of `bytes` whose memory was empty at the first look and is filled now.
pub(crate) fn passed(bytes: usize) {
    add(&PASSED, bytes);
}

/// A look begins at or above such a level, and its memory is still mapped. (With `count` an upper bound: written again just
/// before, the level is uploaded by that very look.)
pub(crate) fn viewed(bytes: usize) {
    add(&VIEWED, bytes);
}

/// With the frame line (every 5 s), with the switch only: since the start, zeros too.
pub(crate) fn log() {
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    let text = |c: &[AtomicU64; 2]| format!("{} ({:.2} MB)", c[0].load(Relaxed), c[1].load(Relaxed) as f64 / 1e6);
    tracing::info!(
        "metal empty levels ({SWITCH}={}, since the start): fine levels filled after an empty first look and passed over {}; \
         viewed later {}, {}",
        if mode == Mode::On { "1" } else { "count" },
        text(&PASSED),
        text(&VIEWED),
        if mode == Mode::On { "and uploaded" } else { "at most, and not uploaded by that view" },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_empty_levels_switch_takes_one_and_count() {
        assert_eq!([None, Some("0"), Some("")].map(mode_of), [Some(Mode::Off); 3]);
        assert_eq!(mode_of(Some("count")), Some(Mode::Count));
        assert_eq!(mode_of(Some("1")), Some(Mode::On));
        assert_eq!(mode_of(Some("2")), None);
    }
}
