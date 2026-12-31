//! mac (`VICTORY_RAY_SCENE=sleep` or `measure`, off by default): the title's walk over its scene for the rays, which it does
//! every frame though nothing here builds the structures it is for.
//!
//! One task of the title's a frame ([`TASK`]) gathers what stands in the scene into the lists the acceleration structures are
//! built from, and hands them to the builder, which is held back here (`victory_gpu`'s `pipeline::held_back`). It has a short
//! way of its own ([`SHORT`]), taken where its one argument is 0, as the title's menus ask for: the tables are turned over and
//! nothing is gathered.
//!
//! **`sleep`**: that argument is made 0 always (two bytes, [`SITE`]), and the title's question whether it
//! builds on a queue of its own is answered no ([`OWN`]): on the short way nothing would signal what the frame then waits for.
//! With `VICTORY_RECORD_THREADS=6` or `VICTORY_TITLE_ASYNC_COMPUTE=0` the answer is no already. The call is counted and timed
//! ([`Slept`]), and a line every 5 s says how many there were, that none went the title's way, and what the short way takes: two
//! readings of the clock a frame. What the title's way takes only `measure` can say.
//!
//! **`measure`**: for one run, not for play. The call is timed, and goes the title's way and the short way in turns of
//! [`TURN`] calls, one a frame ([`asleep`]). The answer about the queue is left as it is; where it is yes the short way is not
//! taken, and the lines say so. A line every 5 s has the sums so far, apart for the stretches of a scenario's counted part
//! named in [`WINDOWS`]: the task's time by the clock, and the frame's (from one call to the next).
//!
//! Who else has what the task leaves (read in the image, 30 December 2026): the tables and lists are read by the task and by
//! what only it calls. The two buffers it fills for the GPU are bound for passes of the title's too: they keep what they held,
//! as in the menus. With no structure built there is no hit to look up in them; whether the picture agrees, eyes have to say.
//! `VICTORY_RAY_SKIP` leaves out passes on the GPU, and this work before them: they go together.
//!
//! The idea and both places are Florida Driving Sim's (v1.5.1, `apps/fds-run/src/ray_scene.rs`, `FDS_RAY_SCENE_SLEEP`,
//! GPL-3.0-or-later; there after recompdev/tequila); the timing and the turns are ours.
//!
//! The bytes at all three places are compared first, by their hash (no code of the title's is kept here); if one differs
//! nothing is written, and the line at the start says so. The title's file is not touched. Without the switch nothing is
//! read, written or run.

use std::time::Duration;

#[cfg(windows)]
use crate::hook_set::Hashed;

pub const SWITCH: &str = "VICTORY_RAY_SCENE";

/// The task, from the image's base.
const TASK: usize = 0x16e_f290;
/// The one call of it, and the two bytes before it that give it its argument.
const CALL: usize = 0x93_cd9c;
const SITE: usize = CALL - 2;
/// The question about the queue: a call whose answer in `al` is kept in [`OWN_FLAG`].
const OWN: usize = 0x325_edd8;
const OWN_FLAG: usize = 0x840_d8b2;
/// The task's turn to its short way.
#[cfg_attr(not(windows), allow(dead_code))]
const SHORT: usize = 0x16e_f2fd;

/// What is compared: from where, and the bytes there. (The call before the argument, the argument, the call; the store before
/// the question to the one after it; the turn to the short way.)
#[cfg(windows)]
const PLACES: [(usize, Hashed); 3] =
    [(SITE - 5, Hashed::new(12, "0a8d206578537e07")), (OWN - 10, Hashed::new(25, "450a725fc1c98a37")), (SHORT, Hashed::new(8, "f964b9cb78094c6b"))];

/// `xor ecx, ecx`.
const NO_ARGUMENT: [u8; 2] = [0x31, 0xC9];
/// `xor eax, eax; nop dword ptr [rax]`.
const ANSWER_NO: [u8; 5] = [0x31, 0xC0, 0x0F, 0x1F, 0x00];

