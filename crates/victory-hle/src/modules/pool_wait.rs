//! mac (`VICTORY_POOL_WAIT=1`, off by default; log only): whose work the
//! title's main thread waits for.
//!
//! Why: a profile says that the main thread waits and that the threads of the
//! title's job pool are busy or not, but not which job the wait ended with.
//! If it is one long job while the other threads have none, that job is what
//! to shorten; if the job stood without a core, it is the cores.
//!
//! The jobs themselves are noted by the loader (`victory_loader::pool_wait`).
//! Here the title's imports of `WaitForSingleObject`, `SetEvent` and
//! `ReleaseSemaphore` are taken, as [`super::event_watch`] takes them. Each
//! calls the host's function with the title's own arguments and gives back
//! its result and its last error.
//!
//! - A wait of a thread of the pool: with no job, or inside one (two readings
//!   of the processor's ticks).
//! - A wait of the main thread, in every [`EVERY`]th frame: where it was
//!   called from; at its beginning and its end the processor time of the
//!   pool's threads (one call of the Metal library); and who signalled the
//!   object. In the other frames only its length.
//! - A signal of the object the main thread waits on just then: the job the
//!   signalling thread runs. If that has only just begun, the job it had to
//!   wait for itself is the one (`Pool::kept_by`).
//!
//! Every 5 s a line "pool wait", every minute one since the start:
//!
//! - `main waits`: all of them, in every frame; the rest is of the frames
//!   looked at.
//! - by place (the callers in the title's image, nearest first): waits and ms
//!   a frame; the thread the wait ended with, by its time in the wait: on a
//!   core, in waits of its own, with no job, and `else` (waiting for a core,
//!   page faults, locks taken without a call of the system: not told apart);
//!   how many threads of the pool had no job and how many were on a core;
//!   the last jobs, by the waits they ended: address, waits, ms a frame, how
//!   long such a job runs (mean, longest), `guessed` where the job is only
//!   the last that ended before the one that signalled, `by a chain` where
//!   its only tie to that one is that a graph's loop ran them one after the
//!   other on one thread, `gap` where something on the way began more than
//!   [`SHORT`] after the end of what it waited for: it stood in the queue, or
//!   something not seen came between; or where what came before was no longer
//!   kept. The line's beginning has the share of the time that ended so or
//!   with a guess.
//! - `jobs a frame`: jobs of the pool, a node of a graph counted as one; how
//!   many are nodes, and how many of those a graph's loop went on to, unknown
//!   to the pool. A thread's last 127 are kept.
//!   `nodes on other threads`: run by one that has had no job of the pool,
//!   not noted.
//! - `no signal seen`: waits whose object was signalled before the look
//!   began, or not through these imports; nothing is said of who ended them.
//! - `the search for hidden objects` (the title's, for which WinMac has a
//!   faster one; whether the frame waits for it): jobs a frame that ran it, in
//!   all frames; in the frames looked at, how long such jobs ran while the
//!   main thread waited, from their first call of it to their end, over all
//!   threads and by the clock: a faster search saves the frame less than the
//!   second, for the jobs do other work too; and the waits that ended with
//!   such a job. None of this where the loader could not note it (the line at
//!   the start says so).
//!
//! Not beside `VICTORY_PAUSE_WATCH=1` with `VICTORY_DSTORAGE_STATS=1` or
//! `VICTORY_SLEEP_DIRECT=waits`, which take the same imports: this one is off
//! then, and says so. A run with it is not one to measure the speed by.
#![allow(non_snake_case)]
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

use victory_loader::pool_wait::{Found, SWITCH};

/// A frame in this many is looked at.
const EVERY: u64 = 8;
const LINE_EVERY: Duration = Duration::from_secs(5);
/// A line of all since the start, after this many lines.
const LINES_TO_SUM: u32 = 12;
/// Places, and last jobs of a place, named in a line.
const PLACES_NAMED: usize = 5;
const JOBS_NAMED: usize = 5;
/// The callers that tell places apart.
const CALLERS: usize = 3;
/// A job that has run for less than this when it signals only passes the word on.
const SHORT: Duration = Duration::from_micros(100);

