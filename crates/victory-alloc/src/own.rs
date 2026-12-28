//! `VICTORY_OWN_COPY=1` (off by default): `memcpy`, `memmove`, `memset` and
//! `memcmp` of the program's own, in place of the C library's.
//!
//! The library's lie in Wine's `ucrtbase.dll`. Under an ARM64 Wine that DLL
//! is ARM64 code, and each call from x86-64 code goes over the boundary
//! between the two: a copy of 64 bytes took 43 ns there, where it takes 6.6
//! under Rosetta (measured 26 December 2026, M1 Max). The program makes
//! some hundred thousand such copies a frame, most of 144 to 192 bytes.
//!
//! The four names are defined here, so the linker takes these before the
//! import library's, for all of the program: our code, the standard library
//! and mimalloc. Without the switch each goes on to the library's function
//! (one compare and one jump, where the import's jump was). The title's own
//! imports are bound to them by `victory_gpu::heap_reports::import`.
//!
//! - Assembly, not Rust: the compiler turns a copying loop into a call of
//!   `memcpy`, which would be the function itself.
//! - `memcpy` is `memmove`: today's Wine has it so, and the title may lean
//!   on it.
//! - No store is wider than 16 bytes. Rosetta cannot take a fault in the
//!   second page of a 32-byte store (`victory-loader`'s `wide`), and the
//!   page guards make such faults.
//! - They use no stack and no register that a call keeps, so they need no
//!   unwind data: a fault in them unwinds as from any leaf function.

use std::ffi::{CStr, c_int, c_void};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicPtr, AtomicU8};

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

type Move = unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> *mut c_void;
type Set = unsafe extern "C" fn(*mut c_void, c_int, usize) -> *mut c_void;
type Compare = unsafe extern "C" fn(*const c_void, *const c_void, usize) -> c_int;

/// 1 once the switch was read and is on; the functions look at it first.
static OWN: AtomicU8 = AtomicU8::new(0);

/// Where the functions go while [`OWN`] is 0: at first to the ones that read
/// the switch, then to the library's.
static GO_MOVE: AtomicPtr<c_void> = AtomicPtr::new(first_move as *const () as *mut c_void);
static GO_SET: AtomicPtr<c_void> = AtomicPtr::new(first_set as *const () as *mut c_void);
static GO_COMPARE: AtomicPtr<c_void> = AtomicPtr::new(first_compare as *const () as *mut c_void);

