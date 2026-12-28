use std::ffi::c_void;
use std::hint::black_box;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Barrier, Mutex};
use std::time::Instant;

use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS,
    RemoveVectoredExceptionHandler,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    VirtualProtect,
};

use super::*;

unsafe extern "C" {
    fn memcpy(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
    fn memset(to: *mut c_void, byte: c_int, n: usize) -> *mut c_void;
    fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int;
}

/// A byte for each place, no two near ones alike.
fn pattern(i: usize) -> u8 {
    (i.wrapping_mul(167) ^ (i >> 3)) as u8
}

fn first_difference(a: &[u8], b: &[u8]) -> Option<usize> {
    a.iter().zip(b).position(|(a, b)| a != b)
}

/// Every length to 512 and some longer, from and to every address in 16.
#[test]
fn copies_are_right_for_every_length_and_place() {
    let from: Vec<u8> = (0..5000).map(pattern).collect();
    for n in (0..=600).chain([1000, 4096, 4097, 4900]) {
        for (a, b) in (0..16).flat_map(|a| (0..16).map(move |b| (a, b))) {
            let mut to = vec![0xa5u8; n + 48];
            let at = to[16 + b..].as_mut_ptr();
            // SAFETY: both ranges lie inside their buffers.
            let back = unsafe { victory_own_move(at.cast(), from[a..].as_ptr().cast(), n) };
            assert_eq!(back, at.cast());
            let right = |i: usize| if (16 + b..16 + b + n).contains(&i) { from[a + i - 16 - b] } else { 0xa5 };
            if let Some(i) = (0..to.len()).find(|&i| to[i] != right(i)) {
                panic!("{n} bytes, from {a} to {b}: byte {} is wrong", i as isize - 16 - b as isize);
            }
        }
    }
}

/// The two ranges over each other, either way, by every distance to 80 and
/// some more: the target is what the source was.
#[test]
fn a_copy_over_itself_is_right_both_ways() {
    // (The buffer's own place decides which stores are moved to a multiple of 16: every one in 16.)
    for (n, place) in (0..=300).map(|n| (n, 0)).chain([511, 512, 513, 575, 576, 577, 1000, 4096].into_iter().flat_map(|n| (0..16).map(move |p| (n, p)))) {
        for by in (1..=80).chain([127, 128, 129, 255, 256]) {
            for back in [false, true] {
                let before: Vec<u8> = (0..n + 300).map(pattern).collect();
                let mut now = before.clone();
                let (from, to) = if back { (place + by, place) } else { (place, place + by) };
                let base = now.as_mut_ptr();
                // SAFETY: both ranges lie inside the buffer.
                unsafe { victory_own_move(base.add(to).cast(), base.add(from).cast_const().cast(), n) };
                let mut right = before.clone();
                for i in 0..n {
                    right[to + i] = before[from + i];
                }
                assert_eq!(first_difference(&now, &right), None, "{n} bytes from {from} to {to}");
            }
        }
    }
}

#[test]
fn fills_are_right_for_every_length_and_place() {
    for n in (0..=512).chain([1000, 4096, 4097]) {
        for at in 0..16 {
            let mut to = vec![0xa5u8; n + 48];
            let start = to[16 + at..].as_mut_ptr();
            // SAFETY: the range lies inside the buffer. Only the value's low byte counts.
            let back = unsafe { victory_own_set(start.cast(), 0x1234_563c, n) };
            assert_eq!(back, start.cast());
            let wrong = (0..to.len()).find(|&i| to[i] != if (16 + at..16 + at + n).contains(&i) { 0x3c } else { 0xa5 });
            assert_eq!(wrong, None, "{n} bytes at {at}");
        }
    }
}

/// One byte differs, at each place: the answer is the library's (the value
/// itself: -1, 0 or 1), and what lies after the first difference or outside
/// the two does not count.
#[test]
fn compares_give_the_librarys_answer() {
    // SAFETY: the library's function of that name.
    let real: Compare = unsafe { std::mem::transmute(library(c"memcmp").expect("ucrtbase has memcmp")) };
    for n in (0..=130).chain([255, 256, 257]) {
        for (off_a, off_b) in [(0, 0), (1, 0), (3, 7), (8, 15)] {
            let mut a = vec![0u8; n + 32];
            let mut b = vec![0xffu8; n + 32];
            for i in 0..n {
                (a[off_a + i], b[off_b + i]) = (pattern(i), pattern(i));
            }
            let both = |a: &[u8], b: &[u8]| {
                let (a, b) = (a[off_a..].as_ptr().cast(), b[off_b..].as_ptr().cast());
                // SAFETY: `n` bytes of each lie inside their buffers.
                unsafe { (victory_own_compare(a, b, n), real(a, b, n)) }
            };
            assert_eq!(both(&a, &b), (0, 0), "{n} alike bytes");
            for at in 0..n {
                let was = b[off_b + at];
                for other in [was.wrapping_add(1), was ^ 0x80] {
                    b[off_b + at] = other;
                    let last = b[off_b + n - 1];
                    if at + 1 < n {
                        b[off_b + n - 1] = !last;
                    }
                    let (ours, theirs) = both(&a, &b);
                    assert_eq!(ours, theirs, "{n} bytes, the first difference at {at}");
                    assert_ne!(ours, 0);
                    b[off_b + n - 1] = last;
                    b[off_b + at] = was;
                }
            }
        }
    }
}

const PAGE: usize = 4096;
/// The pages the handler opens, and how often it did.
static CLOSED: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static OPENED: AtomicUsize = AtomicUsize::new(0);
static ONE: Mutex<()> = Mutex::new(());

/// As the page guards do: the page is opened, and the store runs again.
unsafe extern "system" fn open(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system's record of this exception.
    let record = unsafe { &*(*info).ExceptionRecord };
    let at = record.ExceptionInformation[1];
    let (start, end) = (CLOSED[0].load(Relaxed), CLOSED[1].load(Relaxed));
    if record.ExceptionCode != EXCEPTION_ACCESS_VIOLATION || at < start || at >= end {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    let mut old = 0;
    // SAFETY: a page of the test's own.
    unsafe { VirtualProtect((at & !(PAGE - 1)) as *const c_void, 1, PAGE_READWRITE, &mut old) };
    OPENED.fetch_add(1, Relaxed);
    EXCEPTION_CONTINUE_EXECUTION
}

/// Copies and fills that run into a closed page: the fault is taken, the
/// page opened, and every byte is right, for every length to 512 and a
/// boundary at every eleventh place of it.
#[test]
fn a_store_into_a_closed_page_resumes() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: pages of the test's own; the handler touches no others.
    unsafe {
        let pages = VirtualAlloc(std::ptr::null(), 3 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE).cast::<u8>();
        assert!(!pages.is_null());
        CLOSED[0].store(pages as usize, Relaxed);
        CLOSED[1].store(pages as usize + 3 * PAGE, Relaxed);
        let handler = AddVectoredExceptionHandler(1, Some(open));
        let from: Vec<u8> = (0..1024).map(pattern).collect();
        let mut old = 0;
        for n in (2..=512usize).chain((513..=1024).step_by(37)) {
            for before in (1..n).step_by(11) {
                let to = pages.add(PAGE - before);
                // 0: a copy; 1: a fill; 2: a copy within, from the end; 3: a closed source.
                for kind in 0..4 {
                    std::ptr::write_bytes(pages, 0xa5, 2 * PAGE);
                    let (_, fill) = (kind, 0x3c);
                    if kind == 2 {
                        std::ptr::copy_nonoverlapping(from.as_ptr(), to.sub(1), n);
                    }
                    if kind == 3 {
                        std::ptr::copy_nonoverlapping(from.as_ptr(), to, n);
                    }
                    let closed = if kind == 3 { PAGE_NOACCESS } else { PAGE_READONLY };
                    assert_ne!(VirtualProtect(pages.add(PAGE).cast(), PAGE, closed, &mut old), 0);
                    let had = OPENED.load(Ordering::SeqCst);
                    let mut out = [0u8; 1024];
                    match kind {
                        0 => _ = victory_own_move(to.cast(), from.as_ptr().cast(), n),
                        1 => _ = victory_own_set(to.cast(), fill, n),
                        2 => _ = victory_own_move(to.cast(), to.sub(1).cast_const().cast(), n),
                        _ => _ = victory_own_move(out.as_mut_ptr().cast(), to.cast_const().cast(), n),
                    }
                    assert_eq!(OPENED.load(Ordering::SeqCst) - had, 1, "kind {kind}, {n} bytes, {before} before the page");
                    for i in 0..n {
                        let (got, right) = match kind {
                            1 => (*to.add(i), fill as u8),
                            3 => (out[i], from[i]),
                            _ => (*to.add(i), from[i]),
                        };
                        assert_eq!(got, right, "kind {kind}, {n} bytes, {before} before the page: byte {i}");
                    }
                    assert_eq!(*to.add(n), 0xa5, "kind {kind}, {n} bytes: one too many");
                }
            }
        }
        RemoveVectoredExceptionHandler(handler);
        VirtualFree(pages.cast(), 0, MEM_RELEASE);
    }
}

/// Ranges that touch a closed page at their start or their end: none of the
/// functions reads or writes a byte outside its range, so no fault is taken.
#[test]
fn nothing_outside_a_range_is_touched() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: pages of the test's own; the handler touches no others, and every range lies in the open one.
    unsafe {
        let pages = VirtualAlloc(std::ptr::null(), 3 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE).cast::<u8>();
        assert!(!pages.is_null());
        CLOSED[0].store(pages as usize, Relaxed);
        CLOSED[1].store(pages as usize + 3 * PAGE, Relaxed);
        let mut old = 0;
        for closed in [0, 2 * PAGE] {
            assert_ne!(VirtualProtect(pages.add(closed).cast(), PAGE, PAGE_NOACCESS, &mut old), 0);
        }
        let handler = AddVectoredExceptionHandler(1, Some(open));
        let from: Vec<u8> = (0..PAGE).map(pattern).collect();
        let mut out = vec![0u8; PAGE];
        let had = OPENED.load(Ordering::SeqCst);
        for n in (0..=600).chain([1000, 4095, PAGE]) {
            for at in [pages.add(PAGE), pages.add(2 * PAGE - n)] {
                victory_own_move(at.cast(), from.as_ptr().cast(), n);
                victory_own_move(out.as_mut_ptr().cast(), at.cast_const().cast(), n);
                assert_eq!(first_difference(&out[..n], &from[..n]), None, "{n} bytes");
                assert_eq!(victory_own_compare(at.cast_const().cast(), from.as_ptr().cast(), n), 0, "{n} bytes");
                assert_eq!(victory_own_compare(from.as_ptr().cast(), at.cast_const().cast(), n), 0, "{n} bytes");
                victory_own_set(at.cast(), 0x3c, n);
                assert!(std::slice::from_raw_parts(at, n).iter().all(|&b| b == 0x3c), "{n} bytes");
                assert_eq!(OPENED.load(Ordering::SeqCst) - had, 0, "{n} bytes: a fault outside the range");
            }
        }
        RemoveVectoredExceptionHandler(handler);
        VirtualFree(pages.cast(), 0, MEM_RELEASE);
    }
}