/// Calls in a turn, and those at its start that are not counted: what the turn before left is still on its way.
const TURN: u64 = 64;
const SETTLE: u64 = 8;
/// A longer time from one call to the next is no frame of the ride's (a load, a menu).
const GAP: Duration = Duration::from_secs(1);
/// The stretches kept apart, in seconds of a scenario's counted part; all else is the last sum.
const WINDOWS: [(u64, u64); 2] = [(5, 40), (110, 130)];
const NAMES: [&str; 3] = ["5-40 s", "110-130 s", "elsewhere"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Sleep,
    Measure,
}

/// The switch's value; `Err`: what to say of one that is not its.
fn way(value: Option<&str>) -> Result<Option<Way>, String> {
    match value.map(str::trim) {
        None | Some("" | "0" | "off") => Ok(None),
        Some("sleep") => Ok(Some(Way::Sleep)),
        Some("measure") => Ok(Some(Way::Measure)),
        Some(other) => Err(format!("{SWITCH}={other}: it takes sleep or measure: off, nothing written")),
    }
}

/// Whether `value` of `VICTORY_BVH_BUILDER` may let the builder run, which needs what the task gathers.
fn builder_asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| !matches!(v.trim(), "" | "0" | "off"))
}

/// Whether call `n` goes the short way: turns in the order title's, short, short, title's, so that a ride that grows heavier or
/// lighter all along weighs on both alike.
fn asleep(n: u64) -> bool {
    matches!(n / TURN % 4, 1 | 2)
}

/// Which sum a call `ride` into the counted part belongs to.
fn window(ride: Option<Duration>) -> usize {
    ride.and_then(|t| WINDOWS.iter().position(|&(from, to)| (from..to).contains(&t.as_secs()))).unwrap_or(WINDOWS.len())
}

/// Times by the clock: how many, their sum, the longest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Times {
    n: u64,
    sum: Duration,
    most: Duration,
}

impl Times {
    fn add(&mut self, t: Duration) {
        self.n += 1;
        self.sum += t;
        self.most = self.most.max(t);
    }

    fn mean(&self) -> Option<f64> {
        (self.n > 0).then(|| ms(self.sum) / self.n as f64)
    }
}

fn ms(t: Duration) -> f64 {
    t.as_secs_f64() * 1e3
}

/// `sleep`: what the task's calls came to since the start.
#[derive(Default)]
struct Slept {
    tasks: Times,
    /// Calls in full after all, and calls that found the title's answer about the queue to be yes: none, if both places hold.
    full: u64,
    own: u64,
    /// At the last line: when, and how many calls there had been.
    said: (Duration, u64),
}

impl Slept {
    /// A call that took `took` ended at `now`; the line, if 5 s have gone since the last.
    fn ends(&mut self, took: Duration, full: bool, own: bool, now: Duration) -> Option<String> {
        self.tasks.add(took);
        self.full += u64::from(full);
        self.own += u64::from(own);
        let (then, had) = self.said;
        if now.saturating_sub(then) < Duration::from_secs(5) {
            return None;
        }
        self.said = (now, self.tasks.n);
        Some(format!(
            "{SWITCH}=sleep: the title asked for its scene {} times since the last line, {} since the start; {} of them gathered it and {} found a queue of its own (both must be 0); {:.1} us each, the longest {:.1}, by the clock and not time on a core",
            self.tasks.n - had,
            self.tasks.n,
            self.full,
            self.own,
            self.tasks.mean().unwrap_or(0.0) * 1e3,
            ms(self.tasks.most) * 1e3
        ))
    }
}

/// Differences of two turns one after the other: how many, their sum and the sum of their squares, ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Pairs {
    n: u32,
    sum: f64,
    squares: f64,
}

impl Pairs {
    fn add(&mut self, d: f64) {
        self.n += 1;
        self.sum += d;
        self.squares += d * d;
    }

    /// The mean and its standard error (from three on).
    fn mean(&self) -> Option<(f64, f64)> {
        let n = f64::from(self.n);
        (self.n >= 3).then(|| {
            let mean = self.sum / n;
            (mean, ((self.squares / n - mean * mean).max(0.0) / (n - 1.0)).sqrt())
        })
    }
}

/// A turn's frames so far, and whose sums they are in (`None`: more than one's).
#[derive(Clone, Copy, Debug)]
struct Turn {
    at: u64,
    frames: Times,
    window: Option<usize>,
}

