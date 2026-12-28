//! mac: `VICTORY_SLOT_RETURN=count` or `=1` (off by default; build 1.0.2.1): the slots of the title's pool of single views,
//! from their return to the pool until no list on its way can name them.
//!
//! The title gives a slot back (+0x4FB0580) by a push onto a list that is last in, first out, with no look at the frames on
//! their way: the slot returned last is the next one handed out (+0x55AC240). Lists recorded before may still pick the slot
//! by its index, and show the next owner's texture then. On the console one frame is on its way at most, and a new
//! texture's slot names nothing until its data is there; here more frames are, and our entry of a slot changes at once.
//!
//! A slot's **wait** is over when [`FRAMES`] frames have begun since its return and every submission sent by then has run.
//! (The third frame's beginning says that every list which can name it is sent.)
//!
//! - `count` changes nothing of the title's: it counts the slots handed out again before their wait is over, by the frames
//!   begun since the return, and how many of those had submissions from before the return still to run. What it cannot
//!   tell is whether a list really names such a slot: it counts chances, not faults.
//! - `1` holds the return back until the wait is over. The slot's record is not touched meanwhile, so our entry of it stays
//!   what the lists on their way were recorded with for as long as the title keeps the texture: once it lets it go
//!   (`crate::descriptor::forget`, or the memory's wrap gone) the slot is empty at the next look, not another's. Such a slot
//!   is not made again from its record while it waits ([`waits`]): a view by address alone (`View::Placed`) would be made
//!   over memory that is another's by then. The title's own push writes over the record's first word at the end,
//!   as it did at once before. The slots whose wait is over go back at the title's next return or request.
//!   (Between the end of its wait and that push a sync may still make an emptied slot from the old record, until the
//!   title writes the next one: as at any time without the switch.) The pool has
//!   327,680 slots, says vodka: with more than [`LIMIT`] waiting, or a request the pool has nothing for, the oldest go back
//!   early, and are counted.
//!
//! Both functions give their caller what the title's own gave. The request's answer is its own, and where it is asked a second
//! time the second. The return's is what its exchange left behind, which no caller of the title's reads, says larp
//! (`apps/larp/src/hooks.rs`, `view_pool_freed`): the push's own with `count`, and 0 with `1`, where the push comes later.
//!
//! One line every half minute with the counts since the start.
//!
//! Locks: one of our own, over the queue alone. Under it only the submissions' clock is asked (which has a lock
//! that nothing is taken under); the title's functions are called without it, on the title's thread, where the title calls them itself. Who makes slots asks
//! [`waits`] before a stripe's lock is taken, once with `crate::metal::memory::BUILDING` held shared.
//!
//! After larp and skuza-oss/vodka (`crates/larp-gpu/src/slotfree.rs`, GPL-3.0-or-later), changed: off by default, the
//! count, the record left alone, no worker thread, a request also sends back what is ready.

use std::collections::{HashMap, VecDeque};

/// The switch.
pub const SWITCH: &str = "VICTORY_SLOT_RETURN";

/// Frames begun since a return before the submissions sent by then are waited for.
const FRAMES: u64 = 3;
/// Slots waiting at most with `=1`.
const LIMIT: usize = 65_536;
/// Returns remembered at most with `count` (a load may go on for long without a frame): the oldest are forgotten.
const REMEMBERED: usize = 1 << 19;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Count,
    Hold,
}

/// What the switch asks for: none without it, or why it cannot be.
pub fn wanted(value: Option<&str>) -> Option<Result<Mode, String>> {
    Some(match value.map(str::trim).filter(|v| !matches!(*v, "" | "0"))? {
        "count" => Ok(Mode::Count),
        "1" => Ok(Mode::Hold),
        other => Err(format!("{other:?} is neither count nor 1")),
    })
}

struct Waiting {
    slot: u64,
    /// Its place among all returns.
    turn: u64,
    /// The frame it was returned in, and the last submission sent then.
    frame: u64,
    sent: u64,
    /// The last submission sent when [`FRAMES`] frames had begun since; `None` until then.
    until: Option<u64>,
}

/// The clock the waits go by: the frames begun, and the last submission sent.
#[derive(Clone, Copy)]
struct Now {
    frame: u64,
    sent: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    returned: u64,
    requested: u64,
    /// Handed out again during the wait, by the frames begun since the return: 0, 1, 2, and more.
    again: [u64; FRAMES as usize + 1],
    /// Those of them with submissions from before the return still to run.
    unrun: u64,
    most: usize,
    /// Of those held back: sent back, and before their wait was over.
    back: u64,
    early: u64,
}

