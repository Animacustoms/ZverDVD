//! mac: `VICTORY_SLOT_CACHE=1|check` (off by default; needs
//! `VICTORY_SLOT_DIRECT=1` and `VICTORY_VIEW_INLINE=all`): the record of a
//! placed buffer view also says which wrap its memory lies in.
//!
//! A record takes 12 of its slot's 32 bytes, and the title copies all 32.
//! When a view is made, the other 20 get the wrap's ticket
//! (`crate::metal::memory::tickets`), its id and the view's offset in it.
//! A slot made from a copy then asks the ticket, not the wraps. What it
//! says is taken only while that very wrap is there, was used before, and
//! holds all the view's bytes at that offset, the address being the
//! record's own; anything else is looked up as without the switch. So
//! bytes that are stale, torn or somebody else's cost a lookup, and never
//! give another place than the lookup's.
//!
//! `=check`: every such slot is looked up as without the switch and made
//! so; what the bytes say is only compared, and whether they are what was
//! written with the record is told (the first few that are not, whole).
//!
//! With `VICTORY_METAL_AB=slot_cache` the bytes are used in half B alone,
//! and with `=check` one slot in [`ONE_IN`] of either half is compared (and
//! made by the lookup): one run gives the check and the price. The bytes
//! are written in both halves: the halves do not show that cost, the line
//! does. The line comes with the frame summary.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Instant;

use super::direct;
use crate::descriptor::{View, inline};
use crate::metal::memory::{self, Place, tickets};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mode {
    check: bool,
    halves: bool,
}

/// Of a thread's slots one in this many is compared (with halves), and one timed.
const ONE_IN: u32 = 64;

fn mode_of(value: Option<&str>, ab: Option<&str>) -> Option<Mode> {
    let halves = ab.is_some_and(|ab| ab.trim() == "slot_cache");
    match value.map(str::trim) {
        Some("1") => Some(Mode { check: false, halves }),
        Some("check") => Some(Mode { check: true, halves }),
        _ => None,
    }
}

/// Tests set the mode for the process (0: the environment's; 1: on, 2: check).
pub(super) static TEST_MODE: AtomicU8 = AtomicU8::new(0);

pub(super) fn mode() -> Option<Mode> {
    if cfg!(test) {
        match TEST_MODE.load(Ordering::Relaxed) {
            0 => {}
            n => return Some(Mode { check: n == 2, halves: false }),
        }
    }
    static MODE: OnceLock<Option<Mode>> = OnceLock::new();
    *MODE.get_or_init(|| {
        let ab = std::env::var("VICTORY_METAL_AB").ok();
        let mode = mode_of(std::env::var("VICTORY_SLOT_CACHE").ok().as_deref(), ab.as_deref());
        if mode.is_none() {
            if ab.is_some_and(|ab| ab.trim() == "slot_cache") {
                tracing::warn!("VICTORY_METAL_AB=slot_cache does nothing: its switch (VICTORY_SLOT_CACHE=1 or check) is off");
            }
            return None;
        }
        if direct::mode() == direct::Mode::Off || crate::mac_switches::view_inline() != crate::mac_switches::ViewInline::All {
            tracing::warn!("VICTORY_SLOT_CACHE does nothing without VICTORY_SLOT_DIRECT=1 and VICTORY_VIEW_INLINE=all");
            return None;
        }
        tracing::info!(?mode, "VICTORY_SLOT_CACHE: records of placed buffer views name their wrap (the \"wraps named in records\" line)");
        mode
    })
}

pub(crate) fn on() -> bool {
    mode().is_some()
}

/// What is counted, since the last line.
#[derive(Clone, Copy)]
enum C {
    /// Records written with a wrap; with none, for no wrap held the view, or
    /// it had no ticket; one in [`ONE_IN`] timed: how many, ns.
    Named,
    Unnamed,
    Ticketless,
    NamedTimed,
    NamedNs,
    /// Slots given by the bytes; looked up all the same: when the view was
    /// recorded there was no wrap, or it had no ticket; the wrap went, was
    /// not used yet, is not where the view is.
    Given,
    NoWrap,
    NoTicket,
    Gone,
    Unused,
    Elsewhere,
    /// The check: compared, the bytes gave a place, another than the lookup's;
    /// the bytes are not those written with the record, and changed while read.
    Compared,
    Told,
    Wrong,
    Foreign,
    Torn,
    /// Timed slots, how many and ns: looked up, by the bytes (what they did not give looked up).
    LookedTimed,
    LookedNs,
    AskedTimed,
    AskedNs,
}
const COUNTS: usize = C::AskedNs as usize + 1;
static SAID: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    /// This thread's counts not poured out yet, and how many slots and records it has seen.
    static OWN: std::cell::Cell<[u64; COUNTS]> = const { std::cell::Cell::new([0; COUNTS]) };
    static SEEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static WRITTEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn count(what: C, n: u64) {
    OWN.with(|own| {
        let mut counts = own.get();
        counts[what as usize] += n;
        own.set(counts);
    });
}