/// The sums. By window, and in each the title's way and the short way.
#[derive(Default)]
struct Book {
    calls: u64,
    last: Option<(Duration, u64, usize)>,
    tasks: [[Times; 2]; 3],
    frames: [[Times; 2]; 3],
    pairs: [Pairs; 3],
    turn: Option<Turn>,
    before: Option<Turn>,
    /// Calls the title itself had go the short way, and calls that were to and did not because of the queue.
    menus: u64,
    kept: u64,
    said: Duration,
}

impl Book {
    /// The title asks for the task in full at `now`: whether it goes the short way, and the sum its time is for, if any.
    fn begins(&mut self, now: Duration, ride: Option<Duration>, own_queue: bool) -> (bool, Option<[usize; 2]>) {
        let n = self.calls;
        self.calls += 1;
        let short = asleep(n) && !own_queue;
        self.kept += u64::from(asleep(n) && own_queue);
        let w = window(ride);
        // The frame that ends here is the last call's.
        if let Some((then, m, v)) = self.last.replace((now, n, w)) {
            let took = now.saturating_sub(then);
            if m % TURN >= SETTLE && took < GAP && !own_queue {
                self.frames[v][usize::from(asleep(m))].add(took);
                let at = m / TURN;
                match &mut self.turn {
                    Some(t) if t.at == at => {
                        t.frames.add(took);
                        t.window = t.window.filter(|&one| one == v);
                    }
                    t => {
                        let mut frames = Times::default();
                        frames.add(took);
                        *t = Some(Turn { at, frames, window: Some(v) });
                    }
                }
            }
            if m / TURN != n / TURN {
                self.turn_ends();
            }
        }
        (short, (n % TURN >= SETTLE).then_some([w, usize::from(short)]))
    }

    /// Turns 0 and 1 are a pair, 2 and 3 the next: a pair counts if both were whole and in one stretch.
    fn turn_ends(&mut self) {
        let Some(t) = self.turn.take() else {
            self.before = None;
            return;
        };
        let whole = |t: &Turn| t.frames.n == TURN - SETTLE;
        if t.at % 2 == 1
            && let Some(b) = self.before.take()
            && b.at + 1 == t.at
            && whole(&b)
            && whole(&t)
            && b.window == t.window
            && let (Some(w), Some(first), Some(second)) = (t.window, b.frames.mean(), t.frames.mean())
        {
            // Short less the title's.
            self.pairs[w].add(if asleep(t.at * TURN) { second - first } else { first - second });
        }
        self.before = (t.at % 2 == 0).then_some(t);
    }

    /// The title asks for the short way itself: no frame of the ride's.
    fn menu(&mut self) {
        self.menus += 1;
        self.last = None;
        self.turn = None;
        self.before = None;
    }

    fn ends(&mut self, [w, short]: [usize; 2], took: Duration) {
        self.tasks[w][short].add(took);
    }

    /// The line, if 5 s have gone since the last.
    fn line(&mut self, now: Duration) -> Option<String> {
        if now.saturating_sub(self.said) < Duration::from_secs(5) {
            return None;
        }
        self.said = now;
        Some(self.text())
    }

    fn text(&self) -> String {
        let one = |t: &Times| t.mean().map_or("none".to_owned(), |mean| format!("{mean:.3} ms (longest {:.3}, {} of them)", ms(t.most), t.n));
        let mut s = format!("{} calls in full asked for", self.calls);
        for w in 0..NAMES.len() {
            let ([title, short], [slow, fast]) = (&self.tasks[w], &self.frames[w]);
            if title.n + short.n == 0 {
                continue;
            }
            s += &format!("; {}: the task the title's way {}, the short way {}; the frame {} and {}", NAMES[w], one(title), one(short), one(slow), one(fast));
            if let Some((mean, error)) = self.pairs[w].mean() {
                s += &format!("; short less the title's, by {} pairs of turns, {mean:+.2} +-{error:.2} ms", self.pairs[w].n);
            }
        }
        if self.menus > 0 {
            s += &format!("; the title itself asked for the short way {} times", self.menus);
        }
        if self.kept > 0 {
            s += &format!("; NOT TAKEN {} times: the title builds on a queue of its own", self.kept);
        }
        s + "; all times by the clock, the task's not its time on a core"
    }
}

