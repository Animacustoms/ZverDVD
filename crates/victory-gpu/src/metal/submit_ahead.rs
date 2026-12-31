//! mac: `VICTORY_METAL_SUBMIT_AHEAD=1` (off by default): what `ExecuteCommandLists` still does on the title's thread (the
//! heap sync, the look through the viewed textures, the pieces' making: [`super::queue`]'s `run`) goes to a thread of its
//! own, `victory submit ahead`, in the order of the title's calls. The encoding has long been on another (`victory metal
//! submit`). After skuza-oss/vodka's `submitahead.rs` (`LARP_SUBMIT_AHEAD`, itself from LarpCity #5706; GPL-3.0-or-later),
//! changed as told below.
//!
//! On the title's thread only the lists' segments are taken: the title may reset or release a list as soon as the call
//! returns, and a segment is shared and never changed after its list is closed, as with one a queue holds for a wait.
//!
//! What keeps the order:
//! - a queue's `Signal` and `Wait` go into the same line while anything is in it ([`busy`]); the fence is kept until then;
//! - `PresentX`, a queue's page mappings and its last release wait until all calls before them have run ([`drain`]). So
//!   every frame's work is submitted within it, which the burying of objects by frames and the slots' waits stand on;
//! - an unmapping waits so too, for the marks and copies of a list still in the line are not yet among the writes to come
//!   that it looks for ([`super::unpaid`]), and its number would not cover them. Vodka has no such wait. Not longer than
//!   [`super::unpaid::MOST`], with a warning: `victory-hle` unmaps with the page table's lock held, and other mappings
//!   stand behind it. So it waits before it takes that lock (`crate::metal_submissions_made`), and the wait inside is for
//!   what came between. Our threads that pay do not wait: the line may wait for them.
//!
//! **Nothing the line waits for may unmap title memory** (today: rayon's workers in the heap sync and in the look through
//! the textures, which let go of Metal buffers alone). It would wait for the line, and the line for it, up to that limit:
//! that a thread is the line's own or pays is known of the thread itself, not of its helpers.
//!
//! A CPU's wait for a fence needs nothing: the line goes on by itself.
//!
//! The title's data a submission reads (its heaps' records, textures and buffers brought up to date) is read a little later
//! than before. It is the title's to leave alone until its fence says that the GPU is done, which is later still.
//!
//! Off, with a word, beside the logs that read the lists themselves at the call (`VICTORY_LIGHT_SETS`,
//! `VICTORY_CHAIN_PLACES`, `VICTORY_FRAME_SEAM`, `VICTORY_HOLE_LISTS`).
//!
//! A line every 600 presents.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const SWITCH: &str = "VICTORY_METAL_SUBMIT_AHEAD";
/// The most calls in the line; the title's thread waits for room.
const MOST: usize = 64;
/// Presents to a line of the log.
const LINE_PRESENTS: u64 = 600;

/// Whether the title's submissions go into the line.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
            return false;
        }
        use crate::list::{chain_places, frame_seam, light_sets};
        if light_sets::reads() || chain_places::on() || frame_seam::on() || super::hole_lists::on() {
            tracing::warn!("{SWITCH}=1 does nothing beside VICTORY_LIGHT_SETS, VICTORY_CHAIN_PLACES, VICTORY_FRAME_SEAM, VICTORY_COMPUTE_MOVES or VICTORY_HOLE_LISTS");
            return false;
        }
        tracing::info!("{SWITCH}=1: the heap sync and the rest of a submission run on a thread of their own, in the calls' order");
        true
    })
}

type Work = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Calls {
    waiting: VecDeque<(Work, Instant)>,
    pushed: u64,
    done: u64,
}

/// The calls not yet run, in their order.
struct Line {
    calls: Mutex<Calls>,
    /// Something is there to run.
    given: Condvar,
    /// Something has run.
    ran: Condvar,
    /// `pushed` and `done` for [`Line::busy`], written under the lock.
    pushed: AtomicU64,
    done: AtomicU64,
}

static LINE: Line = Line::new();

thread_local! {
    /// This is the thread that runs them.
    static RUNS: Cell<bool> = const { Cell::new(false) };
}

