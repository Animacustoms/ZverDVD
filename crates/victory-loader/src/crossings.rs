//! mac: `VICTORY_THREAD_CROSSINGS=1` (off by default; log only, and only with `VICTORY_RECORD_THREADS=6..8`): how often
//! what serves the added recording threads calls our own code, by thread.
//!
//! In a native (ARM64EC) build our code is no longer x86 and the title is: each such call would go over that border and
//! back. The ways that stay in x86 and call nothing of ours (a setter called on a recording thread, a slot of the title's
//! own five) are not counted, and nothing is put in them. Counted are, a call each:
//!
//! - a setter called off the recording threads and run again for every added one (`replay`): four calls of ours with one
//!   thread added, one more with each further one;
//! - such a call that runs the setter once: inside another setter, one that only marks the added slots, or before the
//!   threads are there: three calls;
//! - an added thread's texture state cell, and its view of a shadow map: a call each;
//! - something done after a call of the title's (`after`): two calls;
//! - the six plain hooks of the same installation (the run of the render phases, and five where objects are made,
//!   refreshed or reset): a call each. Those also call the title's function back, from our code into its own, which
//!   costs more than a call of ours: the sum has the way in alone.
//!
//! A thread adds in a row of its own and takes a lock once, for its first count. The line is written every five seconds by
//! the thread that runs the render phases. Without the switch each of these calls reads one byte more than before.

// (What it adds up is tested natively as well.)
#![cfg_attr(not(windows), allow(dead_code))]

use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const SWITCH: &str = "VICTORY_THREAD_CROSSINGS";

const LINE_EVERY: Duration = Duration::from_secs(5);
/// Threads named in the line, those with the most calls first.
const TOP: usize = 8;

/// What is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A setter run again for every added thread.
    Again,
    /// A setter's call off the recording threads that ran it once.
    Once,
    /// An added thread's texture state cell.
    Cell,
    /// An added thread's view of a shadow map.
    View,
    /// Something done after a call.
    After,
    /// A plain hook, which calls the title's function back.
    Hook,
}

const KINDS: usize = 6;
type Counts = [u64; KINDS];

/// A thread's counts, which it alone writes.
struct Row {
    thread: u32,
    counts: [AtomicU64; KINDS],
}

static ON: AtomicBool = AtomicBool::new(false);
/// Every thread's row, never taken away.
static ROWS: Mutex<Vec<&'static Row>> = Mutex::new(Vec::new());

thread_local! {
    static MINE: Cell<Option<&'static Row>> = const { Cell::new(None) };
}

/// Turns the counting on where it is asked for; what to say of it at start-up.
pub fn at_start(value: Option<&str>, threads_added: bool) -> Option<String> {
    match value.map(str::trim) {
        None | Some("" | "0") => None,
        Some("1") if threads_added => {
            ON.store(true, Relaxed);
            Some(format!("{SWITCH}=1: calls of ours that serve the added threads are counted, a line every 5 s"))
        }
        Some("1") => Some(format!("{SWITCH}=1 counts nothing: no recording threads were added")),
        Some(other) => Some(format!("{SWITCH}={other} is not known (1): nothing is counted")),
    }
}

/// One more `kind` on this thread.
#[inline(always)]
pub fn count(kind: Kind) {
    if ON.load(Relaxed) {
        counted(kind);
    }
}

#[inline(never)]
fn counted(kind: Kind) {
    let row = MINE.get().unwrap_or_else(|| {
        let row: &'static Row = Box::leak(Box::new(Row { thread: this_thread(), counts: [const { AtomicU64::new(0) }; KINDS] }));
        ROWS.lock().unwrap_or_else(|e| e.into_inner()).push(row);
        MINE.set(Some(row));
        row
    });
    let cell = &row.counts[kind as usize];
    cell.store(cell.load(Relaxed) + 1, Relaxed);
}

