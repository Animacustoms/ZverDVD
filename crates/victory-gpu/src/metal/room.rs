//! mac: `VICTORY_METAL_ROOM=1` (off by default): fewer allocations where the
//! title's lists are recorded and submitted. What is recorded and what is
//! sent to the GPU is the same, word for word.
//!
//! - A list's stream begins with room for what the thread's streams before it
//!   took, instead of growing from nothing by doubling (and copying what it
//!   has each time).
//! - A submission's words are one buffer made as long as its lists' words
//!   are, and a list whose title addresses moved is written straight into
//!   it, not into a copy of its own first. The addresses found for it are
//!   kept in a buffer of the thread's.
//!
//! What WinMac's requests #500, #569 and #627 say of the same places led
//! here (GPL-3.0-or-later); the code is ours. Not taken of #627: slots looked
//! up once a draw, and the short way of a pass.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const NAME: &str = "VICTORY_METAL_ROOM";

/// What a stream's four buffers hold: words, argument units, places of
/// argument addresses, title addresses.
pub(crate) type Sizes = [usize; 4];

/// The most room a stream begins with (64, 16, 16 and 40 KiB): lists live
/// until the GPU has run them, and the room not used with them.
const MOST: Sizes = [8192, 1024, 1024, 1024];

/// Whether the switch is on, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(NAME);
        if on {
            tracing::info!("{NAME}=1: streams begin with the room the ones before took, and a submission is written into one buffer");
        }
        on
    })
}

thread_local! {
    static SIZES: Cell<Sizes> = const { Cell::new([0; 4]) };
}

/// The room for the thread's next stream.
pub(crate) fn sizes() -> Sizes {
    SIZES.get()
}

/// The room after a stream that took `took`, where it was `room`: all of
/// what is more, and half the way down to what is less.
fn next(room: Sizes, took: Sizes) -> Sizes {
    std::array::from_fn(|i| if took[i] >= room[i] { took[i].min(MOST[i]) } else { room[i] - (room[i] - took[i]).div_ceil(2) })
}

static STREAMS: AtomicU64 = AtomicU64::new(0);
static GREW: AtomicU64 = AtomicU64::new(0);
static SENT: AtomicU64 = AtomicU64::new(0);
static MOVED: AtomicU64 = AtomicU64::new(0);

/// A stream of a list is recorded: it began with room for `begun` words. (One
/// without commands took none and says nothing of the next.)
pub(crate) fn took(took: Sizes, begun: usize) {
    if took[0] == 0 {
        return;
    }
    SIZES.set(next(SIZES.get(), took));
    STREAMS.fetch_add(1, Relaxed);
    GREW.fetch_add(u64::from(took[0] > begun), Relaxed);
}

/// Lists were sent (`moved` of them with addresses found anew) in one buffer.
pub(crate) fn sent(lists: usize, moved: usize) {
    SENT.fetch_add(lists as u64, Relaxed);
    MOVED.fetch_add(moved as u64, Relaxed);
}

/// The frame line's part; nothing without the switch.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let per = |n: &AtomicU64| n.swap(0, Relaxed) as f64 / frames.max(1.0);
    tracing::info!(
        "{NAME} per frame: {:.1} streams recorded, {:.1} of them past the room they began with; {:.1} lists sent, {:.1} written with their addresses found anew",
        per(&STREAMS),
        per(&GREW),
        per(&SENT),
        per(&MOVED)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_room_goes_up_at_once_and_down_by_halves() {
        assert_eq!(next([0; 4], [100, 5, 4, 3]), [100, 5, 4, 3]);
        assert_eq!(next([100, 5, 4, 3], [20, 5, 9, 0]), [60, 5, 9, 1]);
        assert_eq!(next([1, 1, 1, 1], [0; 4]), [0; 4], "an empty stream's room is none in the end");
        assert_eq!(next([0; 4], [usize::MAX; 4]), MOST);
        let before = sizes();
        took([40, 3, 2, 1], 0);
        let room = sizes();
        assert_ne!(room, [0; 4]);
        took([0; 4], 40);
        assert_eq!(sizes(), room, "a stream without commands");
        SIZES.set(before);
    }
}
