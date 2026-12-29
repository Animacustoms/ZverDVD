//! mac (`VICTORY_SILENCE_WATCH=1`, off by default; log only): what the title's frame thread did in a silence.
//!
//! A silence is the time from the return of the title's `PresentX` to the next frame's first submission, the third of the
//! times "title:" of [`crate::slow_frame`]'s line. In some jerks nearly all of a frame of 150 to 300 ms is in it, and that
//! line cannot say whether the title computed, slept or waited, and for whom. For a silence of [`SAID_FROM`] and more a
//! line "silence" says it, of the thread that presents:
//!
//! - its time on a core (macOS's count of its processor time, so a wait that spins is in it);
//! - its waits, by kind: for objects (events, semaphores; `victory_hle`'s `silence_watch` takes the title's imports), in
//!   `Sleep`, and for the streaming pager's lock where that was taken when it came. Of that one: how many holders it stood
//!   behind, the last one's thread and what that did, and the steps of the arena made meanwhile;
//! - what is left: off the core in none of these. It is a lock the title takes without a call of ours, a page fault, a wait
//!   inside a call of ours (the slow frame's line has those by kind) or no free core: not told apart;
//! - its longest waits, with the callers in the title's image, and who signalled the object, with that one's callers;
//! - the steps of the arena made by any thread in the silence.
//!
//! No thread is stopped to be looked at: under Wine that can lose it (`crate::profile`). Without the switch each place is
//! one load. With it the clock is read twice a frame and at the frame thread's own waits inside a silence; the pager's lock is timed
//! only where another thread holds it, and an object's signaller is asked for only while the frame thread waits for it. The
//! callers, which cost a walk of a stack, are asked for once a silence has lasted [`PLACED_FROM`]; before that a signaller is
//! a thread's number alone.

#![cfg_attr(not(windows), allow(dead_code))]

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const SWITCH: &str = "VICTORY_SILENCE_WATCH";
/// A silence of this length gets a line.
const SAID_FROM: Duration = Duration::from_millis(60);
/// Lines a run.
const LINES: u32 = 400;
/// Waits named in a line, and kept of a silence for it.
const NAMED: usize = 5;
/// The callers of a wait or a signal.
pub const CALLERS: usize = 4;
/// A wait at least this long is kept for the line.
const KEPT_FROM: Duration = Duration::from_millis(2);
/// Callers are asked for (a walk of the stack, on the frame's path) only once the silence has lasted this long: a frame
/// without a long one costs none.
const PLACED_FROM: Duration = Duration::from_millis(30);

/// The switch, read once.
#[inline]
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on(SWITCH))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Object,
    Sleep,
    PagerLock,
}

const KINDS: [(Kind, &str); 3] = [(Kind::Object, "waiting for objects"), (Kind::Sleep, "in Sleep"), (Kind::PagerLock, "waiting for the pager's lock")];

/// A thread, and its callers in the title's image as offsets (0: no more).
pub type Who = (u32, [usize; CALLERS]);

/// A wait of the frame thread that is over.
#[derive(Clone, Debug)]
struct Wait {
    kind: Kind,
    took: Duration,
    place: [usize; CALLERS],
    /// Who signalled the object, or held the lock last.
    ended_by: Option<Who>,
    /// Of the pager's lock.
    held: Option<Held>,
}

/// What the holders of the pager's lock did while the frame thread stood behind them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    holders: u64,
    /// The last one gave memory back (else it handed memory out).
    frees: bool,
    steps: u64,
    steps_ns: u64,
}

/// A silence so far.
#[derive(Debug)]
struct Silence {
    from: Instant,
    thread: u32,
    frame: u64,
    /// The thread's processor time (ns) at its beginning; 0: not known.
    core_ns: u64,
    port: u64,
    steps: [u64; 2],
    waits: [(u32, Duration); KINDS.len()],
    longest: Vec<Wait>,
    /// A wait that goes on.
    open: Option<(Kind, Instant)>,
}

/// The thread whose silence goes on (0: none).
static THREAD: AtomicU32 = AtomicU32::new(0);
static STATE: Mutex<Option<Silence>> = Mutex::new(None);
/// The object the frame thread waits for in its silence (0: none), and who signalled it first.
static WATCHED: AtomicUsize = AtomicUsize::new(0);
static SIGNAL: Mutex<Option<Who>> = Mutex::new(None);

