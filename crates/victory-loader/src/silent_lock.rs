//! mac: `VICTORY_SILENT_LOCK=1` (off by default; build 1.0.2.1): the title gives its sound lock back where it has no sound
//! device.
//!
//! The function that mixes the title's sound into its output streams (+0x5267720) takes a lock first. With no output stream
//! (`+0x52C` of the lock's owner is 0) it returns at once and does not give the lock back. The title has none when it could
//! not set the playback device up: the first update then leaves the lock taken, the sound thread waits for it for ever,
//! nothing empties the commands the game goes on writing, and with their buffer full the title ends itself, about 15 s after
//! its start (+0x4DCBC9D; once in our logs, 10 December, whose cause the log does not name).
//!
//! With the switch that early way out leads to the function's own usual one, which is the same and gives the lock back: the
//! title runs on without sound. One jump is changed, the one taken only with no output stream: with a device no instruction
//! that runs is another one than before.
//!
//! Lines: at start whether it is in place, and one when the way is taken (the 1st, 2nd, 4th, 8th time and so on).
//!
//! After larp (18229595, `AudioMixUnlock`, GPL-3.0-or-later), changed: off by default, counted, the code around compared as
//! well. Only offsets, hashes and a few bytes of the build are stored here (docs/asset-policy.md).

/// The switch.
pub const SWITCH: &str = "VICTORY_SILENT_LOCK";

/// `je` with a 32-bit displacement.
#[cfg(windows)]
const JE: [u8; 2] = [0x0F, 0x84];

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

    use super::{JE, SWITCH};
    use crate::detour::{patch, reach};

    /// Code of the title's this relies on: where, how long, and its FNV-1a hash. The function up to and with the jump; the
    /// usual way out (the owner to `rcx`, the frame let go, a jump to the lock's giving back); the early one (the frame let
    /// go, `ret`); the giving back.
    const KNOWN: [(usize, usize, u64); 4] = [
        (0x526_7720, 0x2D, 0xB574_61B1_F0A6_818C),
        (0x526_7C7F, 0x1E, 0x6661_8A8E_4AE4_DC31),
        (0x526_7CFB, 0x14, 0xF6CA_5BA9_878A_6210),
        (0x4D9_DAB0, 0x60, 0x11BD_0BAD_0C69_BB7A),
    ];
    /// The jump out where there is no output stream, to the early way out.
    const JUMP: usize = 0x526_7747;
    const USUAL: usize = 0x526_7C7F;
    #[cfg(test)]
    const EARLY: usize = 0x526_7CFB;
    #[cfg(test)]
    const GIVE_BACK: usize = 0x4D9_DAB0;

    /// Written before the jump is changed.
    static USUAL_AT: AtomicUsize = AtomicUsize::new(0);
    /// Calls that had no output stream.
    pub(super) static SILENT: AtomicU64 = AtomicU64::new(0);

    /// Where the jump leads now: counted, then on to the usual way out. That one needs `rdi` and `rsp` alone, which a call
    /// keeps; the stack is as inside the title's function, on a multiple of 16 and with room for what is called.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    unsafe extern "system" fn silent() {
        core::arch::naked_asm!("call {counted}", "jmp [rip + {usual}]", counted = sym counted, usual = sym USUAL_AT)
    }

    /// [`silent`]'s address for a jump that is to go on to `usual`. In the native ARM64 build (ARM64EC) it is the same
    /// assembly as bytes in executable memory (`crate::x86_blob`), with `usual` in them; an error says why they could
    /// not be placed.
    fn silent_at(usual: usize) -> Result<usize, String> {
        #[cfg(target_arch = "x86_64")]
        if !as_bytes() {
            return Ok(silent as *const () as usize);
        }
        let words = [("counted", counted as *const () as u64), ("usual", usual as u64)];
        let placed = crate::x86_blob::place(&crate::x86_blob::silent_lock::SILENT, &words)?;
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

    /// The assembler's routine and the names its two words stand for, for the test that holds the bytes to it.
    #[cfg(all(test, target_arch = "x86_64"))]
    pub(super) fn assemblers() -> (*const u8, [(&'static str, u64); 2]) {
        (silent as *const u8, [("counted", counted as *const () as u64), ("usual", (&raw const USUAL_AT) as u64)])
    }

    extern "system" fn counted() {
        let times = SILENT.fetch_add(1, Relaxed) + 1;
        if times.is_power_of_two() {
            tracing::warn!(times, "{SWITCH}: the title has no sound device and runs without sound; its sound lock is given back (times: since the start)");
        }
    }

    /// Leads the `je` at `jump` to `usual`.
    ///
    /// # Safety
    /// Mapped code: a `je` with a 32-bit displacement at `jump`, at which no thread runs yet, inside a function whose frame
    /// `usual` lets go, with the stack on a multiple of 16 and 32 bytes at its top for a function that is called.
    pub(super) unsafe fn place(jump: usize, usual: usize) -> Result<(), String> {
        // SAFETY: mapped, as the caller says.
        let was: [u8; 6] = unsafe { std::ptr::read_unaligned(jump as *const [u8; 6]) };
        if was[..2] != JE {
            return Err("no such jump there".into());
        }
        USUAL_AT.store(usual, Relaxed);
        // (The displacement of a jump of five bytes one byte on is this one's.)
        let to = reach(jump + 1, silent_at(usual)?).map_err(|e| e.to_string())?;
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
        for (at, len, hash) in KNOWN {
            // SAFETY: inside the image, checked first.
            let same = at + len <= size && crate::title_guards::fnv1a(unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }) == hash;
            if !same {
                return Some(format!("not applied: title+{at:#x} is not the code expected (another build?)"));
            }
        }
        // SAFETY: the code just compared, and the caller's promises.
        Some(match unsafe { place(base + JUMP, base + USUAL) } {
            Ok(()) => "on: with no sound device the title gives its sound lock back and runs without sound".into(),
            Err(why) => format!("not applied: {why}"),
        })
    }

    /// The hashes against an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
    #[cfg(test)]
    pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
        for (at, len, hash) in KNOWN {
            assert_eq!(crate::title_guards::fnv1a(code(at, len)), hash, "{at:#x}");
        }
        let to = |at: usize| (at + 4).wrapping_add_signed(i32::from_le_bytes(code(at, 4).try_into().unwrap()) as isize);
        // `cmp dword [rdi+52Ch], 0`; the jump, to the early way out.
        assert_eq!(code(JUMP - 7, 7), [0x83, 0xBF, 0x2C, 0x05, 0, 0, 0]);
        assert_eq!((code(JUMP, 2), to(JUMP + 2)), (&JE[..], EARLY));
        // The two ways out let the same frame go; before it the usual one takes the owner, behind it the giving back.
        assert_eq!(code(USUAL, 3), [0x48, 0x89, 0xF9]);
        assert_eq!(code(USUAL + 3, 0x13), code(EARLY, 0x13));
        assert_eq!((code(EARLY + 0x13, 1), code(USUAL + 0x16, 4)), (&[0xC3][..], &[0xC5, 0xF8, 0x77, 0xE9][..]));
        assert_eq!(to(USUAL + 0x1A), GIVE_BACK);
    }
}

