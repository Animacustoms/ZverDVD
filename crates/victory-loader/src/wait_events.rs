//! mac: `VICTORY_WAIT_EVENTS=1` (off by default; build 1.0.2.1): the title's wait events and table locks do not run out.
//!
//! The title keeps 40 events its batches of jobs wait on, and 16 locks, one for each of its shared tables. The free ones
//! are the set bits of a word, one word for each kind. What takes one has two faults:
//!
//! - It clears the bit of the place it took with a mask rotated in 32 bits and widened with its sign. For place 31 the
//!   upper half of that mask is 0, and places 32 to 39 go with it, for the rest of the run.
//! - It does not look whether a place is free. With none, it hands out place 64: past the end, memory of another kind. A
//!   wait there is a wait on no event, and giving it back frees place 0, which somebody else holds.
//!
//! With the switch the two functions of each kind that take and give are ours. A place is taken by its own bit alone, and
//! with none free there is one of ours, made when it is needed and kept for the next time. Waiting for a place to come back
//! is no way: an event is held by a batch that may be waiting for a job which begins a batch of its own, and a lock for as
//! long as its table lives. A lock of ours is a copy of the title's first one as that is handed out for the first time.
//!
//! No mutex is taken on the usual way: one atomic step on the title's own word, as before. [`Pool::own`] is taken only with
//! all places in use, or for a place that is not the title's, and nothing is called with it held.
//!
//! Lines: at start whether it is in place; one when the title's own code would have lost places 32 to 39, and one when one
//! of ours is made (the 1st, 2nd, 4th, 8th time and so on). Neither: the case did not arise.
//!
//! After larp (e87c0bd6, `apps/larp/src/wait_events.rs`, GPL-3.0-or-later), changed: off by default, the lost places
//! counted, all four functions or none, no bytes of the build stored.