/// The pager's lock: who holds it (0: nobody), how many have, whether the last one gave memory back.
static HOLDER: AtomicU32 = AtomicU32::new(0);
static LAST: AtomicU32 = AtomicU32::new(0);
static LAST_FREES: AtomicU32 = AtomicU32::new(0);
static HOLDS: AtomicU64 = AtomicU64::new(0);
/// Steps of the arena made, and their time.
static STEPS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn steps() -> [u64; 2] {
    STEPS.each_ref().map(|n| n.load(Relaxed))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The processor time of the thread of `port`, ns; 0 where it is not known.
fn core_ns(port: u64) -> u64 {
    #[cfg(windows)]
    if port != 0 {
        let mut out = [[0u64; 2]];
        if crate::metal_thread_times(&[port], &mut out) {
            return out[0][1];
        }
    }
    let _ = port;
    0
}

/// The calling thread's port, asked for once and kept.
fn port() -> u64 {
    #[cfg(windows)]
    {
        thread_local! {
            static PORT: std::cell::OnceCell<u64> = const { std::cell::OnceCell::new() };
        }
        PORT.with(|p| *p.get_or_init(|| crate::metal_thread_port().map_or(0, |port| port.keep())))
    }
    #[cfg(not(windows))]
    0
}

/// The title's `PresentX` returned on this thread: a silence begins.
pub(crate) fn returned() {
    if !on() {
        return;
    }
    let (thread, port) = (crate::pager::shadow::this_thread(), port());
    *lock(&STATE) = Some(Silence {
        from: Instant::now(),
        thread,
        frame: crate::frame::number(),
        core_ns: core_ns(port),
        port,
        steps: steps(),
        waits: Default::default(),
        longest: Vec::new(),
        open: None,
    });
    THREAD.store(thread, Relaxed);
}

/// A submission is entered, on any thread: the silence, if one goes on, is over.
pub(crate) fn over() {
    if !on() || THREAD.swap(0, Relaxed) == 0 {
        return;
    }
    let Some(silence) = lock(&STATE).take() else { return };
    let lasted = silence.from.elapsed();
    if lasted < SAID_FROM {
        return;
    }
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Relaxed) >= LINES {
        return;
    }
    let core = match (silence.core_ns, core_ns(silence.port)) {
        (0, _) | (_, 0) => None,
        (from, to) => Some(Duration::from_nanos(to.saturating_sub(from))),
    };
    let steps = steps();
    let made = [0, 1].map(|k| steps[k].saturating_sub(silence.steps[k]));
    let open = silence.open.map(|(kind, from)| (kind, from.elapsed()));
    tracing::info!("{}", silence.line(lasted, core, open, made));
}

/// Whether the calling thread is the frame thread in a silence. (One load while there is none.)
#[inline]
pub fn mine() -> bool {
    let thread = THREAD.load(Relaxed);
    thread != 0 && thread == crate::pager::shadow::this_thread()
}

/// The frame thread begins to wait; `object` is the one whose signaller is to be known (0: none). Only where [`mine`].
pub fn waits(kind: Kind, object: usize) -> Instant {
    let now = Instant::now();
    if let Some(s) = lock(&STATE).as_mut() {
        s.open = Some((kind, now));
    }
    if object != 0 {
        *lock(&SIGNAL) = None;
        WATCHED.store(object, Relaxed);
    }
    now
}

/// Whether the silence that goes on has lasted [`PLACED_FROM`].
fn long() -> bool {
    lock(&STATE).as_ref().is_some_and(|s| s.from.elapsed() >= PLACED_FROM)
}

/// That wait, begun at `began`, is over; `place` gives its callers.
pub fn waited(kind: Kind, began: Instant, place: impl FnOnce() -> [usize; CALLERS]) {
    let took = began.elapsed();
    let ended_by = (WATCHED.swap(0, Relaxed) != 0).then(|| lock(&SIGNAL).take()).flatten();
    note(kind, took, place, ended_by, None);
}

fn note(kind: Kind, took: Duration, place: impl FnOnce() -> [usize; CALLERS], ended_by: Option<Who>, held: Option<Held>) {
    let place = if took >= KEPT_FROM && long() { place() } else { [0; CALLERS] };
    if let Some(s) = lock(&STATE).as_mut() {
        s.add(Wait { kind, took, place, ended_by, held });
    }
}

