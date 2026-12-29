//! mac (`VICTORY_POOL_WAIT=1`, off by default; log only): what the threads
//! of the title's job pool run, thread by thread, for the question whose
//! work the title's main thread waits for. The waits themselves, the
//! signals that end them and the log lines are `victory_hle`'s
//! (`modules::pool_wait`).
//!
//! Every thread of the pool takes its jobs in one loop and calls each at one
//! place of the image ([`SITE`]): `mov rcx, rbx; call [rbx]`, five bytes,
//! `rbx` the job. With the switch those five are a call of a thunk that notes
//! the job for its thread and jumps on to the job's function: the function
//! gets the same registers, flags and stack, and returns to where it always
//! did. The bytes are compared first, with the ones around them; if one
//! differs nothing is written, and the line at the start says so.
//!
//! A job, as the pool reads it: the function at +0, the number of the jobs
//! that wait for it (byte at +10) and their addresses from +16. Most have one
//! function in common ([`WRAPPER`]), which is for a node of the title's
//! graphs of work: the job is 104 bytes into the node, the node's own
//! function 24 bytes before the job. The nodes that come after it in its graph
//! are not among the job's: the node has a list of its own ([`AFTER`]).
//!
//! That one runs its node and then, in a loop, whatever others are ready, and
//! the pool knows nothing of those. So the nodes are noted where the loop
//! calls one ([`NODE`]): `and rcx, -16; call [rbx + 80]`, seven bytes, `rbx`
//! the node, rewritten and compared in the same way, and a job of the pool
//! that is a node is noted there alone, as itself. Both places are rewritten
//! or neither. Only a thread that has run a job of the pool is noted; nodes
//! that others run are counted ([`outside`]). The same seven bytes stand at
//! +0x258dc16, +0x4f1aa66 and +0x4f5bb06 too and are left alone there: the
//! first runs a node on a thread that asked for it, not on the pool's word;
//! the others run no nodes.
//!
//! A node's function may return before the node is over, having left its work
//! to other jobs of the pool ([`PIECE`], [`ALONE`], [`LAST`]). Such a job is
//! noted under its own function's name in its node's place, with the node's
//! dependents and its own: what waits for the node waited for the last of them.
//!
//! What is kept of a thread ([`Slot`]): its last [`RING`] jobs with their
//! times, and how long it waited with no job and inside one. A job ends where
//! the next begins or where the thread goes to wait for one. All in the
//! processor's own ticks: Wine's clock is a call out of Windows code.
//!
//! The title's search for hidden objects ([`HIDDEN`]) is no job by itself but
//! work inside some: the first call of it marks the job its thread runs, from
//! then to the job's end ([`Pool::searching`]). Whether the frame waits for it
//! is the question before WinMac's faster one is taken over. Its two entries
//! are compared first too; if one differs neither is written, and the rest
//! goes on without it.
//!
//! Without the switch the image keeps its bytes and nothing here is run or
//! written.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

#[cfg(windows)]
use crate::hook_set::Hashed;

pub const SWITCH: &str = "VICTORY_POOL_WAIT";
/// The one build of the title the places are known for (its file's BLAKE3).
const KNOWN: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
/// The pool's call of a job, from the image's base.
const SITE: usize = 0x221c297;
/// The bytes from [`BEFORE`] ahead of it: the end of the byte loads, the two
/// instructions rewritten, and the start of what follows. (By their hash, as
/// all of the title's here: no code of its own is kept in the repository.)
const BEFORE: usize = 7;
#[cfg(windows)]
const AROUND: Hashed = Hashed::new(16, "212f6b62783ac8c4");
/// The function most jobs have in common, from the image's base.
const WRAPPER: usize = 0x4eaa040;
/// The graphs' call of a node: the seven bytes rewritten, from the image's base.
const NODE: usize = 0x63e71;
/// The bytes from [`NODE_BEFORE`] ahead of them: `lea rcx, [rbx + 15];
/// mov rdx, rbx`, the two instructions rewritten, and the start of what follows.
const NODE_BEFORE: usize = 7;
#[cfg(windows)]
const NODE_AROUND: Hashed = Hashed::new(21, "6da7718fd1b9ad77");
/// Where a node's job is in it.
const JOB_IN_NODE: usize = 104;
/// Where a node has the address of the list of the nodes that come after it
/// in its graph, and their number (a word).
const AFTER: usize = 0x90;
const AFTER_COUNT: usize = 0x98;
/// The functions, from the image's base, of the jobs a node leaves its work
/// to when its own function returns 0 (found by Lada): a piece of work split
/// up, one job put up alone, one of a row of steps and the last of the row.
const PIECE: usize = 0x2570310;
const ALONE: usize = 0x256fa70;
const STEP: usize = 0x50f85a0;
const LAST: usize = 0x3156ce0;
/// Where the pool's wait for a job returns to, from the image's base.
pub const NO_JOB_RETURN: usize = 0x221c3c2;

/// The title's search for hidden objects: a mesh drawn into its small depth
/// picture, and a tile's large triangles; from the image's base, with what
/// each begins with (both from WinMac b47e090d, crates/winmac-loader/src/
/// hidden_check.rs, GPL-3.0-or-later). One triangle's function (+0x4de98b0)
/// is called by the first, too often to be noted by itself; calls of it from
/// elsewhere are not seen.
#[cfg(windows)]
const HIDDEN: [(usize, Hashed); 2] = [(0x4de9760, Hashed::new(17, "ab7d70f7551ea76c")), (0x5283bf0, Hashed::new(19, "0f237c84b99bf9bd"))];
/// Of those the first bytes, four whole instructions that each save a
/// register, are what a jump takes the place of.
#[cfg(windows)]
const HIDDEN_MOVED: usize = 8;
/// The jobs with such a search kept of a thread.
const SEARCHES: u64 = 64;

/// Threads kept, jobs kept of each, and dependents kept of a job.
pub const SLOTS: usize = 64;
/// The jobs kept of a thread, less one: about a frame's. (Many more would
/// reach into the frame before, whose nodes lie at the same addresses, and
/// make the search longer, which the thread about to signal does.)
const RING: u64 = 128;
const NEXT: usize = 16;

/// Whether the switch asks for it.
pub fn wanted(value: Option<&str>) -> bool {
    value.is_some_and(|v| !matches!(v.trim(), "" | "0"))
}

/// The processor's ticks.
#[cfg(target_arch = "x86_64")]
pub fn now() -> u64 {
    // SAFETY: every x86-64 processor has it.
    unsafe { std::arch::x86_64::_rdtsc() }
}

/// Where the title does not run (the tests on the Mac itself): nanoseconds
/// since the first call, never 0 (which stands for none).
#[cfg(not(target_arch = "x86_64"))]
pub fn now() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64 + 1
}

/// A job a thread ran or runs: where it lies, its function, its times
/// (`end` 0: it runs), and the jobs that wait for it. `own`: where it lies
/// itself, which `at` is not for a part of a node.
struct Kept {
    own: AtomicUsize,
    at: AtomicUsize,
    name: AtomicUsize,
    start: AtomicU64,
    end: AtomicU64,
    kind: AtomicUsize,
    /// Whether it searched for hidden objects (0: not so far).
    hidden: AtomicUsize,
    next: [AtomicUsize; NEXT],
}

impl Kept {
    const fn new() -> Kept {
        Kept {
            own: AtomicUsize::new(0),
            at: AtomicUsize::new(0),
            name: AtomicUsize::new(0),
            start: AtomicU64::new(0),
            end: AtomicU64::new(0),
            kind: AtomicUsize::new(0),
            hidden: AtomicUsize::new(0),
            next: [const { AtomicUsize::new(0) }; NEXT],
        }
    }
}

