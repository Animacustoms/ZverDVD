//! mac: `VICTORY_FIRST_LEVEL=1` (off by default; build 1.0.2.1): a texture whose streaming starts at its first level is
//! added to a job without a read 8 GB past its class.
//!
//! The title's function that adds a texture to a streaming job (+0xFCFB0) works out how many pages the levels take. Where a
//! class has them one behind another it takes the end of the level before from a level's end, and does so for the first one
//! too: the index before it is 0xFFFF_FFFF, and the read (+0xFD193) ends the title wherever nothing is mapped there.
//!
//! With the switch the first level goes the way the title has for the other classes: nothing is taken off, for there is
//! nothing before it. The others are as they were.
//!
//! Lines: at start whether it is in place, and one when a first level came by (the 1st, 2nd, 4th, 8th time and so on).
//! Without the switch the title would have read past the class there, which ends it only where nothing is mapped.
//!
//! After larp (da3ec4ed, `apps/larp/src/mips/first_range.rs`, GPL-3.0-or-later; its other half is
//! `VICTORY_MIP_POOL_OWED`), changed: off by default, counted, no bytes of the build stored.

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_FIRST_LEVEL";

/// From the level's end being read to the jump behind the pages' count.
pub(crate) const KNOWN: [Known; 1] = [(0xF_D17C, 0x3D, 0x58B7_824A_0E26_7FC7)];
/// The three instructions replaced: the test of how the class has its levels, its jump behind the other two (the index
/// before, and the subtraction of that level's end), and those.
const SITE: usize = 0xF_D188;
#[cfg(windows)]
const LEN: usize = 17;

#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
pub use hook::at_start;

/// In a build that is neither x86-64 nor the native ARM64 one the routine below, x86-64 code, is not there: asked for,
/// the switch says so and nothing is placed.
///
/// # Safety
/// None is asked: nothing of the image is read or written.
#[cfg(all(windows, not(any(target_arch = "x86_64", target_arch = "arm64ec"))))]
pub unsafe fn at_start(value: Option<&str>, _base: usize, _size: usize) -> Option<String> {
    crate::x86_only(SWITCH, value)
}