#[cfg(windows)]
pub use placed::at_start;

#[cfg(windows)]
mod placed {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;

    use super::*;
    use crate::callhook::{Regs, after_stub, patch_bytes, redirect_call};

    static BOOK: Mutex<Option<Book>> = Mutex::new(None);
    /// Where the title keeps the answer about the queue, and where the task returns to for its time.
    static FLAG: AtomicUsize = AtomicUsize::new(0);
    static BACK: AtomicUsize = AtomicUsize::new(0);

    /// A call this thread times: its real return address, when it began, and the sum it is for.
    #[derive(Clone, Copy)]
    struct Call {
        ret: u64,
        began: Instant,
        sum: Option<[usize; 2]>,
    }

    thread_local! {
        static CALL_HERE: Cell<Option<Call>> = const { Cell::new(None) };
    }

    fn since_start(now: Instant) -> Duration {
        static START: OnceLock<Instant> = OnceLock::new();
        now.saturating_duration_since(*START.get_or_init(|| now))
    }

    /// How far into the scenario's counted part `now` is.
    fn ride(now: Duration) -> Option<Duration> {
        static BEGAN: OnceLock<Duration> = OnceLock::new();
        crate::rush::measuring().then(|| now.saturating_sub(*BEGAN.get_or_init(|| now)))
    }

    /// Before the task: `cl` is its argument.
    pub(super) unsafe extern "C" fn begins(regs: *mut Regs) {
        // SAFETY: the thunk's registers, this thread's alone.
        let regs = unsafe { &mut *regs };
        let mut book = BOOK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(book) = book.as_mut() else { return };
        if regs.rcx & 0xFF == 0 {
            book.menu();
            return;
        }
        let began = Instant::now();
        let now = since_start(began);
        // SAFETY: a byte of the title's image, written once a frame on another thread at most.
        let own_queue = unsafe { (FLAG.load(Relaxed) as *const u8).read_volatile() } != 0;
        let (short, sum) = book.begins(now, ride(now), own_queue);
        if short {
            regs.rcx &= !0xFF;
        }
        // (A call inside a call is not timed: it has one place to keep a return address in.)
        if CALL_HERE.get().is_none() {
            CALL_HERE.set(Some(Call { ret: regs.ret, began, sum }));
            regs.ret = BACK.load(Relaxed) as u64;
        }
    }

    /// After it.
    unsafe extern "C" fn ends(_: u64, ret: *mut u64) {
        let ended = Instant::now();
        // (There is one: only `begins` sends a call here. Without it there is nowhere to return to.)
        let Some(call) = CALL_HERE.take() else { std::process::abort() };
        // SAFETY: the stub's slot.
        unsafe { *ret = call.ret };
        let line = {
            let mut book = BOOK.lock().unwrap_or_else(|e| e.into_inner());
            let Some(book) = book.as_mut() else { return };
            if let Some(sum) = call.sum {
                book.ends(sum, ended.saturating_duration_since(call.began));
            }
            book.line(since_start(ended))
        };
        if let Some(line) = line {
            // SAFETY: no conditions.
            let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
            tracing::info!("ray scene: {line}; thread {thread} now");
        }
    }

    static SLEPT: Mutex<Option<Slept>> = Mutex::new(None);

    thread_local! {
        /// A call this thread counts: its real return address, when it began, whether it is in full, and the title's answer.
        static SLEEPS_HERE: Cell<Option<(u64, Instant, bool, bool)>> = const { Cell::new(None) };
    }

    /// `sleep`: before the task, whose argument is 0 by now. Nothing is changed but where it returns to.
    unsafe extern "C" fn sleeps(regs: *mut Regs) {
        // SAFETY: the thunk's registers, this thread's alone.
        let regs = unsafe { &mut *regs };
        if SLEEPS_HERE.get().is_some() {
            return;
        }
        // SAFETY: a byte of the title's image, written once a frame on another thread at most.
        let own = unsafe { (FLAG.load(Relaxed) as *const u8).read_volatile() } != 0;
        SLEEPS_HERE.set(Some((regs.ret, Instant::now(), regs.rcx & 0xFF != 0, own)));
        regs.ret = BACK.load(Relaxed) as u64;
    }