use std::sync::atomic::{AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_WAIT_EVENTS";

/// The four functions, whole, and the title's set-up of both words (40 bits set in the first, 16 in the second).
pub(crate) const KNOWN: [Known; 5] = [
    (EVENT_GIVE, 0x1F, 0x1D0F_8259_0675_A75F),
    (EVENT_TAKE, 0x30, 0xEF36_C9A9_4FD7_0874),
    (LOCK_GIVE, 0x25, 0x72F6_2CAC_8B61_B570),
    (LOCK_TAKE, 0x37, 0xCCFD_5ED6_4F72_9824),
    (0x1CD_7B0E, 0x37, 0x0854_02E3_26DA_E20F),
];
const EVENT_TAKE: usize = 0x55D_43A0;
const EVENT_GIVE: usize = 0x503_0CD0;
const LOCK_TAKE: usize = 0xAD_5DB0;
const LOCK_GIVE: usize = 0x44_8320;

/// Where the title keeps places of one kind, from the image's start.
struct Places {
    /// The word of free places.
    mask: usize,
    first: usize,
    stride: usize,
    count: usize,
}

const EVENTS: Places = Places { mask: 0x9FE_5F00, first: 0x9FE_5BC0, stride: 8, count: 40 };
const LOCKS: Places = Places { mask: 0x9FE_5F08, first: 0x9FE_5D00, stride: 32, count: 16 };

/// One of ours: as large and as aligned as the larger of the title's.
#[repr(C, align(32))]
struct Own([AtomicU64; 4]);

/// What a new one of ours holds.
#[derive(Clone, Copy)]
enum Fresh {
    /// An event of its own, made by this, its handle in the first word; none where the system makes none.
    Event(fn() -> Option<u64>),
    /// The words of the title's lock at its first hand-out.
    Lock,
}

/// The places of one kind.
struct Pool {
    what: &'static str,
    /// Addresses.
    mask: usize,
    first: usize,
    stride: usize,
    count: usize,
    fresh: Fresh,
    /// [`Fresh::Lock`]'s words.
    lock: OnceLock<[u64; 4]>,
    /// Addresses of ours: every one made, never let go; and those free.
    own: Mutex<(Vec<usize>, Vec<usize>)>,
    /// Takes of place 31 with a place behind it free, which the title's own code would have lost.
    kept: AtomicU64,
}

impl Pool {
    /// # Safety
    /// For an image at `base`, `mask` is an aligned word that stays mapped and that only this pool and the title's set-up
    /// touch, and `first` is the first of `count` places `stride` bytes apart, 32 bytes readable at each for a lock.
    unsafe fn new(what: &'static str, base: usize, places: &Places, fresh: Fresh) -> Self {
        Self {
            what,
            mask: base + places.mask,
            first: base + places.first,
            stride: places.stride,
            count: places.count,
            fresh,
            lock: OnceLock::new(),
            own: Mutex::default(),
            kept: AtomicU64::new(0),
        }
    }

    fn mask(&self) -> &AtomicU64 {
        // SAFETY: by `new`'s promises.
        unsafe { &*(self.mask as *const AtomicU64) }
    }

    /// The bits that are places.
    fn places(&self) -> u64 {
        u64::MAX >> (64 - self.count)
    }

    fn own(&self) -> MutexGuard<'_, (Vec<usize>, Vec<usize>)> {
        self.own.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The address of a place nobody else has.
    fn take(&self) -> usize {
        loop {
            if let Some(at) = self.take_titles() {
                return at;
            }
            if let Some(at) = self.take_own() {
                return at;
            }
            // The system makes no event: only a place given back helps.
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// One of the title's, if any is free.
    fn take_titles(&self) -> Option<usize> {
        // Acquire: what the giver of the place wrote is seen by its taker.
        let free = self.mask().fetch_update(Acquire, Relaxed, |word| {
            let free = word & self.places();
            (free != 0).then(|| word ^ (free & free.wrapping_neg()))
        });
        let free = free.ok()? & self.places();
        let place = free.trailing_zeros() as usize;
        let at = self.first + place * self.stride;
        if place == 31 && free >> 32 != 0 {
            let times = self.kept.fetch_add(1, Relaxed) + 1;
            if times.is_power_of_two() {
                tracing::info!(times, places = (free >> 32).count_ones(), "{SWITCH}: {}: place 31 taken, the free ones behind it are kept; the title's own code loses them (times: since the start)", self.what);
            }
        }
        if matches!(self.fresh, Fresh::Lock) {
            // SAFETY: a place of the title's, this thread's alone now that its bit is.
            self.lock.get_or_init(|| unsafe { (at as *const [u64; 4]).read() });
        }
        Some(at)
    }

    /// One of ours, an old one if any is free.
    fn take_own(&self) -> Option<usize> {
        let free = self.own().1.pop();
        if free.is_some() {
            return free;
        }
        let words = match self.fresh {
            Fresh::Event(make) => [make()?, 0, 0, 0],
            Fresh::Lock => *self.lock.get()?,
        };
        let at = std::ptr::from_ref(Box::leak(Box::new(Own(words.map(AtomicU64::new))))) as usize;
        let made = {
            let mut own = self.own();
            own.0.push(at);
            own.0.len()
        };
        if made.is_power_of_two() {
            tracing::warn!(made, "{SWITCH}: {}: all {} of the title's are in use, one more made (made: since the start)", self.what, self.count);
        }
        Some(at)
    }

    /// What the title's function leaves its caller for the place at `at`: the place's bit, its number counted in 32 bits
    /// and taken modulo 64. For one of ours that bit means nothing, there as here.
    fn answer(&self, at: usize) -> u64 {
        1 << (((at as u32).wrapping_sub(self.first as u32) / self.stride as u32) & 63)
    }

    /// The place at `at` is free again; what the title's function answers ([`Pool::answer`]).
    fn give(&self, at: usize) -> u64 {
        let offset = at.wrapping_sub(self.first);
        if offset < self.count * self.stride {
            // Release: with `take_titles`.
            self.mask().fetch_or(1 << (offset / self.stride), Release);
            return self.answer(at);
        }
        let known = {
            let mut own = self.own();
            let known = own.0.contains(&at) && !own.1.contains(&at);
            if known {
                own.1.push(at);
            }
            known
        };
        if !known {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("{SWITCH}: {}: {at:#x} is given back and is none of them, or was already (said once)", self.what));
        }
        self.answer(at)
    }
}

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::OnceLock;

    use windows_sys::Win32::System::Threading::CreateEventW;

    use super::{EVENT_GIVE, EVENT_TAKE, EVENTS, Fresh, KNOWN, LOCK_GIVE, LOCK_TAKE, LOCKS, Pool};
    use crate::detour::{patch, replace};
    use crate::more_guards::{bytes, holds};

    static EVENT_POOL: OnceLock<Pool> = OnceLock::new();
    static LOCK_POOL: OnceLock<Pool> = OnceLock::new();
    const SET: &str = "set before the functions are replaced";

    /// An event as the title's: it goes down again by the wait that it ends.
    pub(super) fn event() -> Option<u64> {
        // SAFETY: an unnamed event with the default security.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        (!event.is_null()).then_some(event as u64)
    }

    extern "system" fn take_event() -> usize {
        EVENT_POOL.get().expect(SET).take()
    }
    extern "system" fn give_event(at: usize) -> u64 {
        EVENT_POOL.get().expect(SET).give(at)
    }
    extern "system" fn take_lock() -> usize {
        LOCK_POOL.get().expect(SET).take()
    }
    extern "system" fn give_lock(at: usize) -> u64 {
        LOCK_POOL.get().expect(SET).give(at)
    }

    /// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        if value.map(str::trim) != Some("1") {
            return None;
        }
        // SAFETY: the caller's promise.
        if let Err(why) = unsafe { holds(&KNOWN, base, size) } {
            return Some(format!("not applied: {why}"));
        }
        if LOCKS.mask + 8 > size {
            return Some("not applied: the places are outside the image".into());
        }
        // SAFETY: the words and places of this image, which only the functions compared touch.
        unsafe {
            let _ = EVENT_POOL.set(Pool::new("wait events", base, &EVENTS, Fresh::Event(event)));
            let _ = LOCK_POOL.set(Pool::new("table locks", base, &LOCKS, Fresh::Lock));
        }
        let functions = [
            (EVENT_GIVE, give_event as *const () as usize),
            (EVENT_TAKE, take_event as *const () as usize),
            (LOCK_GIVE, give_lock as *const () as usize),
            (LOCK_TAKE, take_lock as *const () as usize),
        ];
        let mut placed: Vec<(usize, [u8; ENTRY])> = Vec::new();
        for (rva, hook) in functions {
            let at = base + rva;
            // SAFETY: whole functions just compared, each longer than its first instruction, and of the hooks' signatures.
            let entry = unsafe { bytes::<ENTRY>(at) };
            // SAFETY: as above.
            let Err(why) = (unsafe { replace(at, &entry, hook) }) else {
                placed.push((at, entry));
                continue;
            };
            // Those replaced already are put back, the last first: with a taking one of ours the title's giving back would
            // get addresses it does not know.
            while let Some(&(at, was)) = placed.last() {
                // SAFETY: mapped code; the bytes that stood there, on this thread before the title's run.
                if let Err(undo) = unsafe { patch(at, &bytes::<ENTRY>(at), &was) } {
                    let stay: Vec<String> = placed.iter().map(|(at, _)| format!("title+{:#x}", at - base)).collect();
                    return Some(format!("only in part: title+{rva:#x}: {why}; {} stay replaced: {undo}", stay.join(", ")));
                }
                placed.pop();
            }
            return Some(format!("not applied: title+{rva:#x}: {why}"));
        }
        Some("on: with the title's 40 wait events or 16 table locks in use there are more".into())
    }

    /// The first instruction of each function, which reads or names an address of the image.
    pub(super) const ENTRY: usize = 7;
}