/// The thread's counts go into the shared ones: at the end of a hold of `BUILDING`, and every [`ONE_IN`] records.
pub(super) fn pour() {
    if !on() {
        return;
    }
    for (shared, n) in SAID.iter().zip(OWN.replace([0; COUNTS])) {
        if n != 0 {
            shared.fetch_add(n, Ordering::Relaxed);
        }
    }
}

fn turn(of: &'static std::thread::LocalKey<std::cell::Cell<u32>>) -> u32 {
    let n = of.get();
    of.set(n.wrapping_add(1));
    n % ONE_IN
}

/// The 20 bytes: a mark made of the record and the rest, the ticket, the
/// wrap's id (0: none, and the ticket says why: [`NO_TICKET`]), the offset.
type Bytes = [u32; 5];

/// In place of a ticket: there was a wrap, and it had none.
const NO_TICKET: u32 = 1;

fn bytes([i, generation]: [u32; 2], (ticket, wrap_id, offset): (u32, u32, u64)) -> Bytes {
    let rest = [ticket, wrap_id, offset as u32, (offset >> 32) as u32];
    let mark = [i, generation].iter().chain(&rest).fold(0x5107_cace_u32, |h, w| (h ^ w).wrapping_mul(0x9e37_79b1).rotate_left(13));
    [mark, rest[0], rest[1], rest[2], rest[3]]
}

/// The record `i`, `generation` of `view` was just written at `handle`, a
/// slot of a view heap: its other bytes, if it is a placed buffer view that
/// goes the direct way.
pub(crate) fn recorded(handle: u64, i: u32, generation: u32, view: &View) {
    if !on() || !matches!(view, View::Placed(_, resource, _) if resource[0] == 1) {
        return;
    }
    let turn = turn(&WRITTEN);
    let began = (turn == 0).then(Instant::now);
    let Some((base, number)) = inline::placed(i, generation) else { return };
    let Some((offset, size)) = direct::range(number) else { return };
    let (said, what) = match tickets::find(base + offset, size) {
        Ok(found) => (found, C::Named),
        Err(tickets::Without::Wrap) => ((0, 0, 0), C::Unnamed),
        Err(tickets::Without::Ticket) => ((NO_TICKET, 0, 0), C::Ticketless),
    };
    // SAFETY: the handle is a slot of a view heap, 32 bytes; its record takes the first 12.
    unsafe { ((handle + 12) as *mut Bytes).write_unaligned(bytes([i, generation], said)) };
    count(what, 1);
    if let Some(began) = began {
        count(C::NamedTimed, 1);
        count(C::NamedNs, began.elapsed().as_nanos() as u64);
        pour();
    }
}

/// `memory::translate` for the `size` bytes at `va`, of the placed buffer
/// view recorded as `record` in the title's slot at `at`. `BUILDING` is held
/// shared.
pub(super) fn translate(at: u64, record: [u32; 2], va: u64, size: u64) -> Option<Place> {
    let Some(mode) = mode().filter(|_| at != 0) else { return memory::translate(va, size) };
    let turn = turn(&SEEN);
    if mode.check && (!mode.halves || turn == 0) {
        return compared(at, record, va, size);
    }
    let began = (turn == ONE_IN / 2).then(Instant::now);
    let asked = !mode.halves || crate::frame::half_b(crate::frame::current());
    let place = if asked { given(at, va, size) } else { None }.or_else(|| memory::translate(va, size));
    if let Some(began) = began {
        let (timed, ns) = if asked { (C::AskedTimed, C::AskedNs) } else { (C::LookedTimed, C::LookedNs) };
        count(timed, 1);
        count(ns, began.elapsed().as_nanos() as u64);
    }
    place
}

fn read(at: u64) -> Bytes {
    // SAFETY: the caller's slot of a view heap, mapped, 32 bytes.
    unsafe { ((at + 12) as *const Bytes).read_unaligned() }
}

fn look([_, ticket, wrap_id, low, high]: Bytes, va: u64, size: u64) -> Result<Place, C> {
    if wrap_id == 0 {
        return Err(if ticket == NO_TICKET { C::NoTicket } else { C::NoWrap });
    }
    tickets::place(ticket, wrap_id, u64::from(low) | u64::from(high) << 32, va, size).map_err(|no| match no {
        tickets::No::Gone => C::Gone,
        tickets::No::Unused => C::Unused,
        tickets::No::Elsewhere => C::Elsewhere,
    })
}