/// The switch, and nothing else that takes the same imports; read once.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let wanted = victory_loader::pool_wait::wanted(std::env::var(SWITCH).ok().as_deref());
        #[cfg(windows)]
        if wanted && (super::event_watch::on() || super::wait_lag::on()) {
            tracing::warn!(
                "{SWITCH}: off, nothing noted: VICTORY_PAUSE_WATCH=1 with VICTORY_DSTORAGE_STATS=1, or VICTORY_SLEEP_DIRECT=waits, \
                 takes the same calls of the title"
            );
            return false;
        }
        wanted && cfg!(windows)
    })
}

/// What a wait ended with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Last {
    /// A job, by its function's address.
    Job(usize),
    /// A thread that runs no job of the pool: its id, and its callers in the image.
    Thread(u32, [usize; CALLERS]),
}

/// One wait of the main thread, looked at. Ticks, but for `core` (ns).
#[derive(Clone, Debug, Default)]
struct Wait {
    place: [usize; CALLERS],
    ticks: u64,
    last: Option<Ended>,
    /// Over all threads of the pool: with no job, and on a core.
    pool_rest: u64,
    pool_core: u64,
    /// `Pool::searching` over the wait.
    hidden: [u64; 3],
}

#[derive(Clone, Copy, Debug)]
struct Ended {
    with: Last,
    /// The job searched for hidden objects.
    hidden: bool,
    /// The job: how long it ran, how it was found, and its thread's time in
    /// the wait: on a core (`None`: not known), with no job, in own waits.
    ran: u64,
    found: Found,
    /// Something may have come between it and the signal, not seen.
    gap: bool,
    core: Option<u64>,
    waited: [u64; 2],
}

#[derive(Default, Clone)]
struct Row {
    waits: u64,
    ticks: u64,
    ran: u64,
    longest: u64,
    guessed: u64,
    chained: u64,
    /// Waits with a gap, and ticks of those and of the guessed ones.
    gaps: u64,
    unsure: u64,
}

#[derive(Default, Clone)]
struct Place {
    waits: u64,
    ticks: u64,
    /// Waits, and ticks of them, that no signal was seen of.
    unseen: [u64; 2],
    /// The waits whose last thread's times are known: ticks of them, its ns
    /// on a core, its ticks with no job and in waits of its own.
    parts: [u64; 4],
    pool_rest: u64,
    pool_core: u64,
    last: HashMap<Last, Row>,
}

/// What a line is made of.
#[derive(Default, Clone)]
struct Sums {
    /// All frames and all waits of the main thread, with their ticks.
    frames: u64,
    waits: u64,
    ticks: u64,
    /// The frames looked at.
    looked: u64,
    places: HashMap<[usize; CALLERS], Place>,
    /// Jobs begun (a graph's node is one), and those with more dependents than
    /// are kept; the nodes among them, and those of the nodes the graphs' loop
    /// went on to by itself; nodes begun by threads that are not noted; jobs
    /// that searched for hidden objects, and calls of that with no job noted.
    jobs: [u64; 7],
    /// The waits' `hidden`, added up; the waits that ended with such a job, and their ticks.
    hidden: [u64; 5],
}

impl Sums {
    fn add(&mut self, wait: &Wait) {
        let ended = wait.last.is_some_and(|last| last.hidden);
        let [threads, clock, cut] = wait.hidden;
        let more = [threads, clock, cut, u64::from(ended), if ended { wait.ticks } else { 0 }];
        self.hidden.iter_mut().zip(more).for_each(|(sum, n)| *sum += n);
        let p = self.places.entry(wait.place).or_default();
        p.waits += 1;
        p.ticks += wait.ticks;
        p.pool_rest += wait.pool_rest;
        p.pool_core += wait.pool_core;
        let Some(ended) = wait.last else {
            p.unseen[0] += 1;
            p.unseen[1] += wait.ticks;
            return;
        };
        let row = p.last.entry(ended.with).or_default();
        row.waits += 1;
        row.ticks += wait.ticks;
        row.ran += ended.ran;
        row.longest = row.longest.max(ended.ran);
        row.guessed += u64::from(ended.found == Found::Guessed);
        row.chained += u64::from(ended.found == Found::Chained);
        row.gaps += u64::from(ended.gap);
        if ended.gap || ended.found == Found::Guessed {
            row.unsure += wait.ticks;
        }
        if let Some(core) = ended.core {
            for (sum, part) in p.parts.iter_mut().zip([wait.ticks, core, ended.waited[0], ended.waited[1]]) {
                *sum += part;
            }
        }
    }

