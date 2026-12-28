//! mac: `VICTORY_BATCH_WAIT=1` (off by default; build 1.0.2.1): a batch of the title's jobs that finds no context free
//! waits for one.
//!
//! Each parallel batch of the title's jobs takes a context from a small fixed pool (three on the Series S profile). The
//! take (+0x8F65B0) reads the pool's list of free ones, and where it is empty jumps to an `int3` (+0x8F67E7), which ends
//! the title (0x80000003). The console's timing never gets there; others saw it under Proton, where a batch begun in a
//! hitch finds the pool empty a few milliseconds before a context comes back.
//!
//! With the switch that one jump leads here: the head of the list is looked at every millisecond, for 5 s at the most, and
//! when a context is free the take goes on at its own test, which reads the pool anew. Its `lock cmpxchg` decides who gets
//! the context, so two that wait together cannot both have it. With none after 5 s the title stops as before. The take's
//! other jump to the same stop (+0x8F6656, no memory for the contexts) is left as it is.
//!
//! Lines: at start whether it is in place; one when a take waited (the 1st, 2nd, 4th, 8th time and so on) with the longest
//! wait; one when none came back.
//!
//! After larp (bfed0eb9, larpcity/larp#2989, `crates/larp-loader/src/frame_batch_take.rs`, GPL-3.0-or-later), changed: off
//! by default; the jump is led here in place of catching the breakpoint, so there is no exception; no bytes of the build
//! stored.

use std::time::Duration;

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_BATCH_WAIT";

/// The take from `movabs rsi, -100000000h` to behind its second jump to the stop; the stop, behind the function's last jump.
pub(crate) const KNOWN: [Known; 2] = [(0x8F_65D6, 0x86, 0x4CE6_6BA0_0766_5F2B), (0x8F_67E2, 6, 0x0414_0650_446F_1CCF)];
/// `mov rcx, [the pool]; mov rax, [rcx+20h]; cmp eax, 1FFFEh`, and the `je` behind them.
const TEST: usize = 0x8F_6607;
const JUMP: usize = 0x8F_6617;
const STOP: usize = 0x8F_67E7;

/// In the pool, the head of its list of free contexts: the first one's index in these bits, or [`NONE`].
const HEAD: usize = 0x20;
const INDEX: u64 = 0x1_FFFF;
const NONE: u64 = 0x1_FFFE;

const MOST: Duration = Duration::from_secs(5);

/// Whether the list with this head has a context.
fn has_one(head: u64) -> bool {
    head & INDEX != NONE
}