/// The names the whole program calls are these, and go where the switch says
/// (run with `VICTORY_OWN_COPY=1` and without).
#[test]
fn the_programs_names_are_ours_and_follow_the_switch() {
    let named = [memcpy as *const () as usize, memset as *const () as usize, memcmp as *const () as usize];
    let ours = [victory_own_move as *const () as usize, victory_own_set as *const () as usize, victory_own_compare as *const () as usize];
    // (x86-64's own layout. In the native ARM64 build the names are functions of Rust that call these, and that the
    // program's names are ours is seen in its import table, which has none of the four.)
    #[cfg(target_arch = "x86_64")]
    for (named, ours) in named.iter().zip(ours) {
        // The switch's compare (7 bytes) and its jump (2 or 6), then the function.
        assert!([9, 13].contains(&(ours - named)), "{} bytes between", ours.wrapping_sub(*named));
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = named;
    let asked = std::env::var("VICTORY_OWN_COPY").as_deref() == Ok("1");
    assert_eq!(on(), asked);
    let go = [GO_MOVE.load(Relaxed), GO_SET.load(Relaxed), GO_COMPARE.load(Relaxed)].map(|p| p as usize);
    let library = [c"memmove", c"memset", c"memcmp"].map(|name| library(name).unwrap() as usize);
    assert_eq!(go, if asked { ours } else { library });
    let (from, mut to) = ([7u8; 200], [0u8; 200]);
    // SAFETY: 200 bytes each.
    unsafe {
        memcpy(to.as_mut_ptr().cast(), from.as_ptr().cast(), black_box(200));
        assert_eq!(memcmp(to.as_ptr().cast(), from.as_ptr().cast(), black_box(200)), 0);
        memset(to.as_mut_ptr().cast(), 9, black_box(200));
    }
    assert_eq!(to, [9; 200]);
}

/// ns a call, the median of `rounds`, of `run` on each of `threads` threads.
fn timed(threads: usize, calls: usize, rounds: usize, run: &(dyn Fn(usize) + Sync)) -> f64 {
    let gate = Barrier::new(threads);
    let all: Mutex<Vec<f64>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                run(calls);
                for _ in 0..rounds {
                    gate.wait();
                    let start = Instant::now();
                    run(calls);
                    let ns = start.elapsed().as_nanos() as f64 / calls as f64;
                    all.lock().unwrap().push(ns);
                }
            });
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by(f64::total_cmp);
    all[all.len() / 2]
}