    /// The line; `per_ms`: ticks in a millisecond; `threads`: of the pool,
    /// and those that found no slot; `base`: the image's; `hidden`: whether the
    /// searches for hidden objects are noted.
    fn line(&self, what: &str, per_ms: f64, threads: [usize; 2], base: usize, hidden: bool) -> String {
        let ms = |ticks: u64| ticks as f64 / per_ms;
        let (frames, looked) = (self.frames.max(1) as f64, self.looked.max(1) as f64);
        let callers = |at: &[usize; CALLERS]| {
            let named: Vec<String> = at.iter().take_while(|&&c| c != 0).map(|c| format!("+{c:#x}")).collect();
            if named.is_empty() { "outside the title's image".to_owned() } else { named.join("<") }
        };
        let mut s = format!(
            "pool wait{what}: {} frames, {} looked at; main waits {:.1} a frame, {:.2} ms; the pool: {} threads, {:.0} jobs a frame",
            self.frames,
            self.looked,
            self.waits as f64 / frames,
            ms(self.ticks) / frames,
            threads[0],
            self.jobs[0] as f64 / frames
        );
        let named = self.places.values().flat_map(|p| &p.last).filter(|(last, _)| matches!(last, Last::Job(_)));
        let named = named.fold([0; 6], |mut sum, (_, row)| {
            let of = [row.waits, row.guessed, row.chained, row.gaps, row.ticks, row.unsure];
            sum.iter_mut().zip(of).for_each(|(sum, n)| *sum += n);
            sum
        });
        let _ = write!(
            s,
            " ({:.0} of them nodes of a graph, {:.0} of those run on in a chain; {:.1} nodes on other threads); jobs named {}, {} of them \
             guessed, {} by a chain alone, {} with a gap; in {:.0} % of their time the name may be incomplete",
            self.jobs[2] as f64 / frames,
            self.jobs[3] as f64 / frames,
            self.jobs[4] as f64 / frames,
            named[0],
            named[1],
            named[2],
            named[3],
            named[5] as f64 / named[4].max(1) as f64 * 100.0
        );
        let unseen = self.places.values().fold([0, 0], |sum, p| [sum[0] + p.unseen[0], sum[1] + p.unseen[1]]);
        let _ = write!(s, "; no signal seen {:.2} a frame, {:.2} ms", unseen[0] as f64 / looked, ms(unseen[1]) / looked);
        if self.jobs[1] != 0 {
            let _ = write!(s, "; jobs with more dependents than are kept {}", self.jobs[1]);
        }
        if threads[1] != 0 {
            let _ = write!(s, "; threads without a slot, not noted {}", threads[1]);
        }
        if hidden {
            let [over, clock, cut, ended, ticks] = self.hidden;
            let _ = write!(
                s,
                "; the search for hidden objects: {:.1} jobs a frame ran it ({:.1} calls with no job noted); while the main thread waited \
                 such jobs ran {:.2} ms a frame over the threads, {:.2} ms by the clock, from their first call of it to their end; waits \
                 that ended with one: {ended}, {:.2} ms a frame",
                self.jobs[5] as f64 / frames,
                self.jobs[6] as f64 / frames,
                ms(over) / looked,
                ms(clock) / looked,
                ms(ticks) / looked
            );
            if cut != 0 {
                let _ = write!(s, "; more of them than are kept, a thread in a wait: {cut} times");
            }
        }
        let mut places: Vec<_> = self.places.iter().collect();
        places.sort_by_key(|(at, p)| (std::cmp::Reverse(p.ticks), **at));
        for (at, p) in places.iter().take(PLACES_NAMED) {
            let whole = ms(p.ticks).max(1e-9);
            let _ = write!(s, " | at {}: {:.2} waits, {:.2} ms a frame", callers(at), p.waits as f64 / looked, ms(p.ticks) / looked);
            if p.parts[0] != 0 {
                let of = ms(p.parts[0]);
                let [core, rest, own] = [p.parts[1] as f64 / 1e6, ms(p.parts[2]), ms(p.parts[3])].map(|part| part / of * 100.0);
                let _ = write!(
                    s,
                    "; the last thread: on a core {core:.0} %, own waits {own:.0} %, no job {rest:.0} %, else {:.0} %",
                    (100.0 - core - own - rest).max(0.0)
                );
            }
            let _ = write!(
                s,
                "; the pool: {:.1} with no job, {:.1} on a core; ended with",
                ms(p.pool_rest) / whole,
                p.pool_core as f64 / 1e6 / whole
            );
            let mut rows: Vec<_> = p.last.iter().collect();
            rows.sort_by_key(|(last, row)| (std::cmp::Reverse(row.ticks), **last));
            for (last, row) in rows.iter().take(JOBS_NAMED) {
                let (n, per_frame) = (row.waits, ms(row.ticks) / looked);
                match last {
                    Last::Job(name) => {
                        let name = match name.checked_sub(base) {
                            Some(offset) if offset < 1 << 30 => format!("+{offset:#x}"),
                            _ => format!("{name:#x}"),
                        };
                        let _ = write!(s, " {name} x{n} {per_frame:.2} ms (runs {:.2}, longest {:.2}", ms(row.ran) / n as f64, ms(row.longest));
                        if row.guessed != 0 {
                            let _ = write!(s, ", guessed {}", row.guessed);
                        }
                        if row.chained != 0 {
                            let _ = write!(s, ", by a chain {}", row.chained);
                        }
                        if row.gaps != 0 {
                            let _ = write!(s, ", gap {}", row.gaps);
                        }
                        s.push_str("),");
                    }
                    Last::Thread(id, at) => {
                        let _ = write!(s, " thread {id} at {} x{n} {per_frame:.2} ms,", callers(at));
                    }
                }
            }
            if rows.len() > JOBS_NAMED {
                let rest = rows.iter().skip(JOBS_NAMED).fold((0, 0), |sum, (_, row)| (sum.0 + row.waits, sum.1 + row.ticks));
                let _ = write!(s, " {} others x{} {:.2} ms,", rows.len() - JOBS_NAMED, rest.0, ms(rest.1) / looked);
            }
            if p.unseen[0] != 0 {
                let _ = write!(s, " not seen x{} {:.2} ms,", p.unseen[0], ms(p.unseen[1]) / looked);
            }
            s.pop();
        }
        if places.len() > PLACES_NAMED {
            let rest: u64 = places.iter().skip(PLACES_NAMED).map(|(_, p)| p.ticks).sum();
            let _ = write!(s, " | {} other places: {:.2} ms a frame", places.len() - PLACES_NAMED, ms(rest) / looked);
        }
        s
    }
}

