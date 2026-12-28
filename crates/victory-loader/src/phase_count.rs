//! mac: `VICTORY_PHASE_COUNT=1` (off by default), log only: how long the
//! title records its frame, how long each render phase takes on a recording
//! thread, and how long the render thread waits for them.
//!
//! The render thread hands the phases that can be recorded beside each other
//! to the recording threads through 128 jobs, and then, for one job after
//! another, waits for its event and submits what was recorded (a batch); a
//! frame has one batch or several. Phases it does not hand over it records
//! itself. Four calls in that code go to ours instead, each of which calls
//! what the title called and reads the clock before and after:
//!
//! - the run of all phases (its one caller): the length of the recording;
//! - a recording thread's run of a job: the phase, its beginning and end;
//! - the render thread's wait for a job;
//! - its wait, after a batch, for the threads to be idle again.
//!
//! Every five seconds a line gives, a recording: its length, what of it the
//! render thread waited, the phases' own time on the recording threads, and
//! the ten longest phases with how long the render thread stood waiting for
//! each and how often it was the last of its batch to end. **The wait is the
//! number to read:** where it is small, an order of the phases or a split of
//! the longest gives nothing.
//!
//! What the numbers are not: a phase's time has in it what its thread slept
//! or waited inside it, and what the clock's two reads cost. The phases the
//! render thread records itself are in the length alone.
//!
//! A thread that records writes its job's own cells; the render thread reads
//! them after it has waited for that job's event, and it alone adds up, so
//! nothing here takes a lock or allocates while a phase is recorded. The
//! line is written after a recording has ended.
//!
//! The three places in the recording's code are vodka-macos's (GPL-3.0-or-
//! later), found again in the build's code; the counting is ours. Only
//! offsets and the five bytes of each call are stored (docs/asset-policy.md).

// (Placed on Windows alone; what it adds up is tested natively as well.)
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

pub const SWITCH: &str = "VICTORY_PHASE_COUNT";

/// How the BLAKE3 (hex) of the executable the offsets are for starts.
#[cfg(windows)]
pub(crate) const BUILD: &str = "b99f876b74d4a77f";

/// The title's jobs, and how long one is.
const JOBS: usize = 128;
#[cfg(windows)]
mod job {
    pub const TABLE: usize = 0x9c3_be60;
    pub const LEN: usize = 0x30;
    /// Its event. (Its first word is its phase.)
    pub const EVENT: usize = 0x18;
}
/// In a phase: its number, and its function.
#[cfg(windows)]
pub(crate) mod phase {
    pub const FUNCTION: usize = 0x08;
    pub const NUMBER: usize = 0x1c;
}

/// Phases told apart by their number; one past them is counted in the last.
const PHASES: usize = 256;
const TOP: usize = 10;
const LINE_EVERY_NS: u64 = 5_000_000_000;

/// What the last recording thread wrote of a job.
struct Job {
    phase: AtomicU32,
    function: AtomicU64,
    begin: AtomicU64,
    end: AtomicU64,
}

/// Sums of a phase since the last line.
struct Phase {
    function: AtomicU64,
    times: AtomicU64,
    ns: AtomicU64,
    longest: AtomicU64,
    /// What the render thread waited for it, in its turn.
    waited: AtomicU64,
    /// Batches it was the last to end of.
    last: AtomicU64,
}

struct Counts {
    jobs: [Job; JOBS],
    phases: [Phase; PHASES],
    /// The batch under way: its last job waited for (+ 1; 0: none), and the
    /// latest end of its phases with that phase's number.
    batch: AtomicUsize,
    batch_end: AtomicU64,
    batch_last: AtomicU32,
    batches: AtomicU64,
    recordings: AtomicU64,
    recording_ns: AtomicU64,
    longest_recording: AtomicU64,
    /// Waits for jobs, their time, waits whose event is no job's, and the
    /// time of the waits for the idle threads.
    waits: AtomicU64,
    waited: AtomicU64,
    unknown: AtomicU64,
    idle: AtomicU64,
    said: AtomicU64,
}

/// `cell += n`, for a cell one thread alone writes.
fn add(cell: &AtomicU64, n: u64) {
    cell.store(cell.load(Relaxed) + n, Relaxed);
}

fn at_least(cell: &AtomicU64, n: u64) {
    if n > cell.load(Relaxed) {
        cell.store(n, Relaxed);
    }
}

fn ms(ns: u64, of: u64) -> f64 {
    ns as f64 / 1e6 / of.max(1) as f64
}

