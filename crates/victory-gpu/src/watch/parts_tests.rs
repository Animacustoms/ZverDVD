//! Tests of the guards with their lock in parts ([`super::parts`]). They hold with the one lock too; with
//! `VICTORY_GUARD_SHARDS=1 VICTORY_TEST_GUARD_SHIFT=0` pages next to each other are of different parts, and these and every
//! test of `watch.rs` are about the parts' borders.

use super::tests::{free, pool, twin_views};
use super::*;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

type Once = Box<dyn FnOnce()>;

thread_local! {
    static BETWEEN_TAKES: std::cell::RefCell<Option<Once>> = const { std::cell::RefCell::new(None) };
}

/// Run once by the thread that set it, when it has let go of its parts to take them again with those of other addresses.
pub(super) fn between_takes() {
    if let Some(then) = BETWEEN_TAKES.with(|b| b.borrow_mut().take()) {
        then();
    }
}

/// The page whose marking is held up, and whether a thread is there.
static SLOW_MARK: AtomicU64 = AtomicU64::new(0);
static MARKING: AtomicBool = AtomicBool::new(false);

/// A block opened under the lock is out of the list and not marked yet.
pub(super) fn before_mark(page: usize) {
    if SLOW_MARK.load(SeqCst) == page as u64 {
        MARKING.store(true, SeqCst);
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// The page whose listing is held up once it is open, and whether a thread is there.
static SLOW_LIST: AtomicU64 = AtomicU64::new(0);
static LISTING: AtomicBool = AtomicBool::new(false);

/// A block opened under the lock is open and not in the list yet.
pub(super) fn open_and_not_listed(page: usize) {
    if SLOW_LIST.load(SeqCst) == page as u64 {
        LISTING.store(true, SeqCst);
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// The address at which a holder's fault waits until another thread has opened the block, whether it is there, and whether
/// that is done.
static SLOW_LOOK: AtomicU64 = AtomicU64::new(0);
static LOOKING: AtomicBool = AtomicBool::new(false);
static OPENED_BY_ANOTHER: AtomicBool = AtomicBool::new(false);

/// A holder has faulted and has not asked for the block's protection yet.
pub(super) fn before_look(at: usize) {
    if SLOW_LOOK.load(SeqCst) == at as u64 {
        LOOKING.store(true, SeqCst);
        let since = Instant::now();
        while !OPENED_BY_ANOTHER.load(SeqCst) && since.elapsed() < Duration::from_secs(20) {
            std::thread::yield_now();
        }
    }
}

/// Waits for `there`, which another thread sets.
fn wait_for(there: &AtomicBool) {
    let since = Instant::now();
    while !there.load(SeqCst) {
        assert!(since.elapsed() < Duration::from_secs(20), "the other thread does not come");
        std::thread::yield_now();
    }
}

fn store(at: usize, value: u64) {
    // SAFETY: committed title memory of the test; a guarded block faults and is opened by the handler.
    unsafe { (at as *mut u64).write_volatile(value) };
}

fn load(at: usize) -> u64 {
    // SAFETY: as above.
    unsafe { (at as *const u64).read_volatile() }
}

/// A link made between the first take of the parts and the second is of the write all the same: its page is marked.
#[test]
fn a_link_made_between_two_takes_of_the_parts_is_seen() {
    let p = pool(3);
    let page = p / PAGE;
    // (Only the tracking takes these pages for the same memory.)
    title_memory_aliased(p + PAGE, &[p]);
    let t = track(p + 2 * PAGE, PAGE, true).expect("pool memory is tracked");
    assert_eq!(t.take(p + 2 * PAGE, p + 3 * PAGE).len(), 1);
    let link = move || title_memory_aliased(p + 2 * PAGE, &[p, p + PAGE]);
    let begun_again = parts::apart(page, page + 1);
    if begun_again {
        // (Another thread's: this one is in the middle of its take.)
        BETWEEN_TAKES.with(|b| *b.borrow_mut() = Some(Box::new(move || std::thread::spawn(link).join().expect("the link is made"))));
    } else {
        link();
    }
    assert!(!t.changed(page + 2), "nothing written yet");
    let write = writing(p, 8);
    assert!(BETWEEN_TAKES.with(|b| b.borrow().is_none()), "the parts were not taken again");
    assert!(aliased(p + 2 * PAGE, 1), "the link is there");
    assert!(t.changed(page + 2), "a write through one address marks the page linked meanwhile");
    drop(write);
    drop(t);
    title_memory_remapped(p, 3 * PAGE);
    free(p);
}

/// A block this thread opened while it held one part is marked before anybody holds any part again, and one who asks for
/// the block's own part while another thread is about to mark it waits for the mark.
#[test]
fn a_block_opened_under_one_part_is_marked_before_any_other_is_taken() {
    let p = pool(2);
    let page = p / PAGE;
    let t = track(p, PAGE, true).expect("pool memory is tracked");
    let open_it = || {
        assert_eq!(t.take(p, p + PAGE).len(), 1);
        assert!(read_only(p) && !t.changed(page));
        let _other = guards(Over::pages(&[page + 1]));
        store(p, 7);
    };
    open_it();
    drop(guards(Over::pages(&[page + 1])));
    assert!(t.changed(page), "the next take, of another part, marks it");

    // Held up from before the block is open: another test's take may be the one that marks it.
    SLOW_MARK.store(page as u64, SeqCst);
    open_it();
    std::thread::scope(|s| {
        s.spawn(|| drop(guards(Over::pages(&[page + 1]))));
        if parts::split() {
            let since = Instant::now();
            while !MARKING.load(SeqCst) {
                assert!(since.elapsed() < Duration::from_secs(20), "nobody marks the block");
                std::thread::yield_now();
            }
        }
        let g = guards(Over::pages(&[page]));
        assert!(!g.protected(page), "the block is open, and the guards say it is guarded");
        assert!(t.changed(page), "open and not marked");
    });
    SLOW_MARK.store(0, SeqCst);
    drop(t);
    free(p);
}

/// Another thread's write into a block a holder has opened, but not put into the list yet, is seen by whoever takes the
/// block's part after it: that take waits for the list and marks the block.
#[test]
fn a_write_into_a_block_open_and_not_listed_is_seen_by_the_next_take() {
    let p = pool(2);
    let page = p / PAGE;
    let t = track(p, PAGE, true).expect("pool memory is tracked");
    assert_eq!(t.take(p, p + PAGE).len(), 1);
    assert!(read_only(p) && t.clean());
    SLOW_LIST.store(page as u64, SeqCst);
    std::thread::scope(|s| {
        s.spawn(|| {
            let _other = guards(Over::pages(&[page + 1]));
            store(p, 7);
        });
        wait_for(&LISTING);
        assert!(writable(p), "the block is open");
        store(p + 512, 8);
        let g = guards(Over::pages(&[page]));
        assert!(!g.protected(page), "the block is open, and the guards say it is guarded");
        assert!(t.changed(page), "written and not marked");
    });
    SLOW_LIST.store(0, SeqCst);
    assert_eq!(t.take(p, p + PAGE), [(p, p + PAGE)]);
    assert_eq!((load(p), load(p + 512)), (7, 8));
    drop(t);
    free(p);
}

/// A thread that holds one part writes into a guarded block of another, and before its fault is looked at a third party opens
/// that block: the write goes on. (Without that the exception is nobody's and ends the program, this test with it.)
#[test]
fn a_holders_write_goes_on_where_another_thread_opened_the_block() {
    let p = pool(2);
    let page = p / PAGE;
    if !parts::apart(page, page + 1) {
        println!("SKIPPED: with one lock nobody can open a block beside a holder (VICTORY_GUARD_SHARDS=1 VICTORY_TEST_GUARD_SHIFT=0)");
        free(p);
        return;
    }
    let t = track(p, PAGE, true).expect("pool memory is tracked");
    assert_eq!(t.take(p, p + PAGE).len(), 1);
    assert!(read_only(p) && !t.changed(page));
    SLOW_LOOK.store(p as u64, SeqCst);
    std::thread::scope(|s| {
        s.spawn(|| {
            wait_for(&LOOKING);
            drop(writing(p + 512, 8));
            OPENED_BY_ANOTHER.store(true, SeqCst);
        });
        let _other = guards(Over::pages(&[page + 1]));
        store(p, 7);
    });
    SLOW_LOOK.store(0, SeqCst);
    assert_eq!(load(p), 7);
    assert!(t.changed(page) && writable(p));
    drop(t);
    free(p);
}

/// More blocks opened in one hold than the list has room for: each is marked, and none is called guarded any more. (Run alone
/// to be sure of more than 64 at once: other tests' takes empty the list meanwhile.)
#[test]
fn blocks_opened_past_the_list_are_marked_too() {
    const PAGES: usize = 200;
    if !parts::split() {
        println!("SKIPPED: with one lock a block past the list is only counted, as before (VICTORY_GUARD_SHARDS=1)");
        return;
    }
    let p = pool(PAGES);
    let page = p / PAGE;
    let t = track(p, PAGES * PAGE, true).expect("pool memory is tracked");
    assert_eq!(t.take(p, p + PAGES * PAGE), [(p, p + PAGES * PAGE)]);
    // Every second one: the others stay guarded, and unmarked.
    let written = |k: usize| k % 2 == 1;
    {
        let _held = guards(Over::pages(&[page]));
        (0..PAGES).filter(|&k| written(k)).for_each(|k| store(p + k * PAGE, 7));
        println!("past the list: {}", PAST_THE_LIST.load(SeqCst));
    }
    drop(guards(Over::pages(&[page])));
    for k in 0..PAGES {
        assert_eq!((t.changed(page + k), page_state(page + k).0, read_only(p + k * PAGE)), (written(k), !written(k), !written(k)), "block {k}");
    }
    drop(t);
    free(p);
}

/// A holder's write that cannot come through is not tried for ever: a block write access cannot be given back to, one that
/// stays writable and faults all the same, and memory that is not there. Asked as the handler asks.
#[test]
fn a_holders_write_that_cannot_come_through_is_given_up() {
    use windows_sys::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile};
    if !parts::split() {
        println!("SKIPPED: with one lock the handler is as it was (VICTORY_GUARD_SHARDS=1)");
        return;
    }
    // SAFETY: a pagefile section seen through a view that may only read.
    let view = unsafe {
        let section = CreateFileMappingW(-1isize as _, std::ptr::null(), PAGE_READWRITE, 0, PAGE as u32, std::ptr::null());
        assert!(!section.is_null());
        MapViewOfFile(section, FILE_MAP_READ, 0, 0, PAGE)
    };
    let closed = view.Value as usize;
    assert!(closed != 0 && read_only(closed));
    assert!(!fault_of_a_holder(closed), "write access cannot be given back, and the write is tried again");
    assert!(read_only(closed));
    assert!(OPENED_UNDER_LOCK.iter().all(|s| s.load(SeqCst) != closed / PAGE), "a block that stayed closed is in the list of the open ones");

    let p = pool(1);
    let tried = || (0..HELD_TRIES + 10).take_while(|_| fault_of_a_holder(p)).count();
    assert!(writable(p));
    assert_eq!(tried(), HELD_TRIES as usize);
    assert!(!fault_of_a_holder(p));
    // The next hold begins anew.
    drop(guards(Over::pages(&[p / PAGE])));
    assert_eq!(tried(), HELD_TRIES as usize);
    drop(guards(Over::pages(&[p / PAGE])));
    free(p);
    // (The lowest 64 KiB are nobody's.)
    assert!(!fault_of_a_holder(64), "nothing is there");
    holds_no_more();
    // SAFETY: the view made above.
    assert_ne!(unsafe { UnmapViewOfFile(view) }, 0);
}

/// A write over the border of two parts keeps the pages of both from being guarded, and lets go of both at its end.
#[test]
fn a_write_over_a_border_is_under_way_in_both_parts() {
    let p = pool(3);
    let page = p / PAGE;
    let t = track(p, 3 * PAGE, true).expect("pool memory is tracked");
    assert_eq!(t.take(p, p + 3 * PAGE), [(p, p + 3 * PAGE)]);
    let write = writing(p + PAGE - 8, 16);
    assert_eq!([0, 1, 2].map(|k| page_state(page + k).1), [true, true, false]);
    assert_eq!(t.take(p, p + 3 * PAGE), [(p, p + 2 * PAGE)]);
    assert!(t.changed(page) && t.changed(page + 1) && !t.changed(page + 2), "pages being written stay changed");
    assert!(!read_only(p) && !read_only(p + PAGE) && read_only(p + 2 * PAGE));
    drop(write);
    assert_eq!([0, 1, 2].map(|k| page_state(page + k).1), [false; 3]);
    assert_eq!(t.take(p, p + 3 * PAGE), [(p, p + 2 * PAGE)]);
    assert!(t.clean() && read_only(p) && read_only(p + PAGE));
    drop(t);
    free(p);
}

/// A range that goes round all the parts takes each once, and its pages are opened, marked and guarded as any.
#[test]
fn a_range_round_all_the_parts_is_marked_and_guarded_whole() {
    const PAGES: usize = 130;
    let p = pool(PAGES);
    let end = p + PAGES * PAGE;
    let t = track(p, PAGES * PAGE, true).expect("pool memory is tracked");
    for _ in 0..2 {
        assert_eq!(t.take(p, end), [(p, end)]);
        assert!(t.clean() && (0..PAGES).all(|k| read_only(p + k * PAGE)));
        drop(writing(p, PAGES * PAGE));
        assert!((0..PAGES).all(|k| t.changed(p / PAGE + k) && !read_only(p + k * PAGE)));
    }
    let many = Tracked::take_many(&[(&t, p, end)]);
    assert_eq!(many[0].0, [(p, end)]);
    assert!(t.clean() && (0..PAGES).all(|k| read_only(p + k * PAGE)));
    drop(t);
    free(p);
}

/// Writers through two addresses of the same memory, a writer the guards are told of, a third address that comes and goes,
/// and two that take what changed and copy it, all at once:
/// - who finds a page unchanged has all that was written before it asked;
/// - at the end the copies are the memory;
/// - a page the guards call guarded is read-only for Windows, and the other way round;
/// - and it ends.
#[test]
fn no_write_is_missed_by_those_who_take_while_others_write() {
    const PAGES: usize = 8;
    const WRITERS: usize = 5;
    const TIME: Duration = Duration::from_secs(4);
    let (a, b) = twin_views(PAGES);
    let slot = |page: usize, writer: usize| page * PAGE + 512 * writer;
    let said: Vec<AtomicU64> = (0..PAGES * WRITERS).map(|_| AtomicU64::new(0)).collect();
    let (stop, over) = (AtomicBool::new(false), AtomicBool::new(false));
    let (writes, asked_clean) = (AtomicU64::new(0), AtomicU64::new(0));
    let trackers = [track(a, PAGES * PAGE, true).expect("views are tracked"), track(b, PAGES * PAGE, true).expect("views are tracked")];
    let bases = [a, b];

    // One round of a taker: what is said to be unchanged is, and what changed is copied.
    let round = |who: usize, copy: &mut Vec<u64>| {
        let (t, base) = (&trackers[who], bases[who]);
        for page in 0..PAGES {
            let before: Vec<u64> = (0..WRITERS).map(|w| said[page * WRITERS + w].load(SeqCst)).collect();
            if t.unchanged(base + page * PAGE, base + (page + 1) * PAGE) {
                asked_clean.fetch_add(1, SeqCst);
                for (w, &before) in before.iter().enumerate() {
                    let have = copy[page * WRITERS + w];
                    assert!(have >= before, "taker {who}, page {page}: \"unchanged\" with write {before} of writer {w} missed, it has {have}");
                }
            }
        }
        let (from, to) = (base, base + PAGES * PAGE);
        let runs = if who == 0 { t.take(from, to) } else { Tracked::take_many(&[(t, from, to)]).remove(0).0 };
        for (from, to) in runs {
            for page in (from - base) / PAGE..(to - base) / PAGE {
                for w in 0..WRITERS {
                    copy[page * WRITERS + w] = load(base + slot(page, w));
                }
            }
        }
    };

    let copies = std::thread::scope(|s| {
        // A thread that waits for ever would keep the whole program: said, with the parts that are held, and ended.
        s.spawn(|| {
            let since = Instant::now();
            while !over.load(SeqCst) {
                if since.elapsed() > TIME * 15 {
                    eprintln!("the threads do not end: parts of the guards held: {:#018x}", parts::not_free());
                    std::process::abort();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let mut writers = Vec::new();
        for w in 0..WRITERS {
            let (stop, said, writes) = (&stop, &said, &writes);
            writers.push(s.spawn(move || {
                let (mut n, mut at) = (0u64, 0x9e37_79b9_7f4a_7c15u64 ^ w as u64);
                while !stop.load(SeqCst) {
                    n += 1;
                    at ^= at << 13;
                    at ^= at >> 7;
                    at ^= at << 17;
                    let page = at as usize % PAGES;
                    let to = bases[(at >> 32) as usize % 2] + slot(page, w);
                    if w == WRITERS - 1 {
                        // A write of ours: opened, made, ended; over a border now and then.
                        let _write = writing(to, if n.is_multiple_of(3) && page + 1 < PAGES { PAGE } else { 8 });
                        store(to, n);
                    } else {
                        store(to, n);
                    }
                    said[page * WRITERS + w].store(n, SeqCst);
                    writes.fetch_add(1, SeqCst);
                    if n.is_multiple_of(16) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            }));
        }
        // Another address comes and goes. (Only the tracking takes it for the same memory: nothing is written there.)
        let other = pool(1);
        let (stop, round) = (&stop, &round);
        let remaps = s.spawn(move || {
            let mut n = 0usize;
            while !stop.load(SeqCst) {
                let at = n % PAGES * PAGE;
                title_memory_aliased(other, &[a + at, b + at]);
                std::thread::yield_now();
                title_memory_remapped(other, PAGE);
                n += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
            free(other);
            n
        });
        let takers: Vec<_> = (0..2)
            .map(|who| {
                s.spawn(move || {
                    let mut copy = vec![0u64; PAGES * WRITERS];
                    while !stop.load(SeqCst) {
                        round(who, &mut copy);
                    }
                    copy
                })
            })
            .collect();
        std::thread::sleep(TIME);
        stop.store(true, SeqCst);
        // (All are waited for before anything is said of one of them: the watch above must end too.)
        let written: Vec<_> = writers.into_iter().map(|t| t.join()).collect();
        let linked = remaps.join();
        let taken: Vec<_> = takers.into_iter().map(|t| t.join()).collect();
        over.store(true, SeqCst);
        assert!(written.iter().all(Result::is_ok), "a writer failed");
        assert!(linked.expect("the links are made") > 0);
        taken.into_iter().map(|copy| copy.expect("a taker failed")).collect::<Vec<_>>()
    });

    let guarded_as_said = || {
        for at in bases.iter().flat_map(|&base| (0..PAGES).map(move |k| base + k * PAGE)) {
            assert_eq!(page_state(at / PAGE).0, read_only(at), "{at:#x}: guarded for the guards and for Windows");
        }
    };
    guarded_as_said();
    for (who, mut copy) in copies.into_iter().enumerate() {
        // (Every write is over: one round takes the last, a second finds nothing.)
        round(who, &mut copy);
        for page in 0..PAGES {
            for w in 0..WRITERS {
                assert_eq!(copy[page * WRITERS + w], load(a + slot(page, w)), "taker {who}, page {page}, writer {w}: the last take has all");
            }
        }
        assert!(trackers[who].take(bases[who], bases[who] + PAGES * PAGE).is_empty(), "taker {who}: changed with nobody writing");
    }
    guarded_as_said();
    let (writes, asked_clean) = (writes.load(SeqCst), asked_clean.load(SeqCst));
    println!("{writes} writes, {asked_clean} pages found unchanged; lock in parts: {}", parts::split());
    assert!(writes > 100 && asked_clean > 0, "nothing was tried: {writes} writes, {asked_clean} pages found unchanged");
}
