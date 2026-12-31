//! mac (`VICTORY_POOL_WAKE=<8, 4 or 2>`, off by default): more threads of the
//! title's job pool woken for the jobs that are queued.
//!
//! Where jobs are put up, the title works out how many threads of the pool
//! should be awake for them: the weight of the jobs queued and at work, over
//! 16, rounded up; those awake already are taken off, and the rest are woken one
//! by one ([`PLACE`]; all four of its callers go through it). So with less than
//! 16 of weight for each thread a job stands in the queue behind others
//! while threads sleep. On the console a job is over sooner, and that costs
//! less. Lada found the place (report of 28 December 2026) and that the title's
//! frame waits behind the queue there; how much this gives is not measured.
//!
//! With the switch the 16 is the switch's number. The place divides by it and
//! rounds up, by two numbers in its code, and those two bytes alone are changed
//! ([`with`]): no call, no thunk, nothing of ours runs. What stands there is
//! compared first, by its hash, with what is around it; if a byte differs nothing
//! is written, and the line at the start says so. No jump in the title's code
//! leads into the place. What jobs run,
//! and which of them wait for which, stays the title's; only when they run
//! changes: a race of the title's own that its waking hid would show. Each thread
//! woken is a call into the system by the thread that puts the job up.
//!
//! `VICTORY_POOL_WAIT` rewrites other places and may be on with it. Without
//! the switch the image keeps its bytes.

#[cfg(windows)]
use crate::hook_set::Hashed;

pub const SWITCH: &str = "VICTORY_POOL_WAKE";
/// Where the title divides, from the image's base.
const PLACE: usize = 0x4da420b;
/// What is compared: from [`BEFORE`] ahead of it, the function's beginning, to the
/// end of the call after it. (By its hash: as `pool_wait`'s.)
const BEFORE: usize = 11;
#[cfg(windows)]
const AROUND: Hashed = Hashed::new(24, "8d3efb06227f2c9c");
/// How long the place is, and where in it the two numbers are: what is added to
/// round up, and the power of two divided by.
const LEN: usize = 6;
const ADDED: usize = 2;
const POWER: usize = 5;

/// The number asked for; `None`: nothing is changed (16 is the title's own: [`at_start`] says so). Another: an error.
fn divisor(value: Option<&str>) -> Result<Option<u8>, String> {
    match value.map(str::trim) {
        None | Some("" | "0" | "16") => Ok(None),
        Some("8") => Ok(Some(8)),
        Some("4") => Ok(Some(4)),
        Some("2") => Ok(Some(2)),
        Some(other) => Err(format!("{SWITCH}={other}: it takes 8, 4 or 2: off, nothing written")),
    }
}

/// `place` with its two numbers for `by`, a power of two under 128; the rest as it is.
fn with(mut place: [u8; LEN], by: u8) -> [u8; LEN] {
    place[ADDED] = by - 1;
    place[POWER] = by.trailing_zeros() as u8;
    place
}

/// Puts the switch's number in, if it is on; what to say at the start. `build`,
/// `base` and `size` are the title's image's.
///
/// # Safety
/// The image is mapped as `base` and `size` say, and no thread of the title's
/// runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: Option<&str>, build: &str, base: usize, size: u32) -> Option<String> {
    if value.is_some_and(|v| v.trim() == "16") {
        return Some(format!("{SWITCH}=16: nothing changed: it is the title's own number"));
    }
    let by = match divisor(value) {
        Ok(by) => by?,
        Err(why) => return Some(why),
    };
    if !build.eq_ignore_ascii_case(crate::pool_wait::KNOWN) || size as usize <= PLACE + AROUND.len() {
        return Some(format!("{SWITCH}={by}: NOT placed, nothing written: its place is of another build of the title"));
    }
    // SAFETY: the caller's promise; inside the image, just checked.
    Some(match unsafe { put(base + PLACE - BEFORE, AROUND, by) } {
        Ok(()) => format!("{SWITCH}={by}: placed (+{PLACE:#x}): a thread of the title's job pool is woken for every {by} of the weight queued, not for every 16"),
        Err(why) => format!("{SWITCH}={by}: NOT placed, nothing written: {why:#}"),
    })
}

