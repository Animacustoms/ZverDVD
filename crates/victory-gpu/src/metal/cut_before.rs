//! mac: `VICTORY_METAL_CUT_BEFORE=<hash,...>` (unset: none): a command buffer ends before each indirect dispatch of the
//! compute programs named by the title's hashes, and the next begins with it.
//!
//! For 4fb416369fc50b6e, which sorts out grass and leaves for the draws after it: others saw them flicker, near by and at
//! the horizon, and found it gone when the program's dispatch begins a command buffer of its own (Florida v0.10.2, some
//! 0.04 ms of the GPU's time a frame there; why it helps they only suppose). Not seen here so far.
//!
//! The list's segment is closed there, as before a wait for memory, and the next is marked ([`Segment::cut`]): `submit_batch`
//! begins a piece with it, and the submit worker joins it to no piece before it. The commands and their order stay as they
//! are, but for clears still waiting for a pass, which get one of their own before the cut. Direct dispatches are
//! not cut. The GPU does not wait for the processor, nor the processor for it.
//!
//! Every 5 s a line says how many such dispatches were recorded and how many command buffers begin with one.
//!
//! The idea from Florida (`crates/fds-gpu/src/drain_before.rs`, GPL-3.0-or-later), which cuts inside the bridge.
//!
//! [`Segment::cut`]: crate::list::metal::Segment::cut

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const NAME: &str = "VICTORY_METAL_CUT_BEFORE";

/// The programs, read once. An unreadable list is none.
fn list() -> &'static [String] {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    LIST.get_or_init(|| match crate::mac_switches::hashes(&std::env::var(NAME).unwrap_or_default()) {
        Ok(list) => {
            if !list.is_empty() {
                tracing::info!(programs = ?list, "{NAME}: a command buffer ends before each indirect dispatch of these");
            }
            list
        }
        Err(bad) => {
            tracing::warn!(bad, "{NAME}: not a list of 16-digit hashes: none");
            Vec::new()
        }
    })
}

/// Whether any program is named.
#[inline]
pub(crate) fn on() -> bool {
    !list().is_empty()
}

pub(crate) fn named(hash: &str) -> bool {
    list().iter().any(|h| h == hash)
}

/// Dispatches recorded behind a cut, and command buffers that begin with one, since the last line.
static COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub(crate) fn recorded() {
    COUNTS[0].fetch_add(1, Relaxed);
}

/// A piece that begins with a cut goes to the worker.
pub(super) fn sent() {
    COUNTS[1].fetch_add(1, Relaxed);
}

/// The line, every 5 s; nothing without the switch.
pub(super) fn log(frames: f64) {
    static SINCE: Mutex<Option<(Instant, f64)>> = Mutex::new(None);
    if !on() {
        return;
    }
    let Ok(mut since) = SINCE.try_lock() else { return };
    let (at, before) = *since.get_or_insert((Instant::now(), 0.0));
    let frames = before + frames;
    if at.elapsed() < Duration::from_secs(5) {
        *since = Some((at, frames));
        return;
    }
    *since = Some((Instant::now(), 0.0));
    tracing::info!("{}", line(COUNTS.each_ref().map(|n| n.swap(0, Relaxed)), frames.max(1.0)));
}

fn line([recorded, sent]: [u64; 2], frames: f64) -> String {
    format!(
        "{NAME}: {:.2} dispatches of the named programs a frame, {:.2} command buffers a frame begin with one",
        recorded as f64 / frames,
        sent as f64 / frames
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_line_is_by_the_frame() {
        assert_eq!(
            super::line([30, 20], 10.0),
            "VICTORY_METAL_CUT_BEFORE: 3.00 dispatches of the named programs a frame, 2.00 command buffers a frame begin with one"
        );
    }
}