/// What a job kept is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Whole = 0,
    /// A node the graphs' loop went on to from the one its thread ran before.
    Follows = 1,
    /// A part of a node: `at` and `next` are the node's, which is over with
    /// the last of its parts, though its own function returned long before.
    Part = 2,
}

/// The same, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    own: usize,
    pub at: usize,
    pub name: usize,
    pub start: u64,
    pub end: u64,
    /// Whether it searched for hidden objects.
    pub hidden: bool,
    kind: Kind,
    next: [usize; NEXT],
}

impl Job {
    /// How long it ran, or has run by `now`.
    pub fn ran(&self, now: u64) -> u64 {
        (if self.end == 0 { now } else { self.end }).saturating_sub(self.start)
    }
}

/// One thread of the pool. Written by that thread alone, read by any.
#[repr(align(64))]
pub struct Slot {
    /// Its Mach port (0: not known yet).
    port: AtomicU64,
    /// Its jobs begun.
    begun: AtomicU64,
    /// Those with more dependents than are kept.
    wide: AtomicU64,
    /// The nodes among them, and those the graphs' loop went on to by itself.
    nodes: AtomicU64,
    chained: AtomicU64,
    /// The node's job the pool has just handed it (0: its node has begun).
    handed: AtomicUsize,
    /// The object it waits on for a job (0: not seen yet).
    rests_on: AtomicUsize,
    /// The wait going on: since when (0: none), and whether for a job.
    since: AtomicU64,
    resting: AtomicU64,
    /// Ticks in waits that are over: with no job, and inside a job.
    rest: AtomicU64,
    own: AtomicU64,
    /// Its jobs that searched for hidden objects, and of the last of them the
    /// first such call and the job's end (0: it runs).
    searches: AtomicU64,
    searched: [[AtomicU64; 2]; SEARCHES as usize],
    ring: [Kept; RING as usize],
}

impl Slot {
    const fn new() -> Slot {
        Slot {
            port: AtomicU64::new(0),
            begun: AtomicU64::new(0),
            wide: AtomicU64::new(0),
            nodes: AtomicU64::new(0),
            chained: AtomicU64::new(0),
            handed: AtomicUsize::new(0),
            rests_on: AtomicUsize::new(0),
            since: AtomicU64::new(0),
            resting: AtomicU64::new(0),
            rest: AtomicU64::new(0),
            own: AtomicU64::new(0),
            searches: AtomicU64::new(0),
            searched: [const { [const { AtomicU64::new(0) }; 2] }; SEARCHES as usize],
            ring: [const { Kept::new() }; RING as usize],
        }
    }

    /// It begins the job at `at`.
    pub fn begins(&self, at: usize, name: usize, next: &[usize], all_next: usize, now: u64) {
        self.handed.store(0, Relaxed);
        self.begins_as(Kind::Whole, [at; 2], name, next, all_next, now);
    }

    /// It begins a job that is a part of a node; `at`: where it lies, and
    /// where the node's job does; `next`: of that one, and its own.
    pub fn begins_part(&self, at: [usize; 2], name: usize, next: &[usize], all_next: usize, now: u64) {
        self.handed.store(0, Relaxed);
        self.begins_as(Kind::Part, at, name, next, all_next, now);
    }

    fn begins_as(&self, kind: Kind, [own, at]: [usize; 2], name: usize, next: &[usize], all_next: usize, now: u64) {
        let n = self.begun.load(Relaxed);
        self.ends(now);
        let k = &self.ring[(n % RING) as usize];
        k.own.store(own, Relaxed);
        k.at.store(at, Relaxed);
        k.name.store(name, Relaxed);
        k.start.store(now, Relaxed);
        k.end.store(0, Relaxed);
        k.kind.store(kind as usize, Relaxed);
        k.hidden.store(0, Relaxed);
        for (i, to) in k.next.iter().enumerate() {
            to.store(next.get(i).copied().unwrap_or(0), Relaxed);
        }
        if all_next > NEXT {
            self.wide.store(self.wide.load(Relaxed) + 1, Relaxed);
        }
        self.begun.store(n + 1, std::sync::atomic::Ordering::Release);
    }

    /// The pool hands it the job at `at`, which is a node's: what ran before
    /// is over, and the node is noted when its function is called (it may be
    /// passed over).
    pub fn handed(&self, at: usize, now: u64) {
        self.ends(now);
        self.handed.store(at, Relaxed);
    }

    /// It begins a node, whose job is at `at`.
    pub fn begins_node(&self, at: usize, name: usize, next: &[usize], all_next: usize, now: u64) {
        let count = |n: &AtomicU64| n.store(n.load(Relaxed) + 1, Relaxed);
        count(&self.nodes);
        let handed = self.handed.swap(0, Relaxed);
        if handed != at {
            count(&self.chained);
        }
        // (The first of a round follows nothing, though the node handed was passed over.)
        self.begins_as(if handed == 0 { Kind::Follows } else { Kind::Whole }, [at; 2], name, next, all_next, now);
    }

    /// The job it runs, if any, is over.
    fn ends(&self, now: u64) {
        if let Some(last) = self.begun.load(Relaxed).checked_sub(1) {
            let k = &self.ring[(last % RING) as usize];
            if k.end.load(Relaxed) == 0 {
                k.end.store(now, Relaxed);
                if k.hidden.load(Relaxed) != 0 {
                    let of = self.searches.load(Relaxed).wrapping_sub(1) % SEARCHES;
                    self.searched[of as usize][1].store(now, Relaxed);
                }
            }
        }
    }

    /// The job it runs searches for hidden objects; `false`: it runs none.
    pub fn searches(&self, now: u64) -> bool {
        let Some(last) = self.begun.load(Relaxed).checked_sub(1) else { return false };
        let k = &self.ring[(last % RING) as usize];
        if k.end.load(Relaxed) != 0 {
            return false;
        }
        if k.hidden.load(Relaxed) == 0 {
            k.hidden.store(1, Relaxed);
            let n = self.searches.load(Relaxed);
            let [from, to] = &self.searched[(n % SEARCHES) as usize];
            from.store(now, Relaxed);
            to.store(0, Relaxed);
            self.searches.store(n + 1, std::sync::atomic::Ordering::Release);
        }
        true
    }

    /// Its jobs that searched for hidden objects.
    pub fn searching_jobs(&self) -> u64 {
        self.searches.load(Relaxed)
    }

    /// Whether its wait on `handle` is the one for a job; `returns` gives
    /// where the wait returns to, asked until that wait was seen once.
    pub fn rests(&self, handle: usize, returns: impl FnOnce() -> usize) -> bool {
        let known = self.rests_on.load(Relaxed);
        if known == 0 && returns() == NO_JOB_RETURN {
            self.rests_on.store(handle, Relaxed);
            return true;
        }
        known != 0 && known == handle
    }

    /// Its wait begins; `resting`: for a job.
    pub fn waits(&self, resting: bool, now: u64) {
        if resting {
            self.ends(now);
        }
        self.resting.store(u64::from(resting), Relaxed);
        self.since.store(now, Relaxed);
    }

    /// Its wait is over.
    pub fn woke(&self, now: u64) {
        let ticks = now.saturating_sub(self.since.swap(0, Relaxed));
        let sum = if self.resting.load(Relaxed) != 0 { &self.rest } else { &self.own };
        sum.store(sum.load(Relaxed) + ticks, Relaxed);
    }

