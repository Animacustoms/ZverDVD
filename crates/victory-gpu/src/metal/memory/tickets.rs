//! mac (`VICTORY_SLOT_CACHE`, `crate::descriptor::metal::slot_cache`): the
//! wraps there are now, by a small number, read without the wraps' lock. A
//! view's record keeps such a number and the wrap's own id; whoever reads
//! it finds the wrap here, or finds that it went.
//!
//! A wrap enters and leaves under the wraps' lock held alone, with
//! [`super::WrapsTable`]: it is out of here before its memory is anyone
//! else's. A wrap's id is never given twice, so a reader that finds the id
//! before and after it read the rest read one wrap's.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering, fence};

use super::{Held, Place, Wrap, wraps_read_counted};

/// Places (64 bytes each), and how many a wrap may take one of ([`tried`]).
/// One that finds them taken has no ticket, and its views are looked up as
/// ever. The title has some 30,000 wraps at a time (drives of 25 December),
/// and had 60,000 to 86,000 before (21 December): 8 MiB.
const PLACES: usize = 1 << 17;
const TRIED: usize = 8;
/// A place being written.
const BUSY: u64 = u64::MAX;
/// In [`Ticket::page`]: the wrap was handed to GPU work and is resident.
const READY: u64 = 1 << 63;

#[derive(Default)]
#[repr(align(64))]
struct Ticket {
    /// The wrap's id; 0: free.
    wrap_id: AtomicU64,
    start: AtomicU64,
    len: AtomicU64,
    handle: AtomicU64,
    base_offset: AtomicU64,
    gpu: AtomicU64,
    /// Its id in the page tables and one (0: none), and [`READY`].
    page: AtomicU64,
}

fn table() -> &'static [Ticket] {
    static TABLE: OnceLock<Box<[Ticket]>> = OnceLock::new();
    TABLE.get_or_init(|| (0..PLACES).map(|_| Ticket::default()).collect())
}

/// Places taken now, and at the most since the start; wraps that found none.
static HELD: AtomicU64 = AtomicU64::new(0);
static MOST: AtomicU64 = AtomicU64::new(0);
static WITHOUT: AtomicU64 = AtomicU64::new(0);

/// How full the table is, for the frame summary's line.
pub(crate) fn fill() -> String {
    let [held, most, without] = [&HELD, &MOST, &WITHOUT].map(|n| n.load(Ordering::Relaxed));
    format!("{held} of {PLACES} places taken, {most} at the most since the start, {without} wraps found none")
}

fn on() -> bool {
    crate::descriptor::metal::slot_cache::on()
}

/// Where the wrap of this id may be: scattered. The ids come in order, and
/// places in order would be one full run of the wraps that stay: when the
/// ids come round to it, none of the new ones would find a place.
fn tried(wrap_id: u64) -> impl Iterator<Item = usize> {
    const SHIFT: u32 = u64::BITS - PLACES.trailing_zeros();
    (0..TRIED as u64).map(move |k| (wrap_id.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(k.wrapping_mul(0xd1b5_4a32_d192_ed03)) >> SHIFT) as usize)
}

fn of(wrap_id: u64) -> Option<usize> {
    tried(wrap_id).find(|&at| table()[at].wrap_id.load(Ordering::Acquire) == wrap_id)
}