unsafe extern "C" {
    fn victory_own_move(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
    fn victory_own_set(to: *mut c_void, byte: c_int, n: usize) -> *mut c_void;
    fn victory_own_compare(a: *const c_void, b: *const c_void, n: usize) -> c_int;
}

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

/// Reads the switch. The first copy of the process comes here, before
/// `main`; threads that race read the same environment and decide alike.
/// Copies made meanwhile are our functions', which are right either way, so
/// a copy made in here does not come back in here.
#[cold]
#[inline(never)]
fn decide() {
    GO_MOVE.store(victory_own_move as *const () as *mut c_void, Relaxed);
    GO_SET.store(victory_own_set as *const () as *mut c_void, Relaxed);
    GO_COMPARE.store(victory_own_compare as *const () as *mut c_void, Relaxed);
    if super::imp::asked(&super::imp::wide(b"VICTORY_OWN_COPY\0"), b"1") {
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

/// For the test that holds the bytes the native ARM64 build has to these functions (`apps/victory`'s `own_copy`):
/// where the three stand, the first of them, and the words they read, by the names the bytes have for them.
#[doc(hidden)]
pub fn assemblers() -> (*const u8, [(&'static str, u64); 4]) {
    unsafe extern "C" {
        fn memcpy(to: *mut c_void, from: *const c_void, n: usize) -> *mut c_void;
    }
    let names = [
        ("own", (&raw const OWN) as u64),
        ("go_move", (&raw const GO_MOVE) as u64),
        ("go_set", (&raw const GO_SET) as u64),
        ("go_compare", (&raw const GO_COMPARE) as u64),
    ];
    (memcpy as *const u8, names)
}

/// Whether the program's copies are its own (`VICTORY_OWN_COPY=1`).
pub fn on() -> bool {
    if OWN.load(Relaxed) == 0 && GO_MOVE.load(Relaxed) == first_move as *const () as *mut c_void {
        decide();
    }
    OWN.load(Relaxed) == 1
}

// rcx, rdx, r8: the arguments; rax: the first of them, given back.
//
// The move: up to 64 bytes are all read before any is written, so it does
// not matter how the two lie. Above that 64 bytes a step, each step read
// whole before it is written: from the end where the target begins inside
// the source, else from the start. What a step has not reached yet is then
// still as it was, and the last 1 to 64 bytes go the short way. From 512
// bytes on the stores of the steps lie on multiples of 16 (elsewhere a copy
// of 4 KiB took a third longer than the library's under Rosetta): the 16
// bytes at the end begun with are read first and written once the first step
// is read, so nothing is written that is still to be read; the first step
// writes up to 15 of them again. A copy of 1,
// 2, 4, 8 or 16 bytes is one store (`je` by the compare before the stores,
// which change no flags), one of 3 or 12 two that do not meet: a second store
// over the first would write the same bytes again, over what another thread
// may have put there in between. The other short lengths do write their
// middle twice.
std::arch::global_asm!(
    ".text",
    ".globl memcpy",
    ".def memcpy; .scl 2; .type 32; .endef",
    ".globl memmove",
    ".def memmove; .scl 2; .type 32; .endef",
    ".globl victory_own_move",
    ".def victory_own_move; .scl 2; .type 32; .endef",
    ".p2align 5",
    "memcpy:",
    "memmove:",
    "cmp byte ptr [rip + {own}], 0",
    "je 90f",
    "victory_own_move:",
    "mov rax, rcx",
    "20:",
    "cmp r8, 16",
    "jb 60f",
    "cmp r8, 32",
    "ja 30f",
    "movups xmm0, [rdx]",
    "movups xmm1, [rdx + r8 - 16]",
    "cmp r8, 16",
    "movups [rcx], xmm0",
    "je 63f",
    "movups [rcx + r8 - 16], xmm1",
    "ret",
    "30:",
    "cmp r8, 64",
    "ja 40f",
    "movups xmm0, [rdx]",
    "movups xmm1, [rdx + 16]",
    "movups xmm2, [rdx + r8 - 32]",
    "movups xmm3, [rdx + r8 - 16]",
    "movups [rcx], xmm0",
    "movups [rcx + 16], xmm1",
    "movups [rcx + r8 - 32], xmm2",
    "movups [rcx + r8 - 16], xmm3",
    "ret",
    "40:",
    "mov r9, rcx",
    "sub r9, rdx",
    "cmp r9, r8",
    "jb 50f",
    "cmp r8, 512",
    "jae 44f",
    "41:",
    "movups xmm0, [rdx]",
    "movups xmm1, [rdx + 16]",
    "movups xmm2, [rdx + 32]",
    "movups xmm3, [rdx + 48]",
    "movups [rcx], xmm0",
    "movups [rcx + 16], xmm1",
    "movups [rcx + 32], xmm2",
    "movups [rcx + 48], xmm3",
    "add rdx, 64",
    "add rcx, 64",
    "sub r8, 64",
    "cmp r8, 64",
    "ja 41b",
    "jmp 20b",
    // From the start, 512 bytes or more: the target to a multiple of 16.
    "44:",
    "mov r10, rcx",
    "neg r10",
    "and r10, 15",
    "je 45f",
    "movups xmm4, [rdx]",
    "add rdx, r10",
    "movups xmm0, [rdx]",
    "movups xmm1, [rdx + 16]",
    "movups xmm2, [rdx + 32]",
    "movups xmm3, [rdx + 48]",
    "movups [rcx], xmm4",
    "add rcx, r10",
    "sub r8, r10",
    "jmp 46f",
    ".p2align 5",
    "45:",
    "movups xmm0, [rdx]",
    "movups xmm1, [rdx + 16]",
    "movups xmm2, [rdx + 32]",
    "movups xmm3, [rdx + 48]",
    "46:",
    "movaps [rcx], xmm0",
    "movaps [rcx + 16], xmm1",
    "movaps [rcx + 32], xmm2",
    "movaps [rcx + 48], xmm3",
    "add rdx, 64",
    "add rcx, 64",
    "sub r8, 64",
    "cmp r8, 64",
    "ja 45b",
    "jmp 20b",
    // From the end, 512 bytes or more: the target's end to a multiple of 16.
    "54:",
    "lea r10, [rcx + r8]",
    "and r10, 15",
    "je 55f",
    "movups xmm4, [rdx + r8 - 16]",
    "lea r11, [rcx + r8 - 16]",
    "sub r8, r10",
    "movups xmm0, [rdx + r8 - 16]",
    "movups xmm1, [rdx + r8 - 32]",
    "movups xmm2, [rdx + r8 - 48]",
    "movups xmm3, [rdx + r8 - 64]",
    "movups [r11], xmm4",
    "jmp 56f",
    ".p2align 5",
    "55:",
    "movups xmm0, [rdx + r8 - 16]",
    "movups xmm1, [rdx + r8 - 32]",
    "movups xmm2, [rdx + r8 - 48]",
    "movups xmm3, [rdx + r8 - 64]",
    "56:",
    "movaps [rcx + r8 - 16], xmm0",
    "movaps [rcx + r8 - 32], xmm1",
    "movaps [rcx + r8 - 48], xmm2",
    "movaps [rcx + r8 - 64], xmm3",
    "sub r8, 64",
    "cmp r8, 64",
    "ja 55b",
    "jmp 20b",
    "50:",
    "cmp r8, 512",
    "jae 54b",
    "51:",
    "movups xmm0, [rdx + r8 - 16]",
    "movups xmm1, [rdx + r8 - 32]",
    "movups xmm2, [rdx + r8 - 48]",
    "movups xmm3, [rdx + r8 - 64]",
    "movups [rcx + r8 - 16], xmm0",
    "movups [rcx + r8 - 32], xmm1",
    "movups [rcx + r8 - 48], xmm2",
    "movups [rcx + r8 - 64], xmm3",
    "sub r8, 64",
    "cmp r8, 64",
    "ja 51b",
    "jmp 20b",
    "60:",
    "cmp r8, 8",
    "jb 61f",
    "mov r9, [rdx]",
    "mov r10, [rdx + r8 - 8]",
    "mov [rcx], r9",
    "je 63f",
    "cmp r8, 12",
    "je 66f",
    "mov [rcx + r8 - 8], r10",
    "ret",
    "66:",
    "shr r10, 32",
    "mov [rcx + 8], r10d",
    "ret",
    "61:",
    "cmp r8, 4",
    "jb 62f",
    "mov r9d, [rdx]",
    "mov r10d, [rdx + r8 - 4]",
    "mov [rcx], r9d",
    "je 63f",
    "mov [rcx + r8 - 4], r10d",
    "ret",
    "62:",
    "test r8, r8",
    "je 63f",
    "movzx r9d, byte ptr [rdx]",
    "cmp r8, 2",
    "jb 64f",
    "movzx r9d, word ptr [rdx]",
    "je 65f",
    "movzx r10d, byte ptr [rdx + 2]",
    "mov [rcx + 2], r10b",
    "65:",
    "mov [rcx], r9w",
    "ret",
    "64:",
    "mov [rcx], r9b",
    "63:",
    "ret",
    "90:",
    "jmp qword ptr [rip + {go}]",
    own = sym OWN,
    go = sym GO_MOVE,
);

// The fill: as the move's short ways up to 64 bytes; above that the first 16
// bytes, 64 a step from the next address a multiple of 16, and the last 64.
std::arch::global_asm!(
    ".text",
    ".globl memset",
    ".def memset; .scl 2; .type 32; .endef",
    ".globl victory_own_set",
    ".def victory_own_set; .scl 2; .type 32; .endef",
    ".p2align 5",
    "memset:",
    "cmp byte ptr [rip + {own}], 0",
    "je 90f",
    "victory_own_set:",
    "mov rax, rcx",
    "movzx edx, dl",
    "movabs r9, 0x0101010101010101",
    "imul rdx, r9",
    "cmp r8, 16",
    "jb 60f",
    "movq xmm0, rdx",
    "punpcklqdq xmm0, xmm0",
    "movups [rcx], xmm0",
    "je 63f",
    "movups [rcx + r8 - 16], xmm0",
    "cmp r8, 32",
    "jbe 63f",
    "movups [rcx + 16], xmm0",
    "movups [rcx + r8 - 32], xmm0",
    "cmp r8, 64",
    "jbe 63f",
    "lea r10, [rcx + r8 - 64]",
    "add rcx, 16",
    "and rcx, -16",
    "cmp rcx, r10",
    "jae 42f",
    "41:",
    "movaps [rcx], xmm0",
    "movaps [rcx + 16], xmm0",
    "movaps [rcx + 32], xmm0",
    "movaps [rcx + 48], xmm0",
    "add rcx, 64",
    "cmp rcx, r10",
    "jb 41b",
    "42:",
    "movups [r10], xmm0",
    "movups [r10 + 16], xmm0",
    "movups [r10 + 32], xmm0",
    "movups [r10 + 48], xmm0",
    "ret",
    "60:",
    "cmp r8, 8",
    "jb 61f",
    "mov [rcx], rdx",
    "je 63f",
    "cmp r8, 12",
    "je 66f",
    "mov [rcx + r8 - 8], rdx",
    "ret",
    "66:",
    "mov [rcx + 8], edx",
    "ret",
    "61:",
    "cmp r8, 4",
    "jb 62f",
    "mov [rcx], edx",
    "je 63f",
    "mov [rcx + r8 - 4], edx",
    "ret",
    "62:",
    "test r8, r8",
    "je 63f",
    "cmp r8, 2",
    "jb 64f",
    "mov [rcx], dx",
    "je 63f",
    "mov [rcx + 2], dl",
    "ret",
    "64:",
    "mov [rcx], dl",
    "63:",
    "ret",
    "90:",
    "jmp qword ptr [rip + {go}]",
    own = sym OWN,
    go = sym GO_SET,
);

// The compare: 8 bytes a step; the last step ends at the end, over bytes
// found alike already. No byte outside the two is read. The answer is -1, 0
// or 1, as Wine's is: the title may lean on more than the sign.
std::arch::global_asm!(
    ".text",
    ".globl memcmp",
    ".def memcmp; .scl 2; .type 32; .endef",
    ".globl victory_own_compare",
    ".def victory_own_compare; .scl 2; .type 32; .endef",
    ".p2align 5",
    "memcmp:",
    "cmp byte ptr [rip + {own}], 0",
    "je 90f",
    "victory_own_compare:",
    "cmp r8, 8",
    "jb 60f",
    "lea r11, [r8 - 8]",
    "xor eax, eax",
    "41:",
    "mov r9, [rcx + rax]",
    "mov r10, [rdx + rax]",
    "cmp r9, r10",
    "jne 50f",
    "add rax, 8",
    "cmp rax, r11",
    "jb 41b",
    "mov r9, [rcx + r11]",
    "mov r10, [rdx + r11]",
    "cmp r9, r10",
    "jne 50f",
    "xor eax, eax",
    "ret",
    "50:",
    "bswap r9",
    "bswap r10",
    "cmp r9, r10",
    "sbb eax, eax",
    "or eax, 1",
    "ret",
    "60:",
    "xor r11d, r11d",
    "61:",
    "cmp r11, r8",
    "jae 62f",
    "movzx eax, byte ptr [rcx + r11]",
    "movzx r9d, byte ptr [rdx + r11]",
    "inc r11",
    "cmp eax, r9d",
    "je 61b",
    "sbb eax, eax",
    "or eax, 1",
    "ret",
    "62:",
    "xor eax, eax",
    "ret",
    "90:",
    "jmp qword ptr [rip + {go}]",
    own = sym OWN,
    go = sym GO_COMPARE,
);

#[cfg(test)]
#[path = "own_tests.rs"]
mod tests;
