//! mac (`VICTORY_RECORD_THREADS=6..8`, off unless set; the plan's step 2):
//! from the fork of the same base (larp 317dda4c, GPL-3.0-or-later,
//! crates/larp-loader/src/after.rs), as it is there but for the thunk's
//! name.
//!
//! Something of ours done right after one call in the title's code returns,
//! whatever the function called takes and returns.
//!
//! The call (`E8 rel32`) is aimed at a stub that names the site and jumps
//! to a thunk. The thunk keeps the return address aside, puts its own
//! second half in its place and jumps to the function the title called,
//! which so runs with the argument registers (rcx, rdx, r8, r9, r10, xmm0
//! to xmm3) and the stack exactly as the title set them. When it returns, the thunk calls what was asked for, with the
//! first argument (rcx) the function was called with, and returns to the
//! title with the function's rax and xmm0. While the function runs, a walk
//! of the thread's stack is wrong above it: the address it returns to is
//! no function's.

use std::cell::RefCell;
use std::sync::Mutex;

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::detour::{DetourError, call_site};

/// A site: the function its call named, and what runs after it (with the
/// call's rcx and the site's cookie).
#[derive(Clone, Copy)]
struct Site {
    callee: usize,
    after: fn(usize, usize),
    cookie: usize,
}

static SITES: Mutex<Vec<Site>> = Mutex::new(Vec::new());

thread_local! {
    /// The calls under way on this thread: site, return address, rcx.
    static UNDER_WAY: RefCell<Vec<(usize, usize, usize)>> = const { RefCell::new(Vec::new()) };
}

extern "C" fn enter(site: usize, back: usize, first: usize) -> usize {
    crate::crossings::count(crate::crossings::Kind::After);
    UNDER_WAY.with_borrow_mut(|calls| calls.push((site, back, first)));
    SITES.lock().unwrap_or_else(|e| e.into_inner())[site].callee
}

extern "C" fn leave() -> usize {
    let (site, back, first) = UNDER_WAY.with_borrow_mut(|calls| calls.pop()).expect("a call that was entered");
    let site = SITES.lock().unwrap_or_else(|e| e.into_inner())[site];
    (site.after)(first, site.cookie);
    back
}

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    fn victory_after_thunk();
}

/// The thunk's address. In the native ARM64 build (ARM64EC) it is the same assembly as bytes in executable memory
/// (`crate::x86_blob`), placed at the first call; `None` if that could not be done, and said.
fn thunk() -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    if !as_bytes() {
        return Some(victory_after_thunk as *const () as usize);
    }
    static PLACED: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *PLACED.get_or_init(|| {
        let words = [("enter", enter as *const () as u64), ("leave", leave as *const () as u64)];
        crate::x86_blob::place(&crate::x86_blob::after::AFTER, &words)
            .inspect_err(|why| tracing::error!("the thunk for what runs after a call of the title's: {why}"))
            .ok()
            .and_then(|placed| placed.at("victory_after_thunk"))
    })
}

/// Whether the thunk is there. In the native ARM64 build its bytes have to be placed, and the log says why they could
/// not be: for an installation to ask before it changes anything.
pub fn ready() -> bool {
    thunk().is_some()
}

// Tests of the x86-64 build: the thread takes the thunk as the native ARM64 build has it.
#[cfg(all(test, target_arch = "x86_64"))]
thread_local! {
    pub(crate) static AS_BYTES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(target_arch = "x86_64")]
fn as_bytes() -> bool {
    #[cfg(test)]
    return AS_BYTES.get();
    #[cfg(not(test))]
    false
}

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    "
    .globl victory_after_thunk
    .def victory_after_thunk; .scl 2; .type 32; .endef
victory_after_thunk:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x68
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    mov [rsp + 0x60], r10
    mov r8, rcx
    mov rdx, [rsp + 0x88]
    mov rcx, r11
    call {enter}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    mov r10, [rsp + 0x60]
    add rsp, 0x68
    pop r9
    pop r8
    pop rdx
    pop rcx
    lea r11, [rip + 2f]
    mov [rsp], r11
    jmp rax
2:
    sub rsp, 0x40
    mov [rsp + 0x20], rax
    movups [rsp + 0x28], xmm0
    call {leave}
    mov r11, rax
    mov rax, [rsp + 0x20]
    movups xmm0, [rsp + 0x28]
    add rsp, 0x40
    jmp r11
    ",
    enter = sym enter,
    leave = sym leave,
);