/// What the functions' own operands name, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    crate::more_guards::same(&KNOWN, code);
    // The operand at `at`, of an instruction that ends at `end`, both from the function's start.
    let names = |function: usize, at: usize, end: usize| {
        let d = i32::from_le_bytes(code(function + at, 4).try_into().unwrap());
        (function + end).wrapping_add_signed(d as isize)
    };
    // The word, read; the first place's address, which for the locks is 0x140 further on.
    assert_eq!((names(EVENT_TAKE, 3, 7), names(EVENT_TAKE, 39, 43)), (EVENTS.mask, EVENTS.first));
    assert_eq!((names(LOCK_TAKE, 3, 7), names(LOCK_TAKE, 42, 46) + 0x140), (LOCKS.mask, LOCKS.first));
    // The first place's address; the word, written.
    assert_eq!((names(EVENT_GIVE, 3, 7), names(EVENT_GIVE, 26, 30)), (EVENTS.first, EVENTS.mask));
    assert_eq!((names(LOCK_GIVE, 3, 7) + 0x140, names(LOCK_GIVE, 32, 36)), (LOCKS.first, LOCKS.mask));
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// Memory laid out as the title's: the word at 0, the places from 64 on, all free, each word of them another number.
    fn pool(count: usize, stride: usize, fresh: Fresh) -> (Pool, usize) {
        let own = |i: usize| Own(std::array::from_fn(|w| AtomicU64::new((i * 4 + w) as u64)));
        let memory: &'static [Own] = Vec::leak((0..64).map(own).collect());
        let base = memory.as_ptr() as usize;
        memory[0].0[0].store(u64::MAX >> (64 - count), Relaxed);
        // SAFETY: the memory above.
        (unsafe { Pool::new("test", base, &Places { mask: 0, first: 64, stride, count }, fresh) }, base + 64)
    }

    /// Numbers in place of handles, each another.
    fn number() -> Option<u64> {
        static NEXT: AtomicU64 = AtomicU64::new(1000);
        Some(NEXT.fetch_add(1, Relaxed))
    }

    /// The word after the title's own taking of a place: its mask, rotated in 32 bits and widened with its sign.
    fn titles_own(free: u64) -> u64 {
        free & (-2i32).rotate_left(free.trailing_zeros() % 32) as i64 as u64
    }

    #[test]
    fn the_places_end_where_the_next_ones_begin() {
        assert_eq!(EVENTS.first + EVENTS.count * EVENTS.stride, LOCKS.first);
        assert_eq!(LOCKS.first + LOCKS.count * LOCKS.stride, EVENTS.mask);
        assert_eq!(EVENTS.mask + 8, LOCKS.mask);
    }

    #[test]
    fn place_31_does_not_take_the_eight_behind_it() {
        assert_eq!(titles_own(0xFF_8000_0000), 0, "the title's arithmetic, for contrast");
        assert_eq!(titles_own(0xFF_C000_0000), 0xFF_8000_0000);
        let (pool, first) = pool(40, 8, Fresh::Event(number));
        for place in 0..40 {
            assert_eq!(pool.take(), first + place * 8);
        }
        assert_eq!((pool.mask().load(Relaxed), pool.kept.load(Relaxed)), (0, 1));
        pool.give(first + 35 * 8);
        pool.give(first + 31 * 8);
        assert_eq!(pool.mask().load(Relaxed), 1 << 35 | 1 << 31);
        assert_eq!((pool.take(), pool.take()), (first + 31 * 8, first + 35 * 8));
        // Place 31 with nothing free behind it: nothing would have been lost.
        pool.give(first + 31 * 8);
        assert_eq!((pool.take(), pool.kept.load(Relaxed)), (first + 31 * 8, 2));
    }

    /// The title's two functions leave the bit of the place given back.
    #[test]
    fn who_gives_a_place_back_gets_its_bit() {
        for (count, stride) in [(40, 8), (16, 32)] {
            let (pool, first) = pool(count, stride, Fresh::Event(number));
            let title: Vec<usize> = (0..count).map(|_| pool.take()).collect();
            let ours = pool.take();
            for (place, at) in title.into_iter().enumerate() {
                assert_eq!(pool.give(at), 1 << place);
            }
            assert_eq!(pool.mask().load(Relaxed), pool.places());
            // Ours, and one that is none: a bit by the same count, and no place of the title's comes free.
            assert_eq!(pool.take(), first);
            assert_eq!(pool.give(ours).count_ones(), 1);
            assert_eq!((pool.give(first + 64 * stride), pool.give(first - stride)), (1, 1 << 63));
            assert_eq!(pool.mask().load(Relaxed), pool.places() - 1);
        }
    }

    #[test]
    fn past_the_last_place_there_are_more_and_none_frees_the_titles() {
        let (pool, first) = pool(40, 8, Fresh::Event(number));
        let title: HashSet<usize> = (0..40).map(|_| pool.take()).collect();
        let more = [pool.take(), pool.take()];
        assert!(more[0] != more[1] && more.iter().all(|at| !title.contains(at)));
        // SAFETY: two of ours.
        let handles = more.map(|at| unsafe { (at as *const u64).read() });
        assert!(handles[0] >= 1000 && handles[1] >= 1000 && handles[0] != handles[1]);
        pool.give(more[0]);
        pool.give(more[0]);
        assert_eq!(pool.mask().load(Relaxed), 0, "nobody's place 0");
        assert_eq!(pool.take(), more[0]);
        assert_ne!(pool.take(), more[0], "given back twice, there once");
        // What the title's own code hands out at an empty word.
        pool.give(first + 64 * 8);
        assert_eq!(pool.mask().load(Relaxed), 0);
        assert_ne!(pool.take(), first + 64 * 8, "none of them, so not handed out");
        // One of the title's given back comes before any of ours.
        pool.give(more[1]);
        pool.give(first + 5 * 8);
        assert_eq!((pool.take(), pool.take()), (first + 5 * 8, more[1]));
    }

    #[test]
    fn a_lock_of_ours_starts_as_the_titles_first_did() {
        let (pool, first) = pool(16, 32, Fresh::Lock);
        // SAFETY: a place of the test's or one of ours.
        let words = |at: usize| unsafe { (at as *const [u64; 4]).read() };
        let fresh = words(first);
        // Bits that are no place are not taken and stay.
        pool.mask().store(u64::MAX, Relaxed);
        assert_eq!(pool.take(), first);
        // SAFETY: as above; its holder changes it.
        unsafe { (first as *mut u64).write(77) };
        for place in 1..16 {
            assert_eq!(pool.take(), first + place * 32);
        }
        let ours = pool.take();
        assert_eq!((ours % 32, words(ours)), (0, fresh));
        assert_eq!(pool.mask().load(Relaxed), u64::MAX << 16);
    }

    #[test]
    fn with_no_event_to_be_had_a_take_waits_for_one_given_back() {
        let (pool, first) = pool(1, 8, Fresh::Event(|| None));
        assert_eq!(pool.take(), first);
        std::thread::scope(|s| {
            let taker = s.spawn(|| pool.take());
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(!taker.is_finished(), "something was handed out twice");
            pool.give(first);
            assert_eq!(taker.join().unwrap(), first);
        });
    }

    #[test]
    fn no_two_threads_hold_the_same_place() {
        let (pool, _) = pool(3, 8, Fresh::Event(number));
        let held = Mutex::new(HashSet::new());
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..2000 {
                        let at = pool.take();
                        assert!(held.lock().unwrap().insert(at), "{at:#x} twice");
                        assert!(held.lock().unwrap().remove(&at));
                        pool.give(at);
                    }
                });
            }
        });
        assert_eq!(pool.mask().load(Relaxed), 0b111);
        assert!(pool.own().0.len() <= 8, "no more than are held at once");
    }

    /// Under Wine: an event of ours works as one of the title's.
    #[cfg(windows)]
    #[test]
    fn an_event_of_ours_ends_one_wait() {
        use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{SetEvent, WaitForSingleObject};
        let event = hook::event().expect("an event") as *mut core::ffi::c_void;
        // SAFETY: the event above.
        unsafe {
            assert_eq!(WaitForSingleObject(event, 0), WAIT_TIMEOUT);
            assert_ne!(SetEvent(event), 0);
            assert_eq!((WaitForSingleObject(event, 0), WaitForSingleObject(event, 0)), (WAIT_OBJECT_0, WAIT_TIMEOUT));
        }
    }
}