    /// Ticks it has waited by `now`, with no job and inside one, the wait
    /// going on counted.
    pub fn waited(&self, now: u64) -> [u64; 2] {
        let mut sums = [self.rest.load(Relaxed), self.own.load(Relaxed)];
        let since = self.since.load(Relaxed);
        if since != 0 {
            sums[usize::from(self.resting.load(Relaxed) == 0)] += now.saturating_sub(since);
        }
        sums
    }

    pub fn port(&self) -> u64 {
        self.port.load(Relaxed)
    }

    /// Jobs begun, those with more dependents than are kept, the nodes among
    /// them, and those of the nodes that were run on in a chain, not handed
    /// by the pool.
    pub fn jobs(&self) -> [u64; 4] {
        [&self.begun, &self.wide, &self.nodes, &self.chained].map(|n| n.load(Relaxed))
    }

    /// Its last jobs, the newest first. (One its thread writes over while it
    /// is read is left out.)
    fn last(&self) -> impl Iterator<Item = Job> + '_ {
        let begun = self.begun.load(std::sync::atomic::Ordering::Acquire);
        (begun.saturating_sub(RING - 1)..begun).rev().filter_map(move |n| {
            let k = &self.ring[(n % RING) as usize];
            let job = Job {
                own: k.own.load(Relaxed),
                at: k.at.load(Relaxed),
                name: k.name.load(Relaxed),
                start: k.start.load(Relaxed),
                end: k.end.load(Relaxed),
                hidden: k.hidden.load(Relaxed) != 0,
                kind: match k.kind.load(Relaxed) {
                    1 => Kind::Follows,
                    2 => Kind::Part,
                    _ => Kind::Whole,
                },
                next: std::array::from_fn(|i| k.next[i].load(Relaxed)),
            };
            std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
            (n + RING > self.begun.load(Relaxed)).then_some(job)
        })
    }
}

/// The threads of the pool, in the order of their first jobs.
pub struct Pool {
    slots: [Slot; SLOTS],
    taken: AtomicUsize,
}

/// How the job that kept the main thread was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// It signalled itself.
    Itself,
    /// A short job signalled; this one was the last it had to wait for.
    Before,
    /// As `Before`, but at a step on the way the only tie is that the
    /// graphs' loop ran one after the other on the same thread: the later
    /// began as the earlier ended, and does not stand among its dependents.
    Chained,
    /// A short job signalled and what it waited for is not among the jobs
    /// kept: the one that ended last before it began (a guess).
    Guessed,
}

impl Pool {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Pool {
        Pool { slots: [const { Slot::new() }; SLOTS], taken: AtomicUsize::new(0) }
    }

    /// A slot for one more thread; `None` when all are taken.
    pub fn take(&self) -> Option<usize> {
        let i = self.taken.fetch_add(1, Relaxed);
        (i < SLOTS).then_some(i)
    }

    /// The threads known.
    pub fn slots(&self) -> &[Slot] {
        &self.slots[..self.taken.load(Relaxed).min(SLOTS)]
    }

    /// Threads that ran a job and have no slot.
    pub fn without_slot(&self) -> usize {
        self.taken.load(Relaxed).saturating_sub(SLOTS)
    }

    /// The job that the end of the job thread `signaller` runs waited for,
    /// with its thread: that job itself if it has run for `short` ticks, else
    /// back along the jobs that had to end before it, to one that long. Of a
    /// node the graphs' loop went on to that is the one before it on its
    /// thread, whose end it began at; of any other the last to end of those
    /// it is a dependent of.
    ///
    /// The last: whether the name may not be the whole of it. On the way one
    /// began more than `short` after the end of what it had to wait for (it
    /// may have stood in the pool's queue, or something not seen came
    /// between), or the way back ended at a short one: what was before it is
    /// no longer kept.
    pub fn kept_by(&self, signaller: usize, short: u64, now: u64) -> Option<(usize, Job, Found, bool)> {
        let signal = self.slots()[signaller].last().next().filter(|j| j.end == 0)?;
        let mut at = (signaller, signal, Found::Itself);
        let mut gap = false;
        // (What a job waited for may not have its end noted yet: its thread
        // lets the next one go first.)
        let ended = |j: &Job| if j.end == 0 { now } else { j.end };
        let mut steps = 0;
        while at.1.ran(now) < short {
            if at.1.kind == Kind::Follows {
                // Back along its thread, as far as what is kept goes.
                let of = (at.1.at, at.1.start);
                let mut back = self.slots()[at.0].last().skip_while(move |j| (j.at, j.start) != of).skip(1);
                while at.1.kind == Kind::Follows && at.1.ran(now) < short {
                    let Some(job) = back.next() else { return Some((at.0, at.1, at.2, true)) };
                    let told = job.next.contains(&at.1.at) && at.2 != Found::Chained;
                    at = (at.0, job, if told { Found::Before } else { Found::Chained });
                }
                continue;
            }
            // (More than a few of these would be a loop of reused addresses.)
            steps += 1;
            if steps > 16 {
                return Some((at.0, at.1, at.2, true));
            }
            // (A part waited for its node's own function, which put it up, and
            // for the steps before it, whose dependent it is itself.)
            let to_part = |j: &Job| at.1.kind == Kind::Part && (j.next.contains(&at.1.own) || j.kind != Kind::Part && j.at == at.1.at);
            let before = self.newest(|j| j.start < at.1.start && (j.next.contains(&at.1.at) || to_part(j)));
            match before.max_by_key(|(_, j)| (ended(j), j.start)) {
                Some((slot, job)) => {
                    gap |= at.1.start.saturating_sub(ended(&job)) > short;
                    at = (slot, job, if at.2 == Found::Chained { at.2 } else { Found::Before });
                }
                None => {
                    let last = self.newest(|j| j.end != 0 && j.end <= at.1.start).max_by_key(|(_, j)| j.end);
                    return Some(match last {
                        Some((slot, job)) => (slot, job, Found::Guessed, gap),
                        None => (at.0, at.1, at.2, true),
                    });
                }
            }
        }
        Some((at.0, at.1, at.2, gap))
    }

    /// How long, from `from` to `to`, jobs of the pool searched for hidden
    /// objects, each from its first such call to its end (so more than the
    /// search itself): added up over the threads, and by the clock (while at
    /// least one did). The last: threads with more such jobs in that time than
    /// are kept, of which the older are missing.
    pub fn searching(&self, from: u64, to: u64) -> [u64; 3] {
        let (mut spans, mut cut) = (Vec::new(), 0);
        for slot in self.slots() {
            let n = slot.searches.load(std::sync::atomic::Ordering::Acquire);
            let oldest = n.saturating_sub(SEARCHES);
            let mut whole = oldest == 0;
            for i in (oldest..n).rev() {
                let [began, ended] = slot.searched[(i % SEARCHES) as usize].each_ref().map(|word| word.load(Relaxed));
                let ended = if ended == 0 { to } else { ended };
                if ended <= from {
                    whole = true;
                    break;
                }
                let span = (began.max(from), ended.min(to));
                if span.0 < span.1 {
                    spans.push(span);
                }
            }
            cut += u64::from(!whole);
        }
        spans.sort_unstable();
        let (mut threads, mut clock, mut until) = (0, 0, from);
        for (began, ended) in spans {
            threads += ended - began;
            clock += ended.saturating_sub(began.max(until));
            until = until.max(ended);
        }
        [threads, clock, cut]
    }

    /// Of each thread the newest job that `is` so, which is also the last of
    /// those to end.
    fn newest(&self, is: impl Fn(&Job) -> bool) -> impl Iterator<Item = (usize, Job)> {
        self.slots().iter().enumerate().filter_map(move |(i, s)| Some((i, s.last().find(&is)?)))
    }
}

#[cfg(windows)]
pub(crate) use host::main_thread_begins;
#[cfg(windows)]
pub use host::{armed, at_start, base, is_main, mine, outside, pool, port_from, searched_elsewhere, searches_noted};

