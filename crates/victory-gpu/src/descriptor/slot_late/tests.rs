//! `VICTORY_SLOT_LATE`: what draws leave is made by the time a list that reads it runs, whoever makes it.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

use super::super::{EXCLUSIVE_SYNC, HEAP_IIDS, HeapDesc, Placement, SHADER_VISIBLE, VIEW_TAG, VIEWS_KIND, View, create_heap, exclusive_sync, heap, inline, metal, sync_heaps, sync_told_at_close};
use super::*;
use crate::metal::memory::{BUILDING, pinned_by, translate, unwrap, wrap};

#[test]
fn the_switch_takes_check_and_close_and_its_halves() {
    assert_eq!([None, Some("0"), Some("1"), Some("check"), Some(" close ")].map(|v| late_of(v, None)), [Late::Off, Late::Off, Late::Off, Late::Check, Late::Close]);
    assert_eq!([None, Some("check"), Some("close")].map(|v| late_of(v, Some("slot_late"))), [Late::Off, Late::Check, Late::Halves]);
}

#[test]
fn the_line_says_what_went_to_the_submission() {
    let mut n = [0; COUNTERS];
    (n[TOLD], n[MADE], n[BUSY], n[LOCKS]) = (2000, 300, 100, 4);
    let said = line(Late::Close, n, 10.0);
    assert!(said.contains("draws left 200 ") && said.contains("made 30 in") && said.contains(" 75.0 slots to a lock") && said.contains(" 10 times one could not be made as BUILDING was busy (25 % of the tries") && said.ends_with("0 not made (must be 0)"), "{said}");
    (n[TIMED_N], n[TIMED_NS]) = (2, 400);
    let said = line(Late::Check, n, 1.0);
    assert!(said.contains("took 0.400 ms"), "{said}");
}

pub(crate) const SLOTS: u32 = 2048;

/// The switch as `late` until it goes.
pub(crate) struct As;

impl As {
    pub(crate) fn new(late: Late) -> As {
        *TEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(late);
        As
    }
}

impl Drop for As {
    fn drop(&mut self) {
        *TEST.lock().unwrap_or_else(|e| e.into_inner()) = None;
        LOOKED.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // (A test turns to frames far ahead: no real one would turn it after that.)
        let held = HELD.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(held);
        assert!(!STOPPED.swap(false, Ordering::Relaxed) || std::thread::panicking(), "a slot was not made after its submission");
    }
}

/// Whether the wrap `handle` is held for the submissions.
pub(crate) fn holds(handle: crate::metal::Handle) -> bool {
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    held.iter().flat_map(|(_, kept)| kept).any(|kept| kept.lock().unwrap_or_else(|e| e.into_inner()).holds(handle))
}