impl Counts {
    const fn new() -> Self {
        const fn zero() -> AtomicU64 {
            AtomicU64::new(0)
        }
        Self {
            jobs: [const { Job { phase: AtomicU32::new(0), function: zero(), begin: zero(), end: zero() } }; JOBS],
            phases: [const { Phase { function: zero(), times: zero(), ns: zero(), longest: zero(), waited: zero(), last: zero() } }; PHASES],
            batch: AtomicUsize::new(0),
            batch_end: zero(),
            batch_last: AtomicU32::new(0),
            batches: zero(),
            recordings: zero(),
            recording_ns: zero(),
            longest_recording: zero(),
            waits: zero(),
            waited: zero(),
            unknown: zero(),
            idle: zero(),
            said: zero(),
        }
    }

    /// A recording thread ran job `job`, before it signals the job's event.
    fn ran(&self, job: usize, phase: u32, function: u64, begin: u64, end: u64) {
        let Some(job) = self.jobs.get(job) else { return };
        job.phase.store(phase, Relaxed);
        job.function.store(function, Relaxed);
        job.begin.store(begin, Relaxed);
        job.end.store(end, Release);
    }

    /// The render thread has waited for job `job` (`None`: for an event that
    /// is no job's). Jobs of a batch are waited for in their order from 0.
    fn waited_for(&self, job: Option<usize>, from: u64, to: u64) {
        let waited = to.saturating_sub(from);
        add(&self.waits, 1);
        add(&self.waited, waited);
        let Some(job) = job.filter(|&j| j < JOBS) else {
            add(&self.unknown, 1);
            return;
        };
        if job < self.batch.load(Relaxed) {
            self.batch_over();
        }
        self.batch.store(job + 1, Relaxed);
        let of = &self.jobs[job];
        // (0: nobody wrote it since the last wait for it.)
        let end = of.end.swap(0, Acquire);
        if end == 0 {
            add(&self.unknown, 1);
            return;
        }
        let took = end.saturating_sub(of.begin.load(Relaxed));
        let number = (of.phase.load(Relaxed) as usize).min(PHASES - 1);
        let phase = &self.phases[number];
        phase.function.store(of.function.load(Relaxed), Relaxed);
        add(&phase.times, 1);
        add(&phase.ns, took);
        at_least(&phase.longest, took);
        add(&phase.waited, waited);
        if end > self.batch_end.load(Relaxed) {
            self.batch_end.store(end, Relaxed);
            self.batch_last.store(number as u32, Relaxed);
        }
    }

    /// The jobs of a batch are all waited for: which ended last.
    fn batch_over(&self) {
        self.batch.store(0, Relaxed);
        if self.batch_end.swap(0, Relaxed) != 0 {
            add(&self.batches, 1);
            add(&self.phases[self.batch_last.load(Relaxed) as usize].last, 1);
        }
    }

    /// A recording is over: the line, where one is due.
    fn recorded(&self, from: u64, to: u64) -> Option<String> {
        self.batch_over();
        let took = to.saturating_sub(from);
        add(&self.recordings, 1);
        add(&self.recording_ns, took);
        at_least(&self.longest_recording, took);
        let said = self.said.load(Relaxed);
        if said == 0 {
            self.said.store(from.max(1), Relaxed);
            return None;
        }
        if to.saturating_sub(said) < LINE_EVERY_NS {
            return None;
        }
        self.said.store(to, Relaxed);
        Some(self.line())
    }

