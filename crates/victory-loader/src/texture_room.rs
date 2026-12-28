//! mac: `VICTORY_TEXTURE_ROOM=<records>` (off by default; build 1.0.2.1): more room in the pool of what the title's texture
//! streaming knows of each texture.
//!
//! The title makes the pool once at its start, of a count that is 40,000 in larp's words (the start-up line says what it is
//! here). In a long session, or as a mission loads another part of the world, it can run empty, and the title stops itself
//! at the next take (0x80000003 at +0x3E425DA).
//!
//! With the switch the one call that makes it (+0x5DC1061) asks for more. All that hangs on the count is made from it there
//! and right after: the records (16 bytes each), the bits of the free ones (+0x1D6F320), and a table 4,096 entries longer
//! (+0x1D4B849 reads the count from the pool). Indices are 16 bits and 0xFFFE of them marks an empty pool, which bounds the
//! count: 60,000 at the most.
//!
//! Lines: at start whether it is in place, and one when the pool is made, with both counts.
//!
//! After larp (d5cb16a4, `apps/larp/src/texture_room.rs`, GPL-3.0-or-later), changed: off by default, the count by the
//! switch, what is made from the count compared as well, no bytes of the build stored.

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_TEXTURE_ROOM";

/// The call; the maker, before and behind its read of the thread's block; the free ones' list; the take with its test for an empty pool; the table made from the count.
pub(crate) const KNOWN: [Known; 6] = [
    (0x5DC_1047, 0x2B, 0x2CA5_A7A1_837F_66F6),
    (MAKER, 0x11, 0x6F05_8F04_39E2_C7B4),
    (0x5B5_5AAA, 0x54, 0xDE4B_F6AD_32CB_6560),
    (0x1D6_F320, 0xC3, 0xCC57_0B4D_76DE_8B2F),
    (0x3E4_2545, 0x5E, 0x6D38_B31B_B53C_7F3B),
    (0x1D4_B849, 0x18, 0xF9D8_E9CC_E832_055D),
];
/// `call MAKER`: the pool, the count, a record's bytes.
const CALL: usize = 0x5DC_1061;
const MAKER: usize = 0x5B5_5A90;

/// The count larp found in the title, the most there can be, and how many entries more the table has.
const STOCK: u32 = 40_000;
const MOST: u32 = 60_000;
const TABLE_MORE: u32 = 4_096;
/// The index that marks an empty pool.
const EMPTY: u32 = 0xFFFE;
const _: () = assert!(MOST + TABLE_MORE < EMPTY);

/// What the switch asks for: none without it, or why it cannot be.
fn wanted(value: Option<&str>) -> Option<Result<u32, String>> {
    let value = value.map(str::trim).filter(|v| !matches!(*v, "" | "0"))?;
    Some(match value.parse() {
        Ok(records) if (STOCK + 1..=MOST).contains(&records) => Ok(records),
        _ => Err(format!("{value:?} is not a number of records from {} to {MOST}", STOCK + 1)),
    })
}

/// The count the pool is made with where the title asks for `asked`: one that is larger already stays, and none stays none.
fn room(wanted: u32, asked: u32) -> u32 {
    if asked == 0 { 0 } else { asked.max(wanted) }
}

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

    use super::{CALL, KNOWN, MAKER, SWITCH, room, wanted};
    use crate::detour::call_site;
    use crate::more_guards::{bytes, holds};

    /// Written before the call is changed.
    pub(super) static MAKER_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static WANTED: AtomicU32 = AtomicU32::new(0);

    /// In place of the title's call of its maker, whose result it does not read; it gets it all the same.
    ///
    /// # Safety
    /// The title's call, or a test's, with both words above set.
    pub(super) unsafe extern "system" fn make(pool: usize, asked: u32, record: u32) -> u64 {
        let records = room(WANTED.load(Relaxed), asked);
        let more = u64::from(records - asked) * u64::from(record);
        tracing::info!(records, before = asked, more, "{SWITCH}: the title's pool of texture records is made (more: bytes of it alone)");
        // SAFETY: the function the call named, with its own arguments but for the count.
        unsafe {
            let maker: unsafe extern "system" fn(usize, u32, u32) -> u64 = std::mem::transmute(MAKER_AT.load(Relaxed));
            maker(pool, records, record)
        }
    }

    /// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        let records = match wanted(value)? {
            Ok(records) => records,
            Err(why) => return Some(format!("not applied: {why}")),
        };
        // SAFETY: the caller's promise.
        if let Err(why) = unsafe { holds(&KNOWN, base, size) } {
            return Some(format!("not applied: {why}"));
        }
        MAKER_AT.store(base + MAKER, Relaxed);
        WANTED.store(records, Relaxed);
        // SAFETY: a direct call in the code just compared, with the hook's arguments.
        let placed = unsafe { call_site(base + CALL, &bytes(base + CALL), make as *const () as usize) };
        Some(match placed {
            Ok(()) => format!("on: {records} records asked for"),
            Err(why) => format!("not applied: {why}"),
        })
    }
}

/// The call and where the count is read again, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    crate::more_guards::same(&KNOWN, code);
    assert!(crate::callhook::is_call_to(code(CALL, 5), CALL, MAKER));
    // The table's `mov ecx, 1000h; add ecx, [rax+0Ch]`.
    assert_eq!(u32::from_le_bytes(code(0x1D4_B851, 4).try_into().unwrap()), TABLE_MORE);
    assert_eq!(code(0x1D4_B855, 3), [0x03, 0x48, 0x0C]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_takes_what_the_indices_can_name() {
        assert_eq!((wanted(None), wanted(Some("0")), wanted(Some(" "))), (None, None, None));
        assert_eq!((wanted(Some("40001")), wanted(Some(" 60000 "))), (Some(Ok(40_001)), Some(Ok(60_000))));
        for bad in ["1", "40000", "60001", "-5", "many"] {
            assert!(wanted(Some(bad)).unwrap().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_smaller_count_is_raised_and_none_is_lowered() {
        assert_eq!([1, STOCK, 59_999].map(|asked| room(60_000, asked)), [60_000; 3]);
        assert_eq!([0, 60_000, 60_001, u32::MAX].map(|asked| room(60_000, asked)), [0, 60_000, 60_001, u32::MAX]);
    }

    /// Under Wine: the maker gets the larger count, and the rest as the title gave it; the title gets its answer.
    #[cfg(windows)]
    #[test]
    fn the_maker_is_given_the_larger_count() {
        use std::sync::Mutex;
        use std::sync::atomic::Ordering::Relaxed;
        static GIVEN: Mutex<Vec<(usize, u32, u32)>> = Mutex::new(Vec::new());
        const ANSWER: u64 = 0xA5A5_0004_0000_0000;
        extern "system" fn maker(pool: usize, count: u32, record: u32) -> u64 {
            GIVEN.lock().unwrap().push((pool, count, record));
            ANSWER + pool as u64
        }
        hook::MAKER_AT.store(maker as *const () as usize, Relaxed);
        hook::WANTED.store(50_000, Relaxed);
        // SAFETY: both words are set.
        unsafe {
            assert_eq!([hook::make(7, STOCK, 16), hook::make(8, 55_000, 16)], [ANSWER + 7, ANSWER + 8]);
        }
        assert_eq!(*GIVEN.lock().unwrap(), [(7, 50_000, 16), (8, 55_000, 16)]);
    }
}
