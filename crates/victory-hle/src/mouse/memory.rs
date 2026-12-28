//! Reads of the title's memory that cannot crash: a page the title freed
//! makes the read fail.
//!
//! The mouse follows the title's own structures from another thread than the
//! one that owns them, so any pointer may be stale by the time it is read.
//! Every read is a copy by instructions that a vectored handler watches (one
//! in the x86-64 build, a few in the native ARM64 one); a fault on any of
//! them goes to the routine's failure return. What a read gives may still be
//! of an object since replaced: callers check what they find.
//!
//! The watched copy is larp's (`crates/larp-hle/src/memcheck.rs`,
//! GPL-3.0-or-later), without its cache of `VirtualQuery` answers: the copy
//! alone decides.

use std::sync::OnceLock;

/// The lowest and past-the-highest addresses a read accepts.
const LOWEST: u64 = 0x1_0000;
const HIGHEST: u64 = 0x8000_0000_0000;

/// A pointer to a structure of the title's may have this value.
pub(super) fn pointer(at: u64) -> bool {
    (LOWEST..HIGHEST).contains(&at) && at & 3 == 0
}

/// Plain data any bits are a value of.
pub(super) trait Plain: Copy + Default {}
impl Plain for u8 {}
impl Plain for u16 {}
impl Plain for i32 {}
impl Plain for u32 {}
impl Plain for u64 {}
impl Plain for f32 {}

/// The value at `at`; `None` where nothing can be read.
///
/// # Safety
/// `at` is not memory that Rust code of this process writes at the same time.
pub(super) unsafe fn read<T: Plain>(at: u64) -> Option<T> {
    let mut value = T::default();
    // SAFETY: the value's own bytes, any of which are a value (`Plain`).
    let bytes =
        unsafe { std::slice::from_raw_parts_mut((&raw mut value).cast::<u8>(), size_of::<T>()) };
    // SAFETY: the caller's promise.
    unsafe { read_bytes(at, bytes) }.then_some(value)
}

/// A pointer at `at` that could be one ([`pointer`]).
///
/// # Safety
/// As [`read`].
pub(super) unsafe fn follow(at: u64) -> Option<u64> {
    // SAFETY: the caller's promise.
    unsafe { read::<u64>(at) }.filter(|&p| pointer(p))
}

/// Fills `to` from `at`; `false` (and `to` in any state) where that cannot
/// be read whole.
///
/// # Safety
/// As [`read`].
pub(crate) unsafe fn read_bytes(at: u64, to: &mut [u8]) -> bool {
    let end = at.checked_add(to.len() as u64);
    if at < LOWEST || end.is_none_or(|end| end > HIGHEST) || !watched() {
        return false;
    }
    // SAFETY: `to` is ours to write; a fault on the title's side ends the
    // copy (the handler is there).
    unsafe { victory_mouse_copy(to.as_mut_ptr(), at as *const u8, to.len()) == 0 }
}

/// Puts `from` at `at`; `false` where that cannot be written whole (some of
/// it may be).
///
/// # Safety
/// `at` is a place of the title's for these bytes, not memory of ours, and
/// nothing else uses it at the same time.
pub(crate) unsafe fn write_bytes(at: u64, from: &[u8]) -> bool {
    let end = at.checked_add(from.len() as u64);
    if at < LOWEST || end.is_none_or(|end| end > HIGHEST) || !watched() {
        return false;
    }
    // SAFETY: the caller's promise; a fault on the title's side ends the copy
    // (the handler is there).
    unsafe { victory_mouse_copy(at as *mut u8, from.as_ptr(), from.len()) == 0 }
}

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".section .text,\"xr\"",
    ".p2align 4",
    ".globl victory_mouse_copy",
    ".def victory_mouse_copy; .scl 2; .type 32; .endef",
    ".seh_proc victory_mouse_copy",
    "victory_mouse_copy:",
    "push rdi",
    ".seh_pushreg rdi",
    "push rsi",
    ".seh_pushreg rsi",
    ".seh_endprologue",
    "mov rdi, rcx",
    "mov rsi, rdx",
    "mov rcx, r8",
    ".globl victory_mouse_copy_at",
    "victory_mouse_copy_at:",
    "rep movsb",
    "xor eax, eax",
    "pop rsi",
    "pop rdi",
    "ret",
    ".globl victory_mouse_copy_fault",
    "victory_mouse_copy_fault:",
    "mov eax, 1",
    "pop rsi",
    "pop rdi",
    "ret",
    ".seh_endproc",
);