/// Rewrites the place [`BEFORE`] after `at` if all that is `expected`
/// stands there (the title's: [`AROUND`]).
///
/// # Safety
/// Mapped code of at least that length that no thread runs.
#[cfg(windows)]
unsafe fn put(at: usize, expected: Hashed, by: u8) -> anyhow::Result<()> {
    // SAFETY: the caller's mapped code.
    let found = unsafe { std::slice::from_raw_parts(at as *const u8, expected.len()) }.to_vec();
    // (Not what is there: that would be the title's code in the log.)
    anyhow::ensure!(expected.is(&found), "the {} bytes at {at:#x} are not the ones expected", found.len());
    let place: [u8; LEN] = found[BEFORE..][..LEN].try_into()?;
    // SAFETY: the caller's promise.
    unsafe { crate::callhook::patch_bytes(at + BEFORE, &place, &with(place, by)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_eight_four_and_two_are_taken() {
        for off in [None, Some(""), Some("0"), Some(" "), Some("16")] {
            assert_eq!(divisor(off), Ok(None), "{off:?}");
        }
        assert_eq!([Some("8"), Some(" 4 "), Some("2")].map(divisor), [Ok(Some(8)), Ok(Some(4)), Ok(Some(2))]);
        for wrong in ["1", "32", "3", "-4", "4.0", "on"] {
            assert!(divisor(Some(wrong)).is_err_and(|why| why.contains("off, nothing written")), "{wrong}");
        }
    }

    #[test]
    fn the_two_numbers_alone_change() {
        let place = [100, 101, 102, 103, 104, 105];
        assert_eq!([8, 4, 2].map(|by| with(place, by)), [[100, 101, 7, 103, 104, 3], [100, 101, 3, 103, 104, 2], [100, 101, 1, 103, 104, 1]]);
    }

    /// Code of ours with its two numbers where the title's place has them, run before and after:
    /// the weight over the number, rounded up; other bytes are left alone.
    #[cfg(windows)]
    #[test]
    fn code_with_the_place_rounds_up_by_the_number_put_in() {
        // Of our own, over 32: eleven of nothing; [lea ecx, [rcx + 31]; sar ecx, 5]; mov eax, ecx; ret; four of nothing.
        let mut code = vec![0x0F, 0x1F, 0x84, 0, 0, 0, 0, 0, 0x0F, 0x1F, 0];
        assert_eq!(code.len(), BEFORE);
        let place = [0x8D, 0x49, 31, 0xC1, 0xF9, 5];
        code.extend(place);
        code.extend([0x89, 0xC8, 0xC3, 0x0F, 0x1F, 0x40, 0]);
        assert_eq!(code.len(), AROUND.len());
        for by in [8, 4, 2] {
            let at = crate::callhook::place(put as *const () as usize, &code).unwrap();
            // SAFETY: the code above.
            let run: extern "C" fn(u32) -> u32 = unsafe { std::mem::transmute(at) };
            assert!((0..300).all(|weight| run(weight) == weight.div_ceil(32)));
            // SAFETY: code of ours that no other thread runs.
            unsafe {
                assert!(put(at, AROUND, by).is_err(), "these are not the title's bytes");
                assert_eq!(std::slice::from_raw_parts(at as *const u8, code.len()), code);
                put(at, Hashed::of(&code), by).unwrap();
                let mut now = code.clone();
                now[BEFORE..][..LEN].copy_from_slice(&with(place, by));
                assert_eq!(std::slice::from_raw_parts(at as *const u8, code.len()), now);
                assert!(put(at, Hashed::of(&code), by).is_err(), "it is there already");
            }
            assert!((0..300).all(|weight| run(weight) == weight.div_ceil(u32::from(by))), "{by}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn another_build_is_left_alone() {
        // SAFETY: no image is read for a build that is not the one known, nor without the switch.
        unsafe {
            assert_eq!(at_start(None, crate::pool_wait::KNOWN, 0, u32::MAX), None);
            assert!(at_start(Some("16"), "00", 0, u32::MAX).is_some_and(|line| line.contains("nothing changed")));
            assert!(at_start(Some("4"), "00", 0, u32::MAX).is_some_and(|line| line.contains("NOT placed, nothing written")));
            assert!(at_start(Some("4"), crate::pool_wait::KNOWN, 0, 4096).is_some_and(|line| line.contains("NOT placed")));
        }
    }
}