impl Line {
    const fn new() -> Self {
        Line {
            calls: Mutex::new(Calls { waiting: VecDeque::new(), pushed: 0, done: 0 }),
            given: Condvar::new(),
            ran: Condvar::new(),
            pushed: AtomicU64::new(0),
            done: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Calls> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn busy(&self) -> bool {
        self.pushed.load(SeqCst) != self.done.load(SeqCst)
    }

    /// `work` behind all that is there.
    fn push(&self, work: Work) {
        let mut calls = self.lock();
        if calls.waiting.len() >= MOST {
            let began = Instant::now();
            while calls.waiting.len() >= MOST {
                calls = self.ran.wait(calls).unwrap_or_else(|e| e.into_inner());
            }
            spent(&ROOM, began);
        }
        calls.waiting.push_back((work, Instant::now()));
        calls.pushed += 1;
        self.pushed.store(calls.pushed, SeqCst);
        LONGEST.fetch_max(calls.waiting.len() as u64, Relaxed);
        drop(calls);
        self.given.notify_one();
    }

    /// Returns once what was there has run, or `most` is over: whether it has.
    fn wait(&self, most: Option<Duration>) -> bool {
        let began = Instant::now();
        let mut calls = self.lock();
        let until = calls.pushed;
        while calls.done < until {
            calls = match most.map(|most| most.saturating_sub(began.elapsed())) {
                None => self.ran.wait(calls).unwrap_or_else(|e| e.into_inner()),
                Some(Duration::ZERO) => return false,
                Some(left) => self.ran.wait_timeout(calls, left).unwrap_or_else(|e| e.into_inner()).0,
            };
        }
        true
    }

    /// Runs the calls as they come, for good.
    fn run(&self) -> ! {
        RUNS.set(true);
        loop {
            let (work, at) = {
                let mut calls = self.lock();
                loop {
                    match calls.waiting.pop_front() {
                        Some(next) => break next,
                        None => calls = self.given.wait(calls).unwrap_or_else(|e| e.into_inner()),
                    }
                }
            };
            spent(&STOOD, at);
            let began = Instant::now();
            // On the title's thread a panic would have ended the process at the call's edge.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
                tracing::error!("{SWITCH}: a submission panicked");
                std::process::abort();
            }
            spent(&RAN, began);
            let mut calls = self.lock();
            calls.done += 1;
            self.done.store(calls.done, SeqCst);
            drop(calls);
            self.ran.notify_all();
        }
    }
}

/// The thread, begun by the first call with the priority of the thread that made it, or what the switches for `victory metal
/// submit` say (`VICTORY_METAL_HIGH_PRIORITY`, `VICTORY_THREAD_CLASS`); whether it is there.
fn started() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL,
        };
        // SAFETY: plain calls on the calling thread.
        let priority = unsafe { GetThreadPriority(GetCurrentThread()) };
        let run = move || {
            // SAFETY: as above.
            unsafe { SetThreadPriority(GetCurrentThread(), priority) };
            // And what `victory metal submit` gets by its switches: the title may raise its own thread later.
            // (Never down: the title's presenting thread is time critical, above both.)
            if priority < THREAD_PRIORITY_HIGHEST {
                super::queue::raise_priority();
            }
            if priority < THREAD_PRIORITY_TIME_CRITICAL {
                crate::thread_class::enter(crate::thread_class::OwnThread::Submit);
            }
            // SAFETY: as above.
            let now = unsafe { GetThreadPriority(GetCurrentThread()) };
            tracing::info!(title = priority, now, "{SWITCH}=1: the thread's priority, beside that of the title's thread that submitted first");
            crate::delivery_log::role(crate::delivery_log::Role::Submits);
            LINE.run()
        };
        match std::thread::Builder::new().name("victory submit ahead".into()).spawn(run) {
            Ok(_) => true,
            Err(e) => {
                tracing::warn!(error = %e, "{SWITCH}: no thread; the calls run where they are made");
                false
            }
        }
    })
}

/// Whether a call before this one may still have to run. A load or two; never without the switch.
pub(crate) fn busy() -> bool {
    LINE.busy() && !RUNS.get()
}

/// `work` once all calls before it have run.
pub(crate) fn push(work: impl FnOnce() + Send + 'static) {
    if started() { LINE.push(Box::new(work)) } else { work() }
}

/// What waits for the line.
#[derive(Clone, Copy)]
pub(crate) enum Why {
    Present,
    /// The same, before the caller's lock is taken.
    BeforeUnmap,
    Unmap,
    Mapping,
    Release,
}

