//! mac: `VICTORY_RECORD_POOL=<records>` (off by default; build 1.0.2.1): more room in the title's pool of draw records.
//!
//! The title keeps 20,000 records of 48 bytes at the end of a region of 47 MiB. When all are taken, the function that gives
//! one (+0x4F3FAD0) goes on with address 0 and the title ends with a write to 0x10. Not seen here so far.
//!
//! - The size of the pool is a number of the title's data, not of its code: the routine that lays the region out
//!   (+0xCC8170) works the bytes out of it and keeps them at +0x77AE300. The pool's room, its list of free records and the
//!   GPU's view of the records are all made from those bytes, later. They are raised right after that routine returns, into
//!   the rest of the region, which the title leaves empty: never past the region's end, and to 39,000 at the most, as the
//!   list of what a frame gives back (+0xB4480) holds 40,000 and is not checked. Where the region or the pool is not as it
//!   was when this was worked out, the size stays the title's.
//! - A pool that is full all the same gives memory of the calling thread's own, which nothing reads, and the number of the
//!   title's record for "none", in place of address 0.
//!
//! Lines: at start whether it is in place, one when the pool is laid out, and one when a record is refused (the 1st, 2nd,
//! 4th, 8th time and so on).
//!
//! After Florida v0.10.2 (`apps/fds-run/src/record_room.rs`, GPL-3.0-or-later), changed: off by default, the code around
//! compared as well. Only offsets, hashes and five bytes of the build are stored here (docs/asset-policy.md).

/// The switch.
pub const SWITCH: &str = "VICTORY_RECORD_POOL";

const RECORD: usize = 48;
/// The most records: 1,000 below what a frame can give back.
const MOST: usize = 39_000;
/// The region's size this was worked out for.
const REGION: usize = 49_283_072;

/// What the switch asks for: none without it, or why it cannot be.
fn wanted(value: Option<&str>) -> Option<Result<usize, String>> {
    let value = value.map(str::trim).filter(|v| !matches!(*v, "" | "0"))?;
    Some(match value.parse() {
        Ok(records) if (20_001..=MOST).contains(&records) => Ok(records),
        _ => Err(format!("{value:?} is not a number of records from 20001 to {MOST}")),
    })
}

/// The pool's bytes for `records`, where it has `pool` (start, bytes) in the `region` (start, bytes); none where they are
/// not as expected, or there is no more room.
fn bytes(records: usize, pool: (usize, usize), region: (usize, usize)) -> Option<usize> {
    let end = region.0.checked_add(region.1)?;
    let expected = region.1 == REGION
        && pool.0 >= region.0
        && pool.1 != 0
        && pool.1.is_multiple_of(RECORD)
        && pool.0.checked_add(pool.1).is_some_and(|pool_end| pool_end <= end);
    if !expected {
        return None;
    }
    let bytes = records.min(MOST).min((end - pool.0) / RECORD) * RECORD;
    (bytes > pool.1).then_some(bytes)
}