#[cfg(windows)]
mod host {
    use super::*;
    use std::cell::Cell;
    use std::sync::OnceLock;
    use std::sync::atomic::AtomicU32;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;

    /// (A static: some 1.4 MiB, too much to be made on a stack. Untouched, it takes no memory.)
    static TABLE: Pool = Pool::new();
    static POOL: OnceLock<&'static Pool> = OnceLock::new();
    /// The image's base; 0: the switch is off, or the place was not rewritten.
    static BASE: AtomicUsize = AtomicUsize::new(0);
    static MAIN: AtomicU32 = AtomicU32::new(0);
    static PORT: OnceLock<fn() -> u64> = OnceLock::new();

    const NONE: usize = usize::MAX;
    const FULL: usize = usize::MAX - 1;
    thread_local! {
        static MINE: Cell<usize> = const { Cell::new(NONE) };
    }

    /// Whether the pool's jobs are noted.
    pub fn armed() -> bool {
        BASE.load(Relaxed) != 0
    }

    /// The image's base.
    pub fn base() -> usize {
        BASE.load(Relaxed)
    }

    pub fn pool() -> Option<&'static Pool> {
        POOL.get().copied()
    }

    /// `of_this_thread` gives the calling thread's Mach port, 0 while it
    /// cannot yet; asked by the pool's threads until each has its own.
    pub fn port_from(of_this_thread: fn() -> u64) {
        let _ = PORT.set(of_this_thread);
    }

    /// Called at the start of the title's main thread (one load without the switch).
    pub(crate) fn main_thread_begins() {
        if armed() {
            // SAFETY: no arguments.
            MAIN.store(unsafe { GetCurrentThreadId() }, Relaxed);
        }
    }

    /// Whether the calling thread is the title's main one.
    pub fn is_main() -> bool {
        // SAFETY: no arguments.
        MAIN.load(Relaxed) == unsafe { GetCurrentThreadId() }
    }

    /// The calling thread's place in the pool, if it ran a job of it.
    pub fn mine() -> Option<usize> {
        Some(MINE.get()).filter(|&i| i < SLOTS)
    }

    /// Nodes begun by threads that have run no job of the pool.
    static OUTSIDE: AtomicU64 = AtomicU64::new(0);

    /// Nodes begun so far by threads that are not noted.
    pub fn outside() -> u64 {
        OUTSIDE.load(Relaxed)
    }

    /// The jobs that wait for `job`: those kept, and how many there are.
    ///
    /// # Safety
    /// `job` is a job about to be called.
    unsafe fn dependents<'a>(job: *const usize) -> (&'a [usize], usize) {
        // SAFETY: the job is alive until its function returns, and the title
        // itself reads its dependents just before.
        unsafe {
            let all = usize::from(*job.cast::<u8>().add(10));
            (std::slice::from_raw_parts(job.add(2), all.min(NEXT)), all)
        }
    }

    /// What waits for `node`: what stands in its job, then the nodes that come
    /// after it in its graph, then `more` (of `all_more`).
    ///
    /// # Safety
    /// `node` is not over.
    unsafe fn after_node(node: usize, more: &[usize], all_more: usize) -> ([usize; NEXT], usize) {
        // SAFETY: the title reads the same list when the node is over.
        unsafe {
            let (in_job, all_in_job) = dependents((node + JOB_IN_NODE) as *const usize);
            let list = *((node + AFTER) as *const *const usize);
            let count = if list.is_null() { 0 } else { usize::from(*((node + AFTER_COUNT) as *const u16)) };
            let nodes = (0..count.min(NEXT)).map(|i| *list.add(i) + JOB_IN_NODE);
            let mut next = [0; NEXT];
            next.iter_mut().zip(in_job.iter().copied().chain(nodes).chain(more.iter().copied())).for_each(|(to, one)| *to = one);
            (next, all_in_job + count + all_more)
        }
    }

    /// The routine of the pool's thunk: `rcx` is the job.
    unsafe extern "C" fn begins(regs: *mut crate::callhook::Regs) {
        let Some(pool) = POOL.get() else { return };
        let i = match MINE.get() {
            NONE => {
                let i = pool.take().unwrap_or(FULL);
                MINE.set(i);
                i
            }
            i => i,
        };
        let Some(slot) = pool.slots.get(i) else { return };
        // SAFETY: the thunk's registers; a job the pool is about to call.
        unsafe {
            let job = (*regs).rcx as *const usize;
            if *job == BASE.load(Relaxed) + WRAPPER {
                slot.handed(job as usize, now());
                return;
            }
            let (name, node) = part_of(job, BASE.load(Relaxed));
            let (next, all) = dependents(job);
            if node == 0 {
                slot.begins(job as usize, name, next, all, now());
            } else {
                // The node's, and after them the part's own, if it has any.
                let (next, all) = after_node(node, next, all);
                slot.begins_part([job as usize, node + JOB_IN_NODE], name, &next, all, now());
            }
        }
        ask_port(slot);
    }

    /// Of a job that is no node's own: the function it is for, and the node
    /// it is a part of (0: none known).
    ///
    /// # Safety
    /// `job` is a job the pool is about to call.
    unsafe fn part_of(job: *const usize, base: usize) -> (usize, usize) {
        // SAFETY: the job's own function reads the same words of it, and the
        // node is not over before its parts are.
        unsafe {
            let more = |at: usize| *((*job.add(3) + at) as *const usize);
            match (*job).wrapping_sub(base) {
                PIECE => (more(0x30), more(0xb0)),
                ALONE => (more(0xb0), more(0x100)),
                // (Its node is its last one's to say, `LAST`: it has dependents of its own on the way there.)
                STEP => (*job.add(12), 0),
                LAST => (*job, *job.add(7)),
                _ => (*job, 0),
            }
        }
    }

    /// The routine of the graphs' thunk: `rdx` is the node.
    unsafe extern "C" fn begins_node(regs: *mut crate::callhook::Regs) {
        let Some(slot) = mine().and_then(|i| Some(&POOL.get()?.slots[i])) else {
            OUTSIDE.fetch_add(1, Relaxed);
            return;
        };
        // SAFETY: the thunk's registers; a node whose function is about to be called.
        unsafe {
            let node = (*regs).rdx as usize;
            let (next, all) = after_node(node, &[], 0);
            slot.begins_node(node + JOB_IN_NODE, *((node + 80) as *const usize), &next, all, now());
        }
        ask_port(slot);
    }

    /// Whether the searches for hidden objects are noted; their calls with no
    /// job of the pool noted for the thread.
    static HIDDEN_NOTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static ELSEWHERE: AtomicU64 = AtomicU64::new(0);

    pub fn searches_noted() -> bool {
        HIDDEN_NOTED.load(Relaxed)
    }

    /// Calls of the search so far on threads that ran no job noted.
    pub fn searched_elsewhere() -> u64 {
        ELSEWHERE.load(Relaxed)
    }

    /// The routine of the search's thunks.
    unsafe extern "C" fn searches(_: *mut crate::callhook::Regs) {
        if !mine().and_then(|i| Some(&POOL.get()?.slots[i])).is_some_and(|slot| slot.searches(now())) {
            ELSEWHERE.fetch_add(1, Relaxed);
        }
    }

    /// The bytes at each of `at`, if they are the ones `expected` there.
    ///
    /// # Safety
    /// Both are mapped code of at least that length, and nothing writes it meanwhile.
    unsafe fn known(at: [usize; 2], expected: [Hashed; 2]) -> anyhow::Result<[Vec<u8>; 2]> {
        // SAFETY: the caller's mapped code.
        let found = [0, 1].map(|i| unsafe { std::slice::from_raw_parts(at[i] as *const u8, expected[i].len()) }.to_vec());
        for i in [0, 1] {
            // (Not what is there: that would be the title's code in the log.)
            anyhow::ensure!(expected[i].is(&found[i]), "the {} bytes at {:#x} are not the ones expected", found[i].len(), at[i]);
        }
        Ok(found)
    }

    /// Has the two functions at `at` say when they begin, if each begins with
    /// what is `expected` (the title's: [`HIDDEN`]); both or neither.
    ///
    /// # Safety
    /// Both are mapped code of at least that length, no thread runs it, no
    /// code jumps into the bytes rewritten past their first, and the first
    /// [`HIDDEN_MOVED`] of those expected are whole instructions that run
    /// anywhere.
    pub(super) unsafe fn put_hidden(at: [usize; 2], expected: [Hashed; 2]) -> anyhow::Result<()> {
        use crate::callhook::{hook_entry, patch_bytes};
        // SAFETY: the caller's promise; what was written is as long as what stood there.
        unsafe {
            let was = known(at, expected)?;
            hook_entry(at[0], &was[0][..HIDDEN_MOVED], searches)?;
            let first = std::slice::from_raw_parts(at[0] as *const u8, HIDDEN_MOVED).to_vec();
            if let Err(why) = hook_entry(at[1], &was[1][..HIDDEN_MOVED], searches) {
                patch_bytes(at[0], &first, &was[0][..HIDDEN_MOVED])?;
                return Err(why);
            }
        }
        HIDDEN_NOTED.store(true, Relaxed);
        Ok(())
    }

    fn ask_port(slot: &Slot) {
        if slot.port.load(Relaxed) == 0
            && slot.begun.load(Relaxed) % 64 == 1
            && let Some(of_this_thread) = PORT.get()
        {
            slot.port.store(of_this_thread(), Relaxed);
        }
    }

    /// The switch at the title's start: the pool's call of a job and the
    /// graphs' of a node are rewritten; the line to print. `build`: the BLAKE3 of the image's file.
    ///
    /// # Safety
    /// The image is mapped at `base`, `size` bytes of it, and no title thread
    /// runs yet.
    pub unsafe fn at_start(build: &str, base: usize, size: u32) -> String {
        if !build.eq_ignore_ascii_case(KNOWN) || size as usize <= WRAPPER {
            return format!("{SWITCH}=1: not started, nothing written: its places are of another build of the title");
        }
        // SAFETY: the caller's promise; inside the image, just checked.
        match unsafe { put([base + SITE - BEFORE, base + NODE - NODE_BEFORE], [AROUND, NODE_AROUND]) } {
            Ok(()) => {
                let _ = POOL.set(&TABLE);
                BASE.store(base, Relaxed);
                let hidden = if HIDDEN.iter().any(|(at, bytes)| size as usize <= at + bytes.len()) {
                    Err(anyhow::anyhow!("its places are outside the image"))
                } else {
                    // SAFETY: the caller's promise; inside the image, just checked.
                    unsafe { put_hidden(HIDDEN.map(|(at, _)| base + at), HIDDEN.map(|(_, bytes)| bytes)) }
                };
                let hidden = match hidden {
                    Ok(()) => format!("so does the search for hidden objects (+{:#x}, +{:#x})", HIDDEN[0].0, HIDDEN[1].0),
                    Err(why) => format!("the search for hidden objects is NOT noted: {why:#}"),
                };
                format!(
                    "{SWITCH}=1: the pool's call of a job (+{SITE:#x}) and the graphs' of a node (+{NODE:#x}) note it first; {hidden}; log \
                     only, not a run to measure the speed by (the lines \"pool wait\")"
                )
            }
            Err(why) => format!("{SWITCH}=1: not started, nothing written: {why:#}"),
        }
    }

    /// Rewrites the five bytes [`BEFORE`] after the first of `at` and the
    /// seven [`NODE_BEFORE`] after the second if all that is `expected`
    /// stands there (the title's: [`AROUND`], [`NODE_AROUND`]); both or neither.
    ///
    /// # Safety
    /// Both are mapped code of at least that length, no thread runs it, no
    /// code jumps into the bytes rewritten past their first, and those are
    /// the instructions named below.
    pub(super) unsafe fn put(at: [usize; 2], expected: [Hashed; 2]) -> anyhow::Result<()> {
        use crate::callhook::{call_for, patch_bytes};
        // SAFETY: the caller's mapped code.
        let was = unsafe { known(at, expected) }?;
        // mov rcx, rbx; call [rbx]
        let job = (at[0] + BEFORE, &was[0][BEFORE..][..5]);
        let job_call = call_for(job.0, &job.1[..3], begins, &[0xFF, 0x23])?;
        // and rcx, -16; call [rbx + 80]: two bytes of nothing, then the call, which ends where it did.
        let node = (at[1] + NODE_BEFORE, &was[1][NODE_BEFORE..][..7]);
        let call = call_for(node.0 + 2, &node.1[..4], begins_node, &[0xFF, 0x63, 0x50])?;
        let node_call = [0x66, 0x90, call[0], call[1], call[2], call[3], call[4]];
        // SAFETY: the caller's promise.
        unsafe {
            patch_bytes(job.0, job.1, &job_call)?;
            if let Err(why) = patch_bytes(node.0, node.1, &node_call) {
                patch_bytes(job.0, &job_call, job.1)?;
                return Err(why);
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        unsafe extern "C" fn job_function(job: *const usize) -> u8 {
            // SAFETY: the test's job; the word after its dependents is the test's.
            unsafe { (*job.add(4) as *const AtomicUsize).as_ref().unwrap().store(job as usize, Relaxed) };
            1
        }

        /// The two places in code of ours. The first: seven bytes of nothing;
        /// `mov rcx, rbx; call [rbx]`; four of nothing. The second:
        /// `mov rdx, rbx; lea rcx, [rbx + 15]`; `and rcx, -16; call [rbx + 80]`;
        /// seven of nothing.
        const JOB_PLACE: [u8; 16] = [0x0F, 0x1F, 0x80, 0, 0, 0, 0, 0x48, 0x89, 0xD9, 0xFF, 0x13, 0x0F, 0x1F, 0x40, 0];
        const NODE_PLACE: [u8; 21] =
            [0x48, 0x89, 0xDA, 0x48, 0x8D, 0x4B, 0x0F, 0x48, 0x83, 0xE1, 0xF0, 0xFF, 0x53, 0x50, 0x0F, 0x1F, 0x80, 0, 0, 0, 0];

        fn places() -> [Hashed; 2] {
            [Hashed::of(&JOB_PLACE), Hashed::of(&NODE_PLACE)]
        }

        /// A function of ours round `place`, with what it was called with in
        /// `rbx`; the second: where in it the place is.
        fn round(place: &[u8]) -> (Vec<u8>, usize) {
            // push rbx; sub rsp, 0x20; mov rbx, rcx
            let mut code = vec![0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xCB];
            let from = code.len();
            code.extend(place);
            // add rsp, 0x20; pop rbx; ret
            code.extend([0x48, 0x83, 0xC4, 0x20, 0x5B, 0xC3]);
            (code, from)
        }

        /// The pool's call in code of ours: the job's function gets the job in
        /// `rcx` and its result comes back; the job is noted with its
        /// dependents; other bytes are left alone.
        #[test]
        fn a_job_called_through_the_rewritten_place_runs_as_before_and_is_noted() {
            let (code, from) = round(&JOB_PLACE);
            let at = crate::callhook::place(begins as *const () as usize, &code).unwrap();
            // SAFETY: the code above.
            let run: unsafe extern "C" fn(*const usize) -> u8 = unsafe { std::mem::transmute(at) };
            let ran = AtomicUsize::new(0);
            // [function; priority and two dependents; the dependents; the test's word]
            let job = [job_function as *const () as usize, 2 << 16, 0x1111, 0x2222, &raw const ran as usize];
            // SAFETY: a job of ours, code of ours that no other thread runs.
            unsafe {
                assert_eq!(run(job.as_ptr()), 1);
                assert_eq!(ran.swap(0, Relaxed), job.as_ptr() as usize);
                let _ = POOL.set(&TABLE);
                let node = crate::callhook::place(at, &NODE_PLACE).unwrap();
                assert!(put([at + from + 1, node], places()).unwrap_err().to_string().contains("expected"));
                assert_eq!(std::slice::from_raw_parts(at as *const u8, code.len()), code);
                put([at + from, node], places()).unwrap();
                assert_eq!(run(job.as_ptr()), 1);
            }
            assert_eq!(ran.load(Relaxed), job.as_ptr() as usize);
            let slot = &pool().unwrap().slots()[mine().unwrap()];
            let noted = slot.last().next().unwrap();
            assert_eq!((noted.at, noted.name, noted.end), (job.as_ptr() as usize, job[0], 0));
            assert_eq!((&noted.next[..2], noted.next[2..].iter().sum()), (&[0x1111, 0x2222][..], 0));
        }

        #[test]
        fn a_node_called_through_the_rewritten_place_runs_as_before_and_is_noted() {
            #[repr(C, align(16))]
            struct Node([usize; 32]);
            /// Gets the node's own words, 16 aligned, and the node; says what it got.
            unsafe extern "C" fn function(words: *const usize, node: *const usize) -> u8 {
                // SAFETY: the test's node; its last word is the test's.
                unsafe { (*node.add(17) as *const [AtomicUsize; 2]).as_ref().unwrap() }
                    .iter()
                    .zip([words as usize, node as usize])
                    .for_each(|(to, got)| to.store(got, Relaxed));
                1
            }
            let (code, from) = round(&NODE_PLACE);
            let node_at = crate::callhook::place(begins as *const () as usize, &code).unwrap() + from;
            let job_at = crate::callhook::place(begins as *const () as usize, &JOB_PLACE).unwrap();
            // SAFETY: the code above.
            let run: unsafe extern "C" fn(*const usize) -> u8 = unsafe { std::mem::transmute(node_at - from) };
            let got = [const { AtomicUsize::new(0) }; 2];
            let mut words = Node([0; 32]);
            let node = words.0.as_mut_ptr();
            let after = [0x4000usize, 0x5000];
            // SAFETY: the node's words: its function, its job's one dependent, the test's word, the nodes after it.
            unsafe {
                *node.add(10) = function as *const () as usize;
                *node.add(14) = 1 << 16;
                *node.add(15) = 0x3333;
                *node.add(17) = &raw const got as usize;
                *node.add(18) = after.as_ptr() as usize;
                *node.add(19) = 2;
            }
            let ran = |want: usize| assert_eq!([got[0].swap(0, Relaxed), got[1].swap(0, Relaxed)], [want, want]);
            // SAFETY: a node of ours, code of ours that no other thread runs.
            unsafe {
                assert_eq!(run(node), 1);
                ran(node as usize);
                let _ = POOL.set(&TABLE);
                // One of the two that differs: neither is written.
                assert!(put([job_at, node_at + 1], places()).unwrap_err().to_string().contains("expected"));
                assert!(put([job_at + 1, node_at], places()).is_err());
                assert_eq!(std::slice::from_raw_parts(job_at as *const u8, JOB_PLACE.len()), JOB_PLACE);
                assert_eq!(std::slice::from_raw_parts(node_at as *const u8, NODE_PLACE.len()), NODE_PLACE);
                put([job_at, node_at], places()).unwrap();
                // A thread that ran no job of the pool: the node runs, counted, not noted.
                let before = outside();
                assert_eq!(run(node), 1);
                ran(node as usize);
                assert!(outside() > before && mine().is_none());
                MINE.set(pool().unwrap().take().unwrap());
                assert_eq!(run(node), 1);
            }
            ran(node as usize);
            let slot = &pool().unwrap().slots()[mine().unwrap()];
            let noted = slot.last().next().unwrap();
            assert_eq!((noted.at, noted.name, noted.end), (node as usize + 104, function as *const () as usize, 0));
            assert_eq!((&noted.next[..3], noted.next[3..].iter().sum()), (&[0x3333, 0x4068, 0x5068][..], 0));
            assert_eq!(slot.jobs(), [1, 0, 1, 1]);
        }

        /// Two functions of ours in the search's place: they run as before and
        /// mark the job their thread runs, once; with other bytes at one,
        /// neither is written.
        #[test]
        fn the_search_for_hidden_objects_marks_the_job_that_runs_it() {
            // push rbx; push rbp; push rsi; push rdi; push r12; push r13; mov rax, rcx; the same back; ret
            let mesh = [0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x48, 0x89, 0xC8, 0x41, 0x5D, 0x41, 0x5C, 0x5F, 0x5E, 0x5D, 0x5B, 0xC3];
            // sub rsp, 0x28; mov rax, rcx; nop; add rsp, 0x28; ret
            let large = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xC8, 0x90, 0x48, 0x83, 0xC4, 0x28, 0xC3];
            let expected = [Hashed::of(&mesh), Hashed::of(&large)];
            let at = [&mesh[..], &large[..]].map(|code| crate::callhook::place(begins as *const () as usize, code).unwrap());
            // SAFETY: the code above, of functions that give back what they get.
            let run = at.map(|at| unsafe { std::mem::transmute::<usize, unsafe extern "C" fn(usize) -> usize>(at) });
            // SAFETY: code of ours that no other thread runs.
            unsafe {
                assert!(put_hidden([at[0], at[1] + 1], expected).unwrap_err().to_string().contains("expected"));
                assert_eq!(std::slice::from_raw_parts(at[0] as *const u8, mesh.len()), mesh);
                put_hidden(at, expected).unwrap();
            }
            assert!(searches_noted());
            let _ = POOL.set(&TABLE);
            // SAFETY: as above.
            let both = || unsafe { assert_eq!((run[0](5), run[1](7)), (5, 7)) };
            // A thread with no job: counted, not noted.
            let before = searched_elsewhere();
            both();
            assert_eq!(searched_elsewhere() - before, 2);
            MINE.set(pool().unwrap().take().unwrap());
            let slot = &pool().unwrap().slots()[mine().unwrap()];
            slot.begins(0x10, 1, &[], 0, now());
            assert!(!slot.last().next().unwrap().hidden);
            both();
            both();
            assert!(slot.last().next().unwrap().hidden);
            slot.begins(0x20, 2, &[], 0, now());
            assert_eq!(slot.last().map(|job| job.hidden).collect::<Vec<_>>(), [false, true]);
            assert_eq!((slot.searching_jobs(), searched_elsewhere() - before), (1, 2));
        }

        /// The nodes after a node stand in its own list alone: the pool hands
        /// one to another thread, and the long one before it is found (Lada's case).
        #[test]
        fn the_nodes_after_a_node_are_read_from_its_list() {
            let list: Vec<usize> = (1..=20).map(|n| n * 0x1000).collect();
            let node = |count: usize, list: usize| {
                let mut words = [0usize; 32];
                (words[18], words[19]) = (list, count);
                words
            };
            // SAFETY: nodes of ours; a list only where there is one.
            let of = |node: &[usize; 32], more: &[usize]| unsafe { after_node(node.as_ptr() as usize, more, more.len()) };
            let none = [0; NEXT];
            assert_eq!(of(&node(0, 0), &[]), (none, 0));
            assert_eq!(of(&node(3, 0), &[]), (none, 0));
            assert_eq!(of(&node(0, 8), &[]), (none, 0));
            let (next, all) = of(&node(1, list.as_ptr() as usize), &[0x77]);
            assert_eq!((&next[..3], all), (&[0x1068, 0x77, 0][..], 2));
            let (cut, all) = of(&node(20, list.as_ptr() as usize), &[0x77]);
            assert_eq!((cut[0], cut[NEXT - 1], all), (0x1068, NEXT * 0x1000 + 0x68, 21));

            static OURS: Pool = Pool::new();
            let [a, b] = [0, 1].map(|_| &OURS.slots[OURS.take().unwrap()]);
            a.handed(0xF, 0);
            a.begins_node(0xF, 1, &next, 2, 0);
            a.waits(true, 1000);
            b.handed(0x1068, 1010);
            b.begins_node(0x1068, 2, &[], 0, 1010);
            let (slot, job, found, gap) = OURS.kept_by(1, 100, 1020).unwrap();
            assert_eq!((slot, job.name, found, gap), (0, 1, Found::Before, false));
        }

        #[test]
        fn a_part_of_a_node_tells_its_function_and_its_node() {
            let mut more = [0usize; 40];
            (more[6], more[22], more[32]) = (0x111, 0x222, 0x333);
            let of = |function: usize| {
                let mut job = [0usize; 16];
                (job[0], job[3], job[7], job[12]) = (0x10_0000 + function, more.as_ptr() as usize, 0x444, 0x555);
                // SAFETY: a job of ours with all the words that are read.
                unsafe { part_of(job.as_ptr(), 0x10_0000) }
            };
            assert_eq!(of(PIECE), (0x111, 0x222));
            assert_eq!(of(ALONE), (0x222, 0x333));
            assert_eq!(of(STEP), (0x555, 0));
            assert_eq!(of(LAST), (0x10_0000 + LAST, 0x444));
            assert_eq!(of(0x77), (0x10_0077, 0));
        }

        /// The user's copy of the title's image (`VICTORY_TEST_TITLE_IMAGE`:
        /// the executable, or the prepared copy of it), skipped without it:
        /// the bytes compared stand at the place, the wait for a job is a
        /// call that returns to [`NO_JOB_RETURN`], and the wrapper takes the
        /// job for a member 104 bytes into what it calls on.
        #[test]
        fn the_places_are_those_of_the_title() {
            let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty()) else {
                eprintln!("SKIPPED: VICTORY_TEST_TITLE_IMAGE names no image");
                return;
            };
            let file = std::fs::read(&path).unwrap();
            let word = |at: usize, len: usize| file[at..at + len].iter().rev().fold(0usize, |all, &b| all << 8 | usize::from(b));
            let pe = word(0x3c, 4);
            let table = pe + 24 + word(pe + 20, 2);
            let at = |rva: usize, len: usize| {
                let from = (0..word(pe + 6, 2))
                    .map(|s| table + 40 * s)
                    .find_map(|s| rva.checked_sub(word(s + 12, 4)).filter(|&o| o < word(s + 16, 4)).map(|o| word(s + 20, 4) + o))
                    .unwrap();
                &file[from..from + len]
            };
            for (place, bytes) in [(SITE - BEFORE, AROUND), (NODE - NODE_BEFORE, NODE_AROUND)].into_iter().chain(HIDDEN) {
                assert!(bytes.is(at(place, bytes.len())), "+{place:#x}");
            }
            assert_eq!(at(NO_JOB_RETURN - 5, 1), [0xE8]);
            // mov r9, rcx; add rcx, -104
            assert!(Hashed::new(7, "e79788892fcaeff4").is(at(WRAPPER + 4, 7)));
        }

        #[test]
        fn another_build_is_left_alone() {
            // SAFETY: refused before anything is read.
            let said = unsafe { at_start("00", 0x1000, u32::MAX) };
            assert!(said.contains("nothing written"), "{said}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (Not made on the stack, which it is too large for.)
    fn pool(threads: usize) -> Box<Pool> {
        // SAFETY: numbers alone, and `Pool::new` has them all 0.
        let pool = unsafe { Box::<Pool>::new_zeroed().assume_init() };
        (0..threads).for_each(|_| assert!(pool.take().is_some()));
        pool
    }

    #[test]
    fn off_unless_asked() {
        for off in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert!(!wanted(off), "{off:?}");
        }
        assert!(wanted(Some("1")));
    }

    #[test]
    fn a_thread_that_rests_ends_its_job_and_one_that_waits_inside_it_does_not() {
        let p = pool(1);
        let s = &p.slots()[0];
        s.begins(0x10, 1, &[], 0, 100);
        // (The wait for a job is known by where it returns to, then by its object.)
        assert!(!s.rests(8, || 0x1234));
        s.waits(false, 120);
        assert_eq!(s.waited(125), [0, 5]);
        s.woke(130);
        assert!(s.rests(9, || NO_JOB_RETURN) && s.rests(9, || unreachable!()) && !s.rests(8, || unreachable!()));
        s.waits(true, 150);
        assert_eq!(s.waited(170), [20, 10]);
        s.woke(180);
        s.begins(0x20, 2, &[], NEXT + 1, 200);
        assert_eq!(s.waited(300), [30, 10]);
        let jobs: Vec<_> = s.last().map(|j| (j.name, j.start, j.end)).collect();
        assert_eq!(jobs, [(2, 200, 0), (1, 100, 150)]);
        assert_eq!(s.jobs(), [2, 1, 0, 0]);
    }

    /// A long node with no dependents, then two short ones the loop went on
    /// to: the second signals, the long one is named (Lada's case).
    #[test]
    fn behind_short_nodes_of_a_chain_the_long_one_before_them_is_found() {
        let p = pool(2);
        let [a, b] = [0, 1].map(|i| &p.slots()[i]);
        // Another thread's, ended just before the short ones and nothing to them.
        b.begins(0xB, 9, &[], 0, 0);
        b.waits(true, 1005);
        a.handed(0xF, 10);
        a.begins_node(0xF, 1, &[], 0, 10);
        a.begins_node(0x71, 2, &[], 0, 1010);
        a.begins_node(0x72, 3, &[], 0, 1020);
        let (slot, job, found, _) = p.kept_by(0, 100, 1030).unwrap();
        assert_eq!((slot, job.name, job.ran(1030), found), (0, 1, 1000, Found::Chained));
        assert_eq!(a.jobs(), [3, 0, 3, 2]);
        // The next round: nothing before its first node is of it; a dependent told of is no chain's guess.
        a.handed(0x80, 1040);
        a.begins_node(0x80, 4, &[0x81], 1, 1040);
        a.begins_node(0x81, 5, &[], 0, 1240);
        let (_, job, found, _) = p.kept_by(0, 100, 1250).unwrap();
        assert_eq!((job.name, found), (4, Found::Before));
        // Handed, passed over, and another run: it follows nothing of the round before.
        a.handed(0x90, 1300);
        a.begins_node(0x91, 6, &[], 0, 1310);
        let (_, job, found, _) = p.kept_by(0, 100, 1320).unwrap();
        assert_eq!((job.name, found), (5, Found::Guessed));
        assert_eq!(a.jobs(), [6, 0, 6, 4]);
    }

    /// A node that left its work to other jobs and returned: what waits for
    /// it waited for the last of them (Lada's cases).
    #[test]
    fn of_a_node_split_up_the_part_that_ended_last_is_found() {
        let p = pool(3);
        let [a, b, c] = [0, 1, 2].map(|i| &p.slots()[i]);
        a.handed(0xF, 0);
        a.begins_node(0xF, 1, &[0xF2], 1, 0);
        a.waits(true, 20);
        b.begins_part([0xB0, 0xF], 2, &[0xF2], 1, 30);
        b.waits(true, 60);
        c.begins_part([0xC0, 0xF], 3, &[0xF2], 1, 30);
        c.waits(true, 1030);
        b.handed(0xF2, 1040);
        b.begins_node(0xF2, 4, &[], 0, 1040);
        let (slot, job, found, gap) = p.kept_by(1, 100, 1050).unwrap();
        assert_eq!((slot, job.name, found, gap), (2, 3, Found::Before, false));
        // With all parts short, back to the node's own function, which put them up.
        let (_, job, found, _) = p.kept_by(1, 5000, 1050).unwrap();
        assert_eq!((job.name, found), (1, Found::Before));
    }

    /// A row of steps: the last closes the node, and is itself a dependent
    /// of the long one before it.
    #[test]
    fn behind_the_last_of_a_row_the_step_before_it_is_found() {
        let p = pool(2);
        let [a, b] = [0, 1].map(|i| &p.slots()[i]);
        a.begins_node(0xF, 1, &[0xF2], 1, 0);
        a.waits(true, 20);
        b.begins(0x51, 2, &[0x52], 1, 30);
        b.waits(true, 1030);
        a.begins_part([0x52, 0xF], 3, &[0xF2], 1, 1035);
        a.handed(0xF2, 1040);
        a.begins_node(0xF2, 4, &[], 0, 1040);
        let (_, job, found, gap) = p.kept_by(0, 100, 1050).unwrap();
        assert_eq!((job.name, found, gap), (2, Found::Before, false));
    }

    /// A node handed and passed over does not cut the tie of a later one to
    /// the job that ran it; and what began long after what it waited for is told.
    #[test]
    fn a_node_after_a_part_follows_it_and_a_gap_is_told() {
        let p = pool(2);
        let [a, b] = [0, 1].map(|i| &p.slots()[i]);
        a.handed(0xF, 0);
        a.begins_part([0xC0, 0xE], 1, &[], 0, 10);
        a.begins_node(0x71, 2, &[], 0, 1010);
        let (_, job, found, gap) = p.kept_by(0, 100, 1020).unwrap();
        assert_eq!((job.name, found, gap), (1, Found::Chained, false));
        for (began, gap) in [(2100, false), (2101, true)] {
            b.begins(0x90, 5, &[0x91], 1, 1500);
            b.waits(true, 2000);
            a.begins(0x91, 6, &[], 0, began);
            let (_, job, found, told) = p.kept_by(0, 100, began + 10).unwrap();
            assert_eq!((job.name, found, told), (5, Found::Before, gap));
        }
    }

    #[test]
    fn the_job_waited_for_is_found_behind_the_short_one_that_signals() {
        let p = pool(3);
        let [a, b, c] = [0, 1, 2].map(|i| &p.slots()[i]);
        // Two that the signalling job (0x99) waits for; the later end counts, though its end is not noted yet.
        a.begins(0xA, 1, &[0x99], 1, 0);
        a.ends(500);
        b.begins(0xB, 2, &[0x5, 0x99], 2, 10);
        // One that ended later than the first and has nothing to do with it.
        c.begins(0xC, 3, &[0x7], 1, 20);
        c.begins(0x99, 4, &[], 0, 990);
        let (slot, job, found, _) = p.kept_by(2, 100, 1000).unwrap();
        assert_eq!((slot, job.name, job.ran(1000), found), (1, 2, 990, Found::Before));
        // Long itself: it is the one.
        let (slot, job, found, _) = p.kept_by(2, 100, 1090).unwrap();
        assert_eq!((slot, job.name, found), (2, 4, Found::Itself));
        // Nobody named it: the last to end before it began.
        c.begins(0x98, 5, &[], 0, 2000);
        a.begins(0xD, 6, &[], 0, 2001);
        let (slot, job, found, _) = p.kept_by(2, 100, 2010).unwrap();
        assert_eq!((slot, job.name, found), (2, 4, Found::Guessed));
        // A thread with no job running signalled nothing of a job's.
        c.ends(2020);
        assert!(p.kept_by(2, 100, 2030).is_none());
    }

    /// Of each such job from its first call of the search to its end; by the
    /// clock what two threads do at once counts once.
    #[test]
    fn the_search_for_hidden_objects_is_added_up_over_the_threads_and_by_the_clock() {
        let p = pool(3);
        let [a, b, c] = [0, 1, 2].map(|i| &p.slots()[i]);
        assert!(!a.searches(5), "no job yet");
        a.begins(0xA, 1, &[], 0, 100);
        assert!(a.searches(120) && a.searches(150));
        a.waits(true, 200);
        assert!(!a.searches(210), "its job is over");
        // One before the time asked for, one that begins in it and still runs.
        b.begins(0xB, 2, &[], 0, 10);
        assert!(b.searches(20));
        b.begins(0xC, 3, &[], 0, 90);
        assert!(b.searches(180));
        // One that searches for nothing.
        c.begins(0xD, 4, &[], 0, 100);
        assert_eq!([a, b, c].map(Slot::searching_jobs), [1, 2, 0]);
        assert_eq!(p.searching(100, 250), [80 + 70, 130, 0]);
        assert_eq!(p.searching(130, 170), [40, 40, 0]);
        assert_eq!(p.searching(95, 110), [0, 0, 0]);
        // More of them than are kept, and the first kept still inside the time: told.
        for n in 0..=SEARCHES {
            c.begins(0xE, 5, &[], 0, 1000 + n * 10);
            assert!(c.searches(1000 + n * 10));
        }
        c.waits(true, 1000 + (SEARCHES + 1) * 10);
        let to = 1000 + (SEARCHES + 1) * 10;
        b.waits(true, 260);
        assert_eq!(p.searching(1000, to), [SEARCHES * 10, SEARCHES * 10, 1]);
        assert_eq!(p.searching(1020, to), [(SEARCHES - 1) * 10, (SEARCHES - 1) * 10, 0]);
    }

    /// Only the newest jobs are kept, and the threads past the last slot are counted.
    #[test]
    fn the_ring_and_the_slots_have_their_ends() {
        let p = pool(SLOTS);
        assert!(p.take().is_none());
        assert_eq!((p.slots().len(), p.without_slot()), (SLOTS, 1));
        let s = &p.slots()[0];
        (1..=300).for_each(|n| s.begins(n, n, &[], 0, n as u64 * 10));
        let names: Vec<_> = s.last().map(|j| j.name).collect();
        assert_eq!(names, (302 - RING as usize..=300).rev().collect::<Vec<_>>());
    }

    /// Behind as many short nodes as are kept the long one is found; behind
    /// one more it is written over, and the answer says it may not be whole.
    #[test]
    fn a_long_chain_is_followed_to_the_end_of_what_is_kept() {
        for (short_ones, name, gap) in [(20, 1, false), (RING - 2, 1, false), (RING - 1, 2, true)] {
            let p = pool(1);
            let s = &p.slots()[0];
            s.handed(0xF, 0);
            s.begins_node(0xF, 1, &[], 0, 0);
            (0..short_ones).for_each(|n| s.begins_node(0x100 + n as usize, 2, &[], 0, 1000 + n));
            let (_, job, found, told) = p.kept_by(0, 100, 1000 + short_ones).unwrap();
            assert_eq!((job.name, found, told), (name, Found::Chained, gap), "{short_ones}");
        }
    }
}