    /// What was counted since the last line, which begins the count again.
    fn line(&self) -> String {
        let take = |cell: &AtomicU64| cell.swap(0, Relaxed);
        let n = take(&self.recordings);
        let batches = take(&self.batches);
        let mut phases: Vec<_> = (0..PHASES)
            .filter_map(|number| {
                let p = &self.phases[number];
                let sums = [&p.ns, &p.times, &p.longest, &p.waited, &p.last].map(take);
                (sums[1] != 0).then(|| (number, p.function.load(Relaxed), sums))
            })
            .collect();
        phases.sort_by_key(|(number, _, sums)| (std::cmp::Reverse(sums[0]), *number));
        let own: u64 = phases.iter().map(|(_, _, sums)| sums[0]).sum();
        let (waits, unknown) = (take(&self.waits), take(&self.unknown));
        let mut line = format!(
            "{SWITCH}: {n} recordings; one takes {:.2} ms ({:.2} at most), of it the render thread waits {:.2} ms for phases ({:.1} waits, {:.1} batches) and {:.2} ms for the threads to be idle; \
             the phases' own time {:.2} ms, {} of them; the longest:",
            ms(take(&self.recording_ns), n),
            ms(take(&self.longest_recording), 1),
            ms(take(&self.waited), n),
            waits as f64 / n.max(1) as f64,
            batches as f64 / n.max(1) as f64,
            ms(take(&self.idle), n),
            ms(own, n),
            phases.len(),
        );
        for (number, function, [ns, times, longest, waited, last]) in phases.iter().take(TOP) {
            line += &format!(
                " {number} (+{function:#x}) {:.2} ms, {:.1} times, {:.2} at most, waited for {:.2}, last {:.0} %;",
                ms(*ns, n),
                *times as f64 / n.max(1) as f64,
                ms(*longest, 1),
                ms(*waited, n),
                100.0 * *last as f64 / batches.max(1) as f64
            );
        }
        if unknown != 0 {
            line += &format!(" {unknown} waits were for no job known;");
        }
        line.pop();
        line
    }
}

static COUNTS: Counts = Counts::new();

#[cfg(windows)]
mod place {
    use super::*;
    use crate::detour::call_site;
    use std::sync::OnceLock;
    use std::time::Instant;

    /// A direct call of the title's: where, and its bytes.
    pub(super) struct Call {
        pub(super) rva: usize,
        pub(super) bytes: [u8; 5],
    }

    impl Call {
        /// What it calls, from the image's start.
        pub(super) fn callee(&self) -> usize {
            let [_, a, b, c, d] = self.bytes;
            (self.rva + 5).wrapping_add_signed(i32::from_le_bytes([a, b, c, d]) as isize)
        }
    }

    /// In the order they are placed: the recording, a job's run, the wait
    /// for a job, the wait for an idle thread.
    pub(super) const CALLS: [Call; 4] = [
        Call { rva: 0x23c_f4ed, bytes: [0xe8, 0xae, 0x43, 0xff, 0x01] },
        Call { rva: 0x43c_430f, bytes: [0xe8, 0x5c, 0x00, 0x00, 0x00] },
        Call { rva: 0x43c_3d58, bytes: [0xe8, 0x73, 0x47, 0xdb, 0xfb] },
        Call { rva: 0x43c_3da0, bytes: [0xe8, 0x2b, 0x47, 0xdb, 0xfb] },
    ];