/// In place of `mov [rsi], eax; mov rax, rdi` (the record's number stored, its address returned): the same where there is
/// a record; where `rdi` is 0, `full`'s memory and the number at `none`.
fn taken(full: usize, none: usize) -> Vec<u8> {
    let mut stub = vec![0x48, 0x85, 0xFF, 0x75, 0]; // test rdi, rdi; jnz there
    stub.extend([0x48, 0x83, 0xEC, 0x28, 0x48, 0xB8]); // sub rsp, 28h; mov rax, full
    stub.extend((full as u64).to_le_bytes());
    stub.extend([0xFF, 0xD0, 0x48, 0x83, 0xC4, 0x28]); // call rax; add rsp, 28h
    stub.extend([0x48, 0x89, 0xC7, 0x48, 0xB9]); // mov rdi, rax; mov rcx, none
    stub.extend((none as u64).to_le_bytes());
    stub.extend([0x8B, 0x01]); // mov eax, [rcx]
    stub[4] = (stub.len() - 5) as u8;
    stub.extend([0x89, 0x06, 0x48, 0x89, 0xF8, 0xC3]); // there: mov [rsi], eax; mov rax, rdi; ret
    stub
}

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::cell::UnsafeCell;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

    use super::{RECORD, bytes, taken, wanted};
    use crate::detour::{call_site, call_stub};

    /// Code of the title's this relies on: where, how long, and its FNV-1a hash. The call of the layout; the bytes worked
    /// out; the pool's start; the pool made from the bytes; the whole function that gives a record; what a frame gives back.
    const KNOWN: [(usize, usize, u64); 6] = [
        (0xCB_A715, 0x10, 0x969A_2653_609F_5E06),
        (0xCC_83E7, 0x14, 0x04C0_4C79_DAA3_6891),
        (0xCC_888A, 0x27, 0xBB9D_2ACE_3150_31EC),
        (0xCC_12B1, 0xD4, 0x1595_0F31_B657_44D0),
        (0x4F3_FAD0, 0x161, 0xBD43_AA4D_587C_01AF),
        (0xB_4480, 0x2A, 0xDBF9_A800_4A74_34A7),
    ];
    pub(super) const LAY_OUT: usize = 0xCC_8170;
    const LAY_OUT_CALL: usize = 0xCB_A720;
    const LAY_OUT_WAS: [u8; 5] = [0xE8, 0x4B, 0xDA, 0, 0];
    const TAKEN: usize = 0x4F3_FC06;
    pub(super) const TAKEN_WAS: [u8; 5] = [0x89, 0x06, 0x48, 0x89, 0xF8];
    /// The pool's start and bytes (32 bits), the region's start and bytes, the number of the record for "none".
    pub(super) const POOL_AT: usize = 0x77A_E2F8;
    const BYTES_AT: usize = 0x77A_E300;
    const REGION_AT: usize = 0x77A_EB08;
    const REGION_BYTES_AT: usize = 0x77A_EB18;
    const NONE_AT: usize = 0x6BA_7C30;

    pub(super) static BASE: AtomicUsize = AtomicUsize::new(0);
    static RECORDS: AtomicUsize = AtomicUsize::new(0);
    pub(super) static REFUSED: AtomicU64 = AtomicU64::new(0);

    #[repr(align(64))]
    pub(super) struct Nowhere(UnsafeCell<[u8; 64]>);
    const _: () = assert!(size_of::<Nowhere>() >= RECORD);

    thread_local! {
        pub(super) static NOWHERE: Nowhere = const { Nowhere(UnsafeCell::new([0; 64])) };
    }

    /// The pool is full: memory for a record that nothing reads.
    pub(super) extern "system" fn full() -> *mut u8 {
        let refused = REFUSED.fetch_add(1, Relaxed) + 1;
        if refused.is_power_of_two() {
            tracing::warn!(refused, "VICTORY_RECORD_POOL: the title's pool of draw records is full: a draw goes without its record");
        }
        NOWHERE.with(|n| n.0.get().cast())
    }

    /// In place of the call of the layout: the layout, then the pool's bytes raised. The caller gets the layout's answer.
    ///
    /// # Safety
    /// The title's call of it, with [`BASE`] set.
    pub(super) unsafe extern "system" fn lay_out(config: usize, sizes: usize, more: u32) -> u64 {
        let base = BASE.load(Relaxed);
        // SAFETY: the function the call named, with its own arguments.
        let answer = unsafe {
            let title: unsafe extern "system" fn(usize, usize, u32) -> u64 = std::mem::transmute(base + LAY_OUT);
            title(config, sizes, more)
        };
        // SAFETY: globals of the image compared at start, on the one thread that has just laid the region out.
        unsafe {
            let long = |at: usize| ((base + at) as *const usize).read_volatile();
            let size = (base + BYTES_AT) as *mut u32;
            let was = size.read_volatile() as usize;
            let (pool, region) = ((long(POOL_AT), was), (long(REGION_AT), long(REGION_BYTES_AT)));
            match bytes(RECORDS.load(Relaxed), pool, region) {
                Some(now) => {
                    size.write_volatile(now as u32);
                    let left = region.0 + region.1 - pool.0 - now;
                    tracing::info!(records = now / RECORD, before = was / RECORD, left, "VICTORY_RECORD_POOL: the title's pool of draw records is larger (left: bytes behind it in its region)");
                }
                None => tracing::warn!(records = was / RECORD, ?pool, ?region, "VICTORY_RECORD_POOL: the pool or its region is not as expected: its size stays the title's"),
            }
        }
        answer
    }

    /// Puts both in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None`
    /// without the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        let records = match wanted(value)? {
            Ok(records) => records,
            Err(why) => return Some(format!("not applied: {why}")),
        };
        for (at, len, hash) in KNOWN {
            // SAFETY: inside the image, checked first.
            let same = at + len <= size && crate::title_guards::fnv1a(unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }) == hash;
            if !same {
                return Some(format!("not applied: title+{at:#x} is not the code expected (another build?)"));
            }
        }
        BASE.store(base, Relaxed);
        RECORDS.store(records, Relaxed);
        // The refusal first: without it the pool is not made larger either.
        // SAFETY: the code just compared: whole instructions no branch enters but at the first (the function's two ways meet
        // six instructions before), `rcx` not read after them; and the caller's promises.
        let refusal = unsafe { call_stub(base + TAKEN, &TAKEN_WAS, &taken(full as *const () as usize, base + NONE_AT)) };
        if let Err(why) = refusal {
            return Some(format!("not applied: {why}"));
        }
        // SAFETY: as above: the call the title makes of its layout.
        let larger = unsafe { call_site(base + LAY_OUT_CALL, &LAY_OUT_WAS, lay_out as *const () as usize) };
        Some(match larger {
            Ok(()) => format!("on: {records} records asked for"),
            Err(why) => format!("the title's size stays, only a full pool is caught: {why}"),
        })
    }

    /// The hashes against an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
    #[cfg(test)]
    pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
        for (at, len, hash) in KNOWN {
            assert_eq!(crate::title_guards::fnv1a(code(at, len)), hash, "{at:#x}");
        }
        assert!(code(LAY_OUT_CALL, 5) == LAY_OUT_WAS && code(TAKEN, 5) == TAKEN_WAS);
        assert_eq!(LAY_OUT_CALL + 5 + 0xDA4B, LAY_OUT);
    }
}