#[cfg(windows)]
mod host {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::Instant;
    use victory_loader::pool_wait::{Job, Pool, SLOTS, armed, base, is_main, mine, now, outside, pool, searched_elsewhere, searches_noted};
    use windows_sys::Win32::Foundation::{GetLastError, HANDLE, SetLastError};
    use windows_sys::Win32::System::Threading::{self as threading, GetCurrentThreadId};
    use windows_sys::core::BOOL;

    /// The object the main thread waits on, in a frame looked at (0: none).
    static WATCHED: AtomicUsize = AtomicUsize::new(0);
    /// The first signal of it since the wait began.
    static SIGNAL: Mutex<Option<Signal>> = Mutex::new(None);
    static STATE: Mutex<Option<State>> = Mutex::new(None);

    enum Signal {
        /// `by`: the signalling thread's slot, and which of its jobs did.
        Job { slot: usize, job: Job, found: Found, gap: bool, at: u64, by: [u64; 2] },
        Thread(u32, [usize; CALLERS]),
    }

    struct State {
        /// When the lines began, by both clocks.
        began: (Instant, u64),
        said: Instant,
        lines: u32,
        frame: u64,
        looked: u64,
        jobs: [u64; 7],
        window: Sums,
        all: Sums,
    }

    /// The pool's threads at one moment.
    struct Look {
        at: u64,
        waited: [[u64; 2]; SLOTS],
        core: [[u64; 2]; SLOTS],
    }