/// What a call costs, the library's and ours, one thread and six:
/// `cargo test --release -p victory-alloc what_a_copy_costs -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore = "a measurement"]
fn what_a_copy_costs() {
    // SAFETY: the library's functions of those names.
    let (move_, set, compare, class): (Move, Set, Compare, unsafe extern "C" fn(f32) -> i16) = unsafe {
        let f = |name| library(name).expect("ucrtbase has it");
        (std::mem::transmute(f(c"memmove")), std::mem::transmute(f(c"memset")), std::mem::transmute(f(c"memcmp")), std::mem::transmute(f(c"_fdclass")))
    };
    println!("the switch is {}; ns a call: the library's, ours, the program's name (as the switch has it)", if on() { "on" } else { "off" });
    let rounds = 31;
    for threads in [1, 6] {
        let line = |what: &str, n: usize, runs: [&(dyn Fn(usize) + Sync); 3]| {
            let calls = (4_000_000 / (n + 40)).max(if n < 1 << 20 { 200 } else { 20 });
            // One after another, twice over: what comes first is not always the same function.
            let a = runs.map(|run| timed(threads, calls, rounds, run));
            let b = [2, 1, 0].map(|i| timed(threads, calls, rounds, runs[i]));
            println!("{threads} thread(s) {what:>7} {n:6}: {:8.2} {:8.2} {:8.2}   again {:8.2} {:8.2} {:8.2}", a[0], a[1], a[2], b[2], b[1], b[0]);
        };
        let sizes = [16, 32, 64, 144, 176, 192, 256, 1024, 4096, 65536, 1 << 20, 4 << 20];
        // The target `off` bytes past the source's alignment: the library aligns its stores to the target, ours from 512 bytes on.
        let apart = [64, 176, 256, 4096, 65536, 1 << 20];
        for (n, off, what) in sizes.map(|n| (n, 0, "copy")).into_iter().chain(apart.into_iter().flat_map(|n| [(n, 4, "copy+4"), (n, 8, "copy+8")])) {
            // Buffers of the thread's own; the places move by 64 within 4 KiB, as slots do.
            let copy = |f: Move| {
                move |calls: usize| {
                    let (from, mut to) = (vec![1u8; n + 4096], vec![0u8; n + 4096 + off]);
                    for i in 0..calls {
                        let at = (i * 64) & 4095;
                        // SAFETY: `n` bytes from `at` (and `off`) lie inside both.
                        unsafe { f(to.as_mut_ptr().add(at + off).cast(), from.as_ptr().add(at).cast(), black_box(n)) };
                    }
                    black_box(&to);
                }
            };
            line(what, n, [&copy(move_), &copy(victory_own_move), &copy(memcpy)]);
        }
        for n in [64, 256, 4096, 65536] {
            let fill = |f: Set| {
                move |calls: usize| {
                    let mut to = vec![0u8; n + 4096];
                    for i in 0..calls {
                        // SAFETY: as above.
                        unsafe { f(to.as_mut_ptr().add((i * 64) & 4095).cast(), 0, black_box(n)) };
                    }
                    black_box(&to);
                }
            };
            line("fill", n, [&fill(set), &fill(victory_own_set), &fill(memset)]);
        }
        for n in [16, 56, 256] {
            let alike = |f: Compare| {
                move |calls: usize| {
                    let (a, b) = (vec![1u8; n + 4096], vec![1u8; n + 4096]);
                    let mut sum = 0;
                    for i in 0..calls {
                        let at = (i * 64) & 4095;
                        // SAFETY: as above.
                        sum += unsafe { f(a.as_ptr().add(at).cast(), b.as_ptr().add(at).cast(), black_box(n)) };
                    }
                    assert_eq!(black_box(sum), 0);
                }
            };
            line("compare", n, [&alike(compare), &alike(victory_own_compare), &alike(memcmp)]);
        }
        let classes = timed(threads, 100_000, rounds, &|calls| {
            for _ in 0..calls {
                // SAFETY: takes a number.
                black_box(unsafe { class(black_box(1.5)) });
            }
        });
        println!("{threads} thread(s) _fdclass: {classes:.2}");
    }
}
