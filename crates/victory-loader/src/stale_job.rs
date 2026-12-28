//! mac: `VICTORY_STALE_JOB=1` (off by default; build 1.0.2.1): a job whose object is gone is left out.
//!
//! A worker of the title takes the lock of the object a job is about, calls the object's method through its table and gives
//! the lock back (+0x27EFA9). An object destroyed while its job was queued has had its memory used again: its table is no
//! table any more, and the call ends the title (0xC0000005 at +0x27EFBE).
//!
//! With the switch the call that takes the lock looks first whether the object's table lies in the title's constant data,
//! where all its classes have theirs. If so the lock is taken as before. If not the worker goes on behind the place where
//! it gives the lock back, as after a job that is done: what stands where the lock was is as little a lock as the table is
//! a table, and is not touched. An object destroyed after that look is not noticed.
//!
//! Lines: at start whether it is in place, and one when a job is left out (the 1st, 2nd, 4th, 8th time and so on).
//!
//! After larp (f5b81888, `apps/larp/src/stale_job.rs`, GPL-3.0-or-later), changed: off by default, the lock's giving back
//! compared as well, no bytes of the build stored.

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_STALE_JOB";

/// The worker from the lock's address to behind the giving back; the start of the lock function, up to
/// its read of the thread's block; its giving back.
pub(crate) const KNOWN: [Known; 3] = [
    (0x27_EFA5, 0x24, 0xC99A_4C49_1AA5_B5AC),
    (LOCK, 0x12, 0xCB2A_3E3B_D286_0AC4),
    (GIVE_BACK, 0x60, 0x11BD_0BAD_0C69_BB7A),
];
/// `call LOCK`, with `rcx` 0x10 behind the object's start.
const CALL: usize = 0x27_EFAC;
const LOCK: usize = 0x4B40;
const GIVE_BACK: usize = 0x4D9_DAB0;
/// Where the worker goes on when the lock is given back.
const BEHIND: usize = 0x27_EFC9;
/// The title's constant data: where, and how many bytes.
const TABLES: (usize, usize) = (0x5F4_1000, 0x8A_0C0C);

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

    use super::{BEHIND, CALL, KNOWN, LOCK, SWITCH, TABLES};
    use crate::detour::call_site;
    use crate::more_guards::{bytes, holds};

    /// What the hook reads, written before it is placed.
    pub(super) static TABLES_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static TABLES_LEN: AtomicUsize = AtomicUsize::new(0);
    pub(super) static LOCK_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static BEHIND_AT: AtomicUsize = AtomicUsize::new(0);
    /// Jobs left out.
    pub(super) static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

    /// In place of the worker's `lock(object + 0x10)`. The lock function finds every register but `rax` and the flags, and
    /// the stack, as from the title.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    pub(super) unsafe extern "system" fn take_lock(_lock: usize) {
        core::arch::naked_asm!(
            "mov rax, [rcx - 0x10]",
            "sub rax, [rip + {tables}]",
            "cmp rax, [rip + {len}]",
            "jae 2f",
            "jmp [rip + {lock}]",
            "2:",
            "mov rdx, [rcx - 0x10]",
            "sub rsp, 0x28",
            "call {left_out}",
            // This frame, and the return address: nothing returns to it.
            "add rsp, 0x30",
            "jmp [rip + {behind}]",
            tables = sym TABLES_AT,
            len = sym TABLES_LEN,
            lock = sym LOCK_AT,
            left_out = sym left_out,
            behind = sym BEHIND_AT,
        )
    }

    /// [`take_lock`]'s address, once the four words it reads are written. In the native ARM64 build (ARM64EC) it is the
    /// same assembly as bytes in executable memory (`crate::x86_blob`), with those four in them; an error says why they
    /// could not be placed.
    fn take_lock_at() -> Result<usize, String> {
        #[cfg(target_arch = "x86_64")]
        {
            Ok(take_lock as *const () as usize)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let words = [
                ("tables", TABLES_AT.load(Relaxed) as u64),
                ("len", TABLES_LEN.load(Relaxed) as u64),
                ("lock", LOCK_AT.load(Relaxed) as u64),
                ("left_out", left_out as *const () as u64),
                ("behind", BEHIND_AT.load(Relaxed) as u64),
            ];
            let placed = crate::x86_blob::place(&crate::x86_blob::stale_job::TAKE_LOCK, &words)?;
            placed.at("victory_blob_start").ok_or_else(|| "the x86-64 code has no start".to_owned())
        }
    }

    /// The assembler's routine and what its five words stand for, for the test that holds the bytes to it.
    #[cfg(all(test, target_arch = "x86_64"))]
    pub(super) fn assemblers() -> (*const u8, [(&'static str, u64); 5]) {
        let names = [
            ("tables", (&raw const TABLES_AT) as u64),
            ("len", (&raw const TABLES_LEN) as u64),
            ("lock", (&raw const LOCK_AT) as u64),
            ("left_out", left_out as *const () as u64),
            ("behind", (&raw const BEHIND_AT) as u64),
        ];
        (take_lock as *const u8, names)
    }

    /// A job was left out: its object's lock would be at `lock`, and `table` is what stands where its table was.
    extern "system" fn left_out(lock: usize, table: u64) {
        let times = LEFT_OUT.fetch_add(1, Relaxed) + 1;
        if times.is_power_of_two() {
            tracing::warn!(times, "{SWITCH}: a job whose object at {:#x} is gone is left out ({table:#x} for its table; times: since the start)", lock.wrapping_sub(0x10));
        }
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
        TABLES_AT.store(base + TABLES.0, Relaxed);
        TABLES_LEN.store(TABLES.1, Relaxed);
        LOCK_AT.store(base + LOCK, Relaxed);
        BEHIND_AT.store(base + BEHIND, Relaxed);
        // SAFETY: a direct call in the code just compared; `take_lock` makes it, or goes on where the worker holds no lock
        // and has the same stack.
        let placed = take_lock_at().and_then(|routine| unsafe { call_site(base + CALL, &bytes(base + CALL), routine) }.map_err(|why| why.to_string()));
        Some(match placed {
            Ok(()) => "on: a job whose object is gone is left out".into(),
            Err(why) => format!("not applied: {why}"),
        })
    }
}

/// The calls and the way on, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    crate::more_guards::same(&KNOWN, code);
    assert!(crate::callhook::is_call_to(code(CALL, 5), CALL, LOCK));
    assert!(crate::callhook::is_call_to(code(BEHIND - 5, 5), BEHIND - 5, GIVE_BACK));
    // `lea r13, [r15+10h]`, and before the method's call `mov rax, [r15]`: the lock is 0x10 behind the table.
    assert_eq!((code(CALL - 7, 4), code(CALL + 12, 3)), (&[0x4D, 0x8D, 0x6F, 0x10][..], &[0x49, 0x8B, 0x07][..]));
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::atomic::Ordering::Relaxed;

    #[cfg(target_arch = "x86_64")]
    use super::hook::{BEHIND_AT, LEFT_OUT, LOCK_AT, TABLES_AT, TABLES_LEN, take_lock};

    /// The bytes the native ARM64 build has for the routine are the routine the assembler made here.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_bytes_are_the_assemblers_routine() {
        let (routine, names) = super::hook::assemblers();
        let blob = &crate::x86_blob::stale_job::TAKE_LOCK;
        // SAFETY: the routine's start.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &names) }, Ok(10));
        // A word taken for another's is seen: the tables' start and length, the lock and the way on.
        for (one, other) in [(0, 1), (2, 4)] {
            let mut swapped = names;
            (swapped[one].1, swapped[other].1) = (names[other].1, names[one].1);
            // SAFETY: as above.
            assert!(unsafe { crate::x86_blob::same_as_compiled(blob, routine, &swapped) }.is_err());
        }
    }

    static TABLE: [u64; 4] = [0; 4];

    extern "system" fn lock(lock: *mut u64) {
        // SAFETY: the test's own object.
        unsafe { *lock += 1 };
    }

    #[cfg(target_arch = "x86_64")]
    /// The worker around the lock's call: 1 where it holds the lock.
    #[unsafe(naked)]
    extern "system" fn worker(_lock: *mut u64) -> u64 {
        core::arch::naked_asm!(
            "push rbx",
            "sub rsp, 0x20",
            "mov ebx, 7",
            "call {take}",
            "lea rax, [rbx - 6]",
            "add rsp, 0x20",
            "pop rbx",
            "ret",
            take = sym take_lock,
        )
    }

    /// Behind the giving back, on the same stack: 2, from the worker's own `rbx`.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    extern "system" fn behind() {
        core::arch::naked_asm!("lea rax, [rbx - 5]", "add rsp, 0x20", "pop rbx", "ret")
    }

    #[cfg(target_arch = "x86_64")]
    /// Under Wine: a live object's lock is taken; one without a table is left out, and what stands in its lock's place is
    /// not touched.
    #[test]
    fn only_an_object_with_a_table_has_its_lock_taken() {
        let start = TABLE.as_ptr() as usize;
        let end = start + size_of_val(&TABLE);
        TABLES_AT.store(start, Relaxed);
        TABLES_LEN.store(end - start, Relaxed);
        LOCK_AT.store(lock as *const () as usize, Relaxed);
        BEHIND_AT.store(behind as *const () as usize, Relaxed);
        let run = |table: u64| {
            // Its table, its state, its lock.
            let mut object = [table, 0, 40];
            (worker(&mut object[2]), object[2])
        };
        for live in [start, start + 8, end - 8] {
            assert_eq!(run(live as u64), (1, 41), "{live:#x}");
        }
        for gone in [0, 0xFFFF_FFFF_0000_0000, start as u64 - 8, end as u64] {
            assert_eq!(run(gone), (2, 40), "{gone:#x}");
        }
        assert_eq!(LEFT_OUT.load(Relaxed), 4);
    }
}