/// Waits until `free`, a millisecond at a time and `most` at the longest: how long, or none if it never was.
fn wait(free: impl Fn() -> bool, most: Duration) -> Option<Duration> {
    let from = std::time::Instant::now();
    loop {
        if free() {
            return Some(from.elapsed());
        }
        if from.elapsed() >= most {
            return None;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};

    use super::{HEAD, JUMP, KNOWN, MOST, STOP, SWITCH, TEST, has_one, wait};
    use crate::detour::{patch, reach};
    use crate::more_guards::{bytes, holds};

    /// Written before the jump is changed.
    pub(super) static TEST_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static STOP_AT: AtomicUsize = AtomicUsize::new(0);
    /// Takes that waited, and the longest wait in us.
    pub(super) static WAITED: AtomicU64 = AtomicU64::new(0);
    static LONGEST: AtomicU64 = AtomicU64::new(0);

    /// Where the jump leads, with the pool in `rcx`. All registers are kept, for the test the take goes on at and for a
    /// crash report of the stop; only the flags are not, which the test sets anew.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    pub(super) unsafe extern "system" fn empty() {
        core::arch::naked_asm!(
            "push rbp",
            "mov rbp, rsp",
            "push rax",
            "push rcx",
            "push rdx",
            "push r8",
            "push r9",
            "push r10",
            "push r11",
            "sub rsp, 0x88",
            "and rsp, -16",
            "movups [rsp + 0x20], xmm0",
            "movups [rsp + 0x30], xmm1",
            "movups [rsp + 0x40], xmm2",
            "movups [rsp + 0x50], xmm3",
            "movups [rsp + 0x60], xmm4",
            "movups [rsp + 0x70], xmm5",
            "call {came_back}",
            "test al, al",
            "movups xmm0, [rsp + 0x20]",
            "movups xmm1, [rsp + 0x30]",
            "movups xmm2, [rsp + 0x40]",
            "movups xmm3, [rsp + 0x50]",
            "movups xmm4, [rsp + 0x60]",
            "movups xmm5, [rsp + 0x70]",
            // (Neither `lea` nor `pop` touches the flags.)
            "lea rsp, [rbp - 0x38]",
            "pop r11",
            "pop r10",
            "pop r9",
            "pop r8",
            "pop rdx",
            "pop rcx",
            "pop rax",
            "pop rbp",
            "je 2f",
            "jmp [rip + {test}]",
            "2:",
            "jmp [rip + {stop}]",
            came_back = sym came_back,
            test = sym TEST_AT,
            stop = sym STOP_AT,
        )
    }

    /// [`empty`]'s address for a jump that is to go on at `test` or `stop`. In the native ARM64 build (ARM64EC) it is the
    /// same assembly as bytes in executable memory (`crate::x86_blob`), with the two in them; an error says why they
    /// could not be placed.
    fn empty_at(test: usize, stop: usize) -> Result<usize, String> {
        #[cfg(target_arch = "x86_64")]
        if !as_bytes() {
            return Ok(empty as *const () as usize);
        }
        let words = [("came_back", came_back as *const () as u64), ("test", test as u64), ("stop", stop as u64)];
        let placed = crate::x86_blob::place(&crate::x86_blob::batch_wait::EMPTY, &words)?;
        placed.at("victory_blob_start").ok_or_else(|| "the x86-64 code has no start".to_owned())
    }

    // Tests of the x86-64 build: the thread takes the routine as the native ARM64 build has it.
    #[cfg(all(test, target_arch = "x86_64"))]
    thread_local! {
        pub(super) static AS_BYTES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[cfg(target_arch = "x86_64")]
    fn as_bytes() -> bool {
        #[cfg(test)]
        return AS_BYTES.get();
        #[cfg(not(test))]
        false
    }

    /// The assembler's routine and what its three words stand for, for the test that holds the bytes to it.
    #[cfg(all(test, target_arch = "x86_64"))]
    pub(super) fn assemblers() -> (*const u8, [(&'static str, u64); 3]) {
        (empty as *const u8, [("came_back", came_back as *const () as u64), ("test", (&raw const TEST_AT) as u64), ("stop", (&raw const STOP_AT) as u64)])
    }

    /// Whether a context of the title's `pool` came back in time.
    ///
    /// # Safety
    /// `pool` is the title's, which it keeps to its end.
    unsafe extern "system" fn came_back(pool: usize) -> bool {
        // The title's own last error, which the sleeping and the log may change.
        // SAFETY: this thread's own value.
        let error = unsafe { GetLastError() };
        // SAFETY: the caller's promise: an aligned word of the pool. Acquire: with the title's giving back.
        let waited = wait(|| has_one(unsafe { &*((pool + HEAD) as *const AtomicU64) }.load(Acquire)), MOST);
        match waited {
            Some(waited) => {
                let us = waited.as_micros() as u64;
                let longest_us = LONGEST.fetch_max(us, Relaxed).max(us);
                let times = WAITED.fetch_add(1, Relaxed) + 1;
                if times.is_power_of_two() {
                    tracing::warn!(times, us, longest_us, "{SWITCH}: a batch of the title's jobs waited for a free context (times, longest_us: since the start)");
                }
            }
            None => tracing::error!("{SWITCH}: no context came back in {} s: the title stops itself", MOST.as_secs()),
        }
        // SAFETY: as above.
        unsafe { SetLastError(error) };
        waited.is_some()
    }

    /// Leads the `je` with a 32-bit displacement at `jump` to [`empty`], which goes on at `test` or `stop`.
    ///
    /// # Safety
    /// Mapped code in which no thread runs yet, with the registers and the stack [`empty`] speaks of.
    pub(super) unsafe fn place(jump: usize, test: usize, stop: usize) -> Result<(), String> {
        // SAFETY: mapped, as the caller says.
        let was = unsafe { bytes::<6>(jump) };
        if was[..2] != [0x0F, 0x84] {
            return Err("no such jump there".into());
        }
        TEST_AT.store(test, Relaxed);
        STOP_AT.store(stop, Relaxed);
        // (The displacement of a jump of five bytes one byte on is this one's.)
        let to = reach(jump + 1, empty_at(test, stop)?).map_err(|e| e.to_string())?;
        let mut now = was;
        now[2..].copy_from_slice(&to.to_le_bytes());
        // SAFETY: the same instruction with another place to go.
        unsafe { patch(jump, &was, &now) }.map_err(|e| e.to_string())
    }

    /// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        if value.map(str::trim) != Some("1") {
            return None;
        }
        // SAFETY: the caller's promise.
        if let Err(why) = unsafe { holds(&KNOWN, base, size) } {
            return Some(format!("not applied: {why}"));
        }
        // SAFETY: the code just compared, and the caller's promises.
        Some(match unsafe { place(base + JUMP, base + TEST, base + STOP) } {
            Ok(()) => "on: a batch of jobs that finds no context free waits for one".into(),
            Err(why) => format!("not applied: {why}"),
        })
    }
}

/// The jump and the test, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    crate::more_guards::same(&KNOWN, code);
    let long = |at: usize| u32::from_le_bytes(code(at, 4).try_into().unwrap());
    assert_eq!((code(JUMP, 2), JUMP + 6 + long(JUMP + 2) as usize, code(STOP, 1)), (&[0x0F, 0x84][..], STOP, &[0xCC][..]));
    // `mov rax, [rcx+20h]; cmp eax, 1FFFEh`, right before the jump.
    assert_eq!((code(TEST + 7, 5), u64::from(long(JUMP - 4))), (&[0x48, 0x8B, 0x41, HEAD as u8, 0x3D][..], NONE));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read_as_the_title_keeps_it() {
        assert!(!has_one(0x7_0000_0000 | NONE), "empty, whatever stands above the index");
        assert!(has_one(0x7_0000_0000 | 2) && has_one(0));
    }

    #[test]
    fn a_wait_ends_with_a_free_one_or_with_its_time() {
        let looks = std::cell::Cell::new(0);
        let third = || looks.replace(looks.get() + 1) == 2;
        assert!(wait(third, MOST).is_some_and(|waited| waited >= Duration::from_millis(2)));
        assert_eq!((looks.get(), wait(|| false, Duration::from_millis(5))), (3, None));
        assert!(wait(|| true, Duration::ZERO).is_some());
    }

    /// The bytes the native ARM64 build has for the routine are the routine the assembler made here.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_bytes_are_the_assemblers_routine() {
        let (routine, names) = hook::assemblers();
        let blob = &crate::x86_blob::batch_wait::EMPTY;
        // SAFETY: the routine's start.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &names) }, Ok(37));
        let swapped = [names[0], ("test", names[2].1), ("stop", names[1].1)];
        // SAFETY: as above.
        assert!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &swapped) }.is_err());
    }

    /// With the routine as it is in this build; in the x86-64 build also with the bytes the native ARM64 build has.
    #[cfg(windows)]
    #[test]
    fn a_take_goes_on_with_the_context_that_came_back() {
        goes_on(0);
        #[cfg(target_arch = "x86_64")]
        {
            hook::AS_BYTES.set(true);
            goes_on(1);
            hook::AS_BYTES.set(false);
        }
    }

    /// Under Wine: a take laid out as the title's, on a pool that another thread fills. What it holds in registers comes
    /// through. `waited`: the takes that waited before this.
    #[cfg(windows)]
    fn goes_on(waited: u64) {
        use std::sync::atomic::{AtomicU64, Ordering};
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        static POOL: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
        POOL[4].store(0x5_0000_0000 | NONE, Ordering::Relaxed);
        // sub rsp, 28h; mov r10, rdx; mov r11, r8; movq xmm0, r9; movq xmm5, r9; mov rcx, POOL.
        let mut code = vec![0x48, 0x83, 0xEC, 0x28, 0x49, 0x89, 0xD2, 0x4D, 0x89, 0xC3];
        code.extend([0x66, 0x49, 0x0F, 0x6E, 0xC1, 0x66, 0x49, 0x0F, 0x6E, 0xE9, 0x48, 0xB9]);
        code.extend((POOL.as_ptr() as u64).to_le_bytes());
        let test = code.len();
        // mov rax, [rcx+20h]; cmp eax, 1FFFEh; je the stop.
        code.extend([0x48, 0x8B, 0x41, 0x20, 0x3D, 0xFE, 0xFF, 1, 0, 0x0F, 0x84, 0, 0, 0, 0]);
        let jump = code.len() - 6;
        // and eax, 1FFFFh; add rax, rdx; add rax, r8; add rax, r9.
        code.extend([0x25, 0xFF, 0xFF, 1, 0, 0x48, 0x01, 0xD0, 0x4C, 0x01, 0xC0, 0x4C, 0x01, 0xC8]);
        // add rax, r10; add rax, r11; movq rcx, xmm0; add rax, rcx; movq rcx, xmm5; add rax, rcx.
        code.extend([0x4C, 0x01, 0xD0, 0x4C, 0x01, 0xD8, 0x66, 0x48, 0x0F, 0x7E, 0xC1, 0x48, 0x01, 0xC8, 0x66, 0x48, 0x0F, 0x7E, 0xE9, 0x48, 0x01, 0xC8]);
        // add rsp, 28h; ret.
        code.extend([0x48, 0x83, 0xC4, 0x28, 0xC3]);
        // The stop, which here gives -1.
        let stop = code.len();
        code.extend([0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF, 0x48, 0x83, 0xC4, 0x28, 0xC3]);
        let to = (stop - jump - 6) as u32;
        code[jump + 2..jump + 6].copy_from_slice(&to.to_le_bytes());
        // SAFETY: memory of the test's own (left to the process), a whole function written into it.
        let at = unsafe {
            let page = VirtualAlloc(std::ptr::null(), code.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
            assert!(!page.is_null());
            page.copy_from_nonoverlapping(code.as_ptr(), code.len());
            page as usize
        };
        // SAFETY: the function above: a number in `rcx`, which it does not read, and three it adds.
        let take: extern "system" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(at) };
        assert_eq!(take(0, 0x100, 0x2000, 0x3_0000), u64::MAX, "as it is, an empty pool stops it");
        // SAFETY: the function above, laid out as `place` asks.
        unsafe { hook::place(at + jump, at + test, at + stop) }.expect("placed");
        std::thread::scope(|s| {
            let taker = s.spawn(|| take(0, 0x100, 0x2000, 0x3_0000));
            std::thread::sleep(Duration::from_millis(20));
            assert!(!taker.is_finished(), "it did not wait");
            POOL[4].store(0x6_0000_0000 | 5, Ordering::Release);
            // The first two arguments twice, the third three times.
            assert_eq!(taker.join().unwrap(), 5 + 2 * 0x2100 + 3 * 0x3_0000);
        });
        assert_eq!((take(0, 1, 0, 0), hook::WAITED.load(Ordering::Relaxed)), (7, waited + 1), "a free one is taken without a wait");
    }
}
