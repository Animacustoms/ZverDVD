//! mac, the native ARM64 build of the program (ARM64EC) alone: small pieces of x86-64 code of ours, where the x86-64
//! build has a routine written in assembly that the title's code calls or jumps to.
//!
//! Such a routine cannot be compiled into an ARM64EC program. Its bytes are put in memory the program asks for and makes
//! executable instead. Memory that is not in the image's map of native code is x86-64 code to the translator, so the title
//! reaches it with no change of the calling convention, with every register and the stack as it left them; a jump from
//! there to a function of ours then goes in by that function's own entry, as any call of the title's does.
//!
//! The way is the WinMac port's (ab50fd9 `replay/hook.rs`, f788711 `hooks.rs`; GPL-3.0-or-later); the code here is ours.

use std::sync::Mutex;

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The argument register that takes the caller's return address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Into {
    Rdx,
    R8,
    R9,
}

/// The bytes of `mov <into>, [rsp]; mov rax, to; jmp rax`: what a routine of the x86-64 build does that hands the address
/// its caller returns to on to `to` as one more argument. `rax` carries nothing into a function.
pub fn passing_return_bytes(into: Into, to: usize) -> Vec<u8> {
    let load: [u8; 4] = match into {
        Into::Rdx => [0x48, 0x8b, 0x14, 0x24],
        Into::R8 => [0x4c, 0x8b, 0x04, 0x24],
        Into::R9 => [0x4c, 0x8b, 0x0c, 0x24],
    };
    let mut code = load.to_vec();
    code.extend([0x48, 0xb8]);
    code.extend((to as u64).to_le_bytes());
    code.extend([0xff, 0xe0]);
    code
}

/// A page of stubs: where it is, and how much of it is used.
static PAGE: Mutex<(usize, usize)> = Mutex::new((0, 0));
const PAGE_BYTES: usize = 1 << 16;

/// Puts `code` (x86-64) in executable memory of the program's own, for good; its address, or `None` where the system
/// gives no memory or the page is full (64 KiB for all of them).
pub fn place(code: &[u8]) -> Option<usize> {
    let mut page = PAGE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: memory this function asks for and alone writes, under the lock; the protection is changed for the write
    // and back, and other stubs of the page are not run meanwhile only if no thread runs them: callers place theirs
    // before the title starts.
    unsafe {
        if page.0 == 0 {
            page.0 = VirtualAlloc(std::ptr::null(), PAGE_BYTES, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READ) as usize;
            if page.0 == 0 {
                return None;
            }
        }
        let at = page.1.next_multiple_of(16);
        if at + code.len() > PAGE_BYTES {
            return None;
        }
        let to = (page.0 + at) as *mut u8;
        let mut was = 0;
        if VirtualProtect(page.0 as *const _, PAGE_BYTES, PAGE_READWRITE, &mut was) == 0 {
            return None;
        }
        std::ptr::copy_nonoverlapping(code.as_ptr(), to, code.len());
        let back = VirtualProtect(page.0 as *const _, PAGE_BYTES, PAGE_EXECUTE_READ, &mut was) != 0;
        FlushInstructionCache(GetCurrentProcess(), to.cast(), code.len());
        if !back {
            return None;
        }
        page.1 = at + code.len();
        Some(to as usize)
    }
}

/// [`place`] of [`passing_return_bytes`].
pub fn passing_return(into: Into, to: usize) -> Option<usize> {
    place(&passing_return_bytes(into, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three loads and the jump, byte for byte (the same instructions an assembler gives for the x86-64 build's
    /// routines, with the jump through `rax` in place of a relative one).
    #[test]
    fn the_bytes_are_the_three_instructions() {
        let to = 0x1122_3344_5566_7788usize;
        let tail = [0x48, 0xb8, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0xff, 0xe0];
        for (into, load) in [(Into::Rdx, [0x48, 0x8b, 0x14, 0x24]), (Into::R8, [0x4c, 0x8b, 0x04, 0x24]), (Into::R9, [0x4c, 0x8b, 0x0c, 0x24])] {
            let code = passing_return_bytes(into, to);
            assert_eq!((&code[..4], &code[4..]), (&load[..], &tail[..]), "{into:?}");
        }
    }
}
