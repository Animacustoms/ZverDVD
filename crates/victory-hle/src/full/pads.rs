//! Whether a hand is on a pad: its input must not be taken for the title's
//! own idle one, and the mouse and keyboard give way to it for a moment.
//!
//! From larp-macos (`crates/larp-hle/src/modules/gameinput.rs`, `PadRests`
//! and `PadActivity`, GPL-3.0-or-later).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// A pad at one poll: its buttons, and the two sticks and the triggers.
pub(crate) type Pad = (u32, [f32; 6]);

/// An axis this far from the middle is held, however still it is.
const HELD: f32 = 0.5;
/// One that moves counts from here on.
const OFF_REST: f32 = 0.25;
/// The play of a rest.
const PLAY: f32 = 0.05;
/// How long a pad keeps its priority, µs.
const KEEPS: u64 = 300_000;

const PADS: usize = 4;

/// Where the axes of a pad rest: a worn stick rests off the middle and
/// trembles there, which is nobody's hand.
#[derive(Clone, Copy, Debug, Default)]
struct Rests(Option<[f32; 6]>);

impl Rests {
    /// A button down counts, and an axis that is held or moves. The first
    /// reading of a pad is its rest.
    fn in_hand(&mut self, (buttons, axes): Pad) -> bool {
        let mut used = buttons != 0;
        for (rest, axis) in self.0.get_or_insert(axes).iter_mut().zip(axes) {
            let pulled = rest.max(axis - PLAY).min(axis + PLAY);
            let moved = pulled != *rest;
            *rest = pulled;
            used |= axis.abs() > HELD || (moved && axis.abs() > OFF_REST);
        }
        used
    }
}

static RESTS: Mutex<[Rests; PADS]> = Mutex::new([Rests(None); PADS]);
/// Until when a pad has its priority, by [`now`].
static UNTIL: AtomicU64 = AtomicU64::new(0);

fn now() -> u64 {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    START.elapsed().as_micros() as u64 + 1
}

/// The pads of the host at one poll, without the keyboard's stand-in.
pub(crate) fn note(pads: impl Iterator<Item = Option<Pad>>) {
    let mut rests = RESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut used = false;
    for (rests, pad) in rests.iter_mut().zip(pads) {
        match pad {
            Some(pad) => used |= rests.in_hand(pad),
            None => *rests = Rests::default(),
        }
    }
    if used {
        UNTIL.fetch_max(now() + KEEPS, Ordering::Relaxed);
    }
}

/// A pad of the host was used in the last 0.3 s.
pub(crate) fn recent() -> bool {
    now() < UNTIL.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stick_that_rests_off_centre_is_no_hand() {
        let mut rests = Rests::default();
        for poll in 0..1250_u16 {
            let noise = f32::from(poll % 5) * 0.01 - 0.02;
            let worn = [-0.28 + noise, 0.0, 0.0, 0.44 - noise, 0.3, 0.0];
            assert!(!rests.in_hand((0, worn)), "poll {poll}");
        }
        assert!(rests.in_hand((0, [-0.45, 0.0, 0.0, 0.44, 0.3, 0.0])));
    }

    #[test]
    fn a_stick_held_still_or_a_button_is_a_hand() {
        let mut rests = Rests::default();
        rests.in_hand((0, [0.0; 6]));
        let held = [0.0, 0.9, 0.0, 0.0, 0.0, 0.0];
        assert!((0..100).all(|_| rests.in_hand((0, held))));
        assert!(rests.in_hand((1, [0.0; 6])));
        assert!(!rests.in_hand((0, [0.0; 6])));
    }
}