/// The place the slot's bytes give, its wrap pinned as the lookup pins it.
fn given(at: u64, va: u64, size: u64) -> Option<Place> {
    match look(read(at), va, size) {
        Ok(place) => {
            memory::pin(place.handle);
            count(C::Given, 1);
            Some(place)
        }
        Err(why) => {
            count(why, 1);
            None
        }
    }
}

/// The check: the lookup's place, and the bytes' against it.
fn compared(at: u64, record: [u32; 2], va: u64, size: u64) -> Option<Place> {
    // (Read before the lookup, asked after it: a wrap that goes meanwhile is gone for the bytes, not wrong.)
    let found = read(at);
    let place = memory::translate(va, size);
    count(C::Compared, 1);
    let whole = |b: Bytes| b == bytes(record, (b[1], b[2], u64::from(b[3]) | u64::from(b[4]) << 32));
    static LINES: AtomicU64 = AtomicU64::new(0);
    if !whole(found) {
        // The title's copy may be under way: the slot once more.
        // SAFETY: as in `read`.
        let now = unsafe { (at as *const [u32; 3]).read_unaligned() };
        let again = read(at);
        if now[1..] != record || whole(again) {
            // (Not compared: what is read now may name a wrap that came after the lookup.)
            count(C::Torn, 1);
            return place;
        }
        count(C::Foreign, 1);
        if LINES.fetch_add(1, Ordering::Relaxed) < 16 {
            tracing::warn!(slot = format_args!("{at:#x}"), record = format_args!("{now:08x?}"), bytes = format_args!("{again:08x?}"), "VICTORY_SLOT_CACHE=check: bytes 12 to 31 of a slot are not what was written with its record");
        }
    }
    match look(found, va, size) {
        Ok(told) => {
            count(C::Told, 1);
            if place != Some(told) {
                count(C::Wrong, 1);
                if LINES.fetch_add(1, Ordering::Relaxed) < 16 {
                    tracing::warn!(va = format_args!("{va:#x}"), size, ?told, looked_up = ?place, "VICTORY_SLOT_CACHE=check: a record names another place than the lookup gives");
                }
            }
        }
        Err(why) => count(why, 1),
    }
    place
}

pub(super) fn take() -> [u64; COUNTS] {
    std::array::from_fn(|i| SAID[i].swap(0, Ordering::Relaxed))
}

/// The line for every frame summary, over its `frames` frames; `None` without the switch.
pub(crate) fn line(frames: f64) -> Option<String> {
    mode().map(|mode| text(mode, frames.max(1.0), take()))
}

fn text(mode: Mode, frames: f64, counts: [u64; COUNTS]) -> String {
    let n = |c: C| counts[c as usize];
    let a = |c: C| n(c) as f64 / frames;
    let each = |ns: C, timed: C| if n(timed) == 0 { "none timed".to_string() } else { format!("{:.0} ns of {}", n(ns) as f64 / n(timed) as f64, n(timed)) };
    format!(
        "wraps named in records (VICTORY_SLOT_CACHE={}{}): a frame, records of buffer views written {:.0} with their wrap, {:.0} with none there, {:.0} whose wrap had no ticket ({} each); \
         slots given by their record's bytes {:.0}; not, and looked up: no wrap when written {:.0}, no ticket {:.0}, the wrap went {:.0}, not used yet {:.0}, elsewhere {:.0}; \
         the place of a slot: looked up {}, by the bytes {}; check: {} compared, {} of them told a place, {} another than the lookup's; \
         bytes 12 to 31 not ours {}, changed while read {}; the wraps' table: {}",
        if mode.check { "check" } else { "1" },
        if mode.halves { ", VICTORY_METAL_AB=slot_cache: half B alone" } else { "" },
        a(C::Named),
        a(C::Unnamed),
        a(C::Ticketless),
        each(C::NamedNs, C::NamedTimed),
        a(C::Given),
        a(C::NoWrap),
        a(C::NoTicket),
        a(C::Gone),
        a(C::Unused),
        a(C::Elsewhere),
        each(C::LookedNs, C::LookedTimed),
        each(C::AskedNs, C::AskedTimed),
        n(C::Compared),
        n(C::Told),
        n(C::Wrong),
        n(C::Foreign),
        n(C::Torn),
        tickets::fill(),
    )
}

/// The switch on for the process while this lives, beside no other test that turns it.
#[cfg(test)]
pub(crate) struct TestOn(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

#[cfg(test)]
impl TestOn {
    pub(crate) fn new() -> Self {
        let alone = super::made::RING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        TEST_MODE.store(1, Ordering::Relaxed);
        Self(alone)
    }
}

#[cfg(test)]
impl Drop for TestOn {
    fn drop(&mut self) {
        TEST_MODE.store(0, Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(super) mod tests;
