//! mac, the native ARM64 build of the program (ARM64EC): `VICTORY_OWN_COPY=1` for the title's own calls.
//!
//! In the x86-64 build under an ARM64 Wine the switch gives the title's imports of `memcpy`, `memmove`, `memset` and
//! `memcmp` the program's own functions (`victory-alloc`'s `own`, x86-64 assembly), so that those calls stay x86-64
//! code and do not go over to the C library, which is native code there, and back. The title makes 35 to 50 thousand
//! of them a frame (`VICTORY_IMPORT_COUNT`, 27 December 2026). The native build has no such assembly, and the title's
//! calls went over the border one by one. Here the same assembly is bytes (`own_bytes.rs`, which
//! `tools/macos/x86-blobs.py` writes from `victory-alloc`'s text) placed in executable memory, and the title's imports
//! are bound to them.
//!
//! `memcpy` and `memmove` only where `VICTORY_HEAP_REPORTS` does not have them tell of what they copy
//! (`victory_gpu::heap_reports`): there they stay bound to that, native code as before.
//!
//! The program's own copies are not changed by this: in the native build they are the C library's, native to native.

#[cfg(any(target_arch = "arm64ec", test))]
mod front_bytes;
#[cfg(any(target_arch = "arm64ec", test))]
mod own_bytes;

// The title's `memcpy` and `memmove` where their copies are told of (`VICTORY_HEAP_REPORTS`), as x86-64 code: the
// copy by the program's own routine, then a look whether it reached into the marked heap, and only then the call of
// our native function that marks. `victory_gpu`'s `copied` does the same, all of it native: the copy first, then the
// heap's length and start as they are after it, the same four bytes at least, the same two ends (an end past the
// address space counts as inside). The four words: where the routine that copies is, where the heap's length and its
// start are kept, where the function that marks is.
//
// rcx, rdx, r8: the arguments; rax: the first of them, given back, as the routine that copies gives it. The stack is
// on a multiple of 16 at both calls, with room for what is called; a frame of its own, so unwinding data.
//
// This is the assembly the bytes of `front_bytes.rs` are made from. The x86-64 build has it for its tests alone.
#[cfg(all(test, target_arch = "x86_64"))]
mod front {
    use std::sync::atomic::AtomicUsize;