/// `object` is about to be signalled by the calling thread. (One load where the frame thread waits for nothing.)
#[inline]
pub fn signals(object: usize, callers: impl FnOnce() -> [usize; CALLERS]) {
    if object == 0 || WATCHED.load(Relaxed) != object {
        return;
    }
    let who = (crate::pager::shadow::this_thread(), if long() { callers() } else { [0; CALLERS] });
    lock(&SIGNAL).get_or_insert(who);
}

/// What stands before a wait for the pager's lock.
pub(crate) struct Before {
    began: Instant,
    holds: u64,
    steps: [u64; 2],
}

/// The calling thread is about to take the pager's lock: what to time its wait by, if it is the frame thread in a silence
/// and another thread holds the lock.
pub(crate) fn pager_asked() -> Option<Before> {
    if HOLDER.load(Relaxed) == 0 || !mine() {
        return None;
    }
    let (holds, steps) = (HOLDS.load(Relaxed), steps());
    Some(Before { began: waits(Kind::PagerLock, 0), holds, steps })
}

/// The calling thread has the pager's lock, to give memory back (`frees`) or to hand it out.
pub(crate) fn pager_taken(before: Option<Before>, frees: bool) {
    if let Some(b) = before {
        let now = steps();
        // (The holder that was met is counted as it lets go.)
        let held = Held {
            holders: HOLDS.load(Relaxed).saturating_sub(b.holds),
            frees: LAST_FREES.load(Relaxed) != 0,
            steps: now[0].saturating_sub(b.steps[0]),
            steps_ns: now[1].saturating_sub(b.steps[1]),
        };
        note(Kind::PagerLock, b.began.elapsed(), || [0; CALLERS], Some((LAST.load(Relaxed), [0; CALLERS])), Some(held));
    }
    LAST_FREES.store(u32::from(frees), Relaxed);
    HOLDER.store(crate::pager::shadow::this_thread(), Relaxed);
}

/// It is about to let the lock go.
pub(crate) fn pager_left() {
    LAST.store(HOLDER.swap(0, Relaxed), Relaxed);
    HOLDS.fetch_add(1, Relaxed);
}