    fn look(pool: &Pool) -> Look {
        let slots = pool.slots();
        let mut ports = [0u64; SLOTS];
        ports.iter_mut().zip(slots).for_each(|(port, slot)| *port = slot.port());
        let mut core = [[0u64; 2]; SLOTS];
        let _ = victory_gpu::metal_thread_times(&ports[..slots.len()], &mut core[..slots.len()]);
        let at = now();
        let mut waited = [[0; 2]; SLOTS];
        waited.iter_mut().zip(slots).for_each(|(w, slot)| *w = slot.waited(at));
        Look { at, waited, core }
    }

    impl Look {
        /// From `self` to `to`: ns on a core of the thread in `slot`, if known.
        fn core(&self, to: &Look, slot: usize) -> Option<u64> {
            let (a, b) = (self.core[slot][1], to.core[slot][1]);
            (a != 0 && b != 0).then(|| b.saturating_sub(a))
        }

        fn waited(&self, to: &Look, slot: usize) -> [u64; 2] {
            [0, 1].map(|k| to.waited[slot][k].saturating_sub(self.waited[slot][k]))
        }
    }

    fn callers() -> [usize; CALLERS] {
        let all = super::super::event_watch::title_callers();
        std::array::from_fn(|i| all[i])
    }

    /// Ticks in a millisecond, by both clocks since `began`; before they have
    /// run together for long enough, those of 1 GHz (Rosetta's).
    fn per_ms(began: (Instant, u64)) -> f64 {
        let wall = began.0.elapsed().as_secs_f64() * 1e3;
        if wall < 5.0 { 1e6 } else { now().saturating_sub(began.1).max(1) as f64 / wall }
    }

    /// The ticks of [`SHORT`]: at 1 GHz (Rosetta's) until the first line, then by both clocks.
    static SHORT_TICKS: AtomicUsize = AtomicUsize::new(100_000);

    fn wait(handle: HANDLE, ms: u32) -> u32 {
        // SAFETY: the title's own arguments, to the host's function.
        unsafe { threading::WaitForSingleObject(handle, ms) }
    }

    /// A wait of the main thread; `looked`: its frame is one to look at.
    pub(super) fn main_waits(pool: &Pool, handle: HANDLE, ms: u32, frame: u64) -> u32 {
        let looked = frame.is_multiple_of(EVERY);
        let (result, error, ticks, seen);
        if looked {
            let place = callers();
            *SIGNAL.lock().unwrap_or_else(|e| e.into_inner()) = None;
            WATCHED.store(handle as usize, SeqCst);
            let from = look(pool);
            result = wait(handle, ms);
            // SAFETY: no arguments.
            error = unsafe { GetLastError() };
            WATCHED.store(0, SeqCst);
            let to = look(pool);
            ticks = to.at.saturating_sub(from.at);
            let signal = SIGNAL.lock().unwrap_or_else(|e| e.into_inner()).take();
            let (at, by) = match &signal {
                Some(Signal::Job { at, by, .. }) => (*at, Some(*by)),
                _ => (to.at, None),
            };
            super::super::pool_queue::post(&super::super::pool_queue::Letter { place, frame, from: from.at, at, by });
            let last = signal.map(|signal| match signal {
                Signal::Job { slot, job, found, gap, at, .. } => Ended {
                    with: Last::Job(job.name),
                    hidden: job.hidden,
                    ran: job.ran(at),
                    found,
                    gap,
                    core: from.core(&to, slot),
                    waited: from.waited(&to, slot),
                },
                Signal::Thread(id, at) => {
                    Ended { with: Last::Thread(id, at), hidden: false, ran: 0, found: Found::Itself, gap: false, core: None, waited: [0; 2] }
                }
            });
            let slots = 0..pool.slots().len();
            seen = Some(Wait {
                place,
                ticks,
                last,
                pool_rest: slots.clone().map(|i| from.waited(&to, i)[0]).sum(),
                pool_core: slots.filter_map(|i| from.core(&to, i)).sum(),
                hidden: pool.searching(from.at, to.at),
            });
        } else {
            let from = now();
            result = wait(handle, ms);
            // SAFETY: no arguments.
            error = unsafe { GetLastError() };
            ticks = now().saturating_sub(from);
            seen = None;
        }
        note(pool, frame, ticks, seen);
        // SAFETY: a plain value: the title's own error, whatever ours did since.
        unsafe { SetLastError(error) };
        result
    }