/// Where the copy's instructions are in the native ARM64 build of the program (ARM64EC), from the first to past the
/// last, and where a fault in them goes on: the routine below writes them down at every call, before it copies, and the
/// handler reads them. (The same three numbers each time: the routine is one, and is never put into its callers.)
#[cfg(target_arch = "arm64ec")]
static COPY_AT: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// The copy in the native ARM64 build of the program (ARM64EC), where the routine above, x86-64 assembly, cannot be
/// compiled: the same in ARM64 code. By loads and stores that the handler watches ([`watch`]), of eight bytes, of four
/// or of one, as the places and the length allow (a value of the title's that another thread may be writing is then
/// taken whole; found by Nina's review): a fault in any of them goes on at the routine's failure return, with the
/// stack as it was, for the routine uses none. So a
/// page freed while the copy runs ends the copy and nothing else, as in the x86-64 build. 0 when done, 1 when a page
/// faulted. (Until 27 December 2026 this build asked the system about the pages first and then copied plainly, which a
/// page freed in between would have crashed.)
#[cfg(target_arch = "arm64ec")]
#[inline(never)]
unsafe fn victory_mouse_copy(to: *mut u8, from: *const u8, len: usize) -> u32 {
    let failed: u64;
    // SAFETY: the caller's promise for the two places; the three words are ours; a fault of the load or the store is
    // taken by the handler to the label 5, where only `failed` is set, and no stack is used.
    unsafe {
        std::arch::asm!(
            "adr {a}, 2f",
            "adr {b}, 4f",
            "stp {a}, {b}, [{at}]",
            "adr {a}, 5f",
            "str {a}, [{at}, #16]",
            "2:",
            // By words of eight where both places and the length are whole in them, of four where in those: a
            // pointer or a number is then read and written in one step, never half of the old and half of the new.
            "orr {a}, {from}, {to}",
            "orr {a}, {a}, {len}",
            "tst {a}, #7",
            "b.eq 8f",
            "tst {a}, #3",
            "b.eq 9f",
            "7:",
            "cbz {len}, 3f",
            "ldrb {b:w}, [{from}], #1",
            "strb {b:w}, [{to}], #1",
            "sub {len}, {len}, #1",
            "b 7b",
            "8:",
            "cbz {len}, 3f",
            "ldr {b}, [{from}], #8",
            "str {b}, [{to}], #8",
            "sub {len}, {len}, #8",
            "b 8b",
            "9:",
            "cbz {len}, 3f",
            "ldr {b:w}, [{from}], #4",
            "str {b:w}, [{to}], #4",
            "sub {len}, {len}, #4",
            "b 9b",
            "3:",
            "mov {failed}, #0",
            "b 6f",
            "4:",
            "5:",
            "mov {failed}, #1",
            "6:",
            a = out(reg) _,
            b = out(reg) _,
            at = in(reg) COPY_AT.as_ptr(),
            len = inout(reg) len => _,
            from = inout(reg) from => _,
            to = inout(reg) to => _,
            failed = out(reg) failed,
            options(nostack),
        );
    }
    failed as u32
}

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    /// Copies `len` bytes; 0 when done, 1 when a page faulted.
    fn victory_mouse_copy(to: *mut u8, from: *const u8, len: usize) -> u32;
    static victory_mouse_copy_at: u8;
    static victory_mouse_copy_fault: u8;
}

/// The handler that ends a copy that faults is there; without it nothing is
/// read.
fn watched() -> bool {
    static WATCHED: OnceLock<bool> = OnceLock::new();
    *WATCHED.get_or_init(|| {
        let there = watch();
        if !there {
            tracing::warn!("mouse: no fault handler, so nothing of the title's is read");
        }
        there
    })
}

