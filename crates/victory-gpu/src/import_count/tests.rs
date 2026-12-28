use super::*;

#[test]
fn what_is_counted() {
    for (dll, name) in [
        ("api-ms-win-crt-math-l1-1-0.dll", "atan2f"),
        ("UCRTBASE.dll", "qsort"),
        ("vcruntime140.dll", "memcpy"),
        ("vcruntime140_1.dll", "__std_terminate"),
        ("api-ms-win-core-heap-l1-1-0.dll", "HeapAlloc"),
        ("msvcp140.dll", "_Mtx_lock"),
    ] {
        assert!(wanted(dll, name), "{dll} {name}");
    }
    for (dll, name) in [
        ("vcruntime140.dll", "??_7type_info@@6B@"),
        ("vcruntime140.dll", "__C_specific_handler"),
        ("vcruntime140_1.dll", "__CxxFrameHandler4"),
        ("vcruntime140.dll", "__intrinsic_setjmp"),
        ("msvcp140.dll", "_Mtx_init"),
        ("msvcp140.dll", "?_Xlength_error@std@@YAXPEBD@Z"),
        ("kernel32.dll", "HeapAlloc"),
        ("ntdll.dll", "memcpy"),
    ] {
        assert!(!wanted(dll, name), "{dll} {name}");
    }
}

#[test]
fn mathematics_by_name() {
    for name in ["sinf", "sin", "atan2f", "erf", "erff", "modff", "_hypotf", "_hypot", "_fdtest", "_dtest", "_fdclass", "lroundf", "tanhf"] {
        assert!(mathematics(name), "{name}");
    }
    for name in ["memcpy", "qsort", "rand", "strtof", "printf", "f", "free"] {
        assert!(!mathematics(name), "{name}");
    }
}

#[test]
fn a_count_that_went_back_is_none() {
    assert_eq!(since(&[101, 7, 5], &[200, 3]), [0, 4, 5]);
}

fn of_thread(id: u32, sound: bool, set: u32, clear: u32, calls: &[u64]) -> OfThread {
    OfThread { id, sound, set, clear, calls: calls.to_vec() }
}

#[test]
fn the_sounds_calls_are_told_apart() {
    let names: Vec<String> = ["fmodf", "atan2f", "memcpy", "memcpy"].map(String::from).to_vec();
    let threads = [
        of_thread(364, true, 0x9FC0, !0x9FC0, &[0, 0, 100, 0, 10, 0]),
        of_thread(352, false, 0x1F80, !0x1F80, &[50, 0, 0, 40, 10, 20]),
        of_thread(356, false, 0x1FC0, !0x1FC0, &[0, 0, 2, 0, 0, 0]),
        // Called nothing since the last line.
        of_thread(360, false, 0x7F80, 0, &[0; 6]),
    ];
    let said = lines(&names, &threads, 10.0, |id| format!("{id} \"t\""));
    assert_eq!(said.len(), 3);
    assert!(said[0].contains("not the sound's: 7 by 2 threads: atan2f 4.0, memcpy 3.0, fmodf 0.2;"), "{}", said[0]);
    assert!(said[0].contains("comparisons (each goes over the border too): qsort 5.0, bsearch 0.0"), "{}", said[0]);
    assert!(said[0].contains("read as zero at times, results flushed to zero never, rounding to nearest always"), "{}", said[0]);
    assert!(said[1].contains("the sound's: 11 by 1 threads: fmodf 10.0, memcpy 1.0;"), "{}", said[1]);
    assert!(said[1].contains("read as zero always, results flushed to zero always"), "{}", said[1]);
    assert!(said[2].contains("364 \"t\", the sound's: 11 (fmodf 10.0, memcpy 1.0); 352 \"t\": 7 (atan2f 4.0, memcpy 3.0); 356"), "{}", said[2]);
    let none = lines(&names, &[], 0.0, |_| String::new());
    assert!(none[0].contains("0 by 0 threads: none;") && none[0].contains("no call of mathematics"), "{}", none[0]);
}

/// The counting itself: the counts are the process's, so what a test counts it counts under names of its own.
#[cfg(windows)]
mod counted {
    use std::ffi::c_void;
    use std::sync::Mutex;