    fn note(pool: &Pool, frame: u64, ticks: u64, seen: Option<Wait>) {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let jobs = || {
            let mut sums = [0, 0, 0, 0, outside(), 0, searched_elsewhere()];
            pool.slots().iter().for_each(|s| {
                sums.iter_mut().zip(s.jobs()).for_each(|(sum, n)| *sum += n);
                sums[5] += s.searching_jobs();
            });
            sums
        };
        let state = state.get_or_insert_with(|| State {
            began: (Instant::now(), now()),
            said: Instant::now(),
            lines: 0,
            frame,
            looked: u64::MAX,
            jobs: jobs(),
            window: Sums::default(),
            all: Sums::default(),
        });
        let (frames, new) = (frame.saturating_sub(state.frame), seen.is_some() && state.looked != frame);
        state.frame = frame;
        if new {
            state.looked = frame;
        }
        for sums in [&mut state.window, &mut state.all] {
            sums.frames += frames;
            sums.looked += u64::from(new);
            sums.waits += 1;
            sums.ticks += ticks;
            if let Some(wait) = &seen {
                sums.add(wait);
            }
        }
        if state.said.elapsed() < LINE_EVERY {
            return;
        }
        state.said = Instant::now();
        state.lines += 1;
        let per_ms = per_ms(state.began);
        SHORT_TICKS.store((per_ms * SHORT.as_secs_f64() * 1e3) as usize, SeqCst);
        let (now, threads) = (jobs(), [pool.slots().len(), pool.without_slot()]);
        for (k, now) in now.iter().enumerate() {
            let more = now.saturating_sub(state.jobs[k]);
            state.window.jobs[k] += more;
            state.all.jobs[k] += more;
        }
        state.jobs = now;
        tracing::info!("{}", state.window.line("", per_ms, threads, base(), searches_noted()));
        state.window = Sums::default();
        if state.lines.is_multiple_of(LINES_TO_SUM) {
            tracing::info!("{}", state.all.line(" since the start", per_ms, threads, base(), searches_noted()));
        }
    }

    /// The object the main thread waits on is about to be signalled by the
    /// calling thread, which runs the pool's `slot` if any.
    pub(super) fn signals(pool: &Pool, slot: Option<usize>, handle: HANDLE) {
        if handle.is_null() || WATCHED.load(SeqCst) != handle as usize {
            return;
        }
        let at = now();
        let kept = slot.and_then(|slot| pool.kept_by(slot, SHORT_TICKS.load(SeqCst) as u64, at));
        // (The calling thread's own job: no other begins on it meanwhile.)
        let by = slot.map_or([0; 2], |slot| [slot as u64, pool.slots()[slot].jobs()[0].saturating_sub(1)]);
        let signal = match kept {
            Some((slot, job, found, gap)) => Signal::Job { slot, job, found, gap, at, by },
            // SAFETY: no arguments.
            None => Signal::Thread(unsafe { GetCurrentThreadId() }, callers()),
        };
        SIGNAL.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(signal);
    }

    pub(super) extern "system" fn WaitForSingleObject(handle: HANDLE, ms: u32) -> u32 {
        // (A wait of 0 ms only asks.)
        let Some(pool) = pool().filter(|_| armed() && ms != 0) else { return wait(handle, ms) };
        if is_main() {
            return main_waits(pool, handle, ms, victory_gpu::frame::number());
        }
        let Some(slot) = mine().map(|i| &pool.slots()[i]) else { return wait(handle, ms) };
        slot.waits(slot.rests(handle as usize, || callers()[0]), now());
        let result = wait(handle, ms);
        slot.woke(now());
        result
    }

    pub(super) extern "system" fn SetEvent(handle: HANDLE) -> BOOL {
        if let Some(pool) = pool() {
            signals(pool, mine(), handle);
        }
        // SAFETY: the title's own argument, to the host's function.
        unsafe { threading::SetEvent(handle) }
    }

    pub(super) extern "system" fn ReleaseSemaphore(handle: HANDLE, count: i32, previous: *mut i32) -> BOOL {
        if let Some(pool) = pool() {
            signals(pool, mine(), handle);
        }
        // SAFETY: the title's own arguments, to the host's function.
        unsafe { threading::ReleaseSemaphore(handle, count, previous) }
    }