    /// After it.
    unsafe extern "C" fn slept(_: u64, ret: *mut u64) {
        let ended = Instant::now();
        // (There is one: only `sleeps` sends a call here. Without it there is nowhere to return to.)
        let Some((back, began, full, own)) = SLEEPS_HERE.take() else { std::process::abort() };
        // SAFETY: the stub's slot.
        unsafe { *ret = back };
        let line = {
            let mut slept = SLEPT.lock().unwrap_or_else(|e| e.into_inner());
            slept.get_or_insert_default().ends(ended.saturating_duration_since(began), full, own, since_start(ended))
        };
        if let Some(line) = line {
            tracing::info!("ray scene: {line}");
        }
    }

    /// `sleep`'s call at `call` of the function at `task` counted; `flag`: the title's answer.
    ///
    /// # Safety
    /// As [`put_measure`].
    pub(super) unsafe fn put_count(call: usize, task: usize, flag: usize) -> anyhow::Result<()> {
        BACK.store(after_stub(slept)?, Relaxed);
        FLAG.store(flag, Relaxed);
        // SAFETY: the caller's promise.
        unsafe { redirect_call(call, task, sleeps) }
    }

    /// Whether what stands at each place is what is expected there.
    ///
    /// # Safety
    /// Mapped code, which nothing writes meanwhile.
    unsafe fn known(at: [usize; 3], expected: [Hashed; 3]) -> anyhow::Result<()> {
        for (at, bytes) in at.into_iter().zip(expected) {
            // SAFETY: the caller's mapped code.
            let found = unsafe { std::slice::from_raw_parts(at as *const u8, bytes.len()) };
            // (Not what is there: that would be the title's code in the log.)
            anyhow::ensure!(bytes.is(found), "the {} bytes at {at:#x} are not the ones expected", bytes.len());
        }
        Ok(())
    }

    /// The argument and the answer rewritten; both or neither.
    ///
    /// # Safety
    /// As [`patch_bytes`], of 2 bytes at `site` and 5 at `own`.
    pub(super) unsafe fn put_sleep(site: usize, own: usize) -> anyhow::Result<()> {
        // SAFETY: the caller's promise.
        unsafe {
            let was = std::slice::from_raw_parts(site as *const u8, 2).to_vec();
            let answer = std::slice::from_raw_parts(own as *const u8, 5).to_vec();
            patch_bytes(site, &was, &NO_ARGUMENT)?;
            if let Err(why) = patch_bytes(own, &answer, &ANSWER_NO) {
                patch_bytes(site, &NO_ARGUMENT, &was)?;
                return Err(why);
            }
        }
        Ok(())
    }

    /// The call at `call` of the function at `task` timed, and sent the short way in its turns; `flag`: the title's answer.
    ///
    /// # Safety
    /// As [`redirect_call`]; `flag` is a byte that stays.
    pub(super) unsafe fn put_measure(call: usize, task: usize, flag: usize) -> anyhow::Result<()> {
        BACK.store(after_stub(ends)?, Relaxed);
        FLAG.store(flag, Relaxed);
        *BOOK.lock().unwrap_or_else(|e| e.into_inner()) = Some(Book::default());
        // SAFETY: the caller's promise.
        unsafe { redirect_call(call, task, begins) }
    }