    pub(super) static MOVE_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static LEN_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static START_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static MARK_AT: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" {
        pub(super) fn victory_copy_front();
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
std::arch::global_asm!(
    "
    .globl victory_copy_front
    .def victory_copy_front; .scl 2; .type 32; .endef
    .seh_proc victory_copy_front
victory_copy_front:
    sub rsp, 0x38
    .seh_stackalloc 0x38
    .seh_endprologue
    mov [rsp + 0x20], rcx
    mov [rsp + 0x28], r8
    call qword ptr [rip + {move_at}]
    mov r8, [rsp + 0x28]
    cmp r8, 4
    jb 2f
    mov r9, [rip + {len_at}]
    mov r9, [r9]
    test r9, r9
    jz 2f
    mov rcx, [rsp + 0x20]
    mov r10, [rip + {start_at}]
    mov r10, [r10]
    add r9, r10
    cmp rcx, r9
    jae 2f
    mov r11, rcx
    add r11, r8
    jc 3f
    cmp r11, r10
    jbe 2f
3:
    mov rdx, r8
    call qword ptr [rip + {mark_at}]
    mov rax, [rsp + 0x20]
2:
    add rsp, 0x38
    ret
    .seh_endproc
    ",
    move_at = sym front::MOVE_AT,
    len_at = sym front::LEN_AT,
    start_at = sym front::START_AT,
    mark_at = sym front::MARK_AT,
);

/// The three routines' addresses, once placed.
#[cfg(any(target_arch = "arm64ec", test))]
fn placed(words: &[(&str, u64)]) -> Result<[usize; 3], String> {
    let placed = victory_loader::x86_blob::place(&own_bytes::OWN, words)?;
    let at = |name: &str| placed.at(name).ok_or_else(|| format!("the x86-64 code has no {name}"));
    Ok([at("victory_own_move")?, at("victory_own_set")?, at("victory_own_compare")?])
}

/// The front of the title's `memcpy` and `memmove`, placed: it copies by the routine at `own_move`, reads the marked
/// heap's length and start at `bounds`, and calls `mark` for a copy that reached into it.
#[cfg(any(target_arch = "arm64ec", test))]
fn placed_front(own_move: usize, bounds: [usize; 2], mark: usize) -> Result<usize, String> {
    let words = [("move_at", own_move as u64), ("len_at", bounds[0] as u64), ("start_at", bounds[1] as u64), ("mark_at", mark as u64)];
    let placed = victory_loader::x86_blob::place(&front_bytes::FRONT, &words)?;
    placed.at("victory_copy_front").ok_or_else(|| "the x86-64 code has no front".to_owned())
}

/// The move, the fill, the compare, and the front of the move where copies are told of.
#[cfg(target_arch = "arm64ec")]
static ROUTINES: std::sync::OnceLock<([usize; 3], Option<usize>)> = std::sync::OnceLock::new();

/// What the title's import `name` is bound to, where it is one of the four.
#[cfg(target_arch = "arm64ec")]
fn title_copy(name: &str) -> Option<usize> {
    let ([move_, set, compare], front) = *ROUTINES.get()?;
    match name {
        "memset" => Some(set),
        "memcmp" => Some(compare),
        // (Told of: by the front. Should that not have been placed, they stay the native functions that tell.)
        "memcpy" | "memmove" if victory_gpu::heap_reports::copies_told() => front.inspect(|_| victory_gpu::heap_reports::bound_to_bytes()),
        "memcpy" | "memmove" => Some(move_),
        _ => None,
    }
}

/// With `VICTORY_OWN_COPY=1`, places the routines and has the title's imports bound to them; the start-up line.
/// Before the title's imports are bound. Nothing in a build that is not the native ARM64 one.
pub fn at_start() -> Option<String> {
    #[cfg(target_arch = "arm64ec")]
    {
        use std::ffi::{c_int, c_void};
        unsafe extern "C" {
            fn memmove(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
            fn memset(to: *mut c_void, byte: c_int, n: usize) -> *mut c_void;
            fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int;
        }
        if std::env::var("VICTORY_OWN_COPY").as_deref() != Ok("1") {
            return None;
        }
        // (The bytes begin with a look at `own`, as the assembly does for the program's own calls: on, and the
        // library's functions for the way they would go otherwise. The title is bound behind that look.)
        let words = [
            ("own", 1),
            ("go_move", memmove as *const () as u64),
            ("go_set", memset as *const () as u64),
            ("go_compare", memcmp as *const () as u64),
        ];
        return Some(match placed(&words) {
            Ok(routines) => {
                let told = victory_gpu::heap_reports::copies_told();
                let front = told
                    .then(|| placed_front(routines[0], victory_gpu::heap_reports::marks_bounds(), victory_gpu::heap_reports::mark_written as *const () as usize))
                    .transpose();
                let line = match (&front, told) {
                    (Err(why), _) => format!("on (VICTORY_OWN_COPY=1) for the title's memset and memcmp, x86-64 code of the program's own; NOT for its memcpy and memmove, which tell of their copies (VICTORY_HEAP_REPORTS): {why}"),
                    (Ok(_), true) => "on (VICTORY_OWN_COPY=1): the title's memcpy, memmove, memset and memcmp are x86-64 code of the program's own; a copy into the marked heap goes on to the function that tells of it (VICTORY_HEAP_REPORTS)".to_owned(),
                    (Ok(_), false) => "on (VICTORY_OWN_COPY=1): the title's memcpy, memmove, memset and memcmp are x86-64 code of the program's own".to_owned(),
                };
                let _ = ROUTINES.set((routines, front.ok().flatten()));
                victory_hle::title_copies_by(title_copy);
                line
            }
            Err(why) => format!("NOT on (VICTORY_OWN_COPY=1): {why}; the title's copies are the C library's"),
        });
    }
    #[cfg(not(target_arch = "arm64ec"))]
    None
}

#[cfg(all(test, windows, target_arch = "x86_64", feature = "mimalloc", not(feature = "diagnostics")))]
mod tests {
    use super::*;

    /// The bytes the native ARM64 build has are the three functions the assembler made here.
    #[test]
    fn the_bytes_are_the_assemblers_functions() {
        let (functions, names) = victory_alloc::own_assemblers();
        // SAFETY: the first of the three, which stand one after another as the assembly has them.
        let same = unsafe { victory_loader::x86_blob::same_as_compiled(&own_bytes::OWN, functions, &names) };
        assert!(matches!(same, Ok(instructions) if instructions > 200), "{same:?}");
        let mut swapped = names;
        (swapped[2].1, swapped[3].1) = (names[3].1, names[2].1);
        // SAFETY: as above.
        assert!(unsafe { victory_loader::x86_blob::same_as_compiled(&own_bytes::OWN, functions, &swapped) }.is_err());
    }

    /// The bytes of the front are the front the assembler made here.
    #[test]
    fn the_fronts_bytes_are_the_assemblers() {
        let names = [
            ("move_at", (&raw const front::MOVE_AT) as u64),
            ("len_at", (&raw const front::LEN_AT) as u64),
            ("start_at", (&raw const front::START_AT) as u64),
            ("mark_at", (&raw const front::MARK_AT) as u64),
        ];
        // SAFETY: the front's start.
        let same = unsafe { victory_loader::x86_blob::same_as_compiled(&front_bytes::FRONT, front::victory_copy_front as *const u8, &names) };
        assert_eq!(same, Ok(27));
        let mut swapped = names;
        (swapped[1].1, swapped[2].1) = (names[2].1, names[1].1);
        // SAFETY: as above.
        assert!(unsafe { victory_loader::x86_blob::same_as_compiled(&front_bytes::FRONT, front::victory_copy_front as *const u8, &swapped) }.is_err());
    }

    thread_local! {
        /// The copies the front went on to have marked.
        static MARKED: std::cell::RefCell<Vec<(usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    extern "system" fn mark(to: *mut u8, n: usize) {
        MARKED.with_borrow_mut(|marked| marked.push((to as usize, n)));
    }

    unsafe extern "C" fn plain_move(to: *mut u8, from: *const u8, n: usize) -> *mut u8 {
        // SAFETY: the caller's two ranges.
        unsafe { std::ptr::copy(from, to, n) };
        to
    }

    /// The front, in both forms, copies and gives the target back at every place and length around a heap, and goes
    /// on to the marking for exactly the copies `victory_gpu`'s native wrapper marks: four bytes at least, a heap
    /// that is there, and one byte or more written inside it.
    #[test]
    fn the_front_marks_what_the_native_wrapper_marks() {
        type Front = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        static LEN: AtomicU64 = AtomicU64::new(0);
        static START: AtomicU64 = AtomicU64::new(0);
        let bounds = [(&raw const LEN) as usize, (&raw const START) as usize];
        front::MOVE_AT.store(plain_move as *const () as usize, Relaxed);
        front::LEN_AT.store(bounds[0], Relaxed);
        front::START_AT.store(bounds[1], Relaxed);
        front::MARK_AT.store(mark as *const () as usize, Relaxed);
        let bytes = placed_front(plain_move as *const () as usize, bounds, mark as *const () as usize).expect("placed");
        // SAFETY: the two forms of the front, by their signature.
        let forms: [(&str, Front); 2] = unsafe { [("the assembler's", std::mem::transmute::<usize, Front>(front::victory_copy_front as *const () as usize)), ("the bytes", std::mem::transmute::<usize, Front>(bytes))] };
        let from: Vec<u8> = (0..256u32).map(|i| (i * 13 + 1) as u8).collect();
        let mut memory = vec![0u8; 1024];
        let base = memory.as_mut_ptr() as usize;
        // The heap: 96 bytes from the 256th of the memory; then none.
        for (start, len) in [(base + 256, 96u64), (base + 256, 0)] {
            START.store(start as u64, Relaxed);
            LEN.store(len, Relaxed);
            for (what, front) in forms {
                let mut calls = 0;
                for at in (200..=360).chain([0, 900]) {
                    for n in [0usize, 1, 3, 4, 5, 31, 32, 33, 64, 96, 100] {
                        let to = base + at;
                        memory.fill(0);
                        MARKED.with_borrow_mut(Vec::clear);
                        // SAFETY: inside the memory, from a buffer of 256 bytes.
                        let back = unsafe { front(to as *mut u8, from.as_ptr(), n) };
                        assert_eq!(back as usize, to, "{what}: the target of {n} at {at}");
                        assert!(memory[at..at + n] == from[..n] && memory[..at].iter().chain(&memory[at + n..]).all(|b| *b == 0), "{what}: {n} at {at}");
                        let inside = len != 0 && n >= 4 && (to as u64) < start as u64 + len && (to + n) as u64 > start as u64;
                        let want: &[(usize, usize)] = if inside { &[(to, n)] } else { &[] };
                        assert_eq!(MARKED.with_borrow(|marked| marked.clone()), want, "{what}: {n} at {at}, a heap of {len}");
                        calls += usize::from(inside);
                    }
                }
                assert_eq!(calls == 0, len == 0, "{what}");
            }
        }
    }

    /// A copy whose end would lie past the address space: its end counts as the last address, as the native wrapper's
    /// saturating sum has it, so it is one into a heap that lies above its start, and none into a heap below it. (The
    /// routine that copies is one that touches nothing here.)
    #[test]
    fn a_copy_that_wraps_the_address_space_is_marked_as_the_native_wrapper_marks_it() {
        type Front = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
        use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
        unsafe extern "C" fn no_move(to: *mut u8, _from: *const u8, _n: usize) -> *mut u8 {
            to
        }
        static LEN: AtomicU64 = AtomicU64::new(0);
        static START: AtomicU64 = AtomicU64::new(0);
        let bounds = [(&raw const LEN) as usize, (&raw const START) as usize];
        let bytes = placed_front(no_move as *const () as usize, bounds, mark as *const () as usize).expect("placed");
        // SAFETY: the front, by its signature; the routine it copies by touches no memory.
        let front = unsafe { std::mem::transmute::<usize, Front>(bytes) };
        // What `victory_gpu`'s `mark_copy` asks, with the heap's two words as they are.
        let native = |to: u64, n: u64| {
            let (start, len) = (START.load(Relaxed), LEN.load(Relaxed));
            len != 0 && n >= 4 && to.max(start) < to.saturating_add(n).min(start + len)
        };
        let top = u64::MAX;
        // A heap at the top of the address space, and one low down; copies that wrap, that end at the last address,
        // that lie below, inside and above.
        for (start, len) in [(top - 100, 96u64), (0x1_0000, 96)] {
            START.store(start, Relaxed);
            LEN.store(len, Relaxed);
            for (to, n) in [(top - 9, 20u64), (top - 19, 20), (top - 120, 20), (top - 110, 20), (top - 50, 8), (top - 3, 8), (0x8000, 20), (0x1_0010, 20), (0x1_0058, 20), (0x1_0060, 20)] {
                MARKED.with_borrow_mut(Vec::clear);
                // SAFETY: nothing is read or written at these addresses.
                assert_eq!(unsafe { front(to as *mut u8, std::ptr::null(), n as usize) } as u64, to);
                let want: &[(usize, usize)] = if native(to, n) { &[(to as usize, n as usize)] } else { &[] };
                assert_eq!(MARKED.with_borrow(|marked| marked.clone()), want, "{n} at {to:#x}, a heap of {len} at {start:#x}");
            }
        }
        // (Both answers are met: the wrap into the heap at the top is marked, the wrap far above the low heap is not.)
        START.store(top - 100, Relaxed);
        assert!(native(top - 9, 20));
        START.store(0x1_0000, Relaxed);
        assert!(!native(top - 9, 20));
    }

    /// Placed, they copy, fill and compare as the standard library does, at every length from 0 to 700 and with the
    /// two ranges of a move lying over each other either way.
    #[test]
    fn the_placed_bytes_copy_fill_and_compare() {
        use std::ffi::{c_int, c_void};
        type Move = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void;
        type Set = unsafe extern "C" fn(*mut c_void, c_int, usize) -> *mut c_void;
        type Compare = unsafe extern "C" fn(*const c_void, *const c_void, usize) -> c_int;
        let [move_, set, compare] = placed(&[("own", 1), ("go_move", 0), ("go_set", 0), ("go_compare", 0)]).expect("placed");
        // SAFETY: the three routines, by their signatures.
        let (move_, set, compare) = unsafe { (std::mem::transmute::<usize, Move>(move_), std::mem::transmute::<usize, Set>(set), std::mem::transmute::<usize, Compare>(compare)) };
        let from: Vec<u8> = (0..1024u32).map(|i| (i * 31 + 7) as u8).collect();
        for n in 0..=700usize {
            // SAFETY: buffers of this test's own, long enough for every length and place below.
            unsafe {
                let mut to = vec![0xA5u8; 1024];
                assert_eq!(move_(to.as_mut_ptr().add(3).cast(), from.as_ptr().add(5).cast(), n), to.as_mut_ptr().add(3).cast());
                assert!(to[3..3 + n] == from[5..5 + n] && to[..3] == [0xA5; 3] && to[3 + n..].iter().all(|b| *b == 0xA5), "copy of {n}");
                for (to_at, from_at) in [(40usize, 33usize), (33, 40)] {
                    let mut both = from.clone();
                    let mut want = from.clone();
                    want.copy_within(from_at..from_at + n, to_at);
                    move_(both.as_mut_ptr().add(to_at).cast(), both.as_ptr().add(from_at).cast(), n);
                    assert!(both == want, "move of {n} from {from_at} to {to_at}");
                }
                let mut filled = vec![0xA5u8; 1024];
                assert_eq!(set(filled.as_mut_ptr().add(9).cast(), 0x1C3, n), filled.as_mut_ptr().add(9).cast());
                assert!(filled[9..9 + n].iter().all(|b| *b == 0xC3) && filled[..9] == [0xA5; 9] && filled[9 + n..].iter().all(|b| *b == 0xA5), "fill of {n}");
                let mut other = from.clone();
                assert_eq!(compare(from.as_ptr().cast(), other.as_ptr().cast(), n), 0, "alike, {n}");
                if n > 0 {
                    other[n - 1] = other[n - 1].wrapping_add(1);
                    let want = from[n - 1].cmp(&other[n - 1]) as c_int;
                    assert_eq!(compare(from.as_ptr().cast(), other.as_ptr().cast(), n), want, "the last of {n} differs");
                    assert_eq!(compare(from.as_ptr().cast(), other.as_ptr().cast(), n - 1), 0, "one before it, {n}");
                }
            }
        }
    }
}

/// The native ARM64 build: the front as it is used there, x86-64 bytes that copy by the placed routine (x86-64 bytes
/// too) and go over to a native function to mark. One copy into a heap and one beside it.
#[cfg(all(test, windows, target_arch = "arm64ec"))]
mod native_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

    static MARKED_AT: AtomicUsize = AtomicUsize::new(0);
    static MARKED_LEN: AtomicUsize = AtomicUsize::new(0);
    static TIMES: AtomicUsize = AtomicUsize::new(0);

    extern "system" fn mark(to: *mut u8, n: usize) {
        MARKED_AT.store(to as usize, Relaxed);
        MARKED_LEN.store(n, Relaxed);
        TIMES.fetch_add(1, Relaxed);
    }

    #[test]
    fn the_front_copies_in_x86_code_and_marks_in_native_code() {
        type Front = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
        static LEN: AtomicU64 = AtomicU64::new(0);
        static START: AtomicU64 = AtomicU64::new(0);
        let [own_move, set, compare] = placed(&[("own", 1), ("go_move", 0), ("go_set", 0), ("go_compare", 0)]).expect("placed");
        let front = placed_front(own_move, [(&raw const LEN) as usize, (&raw const START) as usize], mark as *const () as usize).expect("the front");
        // SAFETY: the front, by its signature.
        let front = unsafe { std::mem::transmute::<usize, Front>(front) };
        let from: Vec<u8> = (0..200u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut memory = vec![0u8; 1024];
        let base = memory.as_mut_ptr() as usize;
        START.store((base + 256) as u64, Relaxed);
        LEN.store(96, Relaxed);
        // What the caller holds over the call: eight words and four numbers that the compiler has in registers a call
        // keeps, or on the stack. (Which of the two is the compiler's choice: this sees a register spoilt only where
        // one of them is in it.)
        let held: [u64; 8] = std::array::from_fn(|i| std::hint::black_box(0x1111_1111_1111_1111 * (i as u64 + 1)));
        let numbers: [f64; 4] = std::array::from_fn(|i| std::hint::black_box(1.5 + i as f64));
        // SAFETY: inside the memory, from a buffer of 200 bytes.
        unsafe {
            for round in 1..=1000usize {
                memory[300..450].fill(0);
                assert_eq!(front((base + 300) as *mut u8, from.as_ptr(), 150) as usize, base + 300, "round {round}");
                assert_eq!(TIMES.load(Relaxed), round);
            }
            TIMES.store(1, Relaxed);
            for (i, word) in held.iter().enumerate() {
                assert_eq!(*word, 0x1111_1111_1111_1111 * (i as u64 + 1), "a word held over the calls");
            }
            for (i, number) in numbers.iter().enumerate() {
                assert_eq!(*number, 1.5 + i as f64, "a number held over the calls");
            }
            assert_eq!((TIMES.load(Relaxed), MARKED_AT.load(Relaxed), MARKED_LEN.load(Relaxed)), (1, base + 300, 150));
            assert_eq!(front((base + 600) as *mut u8, from.as_ptr(), 150) as usize, base + 600);
            assert_eq!(TIMES.load(Relaxed), 1, "beside the heap: not marked");
            assert!(memory[300..450] == from[..150] && memory[600..750] == from[..150] && memory[450..600].iter().all(|b| *b == 0));
            // The fill and the compare, bytes too, called from native code here.
            type Set = unsafe extern "C" fn(*mut std::ffi::c_void, std::ffi::c_int, usize) -> *mut std::ffi::c_void;
            type Compare = unsafe extern "C" fn(*const std::ffi::c_void, *const std::ffi::c_void, usize) -> std::ffi::c_int;
            let (set, compare) = (std::mem::transmute::<usize, Set>(set), std::mem::transmute::<usize, Compare>(compare));
            set(memory.as_mut_ptr().add(800).cast(), 0x5A, 100);
            assert!(memory[800..900].iter().all(|b| *b == 0x5A) && memory[799] == 0 && memory[900] == 0);
            assert_eq!(compare(memory.as_ptr().add(300).cast(), from.as_ptr().cast(), 150), 0);
            assert_ne!(compare(memory.as_ptr().add(301).cast(), from.as_ptr().cast(), 150), 0);
        }
    }
}