    /// The calling thread's Mach port, once the title shows frames: the Metal
    /// library is made where it always was, not by a thread of the pool.
    pub(super) fn port() -> u64 {
        if victory_gpu::frame::number() == 0 { 0 } else { victory_gpu::metal_thread_port().map_or(0, |port| port.keep()) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE};

        /// A wait ends with a short job that signals: the long one before it
        /// is named, with its thread. A frame not looked at only counts. The
        /// host's results and last error come back.
        #[test]
        fn a_wait_of_the_main_thread_names_the_job_it_ended_with() {
            let _one = crate::modules::xmem::ADDRESS_TESTS.lock().unwrap_or_else(|e| e.into_inner());
            // (Half the long job's 20 ms at 1 GHz: the short one may lose its core for a while.)
            SHORT_TICKS.store(10_000_000, SeqCst);
            // (Not made on the stack, which it is too large for.)
            static OURS: Pool = Pool::new();
            let pool = &OURS;
            let (long, short) = (pool.take().unwrap(), pool.take().unwrap());
            // SAFETY: an event of ours, auto-reset, not set.
            let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            let handle = event as usize;
            pool.slots()[long].begins(0x100, 0x5000, &[0x200], 1, now());
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    while WATCHED.load(SeqCst) != handle {
                        std::thread::yield_now();
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    pool.slots()[long].waits(true, now());
                    pool.slots()[short].begins(0x200, 0x6000, &[], 0, now());
                    signals(pool, Some(short), 0x4 as HANDLE); // (another object: nothing)
                    signals(pool, Some(short), handle as HANDLE);
                    // SAFETY: the test's event.
                    unsafe { threading::SetEvent(handle as HANDLE) };
                });
                assert_eq!(main_waits(pool, event, INFINITE, EVERY), WAIT_OBJECT_0);
            });
            // SAFETY: the test's event; plain values.
            unsafe {
                threading::SetEvent(event);
                assert_eq!(main_waits(pool, event, INFINITE, EVERY + 1), WAIT_OBJECT_0);
                CloseHandle(event);
                SetLastError(0);
                assert_eq!(main_waits(pool, std::ptr::null_mut(), 1, EVERY), WAIT_FAILED);
                assert_eq!(GetLastError(), ERROR_INVALID_HANDLE);
            }
            let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let sums = &state.as_ref().unwrap().window;
            assert_eq!((sums.waits, sums.looked, sums.places.len()), (3, 1, 1));
            let place = sums.places.values().next().unwrap();
            assert_eq!((place.waits, place.unseen[0]), (2, 1));
            let rows: Vec<_> = place.last.iter().map(|(last, row)| (*last, row.waits, row.guessed)).collect();
            assert_eq!(rows, [(Last::Job(0x5000), 1, 0)]);
            assert!(place.last[&Last::Job(0x5000)].ran > 0);
        }
    }
}