struct Slots {
    /// Oldest first: turns without a gap, and frames and `until` that only rise.
    queue: VecDeque<Waiting>,
    /// How many at the front have their `until`.
    stamped: usize,
    /// Each waiting slot's latest turn.
    waits: Option<HashMap<u64, u64, crate::fast_keys::Keys>>,
    counts: Counts,
}

impl Slots {
    const fn new() -> Self {
        let counts = Counts { returned: 0, requested: 0, again: [0; FRAMES as usize + 1], unrun: 0, most: 0, back: 0, early: 0 };
        Self { queue: VecDeque::new(), stamped: 0, waits: None, counts }
    }

    fn returned(&mut self, slot: u64, now: Now) {
        let turn = self.counts.returned;
        self.counts.returned += 1;
        self.queue.push_back(Waiting { slot, turn, frame: now.frame, sent: now.sent, until: None });
        self.waits.get_or_insert_with(HashMap::default).insert(slot, turn);
        self.counts.most = self.counts.most.max(self.queue.len());
    }

    /// The slots whose wait is over, and the oldest beyond `most`: out of the queue, the oldest first.
    fn over(&mut self, now: Now, most: usize, has_run: impl Fn(u64) -> bool) -> Vec<u64> {
        while let Some(w) = self.queue.get_mut(self.stamped)
            && now.frame >= w.frame.saturating_add(FRAMES)
        {
            w.until = Some(now.sent);
            self.stamped += 1;
        }
        let mut out = Vec::new();
        while let Some(w) = self.queue.front() {
            let over = w.until.is_some_and(&has_run);
            if !over && self.queue.len() <= most {
                break;
            }
            self.counts.early += u64::from(!over);
            self.stamped -= usize::from(w.until.is_some());
            let (slot, turn) = (w.slot, w.turn);
            self.queue.pop_front();
            // (With `count` it may have been handed out since, and returned again.)
            if let Some(waits) = &mut self.waits
                && waits.get(&slot) == Some(&turn)
            {
                waits.remove(&slot);
            }
            out.push(slot);
        }
        out
    }

    /// The pool handed `slot` out.
    fn handed(&mut self, slot: u64, now: Now, has_run: impl Fn(u64) -> bool) {
        self.counts.requested += 1;
        let Some(turn) = self.waits.as_mut().and_then(|w| w.remove(&slot)) else { return };
        let Some(first) = self.queue.front().map(|w| w.turn) else { return };
        let Some(w) = self.queue.get((turn - first) as usize) else { return };
        self.counts.again[now.frame.saturating_sub(w.frame).min(FRAMES) as usize] += 1;
        self.counts.unrun += u64::from(!has_run(w.sent));
    }
}

#[cfg(windows)]
pub use title::{GIVE, GIVE_WAS, TAKE_BACK, TAKE_BACK_WAS, begin};
#[cfg(windows)]
pub(crate) use title::{holds, waits};
#[cfg(all(windows, test))]
pub(crate) use title::tests::held_back;