fn alloc(bytes: usize) -> u64 {
    // SAFETY: a fresh allocation.
    let at = unsafe { VirtualAlloc(std::ptr::null(), bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
    assert!(at != 0);
    at
}

fn free(at: u64) {
    // SAFETY: a test's own allocation, no longer used.
    unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
}

/// A constant buffer view's record in slot `slot` of the title's heap at `start`.
pub(crate) fn record(start: u64, slot: u32, address: u64) -> u64 {
    let [i, generation] = inline::words(&View::Constant(address, 256), false).expect("named whole");
    let at = start + 32 * u64::from(slot);
    // SAFETY: inside the test's heap.
    unsafe { (at as *mut [u32; 3]).write_volatile([VIEW_TAG, i, generation]) };
    at
}

/// The same and its mark, as a store of the title's leaves them.
pub(crate) fn store(start: u64, slot: u32, address: u64) {
    reports::tests::store_marks(record(start, slot, address));
}

/// Runs `test` on a placed view heap of [`SLOTS`] slots whose marks decide, the switch at `close` and no other test's sync
/// running: the heap's start and twin, and 64 KiB of wrapped title memory. The heap's twin is kept for the run.
pub(crate) fn on_a_told_heap(name: &str, test: impl FnOnce(u64, &'static MetalHeap, u64)) {
    if !crate::metal::on() || crate::metal::metal().is_none() {
        println!("SKIPPED {name}: needs VICTORY_GPU=metal and its bridge");
        return;
    }
    let _one = reports::tests::ONE.lock().unwrap_or_else(|e| e.into_inner());
    let _alone = metal::BUILDING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let (start, data) = (alloc(SLOTS as usize * 32), alloc(1 << 16));
    #[repr(C)]
    struct Extended(HeapDesc, Placement);
    let extended = Extended(
        HeapDesc { kind: VIEWS_KIND, count: SLOTS, flags: SHADER_VISIBLE, nodes: 1 },
        Placement { address: start, size: u64::from(SLOTS) * 32 },
    );
    let mut h = std::ptr::null();
    assert_eq!(create_heap(std::ptr::null(), &extended.0, &HEAP_IIDS[0], &mut h), crate::object::S_OK);
    // (Never released: a recording of a test's holds the twin for good.)
    let twin = heap(h).metal().expect("a view heap's twin");
    wrap(data as usize, 1 << 16);
    {
        let _sync = exclusive_sync();
        let _adopted = reports::tests::adopted(start, SLOTS);
        let _as = As::new(Late::Close);
        test(start, twin, data);
    }
}

fn handle(start: u64, slot: u32) -> u64 {
    start + 32 * u64::from(slot)
}

/// A draw passes by a changed slot of a buffer view that is told of, and no other.
#[test]
fn a_draw_leaves_the_told_slots_of_buffer_views_alone() {
    on_a_told_heap("a_draw_leaves_the_told_slots_of_buffer_views_alone", |start, twin, data| {
        store(start, 3, data);
        record(start, 4, data);
        // (Told of, and no view any more.)
        reports::tests::store_marks(handle(start, 5));
        let mut seen = Seen::begin();
        assert_eq!([3, 4, 5].map(|slot| seen.leaves(start, slot, handle(start, slot))), [true, false, false]);
        assert!(!seen.leaves(start + (1 << 20), 3, handle(start, 3)), "a heap whose slots are not told of");
        assert!(seen.close());
        sync_heaps();
        assert!(!twin.needs_mirror(3, handle(start, 3)), "the submission makes it");
        // Told of and taken: the draw makes it, whatever it is.
        store(start, 6, data);
        assert_eq!(reports::take(start), [(6, 1)]);
        assert!(!Seen::begin().leaves(start, 6, handle(start, 6)));
        // `check` counts and leaves nothing.
        let _check = As::new(Late::Check);
        store(start, 7, data);
        let mut seen = Seen::begin();
        assert!(!seen.leaves(start, 7, handle(start, 7)));
        assert_eq!((seen.told, seen.untold), (1, 0));
        assert!(!seen.close());
    });
}

/// A closing list makes what is told of; with `BUILDING` busy it makes nothing, waits for nobody, and the submission does.
#[test]
fn a_closing_list_makes_told_slots_and_never_waits() {
    on_a_told_heap("a_closing_list_makes_told_slots_and_never_waits", |start, twin, data| {
        let count = |what: usize| COUNTS[what].load(Ordering::Relaxed);
        for slot in 100..700 {
            store(start, slot, data + u64::from(slot % 255) * 256);
        }
        let made = |slots: std::ops::Range<u32>| slots.filter(|&slot| !twin.needs_mirror(slot, handle(start, slot))).count();
        let busy = count(BUSY);
        {
            let _writer = BUILDING.write().unwrap_or_else(|e| e.into_inner());
            sync_told_at_close();
        }
        assert_eq!((made(100..700), count(BUSY) - busy), (0, 600));
        assert!((100..700).all(|slot| reports::marked(start, slot)), "a slot not made lost its mark");
        // The next closing list takes them on (but for another test's wrap made just then).
        let busy = count(BUSY);
        sync_told_at_close();
        assert_eq!(made(100..700) as u64 + count(BUSY) - busy, 600);
        sync_heaps();
        assert_eq!(made(100..700), 600);
        for slot in 100..700 {
            store(start, slot, data + u64::from(slot % 254) * 256);
        }
        // (Another test's wrap may be made just then: what is left is the submission's.)
        let busy = count(BUSY);
        sync_told_at_close();
        let left = count(BUSY) - busy;
        assert_eq!(made(100..700) as u64 + left, 600);
        let marked = (100..700).filter(|&slot| reports::marked(start, slot)).count() as u64;
        assert_eq!(marked, left, "the marks of the slots made go, the others' stay");
    });
}

/// Two lists close at once. The first made the slot and is about to let its mark go when the title writes the slot again
/// and the second list takes it, but cannot make it. The mark is the second's by then: it stays, and the submission makes
/// the slot. (A review's finding: the slot kept the old buffer.)
#[test]
fn a_closing_list_lets_no_other_lists_mark_go() {
    on_a_told_heap("a_closing_list_lets_no_other_lists_mark_go", |start, twin, data| {
        use reports::tests::{BEFORE_A_MARK_GOES, BEFORE_A_MARK_IS_GIVEN_BACK, STOPS};
        const SLOT: u32 = 21;
        // A thread stands at `place` till it is told to go on (not for ever): that it stands, and what lets it go.
        let stand = |place: usize| {
            let (stopped, stands) = std::sync::mpsc::channel();
            let (go_on, going_on) = std::sync::mpsc::channel::<()>();
            STOPS.lock().unwrap()[place] = Some(Box::new(move || {
                let _ = stopped.send(());
                let _ = going_on.recv_timeout(Duration::from_secs(20));
            }));
            (stands, go_on)
        };
        let gpu = translate(data, 256).expect("wrapped").gpu;
        // (A closing list gives up where another test makes or drops a heap just then: tried again.)
        let mut met = false;
        for round in 1..=20u64 {
            let (old, new) = (2 * round * 256, (2 * round + 1) * 256);
            store(start, SLOT, data + old);
            let (first_stands, first_goes) = stand(BEFORE_A_MARK_GOES);
            let (second_stands, second_goes) = stand(BEFORE_A_MARK_IS_GIVEN_BACK);
            std::thread::scope(|s| {
                let first = s.spawn(sync_told_at_close);
                if first_stands.recv_timeout(Duration::from_secs(2)).is_ok() {
                    store(start, SLOT, data + new);
                    // With BUILDING busy, so that the second list cannot make the slot; its mark is on it while it stands.
                    let writer = BUILDING.write().unwrap_or_else(|e| e.into_inner());
                    let second = s.spawn(sync_told_at_close);
                    met = second_stands.recv_timeout(Duration::from_secs(2)).is_ok();
                    drop(writer);
                    let _ = first_goes.send(());
                    first.join().unwrap();
                    assert!(reports::marked(start, SLOT), "the first list let the mark of the second go");
                    let _ = second_goes.send(());
                    second.join().unwrap();
                } else {
                    store(start, SLOT, data + new);
                }
            });
            *STOPS.lock().unwrap() = [None, None];
            sync_heaps();
            assert_eq!(twin.entry_at(SLOT).gpu, gpu + new, "the slot shows the old buffer after the submission");
            if met {
                break;
            }
        }
        assert!(met, "the second list never took the slot on while the first stood");
    });
}

/// The title stores records on two threads that submit, while lists close on two more: at each submission every slot its
/// thread told of before shows its record, whoever took the mark.
#[test]
fn two_submissions_at_once_find_their_slots_made_while_lists_close() {
    on_a_told_heap("two_submissions_at_once_find_their_slots_made_while_lists_close", |start, twin, data| {
        let gpu = translate(data, 256).expect("wrapped").gpu;
        let (done, wrong, closed) = (AtomicBool::new(false), Mutex::new(Vec::new()), AtomicU64::new(0));
        metal::STALLS_TEST.store(true, Ordering::Relaxed);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        sync_told_at_close();
                        closed.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
            let (twin, wrong) = (&twin, &wrong);
            let submitting: Vec<_> = (0..2u32)
                .map(|thread| {
                    s.spawn(move || {
                        // (The syncs are the test's: its threads are let in.)
                        EXCLUSIVE_SYNC.with(|flag| flag.set(true));
                        for round in 0..200u32 {
                            let slots = || (0..SLOTS).filter(|slot| slot % 2 == thread && (slot + round) % 3 != 0);
                            let at = |slot: u32| u64::from((slot + round) % 255) * 256;
                            for slot in slots() {
                                if slot % 7 == 0 {
                                    store(start, slot, data + at(slot + 1));
                                }
                                store(start, slot, data + at(slot));
                            }
                            if round % 2 == 0 {
                                sync_told_at_close();
                            }
                            sync_heaps();
                            let shows = |slot: &u32| {
                                let entry = twin.entry_at(*slot);
                                !twin.needs_mirror(*slot, handle(start, *slot)) && (entry.gpu, entry.metadata) == (gpu + at(*slot), 256)
                            };
                            wrong.lock().unwrap().extend(slots().filter(|slot| !shows(slot)).map(|slot| (thread, round, slot)));
                        }
                    })
                })
                .collect();
            // (The closing threads end whatever these say.)
            let ended: Vec<_> = submitting.into_iter().map(|t| t.join()).collect();
            done.store(true, Ordering::Relaxed);
            ended.into_iter().for_each(|t| t.expect("a submitting thread"));
        });
        metal::STALLS_TEST.store(false, Ordering::Relaxed);
        let wrong = wrong.into_inner().unwrap();
        assert!(wrong.is_empty(), "not made at a submission (thread, round, slot), {} in all: {:?}", wrong.len(), &wrong[..wrong.len().min(8)]);
        println!("RAN two_submissions_at_once_find_their_slots_made_while_lists_close: {} closings beside", closed.load(Ordering::Relaxed));
    });
}

/// The title lets the memory of slots go: between the draw that left them and the submission, and right after the
/// submission. The wrap is held by every submission of the frame and the next till they are over.
#[test]
fn the_memory_of_slots_made_at_close_is_held_for_the_submissions() {
    on_a_told_heap("the_memory_of_slots_made_at_close_is_held_for_the_submissions", |start, twin, _| {
        let frame = 1 << 40;
        for after in [false, true] {
            let data = alloc(1 << 16);
            wrap(data as usize, 1 << 16);
            let wrapped = translate(data, 256).expect("wrapped").handle;
            // (Nothing of an earlier test's or round's.)
            turned(frame + 10 * u64::from(after));
            turned(frame + 10 * u64::from(after) + 1);
            assert_eq!(pinned_by(wrapped), 0);
            store(start, 9, data);
            assert!(Seen::begin().leaves(start, 9, handle(start, 9)));
            sync_told_at_close();
            assert!(pinned_by(wrapped) > 0 || twin.needs_mirror(9, handle(start, 9)), "made and not held");
            if !after {
                unwrap(data as usize, 1 << 16);
            }
            sync_heaps();
            let submission = held();
            if after {
                assert!(!twin.needs_mirror(9, handle(start, 9)));
                unwrap(data as usize, 1 << 16);
            }
            // The slot shows nothing of it any more, for the lists to come; what runs still has the buffer.
            let shows = twin.entry_at(9);
            assert_ne!(translate(data, 256).map(|p| p.handle), Some(wrapped));
            // (With VICTORY_METAL_NULL_GUARD=1 a null view names zeros of ours.)
            assert_eq!(shows.gpu, crate::metal::pages::null_gpu(false), "the slot shows memory that went: {shows:?}");
            // (Where BUILDING was busy at the closing and the memory went before the submission, nothing was made of it.)
            let was = pinned_by(wrapped);
            assert!(was > 0 || !after, "the memory of a slot a submission made is not held");
            turned(frame + 10 * u64::from(after) + 2);
            turned(frame + 10 * u64::from(after) + 3);
            assert_eq!(pinned_by(wrapped), was, "a submission under way let the memory of its slots go");
            drop(submission);
            assert_eq!(pinned_by(wrapped), 0, "held after the last submission");
            free(data);
        }
    });
}

/// The memory of a slot comes at any step of its making at a closing (0 to 3) or after it (4): the slot names it once the
/// submission's sync is done, and a list begun before is looked up again.
#[test]
fn memory_that_comes_while_a_list_closes_is_in_the_slot_at_the_submission() {
    use crate::metal::memory::{VIEW_NOLOCK_TEST, leave, leave_now, unwrap_deferred, wrap_epoch, wrap_slice};
    on_a_told_heap("memory_that_comes_while_a_list_closes_is_in_the_slot_at_the_submission", |start, twin, data| {
        let whole = translate(data, 1).expect("wrapped");
        // SAFETY: addresses alone: nothing reads them here. A view a step, each at its own.
        let views = unsafe { VirtualAlloc(std::ptr::null(), 5 << 16, MEM_RESERVE, PAGE_READWRITE) } as u64;
        assert!(views != 0);
        VIEW_NOLOCK_TEST.store(true, Ordering::Relaxed);
        let mut lost = Vec::new();
        for step in 0..5u8 {
            let (slot, view) = (u32::from(step) * 300, views + (u64::from(step) << 16));
            let (handle, gpu) = (whole.handle, whole.gpu);
            let enter = move || wrap_slice(view as usize, 1 << 16, handle, 0, gpu);
            store(start, slot, view + 0x100);
            let (begun, entered) = (wrap_epoch(), std::rc::Rc::new(Cell::new(false)));
            let seen = entered.clone();
            metal::MISSED_STOP.with(|s| {
                *s.borrow_mut() = Some(Box::new(move |at| {
                    if at == step && !seen.replace(true) {
                        enter();
                    }
                }));
            });
            sync_told_at_close();
            metal::MISSED_STOP.with(|s| *s.borrow_mut() = None);
            if !entered.get() {
                enter();
            }
            assert_ne!(wrap_epoch(), begun, "a list begun before would not be looked up again");
            sync_heaps();
            let made = twin.entry_at(slot);
            if (made.gpu, made.metadata) != (gpu + 0x100, 256) {
                lost.push((step, made));
            }
        }
        VIEW_NOLOCK_TEST.store(false, Ordering::Relaxed);
        for step in 0..5 {
            let _ = unwrap_deferred(views as usize + (step << 16), 1 << 16);
        }
        leave_now(leave::SUBMISSION);
        free(views);
        assert!(lost.is_empty(), "the slot does not name its memory (step, entry): {lost:?}");
    });
}

/// A submission waits for another's making of slots and not for a list that closes.
#[test]
fn a_submission_waits_for_another_submission_alone() {
    on_a_told_heap("a_submission_waits_for_another_submission_alone", |start, twin, data| {
        store(start, 11, data);
        let waits = COUNTS[WAITS].load(Ordering::Relaxed);
        let first = super::super::metal_ahead::call().expect("submissions take turns");
        let over = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                EXCLUSIVE_SYNC.with(|flag| flag.set(true));
                sync_heaps();
                assert!(over.load(Ordering::SeqCst), "went by another submission that was making slots");
            });
            std::thread::sleep(Duration::from_millis(50));
            sync_told_at_close();
            over.store(true, Ordering::SeqCst);
            drop(first);
        });
        assert_eq!(COUNTS[WAITS].load(Ordering::Relaxed) - waits, 1);
        assert!(!twin.needs_mirror(11, handle(start, 11)));
    });
}
