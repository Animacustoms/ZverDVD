//! `VICTORY_OWN_COPY=1` in the native ARM64 build of the program (ARM64EC): `memcpy`, `memmove`, `memset` and `memcmp` of
//! the program's own, in place of the C library's, for the program's own code.
//!
//! The x86-64 build has these in x86-64 assembly (`own.rs`), for itself and for the title. In the native build the
//! title's calls go to that assembly as bytes (`apps/victory/src/own_copy.rs`), and our own code, which is native,
//! went on calling the C library: in an ARM64 Wine that is plain C, eight bytes a step (`dlls/msvcrt/string.c`, the
//! SSE branch is off for this target), reached by an import. These are the same four in ARM64 code.
//!
//! As in `own.rs`: the four names are defined here, so the linker takes them before the import library's for all of
//! the program; without the switch each goes on to the library's function; `memcpy` is `memmove`; the compare answers
//! -1, 0 or 1. The bodies are assembly inside functions of Rust: a loop in Rust that copies is turned by the compiler
//! into a call of `memcpy`, which would be the function itself, and the functions are Rust's so that the compiler
//! makes for them what an ARM64EC function needs to be called from either kind of code.
//!
//! Registers: x0 to x10 and v0 to v7 alone, which a call does not keep and ARM64EC code may use.
//!
//! No load or store of a pair of vector registers (`ldp q`, `stp q`), though that is the usual way of ARM64: in this
//! process they cost about 2.3 ns each, measured, where one register costs a tenth of it and a pair of general ones
//! likewise: 64 bytes by two pairs each way 11.3 ns, by four and four single ones 2.2 ns, whatever the addresses.
//! (The C library's own copy is as slow for the same reason: its loop of words was made into such pairs.)
//!
//! As in `own.rs`, and for its reason: a copy or a fill of 1, 2, 4, 8 or 16 bytes is one store, one of 3 or 12 are
//! stores that do not meet. A second store over the first would write the same bytes again, over what another thread
//! may have put there in between; this code writes into the title's memory as the title's own does. The other short
//! lengths do write their middle twice.

use std::arch::asm;
use std::ffi::{CStr, c_int, c_void};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicPtr, AtomicU8};

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

type Move = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void;
type Set = unsafe extern "C" fn(*mut c_void, c_int, usize) -> *mut c_void;
type Compare = unsafe extern "C" fn(*const c_void, *const c_void, usize) -> c_int;

/// 1 once the switch was read and is on; the functions look at it first.
static OWN: AtomicU8 = AtomicU8::new(0);

/// Where the functions go while [`OWN`] is 0: at first to the ones that read the switch, then to the library's.
static GO_MOVE: AtomicPtr<c_void> = AtomicPtr::new(first_move as *const () as *mut c_void);
static GO_SET: AtomicPtr<c_void> = AtomicPtr::new(first_set as *const () as *mut c_void);
static GO_COMPARE: AtomicPtr<c_void> = AtomicPtr::new(first_compare as *const () as *mut c_void);

/// The library's own function, by its name.
fn library(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: NUL-ended names; the program imports from this DLL, so it is loaded.
    unsafe {
        let dll = GetModuleHandleA(c"ucrtbase.dll".as_ptr().cast());
        if dll.is_null() {
            return None;
        }
        GetProcAddress(dll, name.as_ptr().cast()).map(|f| f as *mut c_void)
    }
}

/// Reads the switch, as `own.rs` does: copies made meanwhile are our functions', which are right either way, so a copy
/// made in here does not come back in here.
#[cold]
#[inline(never)]
fn decide() {
    GO_MOVE.store(own_move as *const () as *mut c_void, Relaxed);
    GO_SET.store(own_set as *const () as *mut c_void, Relaxed);
    GO_COMPARE.store(own_compare as *const () as *mut c_void, Relaxed);
    // (`VICTORY_OWN_COPY_OURS=0` with the switch: the title's calls alone get x86-64 code of the program's own, and the
    // program's own code keeps the library's, as it was before these were written: to tell what each of the two gives.)
    if super::imp::asked(&super::imp::wide(b"VICTORY_OWN_COPY\0"), b"1") && !super::imp::asked(&super::imp::wide(b"VICTORY_OWN_COPY_OURS\0"), b"0") {
        OWN.store(1, Relaxed);
        return;
    }
    // A name the library does not have stays ours.
    for (name, go) in [(c"memmove", &GO_MOVE), (c"memset", &GO_SET), (c"memcmp", &GO_COMPARE)] {
        if let Some(f) = library(name) {
            go.store(f, Relaxed);
        }
    }
}