// mac: in the native ARM64 build of the program (ARM64EC) the routine is the same assembly as bytes in executable
// memory (`crate::x86_blob`, written by tools/macos/x86-blobs.py): the title's code, which calls it, is x86-64 there
// too. (Until 27 December 2026 that build placed nothing and said so, with the switch in the profiles.)
#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
mod hook {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};

    use super::{KNOWN, LEN, SITE, SWITCH};
    use crate::detour::call_stub;
    use crate::more_guards::{bytes, holds};

    /// First levels that came by.
    pub(super) static FIRST: AtomicU64 = AtomicU64::new(0);

    /// What the three instructions do, but for the first level. `r14d` is the level, `r15` the class with the levels' ends
    /// from +0x18, `r9w` this level's end, and the title's byte at `rsp + 0x2E` is 8 further up here. `r8` and the flags are
    /// set anew behind the place; all else stays.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    pub(super) unsafe extern "system" fn before_taken_off() {
        core::arch::naked_asm!(
            "cmp byte ptr [rsp + 0x36], 0",
            "je 3f",
            "test r14d, r14d",
            "jz 2f",
            "lea r8d, [r14 - 1]",
            "sub r9w, word ptr [r15 + r8 * 2 + 0x18]",
            "3:",
            "ret",
            // A first level: counted, with every register a call may change kept.
            "2:",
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
            "call {first}",
            "movups xmm0, [rsp + 0x20]",
            "movups xmm1, [rsp + 0x30]",
            "movups xmm2, [rsp + 0x40]",
            "movups xmm3, [rsp + 0x50]",
            "movups xmm4, [rsp + 0x60]",
            "movups xmm5, [rsp + 0x70]",
            "lea rsp, [rbp - 0x38]",
            "pop r11",
            "pop r10",
            "pop r9",
            "pop r8",
            "pop rdx",
            "pop rcx",
            "pop rax",
            "pop rbp",
            "ret",
            first = sym first,
        )
    }

    extern "system" fn first() {
        let times = FIRST.fetch_add(1, Relaxed) + 1;
        if times.is_power_of_two() {
            // SAFETY: this thread's own value, which the title may read behind this.
            let error = unsafe { GetLastError() };
            tracing::info!(times, "{SWITCH}: a texture is streamed from its first level on, before which the title reads past its class (times: since the start)");
            // SAFETY: as above.
            unsafe { SetLastError(error) };
        }
    }

    /// [`before_taken_off`]'s address. In the native ARM64 build (ARM64EC) it is the same assembly as bytes in executable
    /// memory (`crate::x86_blob`), with [`first`] for them to call, placed once; an error says why they could not be.
    fn routine() -> Result<usize, String> {
        #[cfg(target_arch = "x86_64")]
        if !as_bytes() {
            return Ok(before_taken_off as *const () as usize);
        }
        static PLACED: std::sync::OnceLock<Result<usize, String>> = std::sync::OnceLock::new();
        PLACED
            .get_or_init(|| {
                let placed = crate::x86_blob::place(&crate::x86_blob::first_level::BEFORE_TAKEN_OFF, &[("first", first as *const () as u64)])?;
                placed.at("victory_blob_start").ok_or_else(|| "the x86-64 code has no start".to_owned())
            })
            .clone()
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

    /// The assembler's routine and what its one word stands for, for the test that holds the bytes to it.
    #[cfg(all(test, target_arch = "x86_64"))]
    pub(super) fn assemblers() -> (*const u8, [(&'static str, u64); 1]) {
        (before_taken_off as *const u8, [("first", first as *const () as u64)])
    }

    /// Has the [`LEN`] bytes at `site` done by the routine ([`routine`]).
    ///
    /// # Safety
    /// They are the three instructions in mapped code no thread runs yet, entered at the first alone.
    pub(super) unsafe fn place(site: usize) -> Result<(), String> {
        // `jmp [rip + 0]` and where to.
        let mut stub = vec![0xFF, 0x25, 0, 0, 0, 0];
        stub.extend((routine()? as u64).to_le_bytes());
        // SAFETY: the caller's promise; the routine returns behind the place with what is needed there.
        unsafe { call_stub(site, &bytes::<LEN>(site), &stub) }.map_err(|why| why.to_string())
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
        // SAFETY: the code just compared; that no jump goes in between is `known_in`'s to see.
        Some(match unsafe { place(base + SITE) } {
            Ok(()) => "on: nothing is taken off a texture's first level, before which there is none".into(),
            Err(why) => format!("not applied: {why}"),
        })
    }
}

/// The place in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards: three whole instructions that no
/// jump of the function enters but at the first.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    use iced_x86::{Decoder, DecoderOptions, FlowControl, Mnemonic};
    crate::more_guards::same(&KNOWN, code);
    const FUNCTION: (usize, usize) = (0xF_CFB0, 0x556);
    let all: Vec<_> = Decoder::with_ip(64, code(FUNCTION.0, FUNCTION.1), FUNCTION.0 as u64, DecoderOptions::NONE).iter().collect();
    let place = SITE as u64..(SITE + LEN) as u64;
    let inside: Vec<_> = all.iter().filter(|i| place.contains(&i.ip())).map(|i| i.mnemonic()).collect();
    assert_eq!(inside, [Mnemonic::Cmp, Mnemonic::Je, Mnemonic::Lea, Mnemonic::Sub]);
    assert!(all.iter().any(|i| i.ip() == place.end), "the place ends inside an instruction");
    for i in &all {
        let jumps = matches!(i.flow_control(), FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch);
        assert!(!jumps || i.near_branch_target() == place.start || !place.contains(&i.near_branch_target()), "{:#x}", i.ip());
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::atomic::Ordering::Relaxed;

    use super::hook::FIRST;
    #[cfg(target_arch = "x86_64")]
    use super::hook::before_taken_off;

    /// The two tests below count first levels in the one counter: one at a time.
    static COUNTED: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The bytes the native ARM64 build has for the routine are the routine the assembler made here.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_bytes_are_the_assemblers_routine() {
        let (routine, names) = super::hook::assemblers();
        let blob = &crate::x86_blob::first_level::BEFORE_TAKEN_OFF;
        // SAFETY: the routine's start.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &names) }, Ok(41));
        // (Another function in the word's place is seen.)
        let other = [("first", the_bytes_are_the_assemblers_routine as *const () as u64)];
        // SAFETY: as above.
        assert!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &other) }.is_err());
    }

    #[cfg(target_arch = "x86_64")]
    /// Around the place: the level, the class, the level's end and whether the levels stand one behind another, in the
    /// registers the title has them in; gives the end that is left, plus 0x10000 for each other register that changed.
    #[unsafe(naked)]
    extern "system" fn taken_off(_level: u64, _class: *const u16, _end: u64, _behind: u64) -> u64 {
        core::arch::naked_asm!(
            "push r14",
            "push r15",
            "sub rsp, 0x38",
            "mov r14, rcx",
            "mov r15, rdx",
            "mov [rsp + 0x2E], r9b",
            "mov r9, r8",
            "mov eax, 11",
            "mov ecx, 12",
            "mov edx, 13",
            "mov r10d, 14",
            "mov r11d, 15",
            "movd xmm0, r11d",
            "movd xmm5, r10d",
            "call {place}",
            "movzx r9d, r9w",
            "movd r8d, xmm0",
            "cmp r8d, 15",
            "jne 2f",
            "movd r8d, xmm5",
            "cmp r8d, 14",
            "jne 2f",
            "cmp eax, 11",
            "jne 2f",
            "cmp ecx, 12",
            "jne 2f",
            "cmp edx, 13",
            "jne 2f",
            "cmp r10d, 14",
            "jne 2f",
            "cmp r11d, 15",
            "je 3f",
            "2:",
            "add r9d, 0x10000",
            "3:",
            "mov eax, r9d",
            "add rsp, 0x38",
            "pop r15",
            "pop r14",
            "ret",
            place = sym before_taken_off,
        )
    }

    #[cfg(target_arch = "x86_64")]
    /// Under Wine. The first level of a class that has them one behind another read 8 GB on in the title's way, which ends
    /// this test's process.
    #[test]
    fn nothing_is_taken_off_the_first_level_and_the_others_are_as_they_were() {
        // The levels' ends from +0x18 on.
        let mut class = [0u16; 16];
        class[12..15].copy_from_slice(&[5, 9, 14]);
        let left = |level, end, behind| taken_off(level, class.as_ptr(), end, behind);
        let _one = COUNTED.lock().unwrap_or_else(|e| e.into_inner());
        let was = FIRST.load(Relaxed);
        assert_eq!([left(1, 9, 1), left(2, 14, 1), left(1, 9, 0), left(0, 5, 0)], [4, 5, 9, 5]);
        assert_eq!(FIRST.load(Relaxed), was);
        assert_eq!([left(0, 5, 1), left(0, 7, 1)], [5, 7]);
        assert_eq!(FIRST.load(Relaxed), was + 2);
    }

    /// Under Wine: put over 17 bytes of a function of the test's own. With the routine as it is in this build (in the
    /// native ARM64 one, its bytes); in the x86-64 build also with the bytes the native ARM64 build has.
    #[test]
    fn it_is_called_in_place_of_the_three_instructions() {
        called_in_place();
        #[cfg(target_arch = "x86_64")]
        {
            super::hook::AS_BYTES.set(true);
            called_in_place();
            super::hook::AS_BYTES.set(false);
        }
    }

    fn called_in_place() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        // push r14; push r15; sub rsp, 38h; mov r14, rcx; mov r15, rdx; mov byte [rsp+2Eh], 1; mov r9, r8.
        let mut code = vec![0x41, 0x56, 0x41, 0x57, 0x48, 0x83, 0xEC, 0x38, 0x49, 0x89, 0xCE, 0x49, 0x89, 0xD7, 0xC6, 0x44, 0x24, 0x2E, 1, 0x4D, 0x89, 0xC1];
        let site = code.len();
        // 17 bytes that end the process if they run; mov rax, r9; add rsp, 38h; pop r15; pop r14; ret.
        code.extend([0xCC; super::LEN]);
        code.extend([0x4C, 0x89, 0xC8, 0x48, 0x83, 0xC4, 0x38, 0x41, 0x5F, 0x41, 0x5E, 0xC3]);
        // SAFETY: memory of the test's own (left to the process), a whole function written into it.
        let at = unsafe {
            let page = VirtualAlloc(std::ptr::null(), code.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
            assert!(!page.is_null());
            page.copy_from_nonoverlapping(code.as_ptr(), code.len());
            page as usize
        };
        // SAFETY: the function above, which no thread runs yet.
        let run = unsafe {
            super::hook::place(at + site).expect("placed");
            std::mem::transmute::<usize, extern "system" fn(u64, *const u16, u64) -> u64>(at)
        };
        let mut class = [0u16; 16];
        class[12..14].copy_from_slice(&[5, 9]);
        let _one = COUNTED.lock().unwrap_or_else(|e| e.into_inner());
        let was = FIRST.load(Relaxed);
        assert_eq!(run(1, class.as_ptr(), 9), 4);
        assert_eq!(FIRST.load(Relaxed), was);
        // A first level: nothing is taken off, and it is counted, by a function of ours that the routine calls.
        assert_eq!(run(0, class.as_ptr(), 5), 5);
        assert_eq!(FIRST.load(Relaxed), was + 1);
    }
}
