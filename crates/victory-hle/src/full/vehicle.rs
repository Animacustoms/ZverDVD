//! Where the player sits, for the parts: `crate::mouse::seat`, only while the
//! title is in play; and whether the mouse is an aircraft's stick
//! (`VICTORY_FLIGHT_MOUSE=1`, off by default, as in larp-macos).
//!
//! From larp-macos (`crates/larp-hle/src/vehicle.rs`, GPL-3.0-or-later).

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::memcheck::read;
use crate::mouse::{Seat, seat as seats};

/// The front end, and the title's three kinds of pause: a byte each.
const NOT_IN_PLAY: [usize; 4] = [0x0984_8c01, 0x0abb_e2e0, 0x0abb_e2e1, 0x0744_6278];
/// The local player.
const PLAYER: usize = 0x0ab5_6e38;

/// The image, once the mode is in it.
static BASE: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn know_image(base: usize) {
    BASE.store(base, Ordering::Release);
}

/// No front end, pause or map.
fn in_play(base: usize) -> bool {
    // SAFETY: data of the image.
    unsafe {
        NOT_IN_PLAY
            .iter()
            .all(|flag| read::<u8>(base + flag) == Some(0))
            && read::<u64>(base + PLAYER).is_some_and(|p| p != 0)
    }
}

/// Where the player sits; [`Seat::None`] out of play.
pub(crate) fn seat() -> Seat {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 || !in_play(base) {
        return Seat::None;
    }
    // SAFETY: the image of build 1.0.2.1 ([`know_image`]).
    unsafe { seats::read_seat(base) }
}

/// A component of the player while the title is in play.
///
/// # Safety
/// `base` is the image of build 1.0.2.1 (or a test's stand-in).
pub(crate) unsafe fn player_component(base: usize, which: usize) -> Option<u64> {
    if !in_play(base) {
        return None;
    }
    // SAFETY: the caller's promise.
    unsafe { seats::players_component(base, which as u64) }
}

static FLYING: AtomicBool = AtomicBool::new(false);

/// The mouse is an aircraft's stick now.
pub(crate) fn flight_mouse_active() -> bool {
    FLYING.load(Ordering::Relaxed)
}

/// The mouse is to be an aircraft's stick at all.
pub(crate) fn flight_mouse_wanted() -> bool {
    static WANTED: LazyLock<bool> =
        LazyLock::new(|| super::switch::asked("VICTORY_FLIGHT_MOUSE") == Some(true));
    *WANTED
}

/// Looks where the player sits, once an update of the mapper.
pub(crate) fn update_flight_mouse() -> bool {
    let on = flight_mouse_wanted() && seat() == Seat::Pilot;
    FLYING.store(on, Ordering::Relaxed);
    on
}