    /// The switch at the title's start; what to say, if it is set. `builder`: `VICTORY_BVH_BUILDER`'s value; `build`, `base`
    /// and `size` are the title's image's.
    ///
    /// # Safety
    /// The image is mapped as `base` and `size` say, and no thread of the title's runs yet.
    pub unsafe fn at_start(value: Option<&str>, builder: Option<&str>, build: &str, base: usize, size: u32) -> Option<String> {
        let way = match way(value) {
            Ok(way) => way?,
            Err(why) => return Some(why),
        };
        let name = match way {
            Way::Sleep => "sleep",
            Way::Measure => "measure",
        };
        let not = |why: &str| Some(format!("{SWITCH}={name}: NOT placed, nothing written: {why}"));
        if builder_asked(builder) {
            return not("VICTORY_BVH_BUILDER is on, and the builder needs what the task gathers");
        }
        if !build.eq_ignore_ascii_case(crate::pool_wait::KNOWN) || size as usize <= OWN_FLAG {
            return not("its places are of another build of the title");
        }
        // SAFETY: the caller's promise; inside the image, just checked.
        let put = unsafe {
            known(PLACES.map(|(at, _)| base + at), PLACES.map(|(_, bytes)| bytes)).and_then(|()| match way {
                Way::Sleep => put_sleep(base + SITE, base + OWN),
                Way::Measure => put_measure(base + CALL, base + TASK, base + OWN_FLAG),
            })
        };
        Some(match (put, way) {
            (Err(why), _) => return not(&format!("{why:#}")),
            (Ok(()), Way::Sleep) => {
                // SAFETY: as above; the bytes around the call were compared, and it is not one of those rewritten.
                let counted = match unsafe { put_count(base + CALL, base + TASK, base + OWN_FLAG) } {
                    Ok(()) => "counted (the lines \"ray scene\")".to_owned(),
                    Err(why) => format!("NOT counted: {why:#}"),
                };
                format!("{SWITCH}=sleep: placed (+{SITE:#x}, +{OWN:#x}): the title does not gather its scene for rays nothing traces; its calls are {counted}")
            }
            (Ok(()), Way::Measure) => format!(
                "{SWITCH}=measure: placed (+{CALL:#x}): the gathering of the scene for rays is timed, and left out in every second and third of \
                 four turns of {TURN} frames; not a run to measure the speed by (the lines \"ray scene\")"
            ),
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// `BACK` and `FLAG` are one for the process: a test that places a hook holds this.
        static HOOKS: Mutex<()> = Mutex::new(());

        /// Runs 2 ms where its argument is not 0, and says what it got.
        unsafe extern "C" fn task(full: u8) -> u64 {
            let began = Instant::now();
            while full != 0 && began.elapsed() < Duration::from_millis(2) {
                std::hint::spin_loop();
            }
            0x1234_5678_9ABC_DE00 | u64::from(full)
        }

        /// A function of ours that calls a jump to [`task`] as the title's does its own; the code's address and where in it the
        /// call and the jump are.
        fn caller() -> (usize, usize, usize) {
            // Of our own: sub rsp, 0x28; movzx ecx, cl; call task; add rsp, 0x28; ret; five that never run
            let mut code = vec![0x48, 0x83, 0xEC, 0x28, 0x0F, 0xB6, 0xC9, 0xE8, 10, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3];
            code.extend([0xCC; 5]);
            // task: mov rax, address; jmp rax
            code.extend([0x48, 0xB8]);
            code.extend((task as *const () as usize as u64).to_le_bytes());
            code.extend([0xFF, 0xE0]);
            let at = crate::callhook::place(begins as *const () as usize, &code).unwrap();
            (at, at + 7, at + 22)
        }

        /// The real thunk and stub, on whatever processor this runs: the times are not nothing, the turns turn, and the caller
        /// gets the function's answer and its own return.
        #[test]
        fn the_call_is_timed_and_takes_turns() {
            let _one = HOOKS.lock().unwrap_or_else(|e| e.into_inner());
            let (at, call, jump) = caller();
            // SAFETY: the code above.
            let run: unsafe extern "C" fn(u8) -> u64 = unsafe { std::mem::transmute(at) };
            static ANSWER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
            // SAFETY: code of ours that no other thread runs.
            unsafe {
                assert_eq!(run(1), 0x1234_5678_9ABC_DE01);
                put_measure(call, jump, &raw const ANSWER as usize).unwrap();
                for n in 0..4 * TURN {
                    assert_eq!(run(1), 0x1234_5678_9ABC_DE00 | u64::from(!asleep(n)), "call {n}");
                }
                // The title's own short way goes by.
                assert_eq!(run(0), 0x1234_5678_9ABC_DE00);
                // With the queue the title's way is kept.
                ANSWER.store(1, Relaxed);
                assert_eq!((0..2 * TURN).map(|_| run(1) & 1).sum::<u64>(), 2 * TURN);
            }
            let book = BOOK.lock().unwrap().take().unwrap();
            println!("{}", book.text());
            let [title, short] = book.tasks[2];
            println!("RAN the short way: {} ns on the average of {}", short.sum.as_nanos() / u128::from(short.n.max(1)), short.n);
            assert_eq!((title.n, short.n), (4 * (TURN - SETTLE), 2 * (TURN - SETTLE)));
            assert!(title.mean().unwrap() >= 2.0, "{title:?}");
            assert!(short.sum > Duration::ZERO && short.mean().unwrap() < 1.0, "{short:?}");
            assert_eq!((book.menus, book.kept), (1, TURN));
            assert!(book.frames[2][0].mean().unwrap() > book.frames[2][1].mean().unwrap());
        }

        /// `sleep`'s count, on the real thunk and stub: the call is as it was, its answer and its return too.
        #[test]
        fn a_call_asleep_is_counted_and_left_as_it_is() {
            let _one = HOOKS.lock().unwrap_or_else(|e| e.into_inner());
            let (at, call, jump) = caller();
            // SAFETY: the code above.
            let run: unsafe extern "C" fn(u8) -> u64 = unsafe { std::mem::transmute(at) };
            static ANSWER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
            // SAFETY: code of ours that no other thread runs.
            unsafe {
                put_count(call, jump, &raw const ANSWER as usize).unwrap();
                for _ in 0..100 {
                    assert_eq!(run(0), 0x1234_5678_9ABC_DE00);
                }
                assert_eq!(run(1), 0x1234_5678_9ABC_DE01, "never changed here");
                ANSWER.store(1, Relaxed);
                assert_eq!(run(0), 0x1234_5678_9ABC_DE00);
            }
            let slept = SLEPT.lock().unwrap().take().unwrap();
            println!("RAN asleep: {:.0} ns each of {}", slept.tasks.sum.as_nanos() as f64 / slept.tasks.n as f64, slept.tasks.n);
            assert_eq!((slept.tasks.n, slept.full, slept.own), (102, 1, 1));
            assert!(slept.tasks.most >= Duration::from_millis(2));
        }

        #[test]
        fn asleep_the_argument_and_the_answer_are_nothing() {
            // The first: mov eax, 7; mov ecx, 5; [mov ebx, ecx]; mov eax, ecx; ret. The second: [mov eax, 7]; ret.
            let first = [0xB8, 7, 0, 0, 0, 0xB9, 5, 0, 0, 0, 0x89, 0xCB, 0x89, 0xC8, 0xC3];
            let second = [0xB8, 7, 0, 0, 0, 0xC3];
            let [a, b] = [&first[..], &second[..]].map(|code| crate::callhook::place(begins as *const () as usize, code).unwrap());
            // SAFETY: the code above (`ebx`'s bytes run only once they are rewritten).
            unsafe {
                let answer: extern "C" fn() -> u64 = std::mem::transmute(b);
                assert_eq!(answer(), 7);
                put_sleep(a + 10, b).unwrap();
                let argument: extern "C" fn() -> u64 = std::mem::transmute(a);
                assert_eq!((argument(), answer()), (0, 0));
            }
        }

        #[test]
        fn what_it_was_not_written_for_is_left_alone() {
            let known = crate::pool_wait::KNOWN;
            // SAFETY: refused before anything is read.
            unsafe {
                assert_eq!(at_start(None, None, known, 0, u32::MAX), None);
                assert_eq!(at_start(Some("0"), Some("1"), known, 0, u32::MAX), None);
                for said in [
                    at_start(Some("sleep"), None, "00", 0, u32::MAX),
                    at_start(Some("measure"), None, known, 0, 4096),
                    at_start(Some("sleep"), Some("1"), known, 0, u32::MAX),
                    at_start(Some("1"), None, known, 0, u32::MAX),
                ] {
                    assert!(said.as_deref().is_some_and(|s| s.contains("nothing written")), "{said:?}");
                }
            }
            let ours = [0x90u8; 32];
            let at = ours.as_ptr() as usize;
            // SAFETY: bytes of ours, read alone.
            assert!(unsafe { super::known([at; 3], PLACES.map(|(_, bytes)| bytes)) }.is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn off_unless_asked_and_not_beside_the_builder() {
        for off in [None, Some(""), Some("0"), Some(" off ")] {
            assert_eq!(way(off), Ok(None), "{off:?}");
        }
        assert_eq!([Some("sleep"), Some(" measure ")].map(way), [Ok(Some(Way::Sleep)), Ok(Some(Way::Measure))]);
        assert!(way(Some("1")).is_err_and(|why| why.contains("nothing written")));
        assert_eq!([None, Some("0"), Some(""), Some("off"), Some("1")].map(builder_asked), [false, false, false, false, true]);
    }

    #[test]
    fn a_window_is_seconds_of_the_counted_part() {
        assert_eq!([0, 4, 5, 39, 40, 109, 110, 129, 130].map(|s| window(Some(Duration::from_secs(s)))), [2, 2, 0, 0, 2, 2, 1, 1, 2]);
        assert_eq!(window(None), 2);
    }

    /// Frames of 30 ms the title's way and 28 the short, while the ride grows heavier all along: the pairs say 2 ms.
    #[test]
    fn the_pairs_say_what_a_turn_saves_though_the_ride_changes() {
        let mut book = Book::default();
        let mut now = Duration::ZERO;
        for n in 0..16 * TURN + 1 {
            let (short, sum) = book.begins(now, Some(at(6000)), false);
            assert_eq!(short, asleep(n));
            if let Some(sum) = sum {
                book.ends(sum, if short { at(1) } else { at(3) });
            }
            now += Duration::from_micros(if short { 28_000 } else { 30_000 } + n);
        }
        assert_eq!(book.tasks[0].map(|t| t.sum / t.n as u32), [at(3), at(1)]);
        assert_eq!(book.frames[0].map(|t| t.n), [8 * (TURN - SETTLE); 2]);
        assert_eq!(book.pairs[0].n, 8);
        let (mean, error) = book.pairs[0].mean().unwrap();
        assert!((mean + 2.0).abs() < 0.001 && error < 0.1, "{mean} {error}");
        assert_eq!((book.tasks[1], book.pairs[2]), Default::default());
        assert!(book.text().contains("5-40 s: the task the title's way 3.000 ms"), "{}", book.text());
        assert!(book.text().ends_with("; all times by the clock, the task's not its time on a core"), "{}", book.text());
    }

    #[test]
    fn a_load_a_menu_and_a_turn_across_two_stretches_make_no_pair() {
        let mut book = Book::default();
        let mut now = Duration::ZERO;
        for n in 0..8 * TURN {
            // A load inside the second turn; the ride enters the first stretch inside the sixth.
            now += if n == TURN + 20 { at(4000) } else { at(30) };
            let ride = if n < 5 * TURN + 30 { at(0) } else { at(5000) };
            book.begins(now, Some(ride), false);
        }
        assert_eq!(book.pairs.map(|p| p.n), [0, 0, 1], "turns 2 and 3 alone");
        assert!(book.frames.iter().flatten().all(|t| t.most <= at(30)));
        let counted = book.frames;
        book.menu();
        book.begins(now + at(60), None, false);
        assert_eq!((book.frames, book.menus), (counted, 1));
    }

    #[test]
    fn asleep_the_line_says_how_many_calls_there_were() {
        let mut slept = Slept::default();
        assert_eq!(slept.ends(Duration::from_micros(2), false, false, at(100)), None);
        let line = slept.ends(Duration::from_micros(4), false, false, at(5000)).unwrap();
        assert!(line.contains("2 times since the last line, 2 since the start; 0 of them gathered it and 0 found"), "{line}");
        assert!(line.ends_with("3.0 us each, the longest 4.0, by the clock and not time on a core"), "{line}");
        assert_eq!(slept.ends(at(1), true, false, at(9999)), None);
        let line = slept.ends(at(1), false, true, at(10_000)).unwrap();
        assert!(line.contains("2 times since the last line, 4 since the start; 1 of them gathered it and 1 found"), "{line}");
    }

    #[test]
    fn a_line_comes_every_five_seconds() {
        let mut book = Book::default();
        assert_eq!(book.line(at(4999)), None);
        assert!(book.line(at(5000)).is_some());
        assert_eq!(book.line(at(9000)), None);
        assert!(book.line(at(10_000)).is_some());
    }
}