#[cfg(all(test, windows))]
pub(crate) use hook::known_in;

#[cfg(test)]
mod tests {
    use super::*;

    const AT: (usize, usize) = (0x4EBD_0000, REGION);
    const POOL: (usize, usize) = (0x50FD_0000, 20_000 * RECORD);

    #[test]
    fn the_switch_names_records() {
        assert!([None, Some(""), Some(" 0 ")].into_iter().all(|v| wanted(v).is_none()));
        assert_eq!(wanted(Some(" 39000 ")), Some(Ok(39_000)));
        assert!(["1", "20000", "39001", "many"].iter().all(|v| matches!(wanted(Some(v)), Some(Err(_)))));
    }

    #[test]
    fn the_pool_grows_to_the_end_of_its_region_and_no_further() {
        assert_eq!(bytes(39_000, POOL, AT), Some(39_000 * RECORD));
        assert_eq!(bytes(usize::MAX, POOL, AT), Some(39_000 * RECORD), "what a frame can give back");
        // 30,000 records and 7 bytes are left from the pool's start.
        let near = (AT.0 + AT.1 - 30_000 * RECORD - 7, POOL.1);
        assert_eq!(bytes(39_000, near, AT), Some(30_000 * RECORD));
        assert_eq!(bytes(39_000, (AT.0 + AT.1 - POOL.1, POOL.1), AT), None, "no room behind it");
    }

