//! Tests of `VICTORY_WRITING_SHARED` ([`super::shared_writes`]).

use super::shared_writes::{ENDED, FORCED, OF_THREAD, QUIET, begin, end, has};
use super::tests::{LEAN, free, pool, twin_views};
use super::*;
use std::sync::Barrier;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::SeqCst;

type Once = Box<dyn FnOnce()>;

thread_local! {
    static BEFORE_THE_LOOK: std::cell::RefCell<Option<Once>> = const { std::cell::RefCell::new(None) };
}

/// Run once by the thread that set it: its write is known to be under way and has not looked at its pages yet.
pub(super) fn before_the_look() {
    if let Some(then) = BEFORE_THE_LOOK.with(|b| b.borrow_mut().take()) {
        then();
    }
}

/// How many of this thread's writes were so.
fn mine(what: usize) -> u64 {
    OF_THREAD.with(std::cell::Cell::get)[what]
}

/// This thread's writes go the shared way (or, `false`, the old one), their ends by `VICTORY_GUARD_WRITING_LEAN=1`.
struct Way;

impl Way {
    fn set(shared: bool) -> Self {
        FORCED.with(|f| f.set(Some(shared)));
        LEAN.with(|l| l.set(Some(Lean::On)));
        Self
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        FORCED.with(|f| f.set(None));
        LEAN.with(|l| l.set(None));
    }
}

fn marked(t: &Tracked, page: usize) -> bool {
    t.changed.0.lock().unwrap().contains(&page)
}

/// (guarded, a write under way over it)
fn state(page: usize) -> (bool, bool) {
    let (guarded, busy, ..) = page_state(page);
    (guarded, busy)
}

#[test]
fn a_place_is_of_its_pages_alone() {
    let first = (1 << 34) + 5;
    let place = begin(first, first + 3).expect("a free place");
    assert_eq!([first - 1, first, first + 2, first + 3].map(has), [false, true, true, false]);
    end(place);
    assert!(!has(first));
    assert_eq!([begin(first, first), begin(first, first + (1 << 28)), begin(1 << 36, (1 << 36) + 1)], [None; 3], "no pages, too many, too high");
}

/// Memory nobody watches: the pages are known to be written, and both ends of the write are quiet.
#[test]
fn a_write_where_nothing_is_ours_is_quiet() {
    let _way = Way::set(true);
    let p = pool(2);
    let quiet = mine(QUIET);
    let write = writing(p, PAGE + 1);
    assert!(write.place.is_some() && mine(QUIET) == quiet + 1);
    assert_eq!([state(p / PAGE), state(p / PAGE + 1)], [(false, true); 2]);
    let (opened, ended) = (write.opened, mine(ENDED));
    drop(write);
    // (Another test's take, link or tracker meanwhile makes this end an ordinary one.)
    if since_opening() == opened {
        assert_eq!(mine(ENDED), ended + 1);
    }
    assert_eq!([state(p / PAGE), state(p / PAGE + 1)], [(false, false); 2]);
    free(p);
}

/// A tracker that comes and takes the page in the middle of a quiet write: the page is not guarded, stays changed, and is
/// changed after the write; the next take has it.
#[test]
fn a_tracker_that_comes_during_a_quiet_write_sees_its_end() {
    for shared in [true, false] {
        let _way = Way::set(shared);
        let p = pool(1);
        let write = writing(p, 16);
        assert_eq!(write.place.is_some(), shared);
        let t = track(p, PAGE, true).expect("pool memory is tracked");
        let _ = t.take(p, p + PAGE);
        assert_eq!(state(p / PAGE), (false, true), "{shared}: a page being written is not guarded");
        drop(write);
        assert!(marked(&t, p / PAGE), "{shared}: changed after the write");
        assert_eq!(t.take(p, p + PAGE), [(p, p + PAGE)], "{shared}");
        assert_eq!((state(p / PAGE), marked(&t, p / PAGE)), ((true, false), false), "{shared}: taken and guarded");
        drop(t);
        free(p);
    }
}

/// A tracker that comes and takes the page when the write is known to be under way and has not looked yet: the write finds it
/// and goes the old way, the page is not guarded, and it is changed after the write.
#[test]
fn a_tracker_that_comes_before_the_look_makes_the_write_ordinary() {
    let _way = Way::set(true);
    let p = pool(1);
    let (tell, told) = std::sync::mpsc::channel();
    BEFORE_THE_LOOK.with(|b| {
        *b.borrow_mut() = Some(Box::new(move || {
            let come = std::thread::spawn(move || {
                let t = track(p, PAGE, true).expect("pool memory is tracked");
                let _ = t.take(p, p + PAGE);
                tell.send((t, state(p / PAGE))).unwrap();
            });
            come.join().unwrap();
        }));
    });
    let quiet = mine(QUIET);
    let write = writing(p, 16);
    let (t, then) = told.try_recv().expect("the tracker came before the look");
    assert_eq!(then, (false, true), "the take left the page open: it is being written");
    assert!(write.place.is_some() && mine(QUIET) == quiet, "the write saw the tracker");
    assert!(marked(&t, p / PAGE));
    drop(write);
    assert!(marked(&t, p / PAGE), "changed after the write");
    let _ = t.take(p, p + PAGE);
    assert_eq!((state(p / PAGE), marked(&t, p / PAGE)), ((true, false), false));
    drop(t);
    free(p);
}