#[cfg(all(test, windows))]
pub(crate) use hook::known_in;

#[cfg(all(test, windows))]
mod tests {
    use std::sync::atomic::Ordering::Relaxed;

    use super::*;
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// The lock's owner as the function below knows it: the lock's depth, what the device's way did, the output streams.
    #[repr(C)]
    struct Owner {
        depth: u32,
        mixed: u32,
        between: [u8; 0x52C - 8],
        streams: u32,
    }

    /// A function that begins, jumps and ends the way the title's does (a frame of its own, the two ways out): with an output
    /// stream it adds one to `mixed`. Its first byte and where its `je` and its usual way out are.
    fn function(code: usize) -> (usize, usize) {
        // add rsp, 358h; pop rsi, r13, rbx, r15, rbp, r12, rdi, r14.
        let frame = [0x48, 0x81, 0xC4, 0x58, 0x03, 0, 0, 0x5E, 0x41, 0x5D, 0x5B, 0x41, 0x5F, 0x5D, 0x41, 0x5C, 0x5F, 0x41, 0x5E];
        // push r14, rdi, r12, rbp, r15, rbx, r13, rsi; sub rsp, 358h; mov [rsp+50h], rdx; mov rdi, rcx.
        let mut f = vec![0x41, 0x56, 0x57, 0x41, 0x54, 0x55, 0x41, 0x57, 0x53, 0x41, 0x55, 0x56];
        f.extend([0x48, 0x81, 0xEC, 0x58, 0x03, 0, 0, 0x48, 0x89, 0x54, 0x24, 0x50, 0x48, 0x89, 0xCF]);
        // inc dword [rdi]: the lock taken; cmp dword [rdi+52Ch], 0; je early.
        f.extend([0xFF, 0x07, 0x83, 0xBF, 0x2C, 0x05, 0, 0, 0]);
        let jump = f.len();
        f.extend([0x0F, 0x84, 0, 0, 0, 0]);
        // inc dword [rdi+4].
        f.extend([0xFF, 0x47, 0x04]);
        // The usual way out: mov rcx, rdi; the frame; vzeroupper; the lock given back, dec dword [rcx]; ret.
        let usual = f.len();
        f.extend([0x48, 0x89, 0xF9]);
        f.extend(frame);
        f.extend([0xC5, 0xF8, 0x77, 0xFF, 0x09, 0xC3]);
        let early = f.len();
        f.extend(frame);
        f.push(0xC3);
        f[jump + 2..jump + 6].copy_from_slice(&((early - jump - 6) as u32).to_le_bytes());
        // SAFETY: the caller's fresh page.
        unsafe { std::ptr::copy_nonoverlapping(f.as_ptr(), code as *mut u8, f.len()) };
        (jump, usual)
    }