/// Wrap `w` entered the wraps at `start`.
pub(super) fn entered(start: usize, w: &Wrap) {
    // (A record has 32 bits for the id.)
    if !on() || w.len == 0 || w.wrap_id == 0 || w.wrap_id >> 32 != 0 {
        return;
    }
    let free = |&at: &usize| table()[at].wrap_id.compare_exchange(0, BUSY, Ordering::Acquire, Ordering::Relaxed).is_ok();
    let Some(at) = tried(w.wrap_id).find(free) else {
        WITHOUT.fetch_add(1, Ordering::Relaxed);
        return;
    };
    MOST.fetch_max(HELD.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
    let t = &table()[at];
    // A reader that sees any of what follows sees, at its second look, that the place is another's.
    fence(Ordering::Release);
    let ready = w.touched.load(Ordering::Acquire) && w.lazy.as_ref().is_none_or(|l| l.resident());
    for (word, value) in [
        (&t.start, start as u64),
        (&t.len, w.len as u64),
        (&t.handle, w.handle),
        (&t.base_offset, w.base_offset as u64),
        (&t.gpu, w.gpu),
        (&t.page, w.id.map_or(0, |id| u64::from(id) + 1) | if ready { READY } else { 0 }),
    ] {
        word.store(value, Ordering::Relaxed);
    }
    t.wrap_id.store(w.wrap_id, Ordering::Release);
}

/// Wrap `wrap_id` leaves the wraps.
pub(super) fn left(wrap_id: u64) {
    if on()
        && wrap_id != 0
        && let Some(at) = of(wrap_id)
    {
        table()[at].wrap_id.store(0, Ordering::Release);
        HELD.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The wrap stays and has no place here, as one that found none.
#[cfg(test)]
pub(crate) fn lose(wrap_id: u64) {
    left(wrap_id);
}

/// Wrap `wrap_id` was handed to GPU work and is resident ([`Wrap::used`],
/// under the wraps' lock: it does not leave meanwhile). Until then what a
/// record keeps of it is not taken: the first use is the lookup's.
pub(super) fn ready(wrap_id: u64) {
    if on()
        && wrap_id != 0
        && let Some(at) = of(wrap_id)
        && table()[at].page.load(Ordering::Relaxed) & READY == 0
    {
        table()[at].page.fetch_or(READY, Ordering::Release);
    }
}

/// Why a ticket gives no place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum No {
    /// The wrap went (or never had it).
    Gone,
    /// The wrap was not handed to GPU work yet.
    Unused,
    /// Not all the bytes are in it, or not at the offset said.
    Elsewhere,
}

/// Where the `len` bytes at `va` are, by ticket `at` of wrap `wrap_id`,
/// `offset` bytes from its start: as the lookup gives it, nothing pinned.
pub(crate) fn place(at: u32, wrap_id: u32, offset: u64, va: u64, len: u64) -> Result<Place, No> {
    let id = u64::from(wrap_id);
    let Some(t) = table().get(at as usize).filter(|t| id != 0 && t.wrap_id.load(Ordering::Acquire) == id) else {
        return Err(No::Gone);
    };
    let [start, bytes, handle, base_offset, gpu, page] =
        [&t.start, &t.len, &t.handle, &t.base_offset, &t.gpu, &t.page].map(|w| w.load(Ordering::Relaxed));
    fence(Ordering::Acquire);
    if t.wrap_id.load(Ordering::Relaxed) != id {
        return Err(No::Gone);
    }
    if va.checked_sub(start) != Some(offset) || offset.checked_add(len.max(1)).is_none_or(|end| end > bytes) {
        return Err(No::Elsewhere);
    }
    if page & READY == 0 {
        return Err(No::Unused);
    }
    Ok(Place {
        handle,
        offset: base_offset + offset,
        wrap_offset: offset,
        gpu: gpu + offset,
        left: (bytes - offset) as usize,
        id: (page & !READY).checked_sub(1).map(|id| id as u32),
        wrap_id: id,
    })
}

thread_local! {
    /// The ticket and wrap id [`find`] gave this thread last.
    static LAST: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Why [`find`] finds none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Without {
    /// No wrap holds all of the bytes.
    Wrap,
    /// One does, and found no place here.
    Ticket,
}

/// The ticket, wrap id and offset of the wrap that holds all the `len`
/// bytes at `va` now. The wrap does not count as handed out for it.
pub(crate) fn find(va: u64, len: u64) -> Result<(u32, u32, u64), Without> {
    let (at, wrap_id) = LAST.get();
    let t = &table()[at as usize];
    if wrap_id != 0 && t.wrap_id.load(Ordering::Acquire) == u64::from(wrap_id) {
        let offset = va.wrapping_sub(t.start.load(Ordering::Relaxed));
        // (`Unused` is a place too: the record may be used later.)
        if matches!(place(at, wrap_id, offset, va, len), Ok(_) | Err(No::Unused)) {
            return Ok((at, wrap_id, offset));
        }
    }
    let map = wraps_read_counted(false);
    let Held { start, len: bytes, wrap_id, .. } = map.holding(va as usize, false).ok_or(Without::Wrap)?;
    let offset = va - start as u64;
    if offset.checked_add(len.max(1)).is_none_or(|end| end > bytes as u64) {
        return Err(Without::Wrap);
    }
    let at = of(wrap_id).ok_or(Without::Ticket)? as u32;
    LAST.set((at, wrap_id as u32));
    Ok((at, wrap_id as u32, offset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// As many wraps that stay as the title has had, their ids in order,
    /// find places, and leave some for the ids that come after, all through
    /// the table.
    #[test]
    fn wraps_that_stay_leave_places_for_those_that_come() {
        for stay in [32_000, 70_000] {
            wraps_stay(stay);
        }
    }

    fn wraps_stay(stay: u64) {
        let mut taken = vec![false; PLACES];
        let mut enter = |id: u64, stays: bool| match tried(id).find(|&at| !taken[at]) {
            Some(at) => {
                taken[at] = stays;
                true
            }
            None => false,
        };
        let without = (1..=stay).filter(|&id| !enter(id, true)).count() as u64;
        assert!(without < stay / 100, "{without} of {stay} that stay found no place");
        let come = 4 * PLACES as u64;
        let without = (stay + 1..=stay + come).filter(|&id| !enter(id, false)).count() as u64;
        assert!(without < come / 50, "{without} of {come} that come beside {stay} found no place");
    }

    /// A wrap whose words are made of its id.
    fn wrap(id: u64) -> Wrap {
        Wrap {
            len: 1 << 16,
            handle: id * 3,
            base_offset: id as usize * 5,
            gpu: id << 20,
            id: Some(id as u32 & 0xffff),
            wrap_id: id,
            owned: false,
            touched: std::sync::atomic::AtomicBool::new(true),
            lazy: None,
        }
    }

    /// Twice as many wraps as the table has places: those that find none are
    /// counted and have no ticket, the others keep theirs, and when all went
    /// a new one finds a place.
    #[test]
    fn a_full_table_leaves_wraps_without_and_breaks_nothing() {
        // (Ids no wrap of the other tests has.)
        const FIRST: u64 = 0x7100_0000;
        let _on = crate::descriptor::metal::slot_cache::TestOn::new();
        let ids = FIRST..FIRST + 2 * PLACES as u64;
        let before = WITHOUT.load(Ordering::Relaxed);
        for id in ids.clone() {
            entered((id as usize) << 16, &wrap(id));
        }
        let gives = |id: u64| of(id).is_some_and(|at| place(at as u32, id as u32, 0, id << 16, 1).is_ok_and(|p| p.wrap_id == id));
        let with = ids.clone().filter(|&id| gives(id)).count();
        assert!(with > PLACES * 9 / 10 && with <= PLACES, "{with} of {PLACES} places given");
        assert_eq!(ids.clone().filter(|&id| of(id).is_some()).count(), with);
        assert!(WITHOUT.load(Ordering::Relaxed) - before >= (2 * PLACES - with) as u64);
        assert!(MOST.load(Ordering::Relaxed) >= with as u64);
        ids.clone().for_each(left);
        assert!(!ids.clone().any(|id| of(id).is_some()));
        let new = ids.end;
        entered((new as usize) << 16, &wrap(new));
        assert!(gives(new), "no place once the others went");
        left(new);
    }

    /// Wraps come and go in the same places while other threads ask for
    /// them: a reader gets one wrap's place whole, or none, never two
    /// wraps' words together; and none of one that has gone.
    #[test]
    fn a_reader_gets_one_wraps_place_whole_or_none() {
        // (Ids no wrap of the other tests has.)
        const FIRST: u64 = 0x7000_0000;
        const WRAPS: u64 = 200_000;
        use crate::descriptor::metal::slot_cache::TestOn;
        let _on = TestOn::new();
        let now = AtomicU64::new(FIRST);
        /// The readers end with the writer, however it ends.
        struct Done<'a>(&'a AtomicBool);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let done = AtomicBool::new(false);
        let given = AtomicU64::new(0);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        let id = now.load(Ordering::Relaxed);
                        for at in tried(id) {
                            let Ok(p) = place(at as u32, id as u32, 0x40, (id << 16) + 0x40, 256) else { continue };
                            let whole = Place {
                                handle: id * 3,
                                offset: id * 5 + 0x40,
                                wrap_offset: 0x40,
                                gpu: (id << 20) + 0x40,
                                left: (1 << 16) - 0x40,
                                id: Some(id as u32 & 0xffff),
                                wrap_id: id,
                            };
                            assert_eq!(p, whole);
                            given.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                });
            }
            let _ends = Done(&done);
            let mut without = 0;
            for id in FIRST..FIRST + WRAPS {
                entered((id as usize) << 16, &wrap(id));
                now.store(id, Ordering::Relaxed);
                // (Other tests' wraps may hold every place this one may take.)
                let Some(at) = of(id).map(|at| at as u32) else {
                    without += 1;
                    continue;
                };
                assert!(place(at, id as u32, 0, id << 16, 1).is_ok());
                left(id);
                assert_eq!(place(at, id as u32, 0, id << 16, 1), Err(No::Gone));
            }
            assert!(without < WRAPS / 100, "{without} wraps found no place");
        });
        assert!(given.load(Ordering::Relaxed) > 0, "no reader met a wrap");
    }
}