/// Two writes at once over a page a tracker has: it is opened and marked by the first, and not guarded until both are over.
#[test]
fn two_writes_over_a_watched_page_keep_it_open_till_the_last() {
    let _way = Way::set(true);
    let p = pool(1);
    let t = track(p, PAGE, true).expect("pool memory is tracked");
    let _ = t.take(p, p + PAGE);
    assert!(state(p / PAGE).0);
    let (one, two) = (writing(p, 16), writing(p, PAGE));
    assert!(marked(&t, p / PAGE));
    for write in [one, two] {
        assert_eq!(state(p / PAGE), (false, true));
        let _ = t.take(p, p + PAGE);
        assert!(marked(&t, p / PAGE), "stays changed through a take");
        drop(write);
    }
    assert_eq!(state(p / PAGE), (false, false));
    let _ = t.take(p, p + PAGE);
    assert_eq!((state(p / PAGE).0, marked(&t, p / PAGE)), (true, false));
    drop(t);
    free(p);
}

/// A page nobody watches at its own address, but at another one that shows the same memory: that tracker is told.
#[test]
fn a_write_at_another_address_of_watched_memory_is_not_quiet() {
    let _way = Way::set(true);
    let (a, b) = twin_views(1);
    let t = track(a, PAGE, true).expect("the view is tracked");
    let _ = t.take(a, a + PAGE);
    assert!(!marked(&t, a / PAGE));
    drop(writing(b, 16));
    assert!(marked(&t, a / PAGE));
}

/// Two reads from a file into the same pages at once (the kernel writes, and fails on a guarded page), a thread that stores
/// into them, and one that keeps a copy by what its tracker says is changed. Each round begins with nobody watching, so the
/// first reads are quiet; the tracker comes in the middle of the others, takes the pages several times with another beside it,
/// and goes at the round's end. No read may fail, and when all are still, one more take makes the copy equal to the memory: no
/// page was written unmarked.
#[test]
fn reads_and_stores_into_the_same_pages_lose_nothing() {
    use std::os::windows::fs::FileExt;
    const PAGES: usize = 4;
    const LEN: usize = PAGES * PAGE;
    const ROUNDS: usize = 400;
    let path = std::env::temp_dir().join(format!("victory-writing-shared-{}", std::process::id()));
    let bytes: Vec<u8> = (0..LEN + 251).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, bytes).unwrap();
    for shared in [true, false] {
        let p = pool(PAGES);
        let all = Barrier::new(4);
        let done = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for reader in 0..2usize {
                let (path, all, done) = (&path, &all, &done);
                s.spawn(move || {
                    let _way = Way::set(shared);
                    let file = std::fs::File::open(path).unwrap();
                    let (mut failed, quiet) = (0, mine(QUIET));
                    for round in 0..ROUNDS {
                        all.wait();
                        for k in 0..8 {
                            // (The second reads three pages from the second on: neither the same range nor another.)
                            let (at, len) = (p + reader * PAGE, LEN - reader * PAGE);
                            let write = writing(at, len);
                            // SAFETY: memory of this test, plain bytes; that others write it meanwhile is what is tested.
                            let into = unsafe { std::slice::from_raw_parts_mut(at as *mut u8, len) };
                            failed += usize::from(!matches!(file.seek_read(into, ((round * 8 + k * 2 + reader) % 251) as u64), Ok(n) if n == len));
                            drop(write);
                            done.fetch_add(1, SeqCst);
                        }
                        all.wait();
                        all.wait();
                    }
                    assert_eq!(failed, 0, "{shared}: reads failed on a guarded page");
                    assert_eq!(mine(QUIET) > quiet, shared, "{shared}: reads begun with the lock shared");
                });
            }
            let stores = &all;
            s.spawn(move || {
                for round in 0..ROUNDS {
                    stores.wait();
                    for k in 0..32usize {
                        // SAFETY: as above; a guarded page is opened by the handler.
                        unsafe { ((p + k % PAGES * PAGE + 64 + k * 8) as *mut u64).write_volatile((round << 8 | k) as u64) };
                    }
                    stores.wait();
                    stores.wait();
                }
            });
            let mut copy = vec![0u8; LEN];
            let mut take = |t: &Tracked| {
                for (from, to) in t.take(p, p + LEN) {
                    // SAFETY: memory of this test.
                    unsafe { std::ptr::copy_nonoverlapping(from as *const u8, copy[from - p..].as_mut_ptr(), to - from) };
                }
                // SAFETY: as above.
                (0..LEN).find(|&i| copy[i] != unsafe { ((p + i) as *const u8).read_volatile() })
            };
            let mut lost = None;
            for round in 0..ROUNDS {
                done.store(0, SeqCst);
                all.wait();
                // (Of the round's sixteen.)
                while done.load(SeqCst) < 4 {
                    std::thread::yield_now();
                }
                let t = track(p, LEN, true).expect("pool memory is tracked");
                for _ in 0..6 {
                    let _ = take(&t);
                    let passing = track(p + PAGE, 2 * PAGE, true).expect("pool memory is tracked");
                    let _ = passing.take(p + PAGE, p + 3 * PAGE);
                }
                all.wait();
                // All are still.
                lost = lost.or(take(&t).map(|at| (round, at)));
                drop(t);
                all.wait();
            }
            // (Said when no thread waits for this one any more.)
            assert_eq!(lost, None, "{shared}: (round, byte) written and not told of");
        });
        free(p);
    }
    let _ = std::fs::remove_file(&path);
}