    /// The bytes the native ARM64 build has for the routine are the routine the assembler made here.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_bytes_are_the_assemblers_routine() {
        let (routine, names) = hook::assemblers();
        let blob = &crate::x86_blob::silent_lock::SILENT;
        // SAFETY: the routine's start.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &names) }, Ok(2));
        let swapped = [("counted", names[1].1), ("usual", names[0].1)];
        // SAFETY: as above.
        assert!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &swapped) }.is_err());
    }

    /// With the routine as it is in this build; in the x86-64 build also with the bytes the native ARM64 build has.
    #[test]
    fn the_lock_is_given_back_without_a_device_and_nothing_changes_with_one() {
        given_back(0);
        #[cfg(target_arch = "x86_64")]
        {
            hook::AS_BYTES.set(true);
            given_back(3);
            hook::AS_BYTES.set(false);
        }
    }

    /// Without a device the lock stays taken as the function is, and is given back with the switch; with one the calls do the
    /// same before and after, nothing is counted, and only the place the untaken `je` names has changed. `counted`: the
    /// calls without a device counted before this.
    fn given_back(counted: u64) {
        const SIZE: usize = 0x1000;
        // SAFETY: a page of this test's own (left to the process), a whole function written into it and called on this
        // thread alone, on an owner that outlives the calls.
        unsafe {
            let code = VirtualAlloc(std::ptr::null(), SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(code, 0);
            let (jump, usual) = function(code);
            let bytes = || std::slice::from_raw_parts(code as *const u8, SIZE).to_vec();
            let run = |streams: u32| {
                let mut owner = Owner { depth: 0, mixed: 0, between: [0; 0x52C - 8], streams };
                let f: unsafe extern "system" fn(*mut Owner, usize) = std::mem::transmute(code);
                for _ in 0..3 {
                    f(&mut owner, 0);
                }
                (owner.depth, owner.mixed)
            };
            FlushInstructionCache(GetCurrentProcess(), code as *const _, SIZE);
            assert_eq!(run(0), (3, 0), "the control: the lock stays taken");
            let with_a_device = run(2);
            assert_eq!(with_a_device, (0, 3));
            let before = bytes();

            assert!(hook::place(code + usual, code + usual).is_err(), "no je there");
            assert_eq!(bytes(), before);
            hook::place(code + jump, code + usual).expect("placed");
            let after = bytes();
            let changed: Vec<usize> = (0..SIZE).filter(|&i| before[i] != after[i]).collect();
            assert!(!changed.is_empty() && changed.iter().all(|i| (jump + 2..jump + 6).contains(i)), "{changed:?}");

            assert_eq!((run(2), hook::SILENT.load(Relaxed)), (with_a_device, counted), "with a device nothing is another way");
            assert_eq!((run(0), hook::SILENT.load(Relaxed)), ((0, 0), counted + 3));
            assert_eq!((run(1), hook::SILENT.load(Relaxed)), (with_a_device, counted + 3));
        }
    }

    #[test]
    fn it_is_off_without_the_switch_and_refuses_another_build() {
        let other = vec![0u8; 0x100];
        // SAFETY: nothing past its end is read: the size is checked first.
        let start = |value| unsafe { at_start(value, other.as_ptr() as usize, other.len()) };
        assert_eq!([None, Some("0"), Some("")].map(start), [None, None, None]);
        assert!(start(Some(" 1 ")).is_some_and(|line| line.starts_with("not applied: title+0x5267720")));
    }
}