#[cfg(windows)]
fn this_thread() -> u32 {
    // SAFETY: takes nothing and cannot fail.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

#[cfg(not(windows))]
fn this_thread() -> u32 {
    0
}

/// What the last line was written of.
struct Said {
    at: Instant,
    frames: u64,
    /// Each row's counts then, in the order of [`ROWS`].
    before: Vec<Counts>,
}

/// Writes the line where one is due: `frames` presented so far, `added` threads. For the thread that runs the phases.
pub fn log(frames: impl FnOnce() -> u64, added: usize) {
    static SAID: Mutex<Option<Said>> = Mutex::new(None);
    if !ON.load(Relaxed) {
        return;
    }
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let at = Instant::now();
    if said.as_ref().is_some_and(|s| at - s.at < LINE_EVERY) {
        return;
    }
    let frames = frames();
    let (threads, now): (Vec<u32>, Vec<Counts>) = {
        let rows = ROWS.lock().unwrap_or_else(|e| e.into_inner());
        rows.iter().map(|row| (row.thread, std::array::from_fn(|k| row.counts[k].load(Relaxed)))).unzip()
    };
    if let Some(s) = said.as_ref() {
        let presented = frames.saturating_sub(s.frames);
        if presented == 0 {
            // (Loading: the next line is of this time too.)
            return;
        }
        let since = since(&threads, &now, &s.before);
        tracing::info!("{}", line(&since, presented, added, this_thread()));
    }
    *said = Some(Said { at, frames, before: now });
}

/// Each thread's counts between `before` and `now`; a row made since has none in `before`.
fn since(threads: &[u32], now: &[Counts], before: &[Counts]) -> Vec<(u32, Counts)> {
    let was = |i: usize| before.get(i).copied().unwrap_or_default();
    threads.iter().zip(now).enumerate().map(|(i, (&thread, now))| (thread, std::array::from_fn(|k| now[k] - was(i)[k]))).collect()
}

/// The calls of ours that `counts` are, with `added` threads.
fn calls(counts: &Counts, added: usize) -> u64 {
    let of = |kind: Kind| counts[kind as usize];
    of(Kind::Again) * (3 + added as u64) + of(Kind::Once) * 3 + of(Kind::Cell) + of(Kind::View) + of(Kind::After) * 2 + of(Kind::Hook)
}

/// `render`: the thread that runs the render phases.
fn line(threads: &[(u32, Counts)], frames: u64, added: usize, render: u32) -> String {
    let a_frame = |n: u64| n as f64 / frames as f64;
    let each = |c: &Counts| c.map(|n| format!("{:.1}", a_frame(n))).join(" / ");
    let sum: Counts = std::array::from_fn(|k| threads.iter().map(|(_, c)| c[k]).sum());
    let mut most: Vec<_> = threads.iter().map(|(thread, c)| (calls(c, added), *thread, c)).filter(|&(n, ..)| n != 0).collect();
    most.sort_by_key(|&(n, thread, _)| (std::cmp::Reverse(n), thread));
    let mut line = format!(
        "{SWITCH}: a frame, over {frames} frames, {added} threads added: setters run again / run once / texture state cells / \
         shadow views / after calls / plain hooks: {}; calls of ours {:.1}; by thread:",
        each(&sum),
        a_frame(calls(&sum, added))
    );
    for (n, thread, c) in most.iter().take(TOP) {
        let name = if *thread == render { " (render)" } else { "" };
        line += &format!(" {thread}{name} {:.1} ({});", a_frame(*n), each(c));
    }
    match most.len() {
        0 => line += " none",
        n if n > TOP => line += &format!(" and {} more", n - TOP),
        _ => _ = line.pop(),
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_by_what_was_counted() {
        assert_eq!(calls(&[1, 0, 0, 0, 0, 0], 1), 4, "begin, a pass, restore, end");
        assert_eq!(calls(&[1, 0, 0, 0, 0, 0], 3), 6);
        assert_eq!(calls(&[0, 1, 0, 0, 0, 0], 3), 3, "begin, restore, end");
        assert_eq!(calls(&[0, 0, 5, 7, 0, 0], 1), 12);
        assert_eq!(calls(&[0, 0, 0, 0, 1, 0], 1), 2, "enter, leave");
        assert_eq!(calls(&[0, 0, 0, 0, 0, 3], 1), 3);
        assert_eq!(calls(&[0; KINDS], 3), 0);
    }

    #[test]
    fn a_thread_that_came_since_has_all_its_counts() {
        let now = [[5, 0, 0, 0, 2, 0], [0, 0, 9, 0, 0, 1]];
        assert_eq!(since(&[7, 8], &now, &[[3, 0, 0, 0, 2, 0]]), [(7, [2, 0, 0, 0, 0, 0]), (8, [0, 0, 9, 0, 0, 1])]);
    }

    #[test]
    fn the_line_is_a_frame_and_the_busiest_thread_is_first() {
        let threads = [(10, [2, 0, 0, 0, 0, 4]), (11, [0, 0, 100, 20, 0, 0]), (12, [0; KINDS])];
        let line = line(&threads, 2, 1, 10);
        assert!(line.contains("plain hooks: 1.0 / 0.0 / 50.0 / 10.0 / 0.0 / 2.0; calls of ours 66.0;"), "{line}");
        let by = "by thread: 11 60.0 (0.0 / 0.0 / 50.0 / 10.0 / 0.0 / 0.0); 10 (render) 6.0 (1.0 / 0.0 / 0.0 / 0.0 / 0.0 / 2.0)";
        assert!(line.ends_with(by), "{line}");
        assert!(super::line(&[], 1, 1, 0).ends_with("by thread: none"));
    }

    #[test]
    fn a_line_with_many_threads_names_the_first() {
        let threads: Vec<_> = (0..11).map(|n| (n, [0, 0, u64::from(n) + 1, 0, 0, 0])).collect();
        let line = line(&threads, 1, 1, 99);
        assert!(line.contains("by thread: 10 11.0 (") && line.ends_with("; and 3 more"), "{line}");
    }

    /// The one test that turns the counting on: other tests' threads may count then, so it looks at its own thread's row.
    #[test]
    fn only_asked_for_and_by_thread() {
        let counting = || {
            std::thread::spawn(|| {
                count(Kind::View);
                count(Kind::View);
                count(Kind::After);
                MINE.get().map(|row| row.counts.each_ref().map(|c| c.load(Relaxed)))
            })
            .join()
            .unwrap()
        };
        assert_eq!(at_start(None, true), None);
        assert_eq!(at_start(Some("0"), true), None);
        assert!(at_start(Some("1"), false).unwrap().contains("no recording threads"));
        assert!(at_start(Some("on"), true).unwrap().contains("not known"));
        assert_eq!(counting(), None, "nothing without the switch");
        assert!(at_start(Some("1"), true).is_some());
        assert_eq!(counting(), Some([0, 0, 0, 2, 1, 0]));
        assert_eq!(counting(), Some([0, 0, 0, 2, 1, 0]), "another thread, another row");
        ON.store(false, Relaxed);
    }
}