/// A step of the pager's arena was made memory in `took`.
pub(crate) fn step_made(took: Duration) {
    if on() {
        STEPS[0].fetch_add(1, Relaxed);
        STEPS[1].fetch_add(took.as_nanos() as u64, Relaxed);
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn places(callers: &[usize; CALLERS]) -> String {
    let named: Vec<String> = callers.iter().take_while(|&&c| c != 0).map(|c| format!("+{c:#x}")).collect();
    if named.is_empty() { "a place not asked for or not in the title's image".to_owned() } else { named.join(" < ") }
}

impl Silence {
    fn add(&mut self, wait: Wait) {
        self.open = None;
        let which = KINDS.iter().position(|k| k.0 == wait.kind).expect("every kind is listed");
        self.waits[which].0 += 1;
        self.waits[which].1 += wait.took;
        if wait.took >= KEPT_FROM {
            let at = self.longest.partition_point(|w| w.took >= wait.took);
            self.longest.insert(at, wait);
            self.longest.truncate(NAMED);
        }
    }

    /// `core`: the thread's time on a core, if known; `open`: a wait that goes on; `made`: the arena's steps and their ns.
    fn line(&self, lasted: Duration, core: Option<Duration>, open: Option<(Kind, Duration)>, made: [u64; 2]) -> String {
        let name = |kind: Kind| KINDS.iter().find(|k| k.0 == kind).expect("every kind is listed").1;
        let mut s = format!("silence in frame {}: {:.1} ms from Present to the next submission; the frame thread {}: ", self.frame, ms(lasted), self.thread);
        let _ = match core {
            Some(core) => write!(s, "on a core {:.1} ms", ms(core)),
            None => write!(s, "on a core: not known"),
        };
        let mut waited: Duration = self.waits.iter().map(|w| w.1).sum();
        for ((_, what), (n, took)) in KINDS.iter().zip(self.waits) {
            let _ = write!(s, ", {what} {:.1} ms in {n}", ms(took));
        }
        if let Some((kind, so_far)) = open {
            waited += so_far;
            let _ = write!(s, ", still {} for {:.1} ms", name(kind), ms(so_far));
        }
        if let Some(core) = core {
            let _ = write!(s, ", off the core in none of these {:.1} ms", ms(lasted.saturating_sub(core + waited)));
        }
        let _ = write!(s, "; steps of the arena made by all threads: {} in {:.1} ms", made[0], made[1] as f64 / 1e6);
        for w in &self.longest {
            let _ = write!(s, " | {:.1} ms {}", ms(w.took), name(w.kind));
            match (&w.held, &w.ended_by) {
                (Some(h), Some((thread, _))) => {
                    let _ = write!(
                        s,
                        ", behind {} holders, the last thread {thread}, which {}; {} steps of the arena made meanwhile in {:.1} ms",
                        h.holders,
                        if h.frees { "gave memory back" } else { "handed memory out" },
                        h.steps,
                        h.steps_ns as f64 / 1e6
                    );
                }
                (_, by) => {
                    let _ = write!(s, " at {}", places(&w.place));
                    if let Some((thread, callers)) = by {
                        let _ = write!(s, ", signalled by thread {thread} at {}", places(callers));
                    } else if w.kind == Kind::Object {
                        s.push_str(", no signal seen");
                    }
                }
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silence() -> Silence {
        Silence { from: Instant::now(), thread: 488, frame: 4546, core_ns: 1, port: 0, steps: [0; 2], waits: Default::default(), longest: Vec::new(), open: None }
    }

    fn wait(kind: Kind, ms: u64) -> Wait {
        Wait { kind, took: Duration::from_millis(ms), place: [0; CALLERS], ended_by: None, held: None }
    }

    /// The times by kind, what is left of the silence, and who ended the longest waits.
    #[test]
    fn the_line_says_what_the_thread_did_and_who_ended_its_waits() {
        let mut s = silence();
        s.add(Wait { place: [0x67b779, 0x1000, 0, 0], ended_by: Some((520, [0x22_0000, 0, 0, 0])), ..wait(Kind::Object, 40) });
        s.add(wait(Kind::Object, 1));
        s.add(wait(Kind::Sleep, 4));
        s.add(Wait {
            ended_by: Some((484, [0; CALLERS])),
            held: Some(Held { holders: 2, frees: false, steps: 1, steps_ns: 18_500_000 }),
            ..wait(Kind::PagerLock, 20)
        });
        let line = s.line(Duration::from_millis(100), Some(Duration::from_millis(15)), None, [3, 31_000_000]);
        assert_eq!(
            line,
            "silence in frame 4546: 100.0 ms from Present to the next submission; the frame thread 488: on a core 15.0 ms, waiting for objects 41.0 ms in 2, \
             in Sleep 4.0 ms in 1, waiting for the pager's lock 20.0 ms in 1, off the core in none of these 20.0 ms; steps of the arena made by all threads: 3 in 31.0 ms \
             | 40.0 ms waiting for objects at +0x67b779 < +0x1000, signalled by thread 520 at +0x220000 \
             | 20.0 ms waiting for the pager's lock, behind 2 holders, the last thread 484, which handed memory out; 1 steps of the arena made meanwhile in 18.5 ms \
             | 4.0 ms in Sleep at a place not asked for or not in the title's image"
        );
    }

    /// Without the processor time nothing is said of the rest; a wait that goes on is said and counted.
    #[test]
    fn what_is_not_known_is_said_so() {
        let s = silence();
        let line = s.line(Duration::from_millis(80), None, Some((Kind::Object, Duration::from_millis(30))), [0; 2]);
        assert!(line.contains("on a core: not known") && !line.contains("none of these") && line.contains("still waiting for objects for 30.0 ms"), "{line}");
        let line = s.line(Duration::from_millis(80), Some(Duration::from_millis(10)), Some((Kind::Object, Duration::from_millis(30))), [0; 2]);
        assert!(line.contains("off the core in none of these 40.0 ms"), "{line}");
    }

    /// The longest are named, in order, and no more than [`NAMED`]; short ones are only counted.
    #[test]
    fn the_longest_waits_are_kept() {
        let mut s = silence();
        for took in [3, 1, 9, 5, 7, 4, 6] {
            s.add(wait(Kind::Object, took));
        }
        assert_eq!(s.longest.iter().map(|w| w.took.as_millis()).collect::<Vec<_>>(), [9, 7, 6, 5, 4]);
        assert_eq!(s.waits[0], (7, Duration::from_millis(35)));
    }
}