/// Makes the stub page executable, saying whether it could.
#[cfg(not(test))]
unsafe fn make_stub_executable(stub: usize, size: usize) -> bool {
    let mut was = 0u32;
    // SAFETY: a page of ours, just allocated.
    unsafe { VirtualProtect(stub as *const _, size, PAGE_EXECUTE_READ, &mut was) != 0 }
}

// Tests ask this to fail the stub's protect, to check the error path.
#[cfg(test)]
thread_local! {
    static FAIL_STUB_PROTECT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// As above; on a thread that asked for it, fails without touching the page.
#[cfg(test)]
fn make_stub_executable(stub: usize, size: usize) -> bool {
    if FAIL_STUB_PROTECT.with(|fail| fail.get()) {
        return false;
    }
    let mut was = 0u32;
    // SAFETY: a page of ours, just allocated.
    unsafe { VirtualProtect(stub as *const _, size, PAGE_EXECUTE_READ, &mut was) != 0 }
}

/// Makes the call at `target` (the bytes `old`, `E8 rel32`) run `after`
/// when the function it names has returned, with the rcx that function
/// was called with and `cookie`.
///
/// # Safety
/// `target` is a call instruction of mapped title code with the bytes
/// `old`; the function it names returns to its caller (no jump out past
/// it, no exception through it); no title code runs yet.
pub unsafe fn call_after(target: usize, old: &[u8; 5], after: fn(usize, usize), cookie: usize) -> Result<(), DetourError> {
    const STUB: usize = 24;
    let thunk = thunk().ok_or(DetourError::NoRoom(target))?;
    let callee = (target + 5).wrapping_add_signed(i32::from_le_bytes([old[1], old[2], old[3], old[4]]) as isize);
    let site = {
        let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
        sites.push(Site { callee, after, cookie });
        sites.len() - 1
    };
    // `mov r11, site; mov rax, thunk; jmp rax`, in a page of its own.
    let mut code = [0xCCu8; STUB];
    code[..2].copy_from_slice(&[0x49, 0xBB]);
    code[2..10].copy_from_slice(&(site as u64).to_le_bytes());
    code[10..12].copy_from_slice(&[0x48, 0xB8]);
    code[12..20].copy_from_slice(&(thunk as u64).to_le_bytes());
    code[20..22].copy_from_slice(&[0xFF, 0xE0]);
    // SAFETY: a fresh allocation of ours, written and then made executable;
    // the call is replaced as `call_site` requires, by contract.
    unsafe {
        let stub = VirtualAlloc(std::ptr::null(), STUB, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
        if stub == 0 {
            return Err(DetourError::NoRoom(target));
        }
        std::ptr::copy_nonoverlapping(code.as_ptr(), stub as *mut u8, STUB);
        // The stub is published to the call site next: an executable page it
        // must be, or the first call through it faults.
        if !make_stub_executable(stub, STUB) {
            return Err(DetourError::Protect(stub));
        }
        FlushInstructionCache(GetCurrentProcess(), stub as *const _, STUB);
        call_site(target, old, stub)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};

    /// The stub the call site is patched to reach: `mov r11, site; mov rax,
    /// thunk; jmp rax`, 24 bytes.
    fn read_stub(stub: usize) -> [u8; 24] {
        // SAFETY: our own allocation, still mapped.
        unsafe { std::slice::from_raw_parts(stub as *const u8, 24) }.try_into().expect("24 bytes")
    }

    fn after(_first: usize, _cookie: usize) {}

    /// The bytes the native ARM64 build has for the thunk are the thunk the assembler made here.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_bytes_are_the_assemblers_thunk() {
        let names = [("enter", enter as *const () as u64), ("leave", leave as *const () as u64)];
        let blob = &crate::x86_blob::after::AFTER;
        // SAFETY: the thunk's start.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(blob, victory_after_thunk as *const u8, &names) }, Ok(36));
        // A word taken for another's is seen.
        let swapped = [("enter", names[1].1), ("leave", names[0].1)];
        // SAFETY: as above.
        assert!(unsafe { crate::x86_blob::same_as_compiled(blob, victory_after_thunk as *const u8, &swapped) }.is_err());
    }

    thread_local! {
        static RAN: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
    }

    fn noted(first: usize, cookie: usize) {
        RAN.set(Some((first, cookie)));
    }

    extern "C" fn callee(a: usize, b: usize) -> usize {
        assert!(RAN.get().is_none(), "ran before the function returned");
        a.wrapping_mul(3).wrapping_add(b)
    }

    /// A call made to run something after it: the function gets its arguments, its answer comes back, and what was
    /// asked for has run by then, with the call's first argument and the site's cookie.
    fn runs_after(cookie: usize) {
        // `sub rsp, 28h; call +7; add rsp, 28h; ret; int3 int3; mov rax, callee; jmp rax`
        let mut code = vec![0x48, 0x83, 0xEC, 0x28, 0xE8, 0x07, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0xCC, 0xCC, 0x48, 0xB8];
        code.extend((callee as *const () as u64).to_le_bytes());
        code.extend([0xFF, 0xE0]);
        // SAFETY: a page of ours with that code, made executable; the call in it is replaced as `call_after` asks,
        // and it is then called as the function it is.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(page, 0);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            let mut was = 0u32;
            assert_ne!(VirtualProtect(page as *const _, 0x1000, PAGE_EXECUTE_READ, &mut was), 0);
            call_after(page + 4, &[0xE8, 0x07, 0, 0, 0], noted, cookie).expect("placed");
            RAN.set(None);
            let call = std::mem::transmute::<usize, extern "C" fn(usize, usize) -> usize>(page);
            assert_eq!(call(5, 7), 22);
            assert_eq!(RAN.take(), Some((5, cookie)));
            assert_eq!(call(usize::MAX, 1), usize::MAX.wrapping_mul(3).wrapping_add(1));
            assert_eq!(RAN.take(), Some((usize::MAX, cookie)));
        }
    }

    /// With the thunk as it is in this build; in the x86-64 build also with the bytes the native ARM64 build has.
    #[test]
    fn what_is_asked_for_runs_after_the_call() {
        runs_after(0x51);
        #[cfg(target_arch = "x86_64")]
        {
            AS_BYTES.set(true);
            runs_after(0x52);
            AS_BYTES.set(false);
        }
    }

    #[test]
    fn call_after_patches_call_site_to_stub() {
        // SAFETY: a page of ours, written and made executable, holding a call
        // and a ret; `call_after` patches it as its contract requires.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(page, 0);
            let rel = 0x10i32;
            let mut old = [0xE8u8; 5];
            old[1..].copy_from_slice(&rel.to_le_bytes());
            std::ptr::copy_nonoverlapping(old.as_ptr(), page as *mut u8, 5);
            *(page as *mut u8).add(5) = 0xC3;
            let mut was = 0u32;
            assert_ne!(VirtualProtect(page as *const _, 0x1000, PAGE_EXECUTE_READ, &mut was), 0);

            call_after(page, &old, after, 0).expect("a healthy page must protect");
            let bytes = std::slice::from_raw_parts(page as *const u8, 5);
            assert_eq!(bytes[0], 0xE8, "the call site is still a call");
            let stub = (page + 5).wrapping_add_signed(i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]) as isize);
            let code = read_stub(stub);
            assert_eq!(&code[..2], &[0x49, 0xBB]);
            assert_eq!(&code[10..12], &[0x48, 0xB8]);
            assert_eq!(&code[20..22], &[0xFF, 0xE0]);
            assert_ne!(VirtualFree(page as *mut _, 0, MEM_RELEASE), 0);
        }
    }

    #[test]
    fn call_after_returns_protect_and_leaves_call_site_unchanged() {
        // SAFETY: as above; the stub's protect is made to fail on this thread.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(page, 0);
            let rel = 0x10i32;
            let mut old = [0xE8u8; 5];
            old[1..].copy_from_slice(&rel.to_le_bytes());
            std::ptr::copy_nonoverlapping(old.as_ptr(), page as *mut u8, 5);
            *(page as *mut u8).add(5) = 0xC3;
            let mut was = 0u32;
            assert_ne!(VirtualProtect(page as *const _, 0x1000, PAGE_EXECUTE_READ, &mut was), 0);

            FAIL_STUB_PROTECT.with(|fail| fail.set(true));
            let result = std::panic::catch_unwind(|| call_after(page, &old, after, 0));
            FAIL_STUB_PROTECT.with(|fail| fail.set(false));
            let err: DetourError = result
                .expect("the failed protect must be returned, not panicked on")
                .expect_err("a failed stub protect is an error");
            assert!(matches!(err, DetourError::Protect(_)), "unexpected error: {err:?}");
            assert_eq!(
                std::slice::from_raw_parts(page as *const u8, 5),
                &old,
                "the call site must be as it was"
            );
            assert_ne!(VirtualFree(page as *mut _, 0, MEM_RELEASE), 0);
        }
    }
}