unsafe extern "C" fn first_move(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void {
    decide();
    // SAFETY: `decide` left a `memmove` there; the arguments are the caller's.
    unsafe { std::mem::transmute::<*mut c_void, Move>(GO_MOVE.load(Relaxed))(to, from, n) }
}

unsafe extern "C" fn first_set(to: *mut c_void, byte: c_int, n: usize) -> *mut c_void {
    decide();
    // SAFETY: as above, a `memset`.
    unsafe { std::mem::transmute::<*mut c_void, Set>(GO_SET.load(Relaxed))(to, byte, n) }
}

unsafe extern "C" fn first_compare(a: *const c_void, b: *const c_void, n: usize) -> c_int {
    decide();
    // SAFETY: as above, a `memcmp`.
    unsafe { std::mem::transmute::<*mut c_void, Compare>(GO_COMPARE.load(Relaxed))(a, b, n) }
}

/// Whether the program's copies are its own (`VICTORY_OWN_COPY=1`).
pub fn on() -> bool {
    if OWN.load(Relaxed) == 0 && GO_MOVE.load(Relaxed) == first_move as *const () as *mut c_void {
        decide();
    }
    OWN.load(Relaxed) == 1
}

/// # Safety
/// As the C library's `memcpy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcpy(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void {
    // (Not a call of `memmove` by its name: that is one the compiler knows and may put something of its own for.)
    if OWN.load(Relaxed) == 0 {
        // SAFETY: a `memmove`: the library's, or the one that reads the switch first; the caller's arguments.
        return unsafe { std::mem::transmute::<*mut c_void, Move>(GO_MOVE.load(Relaxed))(to, from, n) };
    }
    // SAFETY: the caller's.
    unsafe { own_move(to, from, n) }
}

/// # Safety
/// As the C library's `memmove`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memmove(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void {
    if OWN.load(Relaxed) == 0 {
        // SAFETY: a `memmove`: the library's, or the one that reads the switch first; the caller's arguments.
        return unsafe { std::mem::transmute::<*mut c_void, Move>(GO_MOVE.load(Relaxed))(to, from, n) };
    }
    // SAFETY: the caller's.
    unsafe { own_move(to, from, n) }
}

/// # Safety
/// As the C library's `memset`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset(to: *mut c_void, byte: c_int, n: usize) -> *mut c_void {
    if OWN.load(Relaxed) == 0 {
        // SAFETY: a `memset`, as above.
        return unsafe { std::mem::transmute::<*mut c_void, Set>(GO_SET.load(Relaxed))(to, byte, n) };
    }
    // SAFETY: the caller's.
    unsafe { own_set(to, byte, n) }
}

/// # Safety
/// As the C library's `memcmp`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> c_int {
    if OWN.load(Relaxed) == 0 {
        // SAFETY: a `memcmp`, as above.
        return unsafe { std::mem::transmute::<*mut c_void, Compare>(GO_COMPARE.load(Relaxed))(a, b, n) };
    }
    // SAFETY: the caller's.
    unsafe { own_compare(a, b, n) }
}