#[cfg(target_arch = "x86_64")]
fn watch() -> bool {
    use windows_sys::Win32::Foundation::{
        EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, STATUS_GUARD_PAGE_VIOLATION,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception and the thread's context.
        unsafe {
            let code = (*(*info).ExceptionRecord).ExceptionCode;
            let context = &mut *(*info).ContextRecord;
            if !matches!(
                code,
                EXCEPTION_ACCESS_VIOLATION | EXCEPTION_IN_PAGE_ERROR | STATUS_GUARD_PAGE_VIOLATION
            ) || context.Rip != &raw const victory_mouse_copy_at as u64
            {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            context.Rip = &raw const victory_mouse_copy_fault as u64;
            EXCEPTION_CONTINUE_EXECUTION
        }
    }
    // SAFETY: the handler moves only a thread whose copy just faulted, to
    // that routine's failure return, where the stack is as it was.
    !unsafe { AddVectoredExceptionHandler(1, Some(on_fault)) }.is_null()
}

/// [`watch`] in the native ARM64 build of the program (ARM64EC): the context there is the x86-64 one, whose `Rip` is the
/// address of the ARM64 instruction that faulted; one of the copy's own ([`COPY_AT`]) goes on at its failure return.
#[cfg(target_arch = "arm64ec")]
fn watch() -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    use windows_sys::Win32::Foundation::{
        EXCEPTION_ACCESS_VIOLATION, EXCEPTION_IN_PAGE_ERROR, STATUS_GUARD_PAGE_VIOLATION,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception and the thread's context.
        unsafe {
            let code = (*(*info).ExceptionRecord).ExceptionCode;
            let context = &mut *(*info).ContextRecord;
            let (first, past, fault) = (COPY_AT[0].load(Relaxed), COPY_AT[1].load(Relaxed), COPY_AT[2].load(Relaxed));
            if !matches!(
                code,
                EXCEPTION_ACCESS_VIOLATION | EXCEPTION_IN_PAGE_ERROR | STATUS_GUARD_PAGE_VIOLATION
            ) || !(first..past).contains(&context.Rip)
            {
                return EXCEPTION_CONTINUE_SEARCH;
            }
            context.Rip = fault;
            EXCEPTION_CONTINUE_EXECUTION
        }
    }
    // SAFETY: the handler moves only a thread whose copy just faulted, to
    // that routine's failure return, which needs no register as it was and no stack.
    !unsafe { AddVectoredExceptionHandler(1, Some(on_fault)) }.is_null()
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    use super::*;

    #[test]
    fn a_freed_page_fails_the_read_and_does_not_crash() {
        // SAFETY: a page of the test's own, not read raw after its release.
        unsafe {
            let page = VirtualAlloc(
                std::ptr::null(),
                0x1000,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            page.cast::<u32>().write(0x1234_5678);
            assert_eq!(read::<u32>(page as u64), Some(0x1234_5678));
            // The last bytes are there, those after them are not.
            assert_eq!(read::<u32>(page as u64 + 0xffc), Some(0));
            assert_eq!(read::<u64>(page as u64 + 0xffc), None);
            // A write is whole or is told; what is past the page is not written.
            assert!(write_bytes(page as u64 + 8, &[1, 2, 3, 4]));
            assert_eq!(read::<u32>(page as u64 + 8), Some(0x0403_0201));
            assert!(!write_bytes(page as u64 + 0xffe, &[5, 6, 7, 8]));
            // (Given back but kept: an address that is free may be another test's by now, and is not written to.)
            VirtualFree(page, 0x1000, MEM_DECOMMIT);
            assert_eq!(read::<u32>(page as u64), None);
            assert_eq!(read::<u64>(page as u64 + 8), None);
            assert!(!write_bytes(page as u64, &[9]));
            assert!(!write_bytes(page as u64 + 16, &[9; 8]));
            VirtualFree(page, 0, MEM_RELEASE);
            assert_eq!(read::<u32>(0), None);
            assert_eq!(read::<u32>(u64::MAX - 1), None);
        }
    }
}