#[cfg(windows)]
mod title {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed}, fence};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use super::{Counts, LIMIT, Mode, Now, REMEMBERED, SWITCH, Slots};

    /// The title's two functions as they were; what stands in their place.
    pub static TAKE_BACK_WAS: AtomicUsize = AtomicUsize::new(0);
    pub static GIVE_WAS: AtomicUsize = AtomicUsize::new(0);
    pub const TAKE_BACK: extern "system" fn(u64) -> u64 = take_back;
    pub const GIVE: unsafe extern "system" fn(*mut u64) -> u64 = give;

    static HOLDS: AtomicBool = AtomicBool::new(false);
    static SLOTS: Mutex<Slots> = Mutex::new(Slots::new());
    /// Slots left empty by [`waits`]' word, each time one was looked at.
    static LEFT_EMPTY: AtomicU64 = AtomicU64::new(0);
    const LINE_EVERY: Duration = Duration::from_secs(30);

    /// Which of the two it is, before the title runs.
    pub fn begin(mode: Mode) {
        HOLDS.store(mode == Mode::Hold, Relaxed);
    }

    /// Whether returns are held back at all.
    #[inline]
    pub(crate) fn holds() -> bool {
        HOLDS.load(Relaxed)
    }

    /// Whether the title has returned the slot at `handle` and it is held back: what our entry of it named is gone, and it
    /// is to stay empty (counted). For a slot whose entry was emptied alone; takes this module's lock.
    pub(crate) fn waits(handle: u64) -> bool {
        let slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        let waits = slots.waits.as_ref().is_some_and(|w| w.contains_key(&handle));
        LEFT_EMPTY.fetch_add(u64::from(waits), Relaxed);
        waits
    }

    fn now() -> Now {
        #[cfg(test)]
        if let Some(now) = *tests::NOW.lock().unwrap_or_else(|e| e.into_inner()) {
            return now;
        }
        let frame = crate::frame::current();
        // The frame first: what was sent before it began is to be among what is waited for.
        fence(Acquire);
        Now { frame, sent: crate::metal::queue::pending_token() }
    }

    fn with<R>(f: impl FnOnce(&mut Slots, Now) -> R) -> R {
        let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        let now = now();
        f(&mut slots, now)
    }

    /// The title's push of `slot` onto its list, and what it answers.
    fn push(slot: u64) -> u64 {
        // SAFETY: the title's function (`begin`'s caller stored it before the hooks could run), with a slot the title
        // returned and nothing else has.
        unsafe {
            let push: extern "system" fn(u64) -> u64 = std::mem::transmute(TAKE_BACK_WAS.load(Acquire));
            push(slot)
        }
    }

    fn send_back(slots: Vec<u64>) {
        for slot in slots {
            push(slot);
        }
    }

    /// The slots waiting that go back now, `most` staying at most; nothing with `count`, which forgets them.
    fn ready(slots: &mut Slots, now: Now, most: usize) -> Vec<u64> {
        let holds = holds();
        let over = slots.over(now, if holds { most } else { REMEMBERED }, crate::metal::queue::token_finished);
        if !holds {
            return Vec::new();
        }
        slots.counts.back += over.len() as u64;
        over
    }

    extern "system" fn take_back(slot: u64) -> u64 {
        let (over, line) = with(|slots, now| {
            slots.returned(slot, now);
            (ready(slots, now, LIMIT), due(slots))
        });
        let answer = if holds() {
            send_back(over);
            0
        } else {
            push(slot)
        };
        say(line);
        answer
    }

    /// # Safety
    /// `out` is the title's place for a slot's address.
    unsafe extern "system" fn give(out: *mut u64) -> u64 {
        send_back(with(|slots, now| ready(slots, now, LIMIT)));
        // SAFETY: the title's function with its own argument.
        let ask = || unsafe {
            let give: unsafe extern "system" fn(*mut u64) -> u64 = std::mem::transmute(GIVE_WAS.load(Acquire));
            let answer = give(out);
            (answer, out.read_unaligned())
        };
        let (mut answer, mut slot) = ask();
        if slot == 0 {
            // Nothing in the pool, which no caller looks for: what waits goes back.
            let waiting = with(|slots, now| ready(slots, now, 0));
            if !waiting.is_empty() {
                send_back(waiting);
                (answer, slot) = ask();
            }
        }
        if slot != 0 {
            with(|slots, now| slots.handed(slot, now, crate::metal::queue::token_finished));
        }
        answer
    }

    /// The counts, if half a minute has passed since they were said last.
    fn due(slots: &Slots) -> Option<(Counts, usize)> {
        static SAID: Mutex<Option<Instant>> = Mutex::new(None);
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        let last = said.get_or_insert_with(Instant::now);
        (last.elapsed() >= LINE_EVERY).then(|| {
            *last = Instant::now();
            (slots.counts, slots.queue.len())
        })
    }

    fn say(line: Option<(Counts, usize)>) {
        let Some((c, waiting)) = line else { return };
        let [same, one, two, more] = c.again;
        tracing::info!(
            returned = c.returned,
            requested = c.requested,
            same_frame = same,
            after_1_frame = one,
            after_2_frames = two,
            after_3_or_more = more,
            submissions_unrun = c.unrun,
            sent_back = c.back,
            sent_back_or_forgotten_early = c.early,
            left_empty = LEFT_EMPTY.load(Relaxed),
            waiting,
            most_waiting = c.most,
            "{SWITCH}: view slots returned and handed out again before their wait was over, since the start"
        );
    }

    #[cfg(test)]
    pub(crate) mod tests {
        use super::*;
        use std::sync::{Mutex, MutexGuard};

        /// The clock these tests stop: other tests begin frames meanwhile.
        pub(super) static NOW: Mutex<Option<Now>> = Mutex::new(None);
        /// The module's state is one for all: a test at a time.
        static ALONE: Mutex<()> = Mutex::new(());

        /// Returns are held back while this stands, and the slot it is made for waits.
        pub(crate) struct HeldBack(#[allow(dead_code)] MutexGuard<'static, ()>);
        impl Drop for HeldBack {
            fn drop(&mut self) {
                begin(Mode::Count);
                *SLOTS.lock().unwrap_or_else(|e| e.into_inner()) = Slots::new();
            }
        }
        pub(crate) fn held_back(slot: u64) -> HeldBack {
            let alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
            *SLOTS.lock().unwrap_or_else(|e| e.into_inner()) = Slots::new();
            begin(Mode::Hold);
            with(|slots, now| slots.returned(slot, now));
            HeldBack(alone)
        }

        /// A pool like the title's: last in, first out.
        static POOL: Mutex<Vec<u64>> = Mutex::new(Vec::new());
        /// Calls of the two, for answers that name the call: no register holds such a number by chance.
        static PUSHES: AtomicU64 = AtomicU64::new(0);
        static GIVES: AtomicU64 = AtomicU64::new(0);
        const PUSHED: u64 = 0xA5A5_0001_0000_0000;
        const GAVE: u64 = 0x5A5A_0002_0000_0000;
        extern "system" fn pool_push(slot: u64) -> u64 {
            POOL.lock().unwrap().push(slot);
            PUSHED + PUSHES.fetch_add(1, Relaxed) + 1
        }
        unsafe extern "system" fn pool_give(out: *mut u64) -> u64 {
            // SAFETY: the test's place.
            unsafe { *out = POOL.lock().unwrap().pop().unwrap_or(0) };
            GAVE + GIVES.fetch_add(1, Relaxed) + 1
        }

        /// The caller gets what the title's function answered: the request's, the second one's where it was asked twice,
        /// and the return's; with `1` the return's push has not run, and the answer is 0. (The hooks are called through the
        /// type they have in the title, so that an answer they do not give is found here and not only by the compiler.)
        #[test]
        fn the_callers_get_what_the_titles_functions_answer() {
            let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
            *NOW.lock().unwrap() = Some(Now { frame: 10, sent: 50 });
            TAKE_BACK_WAS.store(pool_push as *const () as usize, Relaxed);
            GIVE_WAS.store(pool_give as *const () as usize, Relaxed);
            // SAFETY: the hooks, with the signatures of the title's functions.
            let (take_back, give) = unsafe {
                (
                    std::mem::transmute::<*const (), extern "system" fn(u64) -> u64>(TAKE_BACK as *const ()),
                    std::mem::transmute::<*const (), unsafe extern "system" fn(*mut u64) -> u64>(GIVE as *const ()),
                )
            };
            let ask = || {
                let (mut out, before) = (7, GIVES.load(Relaxed));
                // SAFETY: a place of this test's.
                let answer = unsafe { give(&mut out) };
                let last = GIVES.load(Relaxed);
                assert_eq!(answer, GAVE + last, "the answer of the last call of it");
                (out, last - before)
            };
            for mode in [Mode::Count, Mode::Hold] {
                *SLOTS.lock().unwrap() = Slots::new();
                *POOL.lock().unwrap() = vec![0x1000];
                begin(mode);
                let before = PUSHES.load(Relaxed);
                let answer = take_back(0x1020);
                let expected = if mode == Mode::Hold { (0, before) } else { (PUSHED + before + 1, before + 1) };
                assert_eq!((answer, PUSHES.load(Relaxed)), expected, "{mode:?}");
                assert_eq!(ask().1, 1, "{mode:?}: the pool has one");
                let twice = if mode == Mode::Hold { 2 } else { 1 };
                assert_eq!(ask(), (0x1000 + 0x20 * u64::from(mode == Mode::Hold), twice), "{mode:?}: with none left what waits goes back, and it is asked again");
                assert_eq!(ask(), (0, 1), "{mode:?}: nothing waits, nothing is left");
            }
            begin(Mode::Count);
            *SLOTS.lock().unwrap() = Slots::new();
            *NOW.lock().unwrap() = None;
        }

        /// With `count` a slot is handed out again at once, and counted; with `1` another is, and one that waits only
        /// where the pool has no other.
        #[test]
        fn a_returned_slot_is_held_back() {
            let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
            *NOW.lock().unwrap() = Some(Now { frame: 10, sent: 50 });
            TAKE_BACK_WAS.store(pool_push as *const () as usize, Relaxed);
            GIVE_WAS.store(pool_give as *const () as usize, Relaxed);
            let ask = || {
                let mut out = 7;
                // SAFETY: a place of this test's.
                unsafe { GIVE(&mut out) };
                out
            };
            for (mode, second) in [(Mode::Count, 0x1020), (Mode::Hold, 0x1000)] {
                *SLOTS.lock().unwrap() = Slots::new();
                *POOL.lock().unwrap() = vec![0x1000];
                begin(mode);
                TAKE_BACK(0x1020);
                assert_eq!(ask(), second, "{mode:?}");
                let (again, early) = {
                    let slots = SLOTS.lock().unwrap();
                    (slots.counts.again.iter().sum::<u64>(), slots.counts.early)
                };
                assert_eq!((again, early), (u64::from(mode == Mode::Count), 0), "{mode:?}");
                assert_eq!(ask(), 0x1000 + 0x1020 - second, "{mode:?}: the pool's last, or the one that waited");
                assert_eq!(ask(), 0, "{mode:?}: none is left");
                assert_eq!(SLOTS.lock().unwrap().counts.early, u64::from(mode == Mode::Hold), "{mode:?}");
            }
            begin(Mode::Count);
            *SLOTS.lock().unwrap() = Slots::new();
            *NOW.lock().unwrap() = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(frame: u64, sent: u64) -> Now {
        Now { frame, sent }
    }

    #[test]
    fn the_switch_counts_or_holds() {
        assert_eq!((wanted(None), wanted(Some("0")), wanted(Some(""))), (None, None, None));
        assert_eq!((wanted(Some(" count")), wanted(Some("1"))), (Some(Ok(Mode::Count)), Some(Ok(Mode::Hold))));
        assert!(wanted(Some("hold")).unwrap().is_err());
    }

    /// Three frames, then the submissions sent by the third's beginning.
    #[test]
    fn a_slots_wait_ends_after_its_frames_and_submissions() {
        let mut s = Slots::new();
        s.returned(0xA0, at(10, 50));
        s.returned(0xB0, at(11, 52));
        assert!(s.over(at(12, 90), usize::MAX, |_| true).is_empty(), "two frames");
        assert!(s.over(at(13, 60), usize::MAX, |n| n < 60).is_empty(), "submission 60 has not run");
        assert!(s.over(at(13, 70), usize::MAX, |n| n < 60).is_empty(), "a later one is not waited for, 60 is");
        assert_eq!(s.over(at(13, 70), usize::MAX, |n| n <= 60), [0xA0]);
        assert_eq!(s.over(at(14, 71), usize::MAX, |_| true), [0xB0]);
        assert_eq!((s.stamped, s.queue.len(), s.counts.early), (0, 0, 0));
        assert!(s.waits.as_ref().unwrap().is_empty());
    }

    #[test]
    fn beyond_the_limit_the_oldest_go_early() {
        let mut s = Slots::new();
        for slot in 1..=5 {
            s.returned(slot, at(10, 50));
        }
        assert_eq!(s.over(at(10, 50), 3, |_| false), [1, 2]);
        assert_eq!((s.counts.early, s.queue.len(), s.counts.most), (2, 3, 5));
        assert_eq!(s.over(at(13, 50), 3, |_| true), [3, 4, 5]);
        assert_eq!(s.counts.early, 2, "their wait was over");
    }

    #[test]
    fn a_slot_handed_out_during_its_wait_is_counted_once() {
        let mut s = Slots::new();
        s.returned(0xA0, at(10, 50));
        s.returned(0xB0, at(10, 51));
        s.handed(0xB0, at(10, 51), |n| n <= 50);
        s.handed(0xC0, at(10, 51), |_| false);
        assert_eq!((s.counts.again, s.counts.unrun), ([1, 0, 0, 0], 1), "0xC0 was not waiting");
        // Returned again: the later return counts, and the older entry's end does not forget it.
        s.returned(0xB0, at(12, 53));
        assert_eq!(s.over(at(13, 54), usize::MAX, |_| true), [0xA0, 0xB0]);
        s.handed(0xB0, at(14, 55), |_| true);
        assert_eq!((s.counts.again, s.counts.unrun), ([1, 0, 1, 0], 1));
        s.handed(0xB0, at(14, 55), |_| true);
        assert_eq!(s.counts.again, [1, 0, 1, 0]);
        assert_eq!(s.over(at(15, 56), usize::MAX, |_| true), [0xB0]);
        // Three frames on, with a submission left: still during its wait.
        s.returned(0xD0, at(20, 60));
        assert!(s.over(at(25, 70), usize::MAX, |n| n < 70).is_empty());
        s.handed(0xD0, at(25, 70), |n| n < 70);
        assert_eq!((s.counts.again, s.counts.unrun, s.counts.requested), ([1, 0, 1, 1], 1, 5));
    }
}