#[cfg(windows)]
pub(crate) fn module() -> crate::HleModule {
    use crate::hle_export;
    use host::{ReleaseSemaphore, SetEvent, WaitForSingleObject};
    victory_loader::pool_wait::port_from(host::port);
    if super::pool_queue::on() {
        super::pool_queue::start();
    }
    crate::HleModule {
        name: "pool_wait",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-synch-*"],
        exports: vec![hle_export!(WaitForSingleObject), hle_export!(SetEvent), hle_export!(ReleaseSemaphore)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 10 ticks a millisecond; two frames looked at of sixteen.
    #[test]
    fn the_line_says_whose_work_was_waited_for_and_what_was_not_seen() {
        let ended = |with, ran, found, core| Some(Ended { with, hidden: false, ran, found, gap: found == Found::Chained, core, waited: [5, 10] });
        let place = [0x509898d, 0x1234, 0];
        let mut sums = Sums { frames: 16, waits: 48, ticks: 1600, looked: 2, jobs: [32_000, 3, 16_000, 8_000, 24, 0, 0], ..Sums::default() };
        let first = ended(Last::Job(0x7000_1000), 80, Found::Before, Some(6_000_000));
        let second = ended(Last::Job(0x7000_1000), 120, Found::Guessed, None);
        for wait in [
            Wait { place, ticks: 100, last: first, pool_rest: 700, pool_core: 30_000_000, ..Wait::default() },
            Wait { place, ticks: 60, last: second, pool_rest: 420, pool_core: 18_000_000, ..Wait::default() },
            Wait { place, ticks: 50, last: ended(Last::Job(0x7000_2000), 50, Found::Chained, None), ..Wait::default() },
            Wait { place, ticks: 40, last: ended(Last::Thread(77, [0x99, 0, 0]), 0, Found::Itself, None), ..Wait::default() },
            Wait { place: [0; 3], ticks: 20, last: None, ..Wait::default() },
        ] {
            sums.add(&wait);
        }
        assert_eq!(
            sums.line("", 10.0, [20, 0], 0x7000_0000, false),
            "pool wait: 16 frames, 2 looked at; main waits 3.0 a frame, 10.00 ms; the pool: 20 threads, 2000 jobs a frame (1000 of them \
             nodes of a graph, 500 of those run on in a chain; 1.5 nodes on other threads); jobs named 3, 1 of them guessed, 1 by a chain \
             alone, 1 with a gap; in 52 % of their time the name may be incomplete; no signal seen 0.50 a frame, 1.00 ms; jobs with more dependents than are kept 3 | at +0x509898d<+0x1234: 2.00 waits, \
             12.50 ms a frame; the last thread: on a core 60 %, own waits 10 %, no job 5 %, else 25 %; the pool: 4.5 with no job, 1.9 on a \
             core; ended with +0x1000 x2 8.00 ms (runs 10.00, longest 12.00, guessed 1), +0x2000 x1 2.50 ms (runs 5.00, longest 5.00, by a \
             chain 1, gap 1), thread 77 at +0x99 x1 2.00 ms | at outside the title's image: 0.50 \
             waits, 1.00 ms a frame; the pool: 0.0 with no job, 0.0 on a core; ended with not seen x1 1.00 ms"
        );
    }

    /// What is said of the search for hidden objects, and nothing where it is not noted.
    #[test]
    fn the_line_says_whether_the_search_for_hidden_objects_is_waited_for() {
        let mut sums = Sums { frames: 16, looked: 2, jobs: [0, 0, 0, 0, 0, 80, 8], ..Sums::default() };
        let ended = |hidden| {
            let with = Last::Job(0x1000);
            Some(Ended { with, hidden, ran: 5, found: Found::Itself, gap: false, core: None, waited: [0; 2] })
        };
        sums.add(&Wait { ticks: 100, last: ended(true), hidden: [60, 40, 0], ..Wait::default() });
        sums.add(&Wait { ticks: 70, last: ended(false), hidden: [20, 20, 0], ..Wait::default() });
        sums.add(&Wait { ticks: 30, ..Wait::default() });
        let said = sums.line("", 10.0, [20, 0], 0, true);
        let wanted = "; the search for hidden objects: 5.0 jobs a frame ran it (0.5 calls with no job noted); while the main thread waited \
                      such jobs ran 4.00 ms a frame over the threads, 3.00 ms by the clock, from their first call of it to their end; \
                      waits that ended with one: 1, 5.00 ms a frame | at";
        assert!(said.contains(wanted), "{said}");
        assert!(!sums.line("", 10.0, [20, 0], 0, false).contains("hidden"));
        sums.add(&Wait { hidden: [0, 0, 2], ..Wait::default() });
        let said = sums.line("", 10.0, [20, 0], 0, true);
        assert!(said.contains("; more of them than are kept, a thread in a wait: 2 times"), "{said}");
    }

    /// Without the switch the title's imports are not taken; with it they
    /// are this module's, but not beside another that takes them. (Whatever
    /// of these the tests are run with.)
    #[cfg(windows)]
    #[test]
    fn the_imports_are_taken_only_with_the_switch_and_by_one_module() {
        let others = super::super::event_watch::on() || super::super::wait_lag::on();
        let wanted = victory_loader::pool_wait::wanted(std::env::var(SWITCH).ok().as_deref());
        assert_eq!(on(), wanted && !others);
        let takes = |name: &str| crate::registry().iter().filter(|m| m.exports.iter().any(|e| e.name == name)).map(|m| m.name).collect::<Vec<_>>();
        for name in ["WaitForSingleObject", "SetEvent", "ReleaseSemaphore"] {
            assert_eq!(takes(name).contains(&"pool_wait"), on(), "{name}: {:?}", takes(name));
            assert!(!on() || takes(name) == ["pool_wait"], "{name}: {:?}", takes(name));
        }
    }
}
