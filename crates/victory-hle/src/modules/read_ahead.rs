//! `VICTORY_READ_AHEAD_OFF=<names>` (unset or empty: none): macOS does not
//! read ahead in these title files. For a file read slowly in order, such as
//! an archive of movies, macOS fetches up to some 200 MB at once; on a slow
//! drive every other read waits seconds behind that, and with memory full
//! the pages are dropped and fetched again. Names are file names
//! (`movies.rpf`), `,` between them, `all` for every file.
//!
//! `fcntl(F_RDAHEAD, 0)` marks the open file, which Wine's server, this
//! process and every duplicate of the descriptor share, so it is set once on
//! a duplicate and holds for all later reads of the handle. A handle opened
//! again (`ReOpenFile`) is an open file of its own and is marked itself.
//!
//! mac, from WinMac 13567925 (#826), GPL-3.0-or-later.

use std::ffi::c_void;

fn names() -> &'static str {
    static NAMES: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| std::env::var("VICTORY_READ_AHEAD_OFF").unwrap_or_default())
}

/// `handle` was opened for the file at `path` (as the title named it).
/// Leaves the thread's last error as it is.
pub(super) fn opened(path: &[u16], handle: *mut c_void) {
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
    // Before anything else: reading the switch, the first time, sets the last error itself.
    // SAFETY: plain query of the thread's last error.
    let error = unsafe { GetLastError() };
    mark(path, handle);
    // SAFETY: sets the thread's last error.
    unsafe { SetLastError(error) };
}

fn mark(path: &[u16], handle: *mut c_void) {
    if names().is_empty() || handle.is_null() || handle as isize == -1 {
        return;
    }
    let path = String::from_utf16_lossy(path);
    let name = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_lowercase();
    if !names().split(',').map(str::trim).any(|n| n.eq_ignore_ascii_case("all") || n.eq_ignore_ascii_case(&name)) {
        return;
    }
    let off = switch_off(handle);
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&name) {
        tracing::info!(file = %name, off, "a file macOS should not read ahead in (VICTORY_READ_AHEAD_OFF)");
        seen.push(name);
    }
}

/// Marks the open file behind a file handle; false where that is not
/// possible (not Wine on macOS, or not a file).
#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
fn switch_off(handle: *mut c_void) -> bool {
    // x86-64 code names the BSD class in the number; ARM64 code gives the number alone.
    const CLASS: u64 = if cfg!(target_arch = "x86_64") { 0x0200_0000 } else { 0 };
    const CLOSE: u64 = CLASS | 6;
    const FCNTL: u64 = CLASS | 92;
    const F_RDAHEAD: u64 = 45;
    const FILE_READ_DATA: u32 = 1;
    type ToFd = unsafe extern "C" fn(*mut c_void, u32, *mut i32, *mut u32) -> i32;
    if !super::xmem::on_wine() {
        return false;
    }
    let Some(to_fd) = crate::host::function("ntdll.dll", "wine_server_handle_to_fd") else {
        return false;
    };
    let mut fd = -1i32;
    // SAFETY: Wine's export with this signature; it gives a duplicate of the
    // descriptor, ours to close.
    unsafe {
        let to_fd = std::mem::transmute::<usize, ToFd>(to_fd);
        if to_fd(handle, FILE_READ_DATA, &mut fd, std::ptr::null_mut()) != 0 || fd < 0 {
            return false;
        }
        let off = bsd(FCNTL, [fd as u64, F_RDAHEAD, 0]);
        bsd(CLOSE, [fd as u64, 0, 0]);
        off
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "arm64ec")))]
fn switch_off(_: *mut c_void) -> bool {
    false
}

/// A macOS system call; whether it worked.
///
/// # Safety
/// This is x86-64 code on macOS (Rosetta), and the call takes these arguments.
#[cfg(target_arch = "x86_64")]
unsafe fn bsd(number: u64, a: [u64; 3]) -> bool {
    let failed: u8;
    // SAFETY: the x86-64 XNU system call ABI; the carry flag says it failed.
    unsafe {
        core::arch::asm!(
            "syscall",
            "setc {failed}",
            failed = out(reg_byte) failed,
            inlateout("rax") number => _,
            in("rdi") a[0],
            in("rsi") a[1],
            inlateout("rdx") a[2] => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    failed == 0
}

/// A macOS system call; whether it worked. Of the registers `arm64ec` code
/// must leave alone it touches none: macOS keeps x18 (Wine's TEB) and all
/// but x0, x1 and the flags for a thread that runs Windows code.
///
/// # Safety
/// This is ARM64EC code on macOS (native ARM64 Wine), and the call takes these arguments.
#[cfg(target_arch = "arm64ec")]
unsafe fn bsd(number: u64, a: [u64; 3]) -> bool {
    let failed: u32;
    // SAFETY: the ARM64 XNU system call ABI; the carry flag says it failed.
    unsafe {
        core::arch::asm!(
            "svc #0x80",
            "cset {failed:w}, cs",
            failed = out(reg) failed,
            inlateout("x0") a[0] => _,
            inlateout("x1") a[1] => _,
            in("x2") a[2],
            inlateout("x16") number => _,
            lateout("x17") _,
            options(nostack),
        );
    }
    failed == 0
}