    /// The image, once every call is placed (0 before: ours only pass on).
    static BASE: AtomicUsize = AtomicUsize::new(0);
    /// Where the title's functions of [`CALLS`] are.
    static CALLEES: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];

    fn now() -> u64 {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
    }

    type Function = extern "system" fn(usize, usize, usize, usize) -> u64;

    /// The title's function of call `k`.
    fn callee(k: usize) -> Function {
        // SAFETY: stored before the call was made ours; the title's own
        // function there, which takes four arguments of a word at most.
        unsafe { std::mem::transmute::<usize, Function>(CALLEES[k].load(Relaxed)) }
    }

    extern "system" fn recording(list: usize, b: usize, c: usize, d: usize) -> u64 {
        let from = now();
        let result = callee(0)(list, b, c, d);
        if BASE.load(Relaxed) != 0
            && let Some(line) = COUNTS.recorded(from, now())
        {
            tracing::info!("{line}");
        }
        result
    }

    extern "system" fn run_job(at: usize, b: usize, c: usize, d: usize) -> u64 {
        let base = BASE.load(Relaxed);
        // SAFETY: the job the title is about to run, whose first word is its
        // phase; both live until the render thread has waited for the job.
        let (number, function) = unsafe {
            let phase = *(at as *const usize);
            (*((phase + phase::NUMBER) as *const u32), *((phase + phase::FUNCTION) as *const usize))
        };
        let from = now();
        let result = callee(1)(at, b, c, d);
        let to = now();
        let offset = at.wrapping_sub(base + job::TABLE);
        if base != 0 && offset.is_multiple_of(job::LEN) {
            COUNTS.ran(offset / job::LEN, number, function.wrapping_sub(base) as u64, from, to);
        }
        // (`VICTORY_PHASE_ORDER` leaves this call to us and goes by the time.)
        crate::phase_order::took(number, to - from);
        result
    }

    /// The job whose event this is. They are asked for in their order.
    fn job_of(event: usize) -> Option<usize> {
        let base = BASE.load(Relaxed);
        let next = COUNTS.batch.load(Relaxed);
        // SAFETY: the title's table of jobs, whose events are made before
        // the first job is handed out and stay.
        let is = |&job: &usize| unsafe { *((base + job::TABLE + job * job::LEN + job::EVENT) as *const usize) } == event;
        (base != 0).then(|| (next..JOBS).chain(0..next.min(JOBS)).find(is)).flatten()
    }

    extern "system" fn wait_for_job(event: usize, b: usize, c: usize, d: usize) -> u64 {
        let from = now();
        let result = callee(2)(event, b, c, d);
        COUNTS.waited_for(job_of(event), from, now());
        result
    }

    extern "system" fn wait_for_idle(event: usize, b: usize, c: usize, d: usize) -> u64 {
        let from = now();
        let result = callee(3)(event, b, c, d);
        add(&COUNTS.idle, now() - from);
        result
    }

    /// Whether the calls are ours, a recording thread's run of a job among
    /// them.
    pub fn placed() -> bool {
        BASE.load(Relaxed) != 0
    }

    /// Makes the four calls ours, or says why none of them is.
    ///
    /// # Safety
    /// As [`at_start`].
    unsafe fn put(base: usize) -> Result<(), String> {
        let hooks: [Function; 4] = [recording, run_job, wait_for_job, wait_for_idle];
        for (call, callee) in CALLS.iter().zip(&CALLEES) {
            // SAFETY: inside the mapped image, by contract.
            if unsafe { std::slice::from_raw_parts((base + call.rva) as *const u8, 5) } != call.bytes {
                return Err(format!("the bytes at +{:#x} are other ones", call.rva));
            }
            callee.store(base + call.callee(), Relaxed);
        }
        now(); // (the clock's start is made here, not in a phase)
        for (k, (call, hook)) in CALLS.iter().zip(hooks).enumerate() {
            // SAFETY: a direct call, its bytes just compared; ours passes the
            // arguments on to the function it named and gives its result.
            if let Err(e) = unsafe { call_site(base + call.rva, &call.bytes, hook as usize) } {
                // (The ones placed pass on and count nothing: `BASE` is 0.)
                return Err(format!("the call at +{:#x} was not replaced, {k} before it pass on and count nothing: {e}", call.rva));
            }
        }
        BASE.store(base, Relaxed);
        Ok(())
    }

    /// Places the count in the image of `size` bytes mapped at `base`, whose
    /// original's BLAKE3 (hex) is `build`, where the switch is `1`. The
    /// start-up line, if it is asked for.
    ///
    /// # Safety
    /// The title's image is mapped at `base` for `size` bytes and stays so;
    /// no thread runs its code yet.
    pub unsafe fn at_start(value: Option<&str>, build: &str, base: usize, size: u32) -> Option<String> {
        match value.map(str::trim) {
            None | Some("" | "0") => return None,
            Some("1") => {}
            Some(other) => return Some(format!("{SWITCH}={other} is not 0 or 1: nothing is counted")),
        }
        let known = build.get(..BUILD.len()).is_some_and(|start| start.eq_ignore_ascii_case(BUILD));
        let fits = job::TABLE + JOBS * job::LEN <= size as usize;
        let done = if known && fits {
            // SAFETY: the caller's promise; every place is inside the image.
            unsafe { put(base) }
        } else {
            Err("not the build it was written for".into())
        };
        Some(match done {
            Ok(()) => format!("the recording of the render phases is timed, a line every 5 s ({SWITCH}=1); nothing else changes"),
            Err(why) => format!("NOT timed ({SWITCH}=1): {why}"),
        })
    }
}

