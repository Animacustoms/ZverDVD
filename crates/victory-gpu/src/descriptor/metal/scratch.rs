//! mac: `VICTORY_HEAP_SYNC_SCRATCH=1|count` (off by default): a heap sync's two lists that were still made anew for each
//! sync are the thread's own between syncs: the slots found changed, and what the slots written let go of.
//!
//! The three lists of plain data inside a sync are kept by `VICTORY_SLOT_MOVES_LEAN=1` already
//! ([`super::SyncLists`]). These two are taken whole for a sync and given back empty, so a sync inside a sync (a release can
//! come back here) finds none and makes its own. What was let go of is dropped where it was before: after the sync's locks.
//! A list that grew past [`MOST`] is not kept.
//!
//! `count`: nothing is kept, and the line says how many syncs made a list.
//!
//! After WinMac's `WINMAC_METAL_SYNC_SCRATCH` (`crates/winmac-gpu/src/descriptor/metal.rs`, GPL-3.0-or-later).

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::thread::LocalKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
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

#[cfg(test)]
thread_local! {
    pub(super) static FORCED: Cell<Option<Mode>> = const { Cell::new(None) };
}

#[inline]
fn mode() -> Mode {
    #[cfg(test)]
    if let Some(mode) = FORCED.get() {
        return mode;
    }
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_HEAP_SYNC_SCRATCH").ok();
        let mode = mode_of(value.as_deref());
        match mode {
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => tracing::warn!(?value, "VICTORY_HEAP_SYNC_SCRATCH is 1 or count: it does nothing"),
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_HEAP_SYNC_SCRATCH=count: the lists heap syncs make are counted; nothing else changes"),
            Mode::On => tracing::info!("VICTORY_HEAP_SYNC_SCRATCH=1: the lists of a heap sync's changed slots and of what they let go of are the thread's own"),
        }
        mode
    })
}

/// What a slot written over held.
pub(super) type LetGo = (
    Option<super::super::ViewPin>,
    Option<std::sync::Arc<crate::metal::texture::MetalTexture>>,
    Option<(std::sync::Arc<crate::metal::texture::MetalTexture>, bool)>,
);

type Own<T> = LocalKey<Cell<Vec<T>>>;

thread_local! {
    pub(super) static CHANGED: Cell<Vec<(u32, u64)>> = const { Cell::new(Vec::new()) };
    pub(super) static LET_GO: Cell<Vec<LetGo>> = const { Cell::new(Vec::new()) };
}

/// The most bytes a list keeps between syncs.
const MOST: usize = 64 * 1024;

const USED: usize = 0;
const GREW: usize = 1;
const TOO_LARGE: usize = 2;
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A list for one sync, empty; and the room it came with.
#[inline]
pub(super) fn taken<T>(own: &'static Own<T>) -> (Vec<T>, usize) {
    if mode() != Mode::On {
        return (Vec::new(), 0);
    }
    // (None is left at the thread's end.)
    let list = own.try_with(Cell::take).unwrap_or_default();
    let room = list.capacity();
    (list, room)
}

/// The sync is done with `list`: what it holds is dropped here.
#[inline]
pub(super) fn back<T>(own: &'static Own<T>, mut list: Vec<T>, room: usize) {
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    if !list.is_empty() {
        COUNTS[USED].fetch_add(1, Relaxed);
        COUNTS[GREW].fetch_add(u64::from(list.capacity() > room), Relaxed);
    }
    if mode == Mode::Count {
        return;
    }
    // (While the list is in nobody's place: a release may come to another sync.)
    list.clear();
    if list.capacity() * size_of::<T>() > MOST {
        COUNTS[TOO_LARGE].fetch_add(1, Relaxed);
        return;
    }
    let _ = own.try_with(|own| own.set(list));
}

/// The switch's line with the frame summary; nothing without it.
pub(crate) fn log(frames: f64) {
    let mode = mode();
    if mode != Mode::Off {
        tracing::info!("{}", line(mode, COUNTS.each_ref().map(|n| n.swap(0, Relaxed)), frames));
    }
}

fn line(mode: Mode, counts: [u64; 3], frames: f64) -> String {
    let a_frame = |n: usize| counts[n] as f64 / frames.max(1.0);
    format!(
        "metal heap sync lists (VICTORY_HEAP_SYNC_SCRATCH={}): a frame {:.1} filled, {:.1} of them asked for memory; {} grew too large to keep",
        if mode == Mode::On { "1" } else { "count" },
        a_frame(USED),
        a_frame(GREW),
        counts[TOO_LARGE],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_and_its_line() {
        assert_eq!([None, Some("0"), Some("yes")].map(mode_of), [Mode::Off; 3]);
        assert_eq!([Some("1"), Some("count")].map(mode_of), [Mode::On, Mode::Count]);
        assert_eq!(
            line(Mode::On, [500, 5, 1], 10.0),
            "metal heap sync lists (VICTORY_HEAP_SYNC_SCRATCH=1): a frame 50.0 filled, 0.5 of them asked for memory; 1 grew too large to keep"
        );
    }

    /// A list comes back empty with its room, a sync inside a sync has another, one too large is not kept, and without the
    /// switch nothing is.
    #[test]
    fn a_list_is_the_threads_own_between_syncs() {
        std::thread_local! {
            static NUMBERS: Cell<Vec<u64>> = const { Cell::new(Vec::new()) };
        }
        for mode in [Mode::Off, Mode::Count, Mode::On] {
            FORCED.set(Some(mode));
            let (mut outer, room) = taken(&NUMBERS);
            assert_eq!((outer.len(), room), (0, 0));
            outer.extend(0..100);
            let (mut inner, room_inner) = taken(&NUMBERS);
            assert_eq!((inner.len(), room_inner), (0, 0), "the outer sync has it");
            inner.push(7);
            back(&NUMBERS, inner, room_inner);
            back(&NUMBERS, outer, room);
            let (again, room) = taken(&NUMBERS);
            assert!(again.is_empty());
            assert_eq!(room >= 100, mode == Mode::On, "{mode:?}: {room}");
            back(&NUMBERS, again, room);
            let (mut large, room) = taken(&NUMBERS);
            large.resize(MOST / 8 + 1, 1);
            back(&NUMBERS, large, room);
            assert_eq!(taken(&NUMBERS).1, 0, "too large to keep");
        }
        FORCED.set(None);
    }
}
