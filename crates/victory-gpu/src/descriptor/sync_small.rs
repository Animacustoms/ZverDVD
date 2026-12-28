//! mac: `VICTORY_HEAP_SYNC_SMALL=1|count` (off by default): a small sync of a heap whose changes are told by memory pages is
//! done by the thread that asks.
//!
//! The heap whose slots the title's own stores tell of is shared out only from `VICTORY_HEAP_SYNC_PAR_MIN` slots on (4,096
//! without it). The other heaps, the samplers' among them, go by the pages written, and from four ranges on were always
//! shared out to rayon's workers, however few slots there were: waking them and waiting can take longer than the slots. With
//! the switch a pass of up to [`MOST`] slots stays with its thread. `VICTORY_HEAP_SYNC_CALLER=1` has a way of its own for
//! 2,048 slots and more, and keeps it.
//!
//! `count` has the line alone: how many such passes there are.
//!
//! After WinMac's `WINMAC_METAL_HEAP_ASSIST` (`crates/winmac-gpu/src/descriptor/metal/batches.rs`, GPL-3.0-or-later), of
//! which this is the first half; the second, large passes with the caller's help, is `VICTORY_HEAP_SYNC_CALLER` here.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    On,
}

fn mode_of(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::On,
        Some("count") => Mode::Count,
        _ => Mode::Off,
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_HEAP_SYNC_SMALL").ok();
        let mode = mode_of(value.as_deref());
        match mode {
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => tracing::warn!(?value, "VICTORY_HEAP_SYNC_SMALL is 1 or count: it does nothing"),
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_HEAP_SYNC_SMALL=count: small heap syncs by written pages are counted; nothing else changes"),
            Mode::On => tracing::info!("VICTORY_HEAP_SYNC_SMALL=1: a heap sync by written pages of up to {MOST} slots is done by the thread that asks"),
        }
        mode
    })
}

/// The most slots a pass has that its thread does alone.
const MOST: u64 = 4096;

static PASSES: AtomicU64 = AtomicU64::new(0);
static SLOTS: AtomicU64 = AtomicU64::new(0);

/// A pass of `slots` slots is about to be shared out: whether its thread does it alone instead.
pub(super) fn alone(slots: u64) -> bool {
    let mode = mode();
    if mode == Mode::Off || !small(slots) {
        return false;
    }
    PASSES.fetch_add(1, Relaxed);
    SLOTS.fetch_add(slots, Relaxed);
    mode == Mode::On
}

fn small(slots: u64) -> bool {
    slots <= MOST
}

/// The switch's line with the frame summary; nothing without it.
pub(crate) fn log(frames: f64) {
    let mode = mode();
    if mode != Mode::Off {
        tracing::info!("{}", line(mode, PASSES.swap(0, Relaxed), SLOTS.swap(0, Relaxed), frames));
    }
}

fn line(mode: Mode, passes: u64, slots: u64, frames: f64) -> String {
    format!(
        "metal small heap syncs by written pages (VICTORY_HEAP_SYNC_SMALL={}): {:.2} a frame of {:.0} slots, {}",
        if mode == Mode::On { "1" } else { "count" },
        passes as f64 / frames.max(1.0),
        slots as f64 / passes.max(1) as f64,
        if mode == Mode::On { "done by the thread that asked" } else { "shared out as before" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_its_bound_and_its_line() {
        assert_eq!([None, Some("0"), Some("2")].map(mode_of), [Mode::Off; 3]);
        assert_eq!([Some("1"), Some("count")].map(mode_of), [Mode::On, Mode::Count]);
        assert_eq!([0, 4096, 4097].map(small), [true, true, false]);
        assert_eq!(
            line(Mode::On, 20, 6000, 10.0),
            "metal small heap syncs by written pages (VICTORY_HEAP_SYNC_SMALL=1): 2.00 a frame of 300 slots, done by the thread that asked"
        );
    }
}
