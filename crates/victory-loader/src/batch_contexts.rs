//! mac: `VICTORY_BATCH_CONTEXTS=<contexts>` (off by default; build 1.0.2.1): more room in the pool each parallel batch of the
//! title's jobs takes a context from.
//!
//! The title makes the pool once at its start (+0x5ADA140), with a count it looks up by name in its settings (+0x50CEF40):
//! three on the Series S profile, vodka says. A batch that finds none free ends the title; `VICTORY_BATCH_WAIT` has it
//! wait, this has it find one. The two stand apart, and either works without the other.
//!
//! With the switch the one call that looks this count up gets the larger number; the look-up answers all others as before.
//! A context is 0x9660 bytes, so 12 of them are 451 KiB in place of 113. Everything else asks the pool itself where a
//! context lies in it, and its indices have 17 bits.
//!
//! Lines: at start whether it is in place, and one when the pool is made, with both counts.
//!
//! After skuza-oss/vodka (`apps/larp/src/batch_contexts.rs`, there from @notgoodatstocks, #4882, and Vilocity 85e8db98;
//! GPL-3.0-or-later), changed: off by default, the count by the switch, no bytes of the build stored.

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_BATCH_CONTEXTS";

/// The making of the pool up to where it is stored; the look-up, whole.
pub(crate) const KNOWN: [Known; 2] = [(0x5AD_A140, 0x73, 0xBB6F_8DC4_7AC4_7DA3), (LOOK_UP, 0x32, 0x5ED7_7D0D_35E2_EA5F)];
/// `call LOOK_UP`: the table, its buckets, the setting's name, and what it is where the table does not have it.
const CALL: usize = 0x5AD_A160;
const LOOK_UP: usize = 0x50C_EF40;

/// More than the title's three, and vodka's bound.
const LEAST: u32 = 4;
const MOST: u32 = 32;

/// What the switch asks for: none without it, or why it cannot be.
fn wanted(value: Option<&str>) -> Option<Result<u32, String>> {
    let value = value.map(str::trim).filter(|v| !matches!(*v, "" | "0"))?;
    Some(match value.parse() {
        Ok(contexts) if (LEAST..=MOST).contains(&contexts) => Ok(contexts),
        _ => Err(format!("{value:?} is not a number of contexts from {LEAST} to {MOST}")),
    })
}

/// The count the pool is made with where the title's own is `own`: a larger one stays, and none stays none.
fn room(wanted: u32, own: u32) -> u32 {
    if own == 0 { 0 } else { own.max(wanted) }
}

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

    use super::{CALL, KNOWN, LOOK_UP, SWITCH, room, wanted};
    use crate::detour::call_site;
    use crate::more_guards::{bytes, holds};

    /// Written before the call is changed.
    pub(super) static LOOK_UP_AT: AtomicUsize = AtomicUsize::new(0);
    pub(super) static WANTED: AtomicU32 = AtomicU32::new(0);

    /// In place of the title's look-up of the count.
    ///
    /// # Safety
    /// The title's call, or a test's, with both words above set.
    pub(super) unsafe extern "system" fn count(table: usize, buckets: u32, name: u32, otherwise: u32) -> u32 {
        // SAFETY: the function the call named, with its own arguments.
        let own = unsafe {
            let look_up: unsafe extern "system" fn(usize, u32, u32, u32) -> u32 = std::mem::transmute(LOOK_UP_AT.load(Relaxed));
            look_up(table, buckets, name, otherwise)
        };
        let contexts = room(WANTED.load(Relaxed), own);
        tracing::info!(contexts, before = own, "{SWITCH}: the title's pool of job batches' contexts is made");
        contexts
    }

    /// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        let contexts = match wanted(value)? {
            Ok(contexts) => contexts,
            Err(why) => return Some(format!("not applied: {why}")),
        };
        // SAFETY: the caller's promise.
        if let Err(why) = unsafe { holds(&KNOWN, base, size) } {
            return Some(format!("not applied: {why}"));
        }
        LOOK_UP_AT.store(base + LOOK_UP, Relaxed);
        WANTED.store(contexts, Relaxed);
        // SAFETY: a direct call in the code just compared, with the hook's arguments and result.
        let placed = unsafe { call_site(base + CALL, &bytes(base + CALL), count as *const () as usize) };
        Some(match placed {
            Ok(()) => format!("on: {contexts} contexts asked for"),
            Err(why) => format!("not applied: {why}"),
        })
    }
}

/// The call, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    crate::more_guards::same(&KNOWN, code);
    assert!(crate::callhook::is_call_to(code(CALL, 5), CALL, LOOK_UP));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_takes_a_few_contexts_more() {
        assert_eq!((wanted(None), wanted(Some("0")), wanted(Some(""))), (None, None, None));
        assert_eq!((wanted(Some(" 4 ")), wanted(Some("32"))), (Some(Ok(4)), Some(Ok(32))));
        for bad in ["1", "3", "33", "-4", "all"] {
            assert!(wanted(Some(bad)).unwrap().is_err(), "{bad}");
        }
        assert_eq!([0, 3, 12, 40].map(|own| room(12, own)), [0, 12, 12, 40]);
    }

    /// Under Wine: the look-up is asked what the title asked, and its answer raised.
    #[cfg(windows)]
    #[test]
    fn the_count_looked_up_is_raised() {
        use std::sync::atomic::Ordering::Relaxed;
        extern "system" fn look_up(table: usize, buckets: u32, name: u32, otherwise: u32) -> u32 {
            if (table, buckets, name) == (0x1_2345_6789, 16, 73) { 3 } else { otherwise }
        }
        hook::LOOK_UP_AT.store(look_up as *const () as usize, Relaxed);
        hook::WANTED.store(12, Relaxed);
        // SAFETY: both words are set.
        let asked = unsafe { [hook::count(0x1_2345_6789, 16, 73, 1), hook::count(0, 16, 73, 20), hook::count(0, 16, 73, 0)] };
        assert_eq!(asked, [12, 20, 0]);
    }
}