    #[test]
    fn a_pool_or_a_region_not_as_expected_is_left_alone() {
        for pool in [(0, 0), (POOL.0, 0), (POOL.0, 100), (AT.0 - 48, POOL.1), (AT.0 + AT.1, 48), (usize::MAX - 8, 48)] {
            assert_eq!(bytes(39_000, pool, AT), None, "{pool:x?}");
        }
        for region in [(0, 0), (AT.0, REGION - 65_536), (AT.0, REGION + 1), (usize::MAX - 5, REGION)] {
            assert_eq!(bytes(39_000, POOL, region), None, "{region:x?}");
        }
    }

    /// Under Wine: an address range of the title's size with a layout of ours in it and no pool: the caller gets its answer.
    #[cfg(windows)]
    #[test]
    fn the_layouts_caller_gets_its_answer() {
        use std::sync::atomic::Ordering::Relaxed;
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc};
        const ANSWER: u64 = 0xA5A5_0004_0000_0000;
        const PAGE: usize = 0x1000;
        // lea rax, [rcx+rdx]; add rax, r8; mov r9, ANSWER; add rax, r9; ret.
        let mut code = vec![0x48, 0x8D, 0x04, 0x11, 0x4C, 0x01, 0xC0, 0x49, 0xB9];
        code.extend(ANSWER.to_le_bytes());
        code.extend([0x4C, 0x01, 0xC8, 0xC3]);
        // SAFETY: a fresh reservation, of which the pages used are committed; the layout is the code just written.
        let answer = unsafe {
            let base = VirtualAlloc(std::ptr::null(), 0x77B_0000, MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(base, 0);
            let commit = |at: usize, len: usize, kind| assert!(!VirtualAlloc((base + at) as *const _, len, MEM_COMMIT, kind).is_null());
            commit(hook::LAY_OUT, code.len(), PAGE_EXECUTE_READWRITE);
            commit(hook::POOL_AT & !(PAGE - 1), PAGE, PAGE_READWRITE);
            std::ptr::copy_nonoverlapping(code.as_ptr(), (base + hook::LAY_OUT) as *mut u8, code.len());
            hook::BASE.store(base, Relaxed);
            hook::lay_out(100, 20, 3)
        };
        assert_eq!(answer, ANSWER + 123);
    }

    /// Under Wine: a function that holds the record in `rdi` and where its number goes in `rsi`, as the title's does, with
    /// the stub in it.
    #[cfg(windows)]
    #[test]
    fn a_full_pool_gives_the_record_for_none() {
        static NONE: u32 = 77;
        // push rsi; push rdi; sub rsp, 28h; mov rsi, rcx; mov rdi, rdx; mov eax, r8d; the two instructions; add rsp, 28h;
        // pop rdi; pop rsi; ret.
        let mut code = vec![0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x89, 0xCE, 0x48, 0x89, 0xD7, 0x44, 0x89, 0xC0];
        let site = code.len();
        code.extend(hook::TAKEN_WAS);
        code.extend([0x48, 0x83, 0xC4, 0x28, 0x5F, 0x5E, 0xC3]);
        let at = crate::callhook::place(hook::full as *const () as usize, &code).expect("a page");
        // SAFETY: the code just written.
        let run: unsafe extern "system" fn(*mut u32, usize, u32) -> usize = unsafe { std::mem::transmute(at) };
        let mut index = 0;
        // SAFETY: our own code, which no thread runs while it is changed.
        unsafe {
            assert_eq!((run(&mut index, 0x1234_5678_9ABC, 5), index), (0x1234_5678_9ABC, 5));
            crate::detour::call_stub(at + site, &hook::TAKEN_WAS, &taken(hook::full as *const () as usize, &raw const NONE as usize)).expect("placed");
            assert_eq!((run(&mut index, 0x1234_5678_9ABC, 6), index), (0x1234_5678_9ABC, 6));
            assert_eq!(hook::REFUSED.load(std::sync::atomic::Ordering::Relaxed), 0);
            let nowhere = run(&mut index, 0, 0xDEAD);
            assert_eq!((nowhere, index), (hook::NOWHERE.with(|n| std::ptr::from_ref(n) as usize), 77));
            (nowhere as *mut [u8; RECORD]).write([1; RECORD]);
        }
        assert_eq!(hook::REFUSED.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}