    use windows_sys::Win32::System::Threading::GetCurrentThreadId;

    use super::super::hook::{counting, mark_sound, take};
    use super::super::{COMPARISONS, OfThread};

    /// One at a time: [`take`] gives each call to whoever asks first.
    static ALONE: Mutex<()> = Mutex::new(());

    /// What was called since the last asking, by this test's threads.
    fn calls(names: &[String], threads: &[OfThread], id: u32, name: &str) -> u64 {
        let place = COMPARISONS.len() + names.iter().position(|n| n == name).expect("counted");
        threads.iter().filter(|t| t.id == id).map(|t| t.calls[place]).sum()
    }

    fn this_thread() -> u32 {
        // SAFETY: no preconditions.
        unsafe { GetCurrentThreadId() }
    }

    type Many = extern "system" fn(u64, f64, u64, f32, u64, f64, u64) -> f64;

    #[inline(never)]
    extern "system" fn many(a: u64, b: f64, c: u64, d: f32, e: u64, f: f64, g: u64) -> f64 {
        a as f64 + 2.0 * b + 3.0 * c as f64 + 4.0 * f64::from(d) + 5.0 * e as f64 + 6.0 * f + 7.0 * g as f64
    }

    #[test]
    fn a_call_arrives_whole_and_is_counted_for_its_thread() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        // By a name of mathematics too, whose code is the longer.
        for name in ["test_many", "sinhf"] {
            let at = counting(name, many as *const () as usize).unwrap();
            assert_ne!(at, many as *const () as usize);
            assert_eq!(counting(name, many as *const () as usize), Ok(at), "made once");
            // SAFETY: the code goes on to `many`, whose type this is.
            let through: Many = unsafe { std::mem::transmute(at) };
            take();
            let call = move || {
                assert_eq!(through(1, 2.0, 3, 4.0, 5, 6.0, 7), many(1, 2.0, 3, 4.0, 5, 6.0, 7));
                this_thread()
            };
            let here = call();
            call();
            let there = std::thread::spawn(move || {
                mark_sound();
                call()
            });
            let there = there.join().unwrap();
            let (names, threads) = take();
            assert_eq!(calls(&names, &threads, here, name), 2);
            assert_eq!(calls(&names, &threads, there, name), 1);
            assert!(threads.iter().any(|t| t.id == there && t.sound) && threads.iter().all(|t| t.id != here || !t.sound));
            let (names, threads) = take();
            assert_eq!(calls(&names, &threads, here, name), 0, "a call is told once");
        }
    }

    // (x86-64 assembly, and a register of x86-64's: not in the native ARM64 build's tests.)
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_state_of_floats_is_kept() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        extern "system" fn same(x: f32) -> f32 {
            x
        }
        let at = counting("coshf", same as *const () as usize).unwrap();
        // SAFETY: the code goes on to `same`.
        let through: extern "system" fn(f32) -> f32 = unsafe { std::mem::transmute(at) };
        // A thread of its own: its row begins empty, or was a thread's that has ended (bits are only ever added).
        let id = std::thread::spawn(move || {
            let mut was = 0u32;
            // SAFETY: this thread's MXCSR, put back below; both slots are locals.
            unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut was, options(nostack)) };
            let zeroes = was | 0x8040;
            // SAFETY: as above; the two bits are "denormals are zero" and "flush to zero".
            unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const zeroes, options(nostack)) };
            let answer = through(1.5);
            let mut after = 0u32;
            // SAFETY: as above.
            unsafe {
                std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut after, options(nostack));
                std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const was, options(nostack));
            }
            assert_eq!((answer, after & 0xFFC0), (1.5, zeroes & 0xFFC0), "the counting changes neither");
            this_thread()
        });
        let id = id.join().unwrap();
        let (_, threads) = take();
        let of = threads.iter().find(|t| t.id == id).expect("counted");
        assert_eq!(of.set & 0x8040, 0x8040);
        assert_eq!(of.clear & 0x6000, 0x6000, "rounding to nearest: both bits clear");
    }

    /// A comparison that leaves by an exception takes its sort with it: the sort around that one has its own again.
    #[test]
    fn a_sort_left_by_an_exception_gives_the_comparison_back() {
        use super::super::hook::{COMPARE, Compare, Within};
        unsafe extern "system-unwind" fn outer(_: *const c_void, _: *const c_void) -> i32 {
            1
        }
        unsafe extern "system-unwind" fn inner(_: *const c_void, _: *const c_void) -> i32 {
            2
        }
        // SAFETY: neither reads what it is given.
        let now = || COMPARE.get().map(|f| unsafe { f(std::ptr::null(), std::ptr::null()) });
        let around = Within::new(Some(outer as Compare));
        let left = std::panic::catch_unwind(|| {
            let _within = Within::new(Some(inner as Compare));
            assert_eq!(now(), Some(2));
            std::panic::resume_unwind(Box::new(()));
        });
        assert!(left.is_err());
        assert_eq!(now(), Some(1));
        drop(around);
        assert_eq!(now(), None);
    }

    #[test]
    fn data_is_left_alone() {
        static DATA: [u64; 4] = [1; 4];
        assert!(counting("test_data", DATA.as_ptr() as usize).is_err());
        assert!(counting("test_nothing", 0x10).is_err());
    }

    type Compare = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;

    unsafe extern "C" {
        fn qsort(base: *mut c_void, n: usize, size: usize, compare: Compare);
        fn bsearch(key: *const c_void, base: *const c_void, n: usize, size: usize, compare: Compare) -> *mut c_void;
    }

    unsafe extern "C" fn plain(a: *const c_void, b: *const c_void) -> i32 {
        // SAFETY: both are items of the arrays of `u32` below.
        unsafe { (*a.cast::<u32>()).cmp(&*b.cast::<u32>()) as i32 }
    }

    /// Sorts an array of its own at each comparison, the other way round.
    unsafe extern "C" fn nested(a: *const c_void, b: *const c_void) -> i32 {
        unsafe extern "C" fn down(a: *const c_void, b: *const c_void) -> i32 {
            // SAFETY: as in `plain`.
            -unsafe { plain(a, b) }
        }
        let mut inner = [1u32, 3, 2];
        // SAFETY: three items of four bytes.
        unsafe { sorted()(inner.as_mut_ptr().cast(), 3, 4, down) };
        assert_eq!(inner, [3, 2, 1]);
        // SAFETY: as in `plain`.
        unsafe { plain(a, b) }
    }

    fn sorted() -> unsafe extern "C" fn(*mut c_void, usize, usize, Compare) {
        let at = counting("qsort", qsort as *const () as usize).unwrap();
        // SAFETY: the code goes on to our `qsort`, of the same type.
        unsafe { std::mem::transmute(at) }
    }

    #[test]
    fn comparisons_are_counted_and_a_sort_in_a_sort_keeps_its_own() {
        let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
        let sort = sorted();
        let at = counting("bsearch", bsearch as *const () as usize).unwrap();
        // SAFETY: the code goes on to our `bsearch`, of the same type.
        let search: unsafe extern "C" fn(*const c_void, *const c_void, usize, usize, Compare) -> *mut c_void =
            unsafe { std::mem::transmute(at) };
        for (compare, inside) in [(plain as Compare, false), (nested as Compare, true)] {
            take();
            let mut items: Vec<u32> = (0..50).map(|n| n * 37 % 50).collect();
            // SAFETY: fifty items of four bytes.
            unsafe { sort(items.as_mut_ptr().cast(), items.len(), 4, compare) };
            assert!(items.iter().copied().eq(0..50));
            let key = 31u32;
            // SAFETY: as above, and the key is one.
            let found = unsafe { search((&raw const key).cast(), items.as_ptr().cast(), items.len(), 4, plain) };
            assert_eq!(found.cast_const().cast::<u32>(), &raw const items[31]);
            let (names, threads) = take();
            let of = threads.iter().find(|t| t.id == this_thread()).expect("counted");
            let sorts = calls(&names, &threads, this_thread(), "qsort");
            assert!(of.calls[0] >= 49 && of.calls[1] >= 1, "{:?}", &of.calls[..2]);
            assert_eq!(calls(&names, &threads, this_thread(), "bsearch"), 1);
            assert!(if inside { sorts > 49 } else { sorts == 1 }, "{sorts}");
        }
    }
}