#[cfg(windows)]
pub use place::{at_start, placed};

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    /// Two recordings of two batches each, by hand.
    #[test]
    fn a_line_has_the_wait_the_phases_and_which_ended_last() {
        let c = Box::new(Counts::new());
        let mut t = MS;
        assert_eq!(c.recorded(t, t + 1), None, "the first begins the time");
        c.line();
        for _ in 0..2 {
            let from = t;
            // The first batch: phase 7 for 6 ms, phase 9 for 2 ms. The render
            // thread comes after 1 ms, waits 5 for the first, none for the second.
            c.ran(0, 7, 0x70, t, t + 6 * MS);
            c.ran(1, 9, 0x90, t, t + 2 * MS);
            c.waited_for(Some(0), t + MS, t + 6 * MS);
            c.waited_for(Some(1), t + 6 * MS, t + 6 * MS);
            // The second: phase 9 again, 1 ms, waited for all of it.
            t += 6 * MS;
            c.ran(0, 9, 0x90, t, t + MS);
            c.waited_for(Some(0), t, t + MS);
            t += 2 * MS;
            assert_eq!(c.recorded(from, t), None, "no line is due yet");
        }
        let line = c.line();
        for part in [
            "2 recordings; one takes 8.00 ms (8.00 at most)",
            "waits 6.00 ms for phases (3.0 waits, 2.0 batches)",
            "own time 9.00 ms, 2 of them",
            " 7 (+0x70) 6.00 ms, 1.0 times, 6.00 at most, waited for 5.00, last 50 %;",
            " 9 (+0x90) 3.00 ms, 2.0 times, 2.00 at most, waited for 1.00, last 50 %",
        ] {
            assert!(line.contains(part), "{part:?} is not in {line:?}");
        }
        assert!(!line.contains("no job known") && !line.ends_with(';'), "{line}");
        assert!(c.line().contains(": 0 recordings;"), "a line begins the count again");
    }

    #[test]
    fn a_line_comes_every_five_seconds() {
        let c = Box::new(Counts::new());
        let at = |s: u64| s * 1_000 * MS;
        assert_eq!(c.recorded(at(10), at(10) + MS), None);
        assert_eq!(c.recorded(at(14), at(14) + MS), None);
        let line = c.recorded(at(15), at(15) + MS).expect("a line");
        assert!(line.contains(": 3 recordings; one takes 1.00 ms"), "{line}");
        assert_eq!(c.recorded(at(16), at(16) + MS), None);
    }

    /// What does not fit is said and nothing is read past an array: an event
    /// that is no job's, a job nobody ran, a phase and a job past the last.
    #[test]
    fn what_is_not_known_is_counted_as_that() {
        let c = Box::new(Counts::new());
        c.waited_for(None, 0, MS);
        c.waited_for(Some(3), 0, MS);
        c.waited_for(Some(JOBS), 0, MS);
        c.ran(JOBS, 1, 0, 1, 2);
        c.ran(4, u32::MAX, 0, 1, 1 + MS);
        c.waited_for(Some(4), 0, MS);
        c.recorded(1, 1 + 4 * MS);
        let line = c.line();
        assert!(line.contains(" 3 waits were for no job known") && line.contains(&format!(" {} (+0x0) 1.00 ms", PHASES - 1)), "{line}");
        assert!(line.contains("waits 4.00 ms for phases (4.0 waits, 1.0 batches)"), "{line}");
    }

    #[cfg(windows)]
    #[test]
    fn the_switch_and_another_build() {
        // SAFETY: nothing is read: the switch or the build is refused first.
        let said = |value, build| unsafe { at_start(value, build, 0x1000, u32::MAX) };
        for off in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert_eq!(said(off, BUILD), None);
        }
        assert!(said(Some("2"), BUILD).unwrap().contains("not 0 or 1"));
        assert!(said(Some("1"), "c99f876b74d4a77f").unwrap().starts_with("NOT timed"));
        // SAFETY: as above: the image is too small.
        assert!(unsafe { at_start(Some("1"), BUILD, 0x1000, 0x1000) }.unwrap().starts_with("NOT timed"));
    }

    /// The four calls in the user's own copy of the image, and what they
    /// call: the waits one function, the run of a job the function right
    /// behind the recording thread's.
    #[cfg(windows)]
    #[test]
    fn the_calls_are_in_the_titles_image() {
        let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty()) else {
            println!("SKIPPED the_calls_are_in_the_titles_image: VICTORY_TEST_TITLE_IMAGE names no image");
            return;
        };
        let file = std::fs::read(path).expect("the image");
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let sections = word(pe + 6) & 0xffff;
        let table = pe + 24 + (word(pe + 20) & 0xffff);
        let in_file = |rva: usize| {
            (0..sections).map(|i| table + 40 * i).find(|&s| (word(s + 12)..word(s + 12) + word(s + 16)).contains(&rva)).map(|s| rva - word(s + 12) + word(s + 20)).expect("a section")
        };
        for call in &place::CALLS {
            let at = in_file(call.rva);
            assert_eq!(file[at..at + 5], call.bytes, "+{:#x}", call.rva);
        }
        assert_eq!(place::CALLS.each_ref().map(place::Call::callee), [0x43c_38a0, 0x43c_4370, 0x17_84d0, 0x17_84d0]);
    }
}
