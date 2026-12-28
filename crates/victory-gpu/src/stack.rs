//! mac: who called: the return addresses on this thread's own stack.
//!
//! In place of the system's `RtlCaptureStackBackTrace`. An ARM64 Wine asks
//! there whether each address is ARM64EC code, in a map it reads past the end
//! of for an address no code can have: one such word on the stack above a
//! frame without unwind data (our trampolines, the title's leaf functions)
//! ended the process without a word. It also counts a frame of its own as the
//! first, so that `skip` named the wrong caller. The walk is the sampling
//! profile's (`crate::profile::walk`), which checks every step.

use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, RtlCaptureContext};
use windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits;

use crate::profile::walk::{Copied, walk_own};

/// The most frames [`callers`] looks at, those skipped among them.
const MOST: usize = 32;

/// How many places further than it was asked for the walk goes, in the native ARM64 build of the program: one. The
/// walk leaves an entry thunk out only when it steps past it (`walk_own`), so the last place of a full list would
/// keep one: of a list with room for one caller, the thunk the title's code called our method through, and not the
/// title's code.
const FURTHER: usize = cfg!(target_arch = "arm64ec") as usize;

#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// Finds what [`callers`] asks the system by, which takes the loader's lock:
/// called before the title's code runs, so that no thread waits for that lock
/// in the middle of a question.
pub fn prepare() {
    crate::profile::walk::ec_question();
}