/// Returns once every call made before this one has run (an unmapping's wait has an end).
pub(crate) fn drain(why: Why) {
    let unmaps = matches!(why, Why::Unmap | Why::BeforeUnmap);
    if busy() && !(unmaps && super::unpaid::pays()) {
        let began = Instant::now();
        if !LINE.wait(unmaps.then_some(super::unpaid::MOST)) {
            static SAID: AtomicU64 = AtomicU64::new(0);
            if SAID.fetch_add(1, Relaxed) < 10 {
                tracing::warn!("{SWITCH}: an unmapping gave up waiting for the submissions before it");
            }
        }
        spent(&WAITED[why as usize], began);
    }
    if matches!(why, Why::Present) && on() {
        said();
    }
}

/// How many, their nanoseconds, the longest.
type Spent = [AtomicU64; 3];
static TAKEN: Spent = [const { AtomicU64::new(0) }; 3];
static ROOM: Spent = [const { AtomicU64::new(0) }; 3];
static STOOD: Spent = [const { AtomicU64::new(0) }; 3];
static RAN: Spent = [const { AtomicU64::new(0) }; 3];
static WAITED: [Spent; 5] = [const { [const { AtomicU64::new(0) }; 3] }; 5];
static LONGEST: AtomicU64 = AtomicU64::new(0);

fn spent(to: &Spent, since: Instant) {
    let ns = since.elapsed().as_nanos() as u64;
    to[0].fetch_add(1, Relaxed);
    to[1].fetch_add(ns, Relaxed);
    to[2].fetch_max(ns, Relaxed);
}

/// The title's thread took a call's lists, from `since`.
pub(crate) fn taken(since: Instant) {
    spent(&TAKEN, since);
}

fn said() {
    static PRESENTS: AtomicU64 = AtomicU64::new(0);
    if !(PRESENTS.fetch_add(1, Relaxed) + 1).is_multiple_of(LINE_PRESENTS) {
        return;
    }
    let of = |s: &Spent| {
        let [n, ns, most] = s.each_ref().map(|v| v.swap(0, Relaxed));
        let frames = LINE_PRESENTS as f64;
        format!("{:.2} ms ({:.1}, the longest {:.2})", ns as f64 / 1e6 / frames, n as f64 / frames, most as f64 / 1e6)
    };
    let [present, before, unmap, mapping, release] = WAITED.each_ref().map(of);
    tracing::info!(
        "{SWITCH}=1, a frame over {LINE_PRESENTS}, time (times): the title's threads took lists {}, waited at the present {present}, \
         before unmappings {before} and in them, with the page table's lock, {unmap}, page mappings {mapping}, a queue's release {release}, for room {}; the calls stood in the line {} and ran {}; \
         at most {} waited at once",
        of(&TAKEN),
        of(&ROOM),
        of(&STOOD),
        of(&RAN),
        LONGEST.swap(0, Relaxed),
    );
}

/// Tests: the line stands still until the sender goes.
#[cfg(test)]
pub(crate) fn stand_still() -> std::sync::mpsc::Sender<()> {
    let (go, wait) = std::sync::mpsc::channel::<()>();
    push(move || {
        let _ = wait.recv();
    });
    go
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn line() -> &'static Line {
        let line: &'static Line = Box::leak(Box::new(Line::new()));
        std::thread::spawn(|| line.run());
        line
    }

    /// More calls than there is room for, from one thread: all run, in their order, and a wait returns after the last.
    #[test]
    fn calls_run_in_their_order_and_a_wait_is_for_all_before_it() {
        let line = line();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for i in 0..3 * MOST {
            let seen = seen.clone();
            line.push(Box::new(move || {
                if i % 50 == 0 {
                    std::thread::sleep(Duration::from_millis(2));
                }
                seen.lock().unwrap().push(i);
            }));
        }
        assert!(line.wait(None));
        assert_eq!(*seen.lock().unwrap(), (0..3 * MOST).collect::<Vec<_>>());
        assert!(!line.busy());
    }

    /// A wait with an end gives up on a call that does not finish, and one without waits for that call alone.
    #[test]
    fn a_wait_with_an_end_ends() {
        let line = line();
        let (go, stop) = std::sync::mpsc::channel::<()>();
        line.push(Box::new(move || {
            let _ = stop.recv();
        }));
        assert!(line.busy());
        assert!(!line.wait(Some(Duration::from_millis(30))));
        drop(go);
        assert!(line.wait(Some(Duration::from_secs(5))));
    }
}