/// The move. Up to 128 bytes all are read before any is written, so it does not matter how the two lie; 1, 2, 4, 8
/// and 16 bytes are one store, 3 and 12 stores that do not meet (the file's head says why). Above that 64
/// bytes a step, each step read whole before it is written: from the start where the target lies before the source
/// or does not reach into it, else from the end; the 64 bytes at the other end are read before the first step and
/// written after the last, over what the last step wrote of them.
///
/// # Safety
/// As `memmove`.
#[inline(never)]
pub(crate) unsafe extern "C" fn own_move(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void {
    // SAFETY: reads `n` bytes at `from` and writes `n` at `to`, which the caller gives; no stack, no register a call keeps.
    unsafe {
        asm!(
            "cmp x2, #16",
            "b.hi 20f",
            // 0 to 16 bytes.
            "cmp x2, #8",
            "b.lo 10f",
            // 8 to 16. (A load changes no flags: 8 itself is one store.)
            "ldr x3, [x1]",
            "b.eq 12f",
            "cmp x2, #16",
            "b.eq 17f",
            "cmp x2, #12",
            "b.eq 13f",
            "add x5, x1, x2",
            "ldur x4, [x5, #-8]",
            "add x6, x0, x2",
            "str x3, [x0]",
            "stur x4, [x6, #-8]",
            "b 99f",
            "12:",
            "str x3, [x0]",
            "b 99f",
            // 12: 8 and 4, which do not meet.
            "13:",
            "ldr w4, [x1, #8]",
            "str x3, [x0]",
            "str w4, [x0, #8]",
            "b 99f",
            // 16: one store.
            "17:",
            "ldr q0, [x1]",
            "str q0, [x0]",
            "b 99f",
            "10:",
            "cmp x2, #4",
            "b.lo 11f",
            // 4 to 7; 4 itself is one store.
            "ldr w3, [x1]",
            "b.eq 14f",
            "add x5, x1, x2",
            "ldur w4, [x5, #-4]",
            "add x6, x0, x2",
            "str w3, [x0]",
            "stur w4, [x6, #-4]",
            "b 99f",
            "14:",
            "str w3, [x0]",
            "b 99f",
            "11:",
            "cbz x2, 99f",
            "cmp x2, #2",
            "b.lo 15f",
            "b.eq 16f",
            // 3: three bytes, each read before any is written.
            "ldrb w3, [x1]",
            "ldrb w4, [x1, #1]",
            "ldrb w8, [x1, #2]",
            "strb w3, [x0]",
            "strb w4, [x0, #1]",
            "strb w8, [x0, #2]",
            "b 99f",
            "15:",
            "ldrb w3, [x1]",
            "strb w3, [x0]",
            "b 99f",
            "16:",
            "ldrh w3, [x1]",
            "strh w3, [x0]",
            "b 99f",
            "20:",
            "add x5, x1, x2",
            "add x6, x0, x2",
            "cmp x2, #32",
            "b.hi 30f",
            // 17 to 32.
            "ldr q0, [x1]",
            "ldur q1, [x5, #-16]",
            "str q0, [x0]",
            "stur q1, [x6, #-16]",
            "b 99f",
            "30:",
            "cmp x2, #64",
            "b.hi 40f",
            // 33 to 64.
            "ldr q0, [x1]",
            "ldr q1, [x1, #16]",
            "ldur q2, [x5, #-32]",
            "ldur q3, [x5, #-16]",
            "str q0, [x0]",
            "str q1, [x0, #16]",
            "stur q2, [x6, #-32]",
            "stur q3, [x6, #-16]",
            "b 99f",
            "40:",
            "cmp x2, #128",
            "b.hi 50f",
            // 65 to 128.
            "ldr q0, [x1]",
            "ldr q1, [x1, #16]",
            "ldr q2, [x1, #32]",
            "ldr q3, [x1, #48]",
            "ldur q4, [x5, #-64]",
            "ldur q5, [x5, #-48]",
            "ldur q6, [x5, #-32]",
            "ldur q7, [x5, #-16]",
            "str q0, [x0]",
            "str q1, [x0, #16]",
            "str q2, [x0, #32]",
            "str q3, [x0, #48]",
            "stur q4, [x6, #-64]",
            "stur q5, [x6, #-48]",
            "stur q6, [x6, #-32]",
            "stur q7, [x6, #-16]",
            "b 99f",
            "50:",
            // More than 128. From the start unless the target begins inside the source.
            "sub x7, x0, x1",
            "cmp x7, x2",
            "b.lo 60f",
            // From the start: the last 64 bytes first into registers.
            "ldur q4, [x5, #-64]",
            "ldur q5, [x5, #-48]",
            "ldur q6, [x5, #-32]",
            "ldur q7, [x5, #-16]",
            "mov x8, x0",
            "mov x9, x1",
            "sub x10, x6, #64",
            "51:",
            "ldr q0, [x9]",
            "ldr q1, [x9, #16]",
            "ldr q2, [x9, #32]",
            "ldr q3, [x9, #48]",
            "add x9, x9, #64",
            "str q0, [x8]",
            "str q1, [x8, #16]",
            "str q2, [x8, #32]",
            "str q3, [x8, #48]",
            "add x8, x8, #64",
            "cmp x8, x10",
            "b.lo 51b",
            "stur q4, [x6, #-64]",
            "stur q5, [x6, #-48]",
            "stur q6, [x6, #-32]",
            "stur q7, [x6, #-16]",
            "b 99f",
            "60:",
            // From the end: the first 64 bytes first into registers.
            "ldr q4, [x1]",
            "ldr q5, [x1, #16]",
            "ldr q6, [x1, #32]",
            "ldr q7, [x1, #48]",
            "mov x8, x6",
            "mov x9, x5",
            "add x10, x0, #64",
            "61:",
            "ldur q0, [x9, #-64]",
            "ldur q1, [x9, #-48]",
            "ldur q2, [x9, #-32]",
            "ldur q3, [x9, #-16]",
            "sub x9, x9, #64",
            "stur q0, [x8, #-64]",
            "stur q1, [x8, #-48]",
            "stur q2, [x8, #-32]",
            "stur q3, [x8, #-16]",
            "sub x8, x8, #64",
            "cmp x8, x10",
            "b.hi 61b",
            "str q4, [x0]",
            "str q5, [x0, #16]",
            "str q6, [x0, #32]",
            "str q7, [x0, #48]",
            "99:",
            in("x0") to,
            in("x1") from,
            in("x2") n,
            out("x3") _, out("x4") _, out("x5") _, out("x6") _, out("x7") _, out("x8") _, out("x9") _, out("x10") _,
            out("v0") _, out("v1") _, out("v2") _, out("v3") _, out("v4") _, out("v5") _, out("v6") _, out("v7") _,
            options(nostack),
        );
    }
    to
}

/// The fill: as the move's short ways up to 64 bytes; above that 64 a step from the start, and the last 64.
///
/// # Safety
/// As `memset`.
#[inline(never)]
pub(crate) unsafe extern "C" fn own_set(to: *mut c_void, byte: c_int, n: usize) -> *mut c_void {
    // SAFETY: writes `n` bytes at `to`, which the caller gives; no stack, no register a call keeps.
    unsafe {
        asm!(
            "and x1, x1, #0xff",
            "mov x3, #0x0101010101010101",
            "mul x3, x1, x3",
            "add x6, x0, x2",
            "cmp x2, #16",
            "b.hi 20f",
            "cmp x2, #8",
            "b.lo 10f",
            // 8 to 16: 8 and 16 are one store, 12 is 8 and 4.
            "b.eq 12f",
            "cmp x2, #16",
            "b.eq 17f",
            "cmp x2, #12",
            "b.eq 13f",
            "str x3, [x0]",
            "stur x3, [x6, #-8]",
            "b 99f",
            "12:",
            "str x3, [x0]",
            "b 99f",
            "13:",
            "str x3, [x0]",
            "str w3, [x0, #8]",
            "b 99f",
            "17:",
            "dup v0.16b, w3",
            "str q0, [x0]",
            "b 99f",
            "10:",
            "cmp x2, #4",
            "b.lo 11f",
            "str w3, [x0]",
            "b.eq 99f",
            "stur w3, [x6, #-4]",
            "b 99f",
            "11:",
            "cbz x2, 99f",
            "cmp x2, #2",
            "b.lo 15f",
            "b.eq 16f",
            "strb w3, [x0]",
            "strb w3, [x0, #1]",
            "strb w3, [x0, #2]",
            "b 99f",
            "15:",
            "strb w3, [x0]",
            "b 99f",
            "16:",
            "strh w3, [x0]",
            "b 99f",
            "20:",
            "dup v0.16b, w3",
            "cmp x2, #32",
            "b.hi 30f",
            "str q0, [x0]",
            "stur q0, [x6, #-16]",
            "b 99f",
            "30:",
            "cmp x2, #64",
            "b.hi 40f",
            "str q0, [x0]",
            "str q0, [x0, #16]",
            "stur q0, [x6, #-32]",
            "stur q0, [x6, #-16]",
            "b 99f",
            "40:",
            "mov x8, x0",
            "sub x10, x6, #64",
            "41:",
            "str q0, [x8]",
            "str q0, [x8, #16]",
            "str q0, [x8, #32]",
            "str q0, [x8, #48]",
            "add x8, x8, #64",
            "cmp x8, x10",
            "b.lo 41b",
            "stur q0, [x6, #-64]",
            "stur q0, [x6, #-48]",
            "stur q0, [x6, #-32]",
            "stur q0, [x6, #-16]",
            "99:",
            in("x0") to,
            inout("x1") byte as u64 => _,
            in("x2") n,
            out("x3") _, out("x6") _, out("x7") _, out("x8") _, out("x10") _,
            out("v0") _,
            options(nostack),
        );
    }
    to
}

/// The compare: 8 bytes a step, then what is left a byte at a time; where two words differ, the first byte that does
/// decides, as numbers without a sign. -1, 0 or 1, as Wine's answers. No byte outside the two is read.
///
/// # Safety
/// As `memcmp`.
#[inline(never)]
pub(crate) unsafe extern "C" fn own_compare(a: *const c_void, b: *const c_void, n: usize) -> c_int {
    let answer: i64;
    // SAFETY: reads `n` bytes at each of the two, which the caller gives; no stack, no register a call keeps.
    unsafe {
        asm!(
            "mov x8, #0",
            "2:",
            "cmp x2, #8",
            "b.lo 5f",
            "ldr x3, [x0], #8",
            "ldr x4, [x1], #8",
            "sub x2, x2, #8",
            "cmp x3, x4",
            "b.eq 2b",
            // The first byte that differs is the lowest in memory: the highest once the words are turned round.
            "rev x3, x3",
            "rev x4, x4",
            "cmp x3, x4",
            "b 8f",
            "5:",
            "cbz x2, 9f",
            "ldrb w3, [x0], #1",
            "ldrb w4, [x1], #1",
            "sub x2, x2, #1",
            "cmp w3, w4",
            "b.eq 5b",
            "8:",
            "mov x8, #1",
            "cneg x8, x8, lo",
            "9:",
            inout("x0") a => _,
            inout("x1") b => _,
            inout("x2") n => _,
            out("x3") _, out("x4") _,
            out("x8") answer,
            options(nostack, readonly),
        );
    }
    answer as c_int
}

// The tests `own.rs` has for its three, with these three in their place: every place within 16 bytes, a store into a
// closed page, the bytes around a range, and that the program's names are these and follow the switch.
#[cfg(test)]
use {own_compare as victory_own_compare, own_move as victory_own_move, own_set as victory_own_set};
#[cfg(test)]
#[path = "own_tests.rs"]
mod as_own;

#[cfg(test)]
mod tests {
    use super::*;

    /// The three, called as they are with the switch on, against the standard library's ways at every length from 0 to
    /// 700: a copy between two buffers, a move over itself both ways at several distances, a fill, and a compare of
    /// two alike and of two that differ in their last byte or in one before it.
    #[test]
    fn they_copy_fill_and_compare_at_every_length() {
        let from: Vec<u8> = (0..2048u32).map(|i| (i * 31 + 7) as u8).collect();
        for n in 0..=700usize {
            // SAFETY: buffers of this test's own, long enough for every length and place below.
            unsafe {
                let mut to = vec![0xA5u8; 1024];
                assert_eq!(own_move(to.as_mut_ptr().add(3).cast(), from.as_ptr().add(5).cast(), n), to.as_mut_ptr().add(3).cast());
                assert!(to[3..3 + n] == from[5..5 + n] && to[..3] == [0xA5; 3] && to[3 + n..].iter().all(|b| *b == 0xA5), "copy of {n}");
                for distance in [1usize, 7, 8, 15, 16, 31, 63, 64, 65, 200] {
                    for (to_at, from_at) in [(300 + distance, 300), (300, 300 + distance)] {
                        let mut both = from.clone();
                        let mut want = from.clone();
                        want.copy_within(from_at..from_at + n, to_at);
                        own_move(both.as_mut_ptr().add(to_at).cast(), both.as_ptr().add(from_at).cast(), n);
                        assert!(both == want, "move of {n} from {from_at} to {to_at}");
                    }
                }
                let mut filled = vec![0xA5u8; 1024];
                assert_eq!(own_set(filled.as_mut_ptr().add(9).cast(), 0x1C3, n), filled.as_mut_ptr().add(9).cast());
                assert!(filled[9..9 + n].iter().all(|b| *b == 0xC3) && filled[..9] == [0xA5; 9] && filled[9 + n..].iter().all(|b| *b == 0xA5), "fill of {n}");
                let mut other = from.clone();
                assert_eq!(own_compare(from.as_ptr().cast(), other.as_ptr().cast(), n), 0, "alike, {n}");
                for back in 1..=n.min(9) {
                    let at = n - back;
                    for step in [1u8, 0x80, 0xFF] {
                        other[at] = from[at].wrapping_add(step);
                        let want = from[..n].cmp(&other[..n]) as c_int;
                        assert_eq!(own_compare(from.as_ptr().cast(), other.as_ptr().cast(), n), want, "byte {at} of {n} by {step}");
                        assert_eq!(own_compare(other.as_ptr().cast(), from.as_ptr().cast(), n), -want, "the other way, byte {at} of {n}");
                        assert_eq!(own_compare(from.as_ptr().cast(), other.as_ptr().cast(), at), 0, "before it, {at}");
                    }
                    other[at] = from[at];
                }
            }
        }
    }
}