/// Fills `frames` with return addresses, nearest first, and says how many
/// there are. With `skip` 0 the first is in the function that calls this one,
/// as `RtlCaptureStackBackTrace` counts. The walk ends at the native code of
/// an ARM64 Wine. Not in the native ARM64 build of the program, where our own
/// code is native and the title's is above it: there the walk goes through
/// native frames (`walk_own`).
#[inline(never)]
pub fn callers(skip: usize, frames: &mut [usize]) -> usize {
    let (mut low, mut high) = (0, 0);
    // SAFETY: zeroed is a valid CONTEXT.
    let mut context = Aligned(unsafe { std::mem::zeroed() });
    // SAFETY: both write to places of ours; the context is aligned.
    unsafe {
        GetCurrentThreadStackLimits(&mut low, &mut high);
        RtlCaptureContext(&mut context.0);
    }
    let rsp = context.0.Rsp as usize;
    if !(low..high).contains(&rsp) {
        return 0;
    }
    // The stack as it is, taken for its own copy: this thread does not change
    // what lies above this function while it walks.
    let stack = Copied { base: rsp, room: high - rsp, offset: 0, got: high - rsp };
    let mut found = [0u64; MOST + FURTHER];
    let most = (skip + 1 + frames.len()).min(MOST);
    // SAFETY: `stack` is this thread's stack from the stack pointer to its end,
    // and the context this thread's own, just captured.
    let n = unsafe { walk_own(&mut context.0, &stack, low, high, &mut found[..most + FURTHER]) }.min(most);
    // The first is in this function; the walk gives the others minus one.
    let above = found[..n].get(skip + 1..).unwrap_or_default();
    for (to, from) in frames.iter_mut().zip(above) {
        *to = *from as usize + 1;
    }
    above.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start of the function that holds `at`.
    fn start(at: usize) -> usize {
        let (entry, image) = crate::profile::walk::function_entry(at as u64);
        assert!(!entry.is_null(), "no function at {at:#x}");
        // SAFETY: the entry just looked up.
        image as usize + unsafe { (*entry).BeginAddress } as usize
    }

    #[inline(never)]
    fn inner(skip: usize) -> Vec<usize> {
        let mut frames = [0; 8];
        let n = callers(skip, &mut frames);
        std::hint::black_box(frames)[..n].to_vec()
    }

    #[inline(never)]
    fn outer(skip: usize) -> Vec<usize> {
        std::hint::black_box(inner(skip))
    }

    #[test]
    fn callers_are_counted_from_the_function_that_asks() {
        let all = outer(0);
        assert!(all.len() > 2, "{all:x?}");
        assert_eq!(start(all[0]), start(inner as *const () as usize));
        assert_eq!(start(all[1]), start(outer as *const () as usize));
        assert_eq!(start(outer(1)[0]), start(outer as *const () as usize));
        assert_eq!(callers(MOST, &mut [0; 4]), 0);
    }

    /// Calls `back` from a page with the x86-64 `code`, which takes it in `rcx`, and says where the page was.
    fn called_from_a_page(code: &[u8], back: extern "system" fn()) -> usize {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};
        // SAFETY: a page of ours with the caller's code, which keeps the stack aligned at its call and gives it
        // back.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast(), code.len());
            std::mem::transmute::<*mut core::ffi::c_void, extern "system" fn(extern "system" fn())>(page)(back);
            VirtualFree(page, 0, MEM_RELEASE);
            page as usize
        }
    }

    /// Calls back from code without unwind data, with words on its stack that
    /// are no addresses: this ended the process in an ARM64 Wine.
    #[test]
    fn words_that_are_no_addresses_above_code_without_unwind_data_are_survived() {
        static FOUND: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
        extern "system" fn back() {
            *FOUND.lock().unwrap() = inner(1);
        }
        for word in [0x0100_0000_0000_1234u64, 0x7fff_ffff_0000, u64::MAX - 0xfff, 0x1234] {
            // sub rsp, 0x38; mov rax, <word>; mov [rsp], rax; mov [rsp+8], rax;
            // mov [rsp+0x10], rax; call rcx; add rsp, 0x38; ret.
            let mut code = vec![0x48, 0x83, 0xec, 0x38, 0x48, 0xb8];
            code.extend(word.to_le_bytes());
            code.extend([0x48, 0x89, 0x04, 0x24, 0x48, 0x89, 0x44, 0x24, 0x08, 0x48, 0x89, 0x44, 0x24, 0x10]);
            code.extend([0xff, 0xd1, 0x48, 0x83, 0xc4, 0x38, 0xc3]);
            let at = called_from_a_page(&code, back);
            let found = std::mem::take(&mut *FOUND.lock().unwrap());
            assert_eq!(start(found[0]), start(back as *const () as usize), "{word:#x}: {found:x?}");
            assert!((at..at + code.len()).contains(&found[1]), "{word:#x}: {found:x?}");
        }
    }

    /// A list with room for one caller has the code that called, as the name of who called a method that is not
    /// there has (`object::caller`). In the native ARM64 build x86-64 code calls ours through an entry thunk, and the
    /// walk left it out only when it stepped past it: a list that was full at the thunk kept it.
    #[test]
    fn the_only_caller_asked_for_is_the_code_that_called() {
        static FOUND: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
        #[inline(never)]
        extern "system" fn back() {
            let mut one = [0];
            // (Skips this function.)
            let n = callers(1, &mut one);
            *FOUND.lock().unwrap() = std::hint::black_box(one)[..n].to_vec();
        }
        // sub rsp, 0x28; call rcx; add rsp, 0x28; ret.
        let code = [0x48, 0x83, 0xec, 0x28, 0xff, 0xd1, 0x48, 0x83, 0xc4, 0x28, 0xc3];
        let at = called_from_a_page(&code, back);
        let found = std::mem::take(&mut *FOUND.lock().unwrap());
        assert!(found.len() == 1 && (at..at + code.len()).contains(&found[0]), "{found:x?}, the page at {at:#x}");
    }

    /// What a question costs, beside the system's.
    #[test]
    #[ignore = "a measurement"]
    fn what_a_question_costs() {
        use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
        const TIMES: u32 = 20_000;
        for _ in 0..3 {
            let began = std::time::Instant::now();
            for _ in 0..TIMES {
                std::hint::black_box(callers(1, &mut [0; 24]));
            }
            let ours = began.elapsed() / TIMES;
            let began = std::time::Instant::now();
            for _ in 0..TIMES {
                let mut frames = [std::ptr::null_mut(); 24];
                // SAFETY: room for that many frames.
                std::hint::black_box(unsafe { RtlCaptureStackBackTrace(1, 24, frames.as_mut_ptr(), std::ptr::null_mut()) });
            }
            println!("  a question: ours {ours:?}, the system's {:?}", began.elapsed() / TIMES);
        }
    }
}
