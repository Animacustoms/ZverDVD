//! mac: `VICTORY_METAL_REAP_APART=1` (off by default): the end of a frame's letting go ([`super::memory::reap`]) on a thread
//! of its own, `victory metal reap`, instead of the thread that submits, whose next submission waits for it. `=count`: where
//! it was, timed.
//!
//! The pass looks for textures and views nobody uses, frees the page table's places and lets go of the objects and memory
//! that were buried frames before. All of it goes by the frame it is told and by what the GPU has run, asked at that
//! moment: done later it lets go of the same or more, never of something too early. A pass is done for every present, in
//! their order; none is left out, so what goes by the frame's number (a part of the maps a frame) goes as before. Its locks
//! are those it took on the submitting thread, which recording threads met there too; new is that the submitting thread
//! itself may meet them.
//!
//! With `VICTORY_METAL_RELEASE_BATCH` or `VICTORY_METAL_REAP_MAX` ([`super::reaping`]) both do what they say, but they are
//! three ways to the same end: measured together none of them is measured.
//!
//! Every 600 passes a line: the submitting thread's time in a pass or in handing one over, the passes' own, and the most
//! that waited.
//!
//! After WinMac #498 (`WINMAC_METAL_ASYNC_REAP`, GPL-3.0-or-later), changed: a pass a present and not one for several, no
//! lower priority (the pass takes locks the frame's threads wait for), back on the submitting thread if there is no
//! thread, a count without the change. On their M4 Max the change took 0.19 ms a frame from the submitting thread and left
//! the frame rate; on an M5 Air it was slower.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::time::Instant;

const SWITCH: &str = "VICTORY_METAL_REAP_APART";
/// Passes to a line.
const LINE: u64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    Apart,
}

fn read(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::Apart,
        Some("count") => Mode::Count,
        _ => Mode::Off,
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var(SWITCH).ok();
        let mode = read(value.as_deref());
        match mode {
            Mode::Apart => tracing::info!("{SWITCH}=1: a frame's end lets go on a thread of its own"),
            Mode::Count => tracing::info!("{SWITCH}=count: a frame's letting go timed where it was"),
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => tracing::warn!("{SWITCH} is neither count nor 1: off"),
            Mode::Off => {}
        }
        mode
    })
}

type Pass = fn(u64, u64);

/// The thread and the way to it: none if it could not be started.
struct Apart(Option<Sender<(u64, u64)>>);

impl Apart {
    fn start(pass: Pass) -> Self {
        let (send, passes) = channel::<(u64, u64)>();
        let run = move || {
            for (frame, last) in passes {
                let began = Instant::now();
                pass(frame, last);
                spent(&PASS, began);
                WAITING.fetch_sub(1, Relaxed);
            }
        };
        match std::thread::Builder::new().name("victory metal reap".into()).spawn(run) {
            Ok(_) => Self(Some(send)),
            Err(e) => {
                tracing::warn!(%e, "{SWITCH}: no thread: the submitting one goes on letting go");
                Self(None)
            }
        }
    }

    /// Whether the pass was handed over.
    fn hand(&self, frame: u64, last: u64) -> bool {
        let Some(send) = &self.0 else { return false };
        let waiting = WAITING.fetch_add(1, Relaxed) + 1;
        if send.send((frame, last)).is_err() {
            WAITING.fetch_sub(1, Relaxed);
            return false;
        }
        MOST.fetch_max(waiting, Relaxed);
        true
    }
}

/// Handed over and not done.
static WAITING: AtomicU64 = AtomicU64::new(0);
/// Since the last line: the most waiting; the submitting thread's time and the passes' own (µs: all, the longest).
static MOST: AtomicU64 = AtomicU64::new(0);
static HERE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static PASS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn spent([all, longest]: &[AtomicU64; 2], began: Instant) {
    let us = began.elapsed().as_micros() as u64;
    all.fetch_add(us, Relaxed);
    longest.fetch_max(us, Relaxed);
}

/// At the present of `frame`, on the thread that submits, with `last` the last serial submitted: its letting go, here or
/// apart.
pub(super) fn at_present(frame: u64, last: u64) {
    let pass: Pass = super::memory::reap;
    let mode = mode();
    if mode == Mode::Off {
        return pass(frame, last);
    }
    static APART: OnceLock<Apart> = OnceLock::new();
    let began = Instant::now();
    if mode == Mode::Count || !APART.get_or_init(|| Apart::start(pass)).hand(frame, last) {
        pass(frame, last);
    }
    spent(&HERE, began);
    static PRESENTS: AtomicU64 = AtomicU64::new(0);
    if (PRESENTS.fetch_add(1, Relaxed) + 1).is_multiple_of(LINE) {
        let [[here, here_most], [all, longest]] = [&HERE, &PASS].map(|n| n.each_ref().map(|n| n.swap(0, Relaxed) as f64 / 1e3));
        tracing::info!(
            "{SWITCH}, {LINE} presents: on the submitting thread {:.3} ms a present ({here_most:.2} the longest), apart {:.3} \
             ({longest:.2}), {} waiting at most",
            here / LINE as f64,
            all / LINE as f64,
            MOST.swap(0, Relaxed)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Condvar, Mutex};
    use std::thread::ThreadId;

    #[test]
    fn the_switch_is_read() {
        assert_eq!([None, Some("0"), Some("2")].map(read), [Mode::Off; 3]);
        assert_eq!([Some(" 1"), Some("count")].map(read), [Mode::Apart, Mode::Count]);
    }

    static DONE: Mutex<Vec<(u64, u64, ThreadId)>> = Mutex::new(Vec::new());
    static MORE: Condvar = Condvar::new();
    fn note(frame: u64, last: u64) {
        DONE.lock().unwrap().push((frame, last, std::thread::current().id()));
        MORE.notify_all();
    }

    /// Every pass, in order, on one other thread; with no thread none is taken.
    #[test]
    fn passes_go_in_order_on_another_thread() {
        let apart = Apart::start(note);
        assert!((0..50).all(|n| apart.hand(n, n + 100)));
        let done = MORE
            .wait_timeout_while(DONE.lock().unwrap(), std::time::Duration::from_secs(20), |done| done.len() < 50)
            .unwrap()
            .0;
        assert_eq!(done.iter().map(|&(f, l, _)| (f, l)).collect::<Vec<_>>(), (0..50).map(|n| (n, n + 100)).collect::<Vec<_>>());
        assert!(done.iter().all(|d| d.2 == done[0].2 && d.2 != std::thread::current().id()));
        assert!(!Apart(None).hand(1, 1), "the caller is to do it itself");
    }
}
