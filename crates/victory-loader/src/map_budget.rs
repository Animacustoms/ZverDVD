//! macOS port: the title's time budget for placing map pieces, made larger.
//!
//! Grand Theft Auto VI 1.0.2.1 (b99f876b...) lets its streaming engine work
//! on map pieces for a set time each frame. The governor at +0x2294750 sets
//! that time (the dword at the engine's +0x166c8, microseconds) every frame
//! while bit 1 of its mode word (+0xab44324) is set: its estimate of the
//! work (96 a piece and 64 an entity placed) divided by a time from the
//! title's clock (the float at +0x78 of the object at +0xab44328, most
//! likely the last frame's time) in units of 33,333 microseconds, kept
//! between 250 and 1250. The engine's stage runner (+0x9d94a0) puts off the
//! map pieces whose requests may wait once the time is spent.
//!
//! On a console that is 7.5 to 37 ms of such work a second. At two frames a
//! second the division brings the budget to the lower limit, 250
//! microseconds a frame: half a millisecond a second, under Rosetta. This
//! may be why map pieces finish loading long after their place was left and
//! why 700 to 2,800 requests wait at every stop of the opening sequence
//! (notes/pool-crash.md); that is a guess the watch's `streaming` line is
//! there to check.
//!
//! `VICTORY_MAPDATA_BUDGET=<k>` (2 to 200) multiplies the governor's two
//! limits by `k`: four immediates in its code. With 40 the budget is 10 to
//! 50 ms a frame. What it changes in the title: more of a frame's time may
//! go into placing map pieces before the rest is put off, so frames in
//! which much is placed get longer by up to the larger budget. Nothing else
//! is touched. Not tried in the game yet.
//!
//! Only offsets, the two limits and a hash of the build are stored here
//! (docs/asset-policy.md): what is written back is made from the bytes the
//! image has at the site, once the hash says they are the known ones.

use crate::title_code::Code;

/// The switch.
pub const SWITCH: &str = "VICTORY_MAPDATA_BUDGET";

/// Where the governor keeps its time between the two limits.
const SITE_LEN: usize = 30;
const SITE: Code = Code { at: 0x0229_4814, len: SITE_LEN, hash: "4bf3ab8f467c982f" };
/// Where the four immediates are in the site: the upper limit twice, the
/// lower limit, and the lower limit plus one.
const UPPER_AT: [usize; 2] = [1, 6];
const LOWER_AT: usize = 11;
const ABOVE_LOWER_AT: usize = 20;
const UPPER: u32 = 1250;
const LOWER: u32 = 250;

/// The factor the switch's value asks for; `None` leaves the title as it is
/// (unset, 0, 1 or not a number from 2 to 200).
pub fn wanted(value: Option<&str>) -> Option<u32> {
    value?.trim().parse().ok().filter(|k| (2..=200).contains(k))
}

/// The bytes `found` at the site with both limits multiplied by `k`; `None`
/// if they are not the `known` ones, and then nothing is to be written.
fn scaled(known: &Code, found: &[u8], k: u32) -> Option<[u8; SITE_LEN]> {
    let mut bytes: [u8; SITE_LEN] = found.try_into().ok().filter(|_| known.is(found))?;
    let mut put = |at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    for at in UPPER_AT {
        put(at, UPPER * k);
    }
    put(LOWER_AT, LOWER * k);
    put(ABOVE_LOWER_AT, LOWER * k + 1);
    Some(bytes)
}

/// Multiplies the governor's limits of the image mapped at `base` by `k`.
/// Before any title thread runs. Says why if it does not.
#[cfg(windows)]
pub fn patch(base: u64, k: u32) -> Result<(), &'static str> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let site = (base as usize + SITE.at) as *mut u8;
    // SAFETY: the image is mapped and the site is inside its code.
    let Some(bytes) = scaled(&SITE, unsafe { std::slice::from_raw_parts(site, SITE.len) }, k) else {
        return Err("not the build it was written for (bytes differ)");
    };
    let mut old = 0;
    // SAFETY: the site is the title's code, made writable for the write,
    // before any title thread runs; only four immediates change.
    unsafe {
        if VirtualProtect(site as *const _, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Err("the title's code could not be made writable");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), site, bytes.len());
        VirtualProtect(site as *const _, bytes.len(), old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), std::ptr::null(), 0);
    }
    Ok(())
}

/// The site in an image's code (`VICTORY_TEST_TITLE_IMAGE`): that one and no other, and it holds the limits where the
/// offsets say. For the test of all guards ([`crate::title_guards`]).
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
    let site = code(SITE.at, SITE.len);
    SITE.is_only(site);
    let dword = |at: usize| u32::from_le_bytes(site[at..at + 4].try_into().unwrap());
    assert_eq!(UPPER_AT.map(dword), [UPPER; 2]);
    assert_eq!((dword(LOWER_AT), dword(ABOVE_LOWER_AT)), (LOWER, LOWER + 1));
    assert_eq!(scaled(&SITE, site, 1).as_ref().map(|b| &b[..]), Some(site), "more than the limits is written");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_takes_two_to_two_hundred() {
        assert_eq!(wanted(Some("40")), Some(40));
        assert_eq!(wanted(Some(" 2 ")), Some(2));
        assert_eq!(wanted(Some("200")), Some(200));
        for off in [None, Some(""), Some("0"), Some("1"), Some("201"), Some("-4"), Some("on")] {
            assert_eq!(wanted(off), None, "{off:?}");
        }
    }

    /// Bytes of our own in the title's place, and what they are known by.
    fn ours() -> ([u8; SITE_LEN], Code) {
        let bytes = std::array::from_fn(|i| 0x80 + i as u8);
        let hash: &'static str = Box::leak(blake3::hash(&bytes).to_hex()[..16].to_owned().into_boxed_str());
        (bytes, Code { hash, ..SITE })
    }

    #[test]
    fn only_the_four_immediates_change() {
        let (was, known) = ours();
        let bytes = scaled(&known, &was, 40).expect("the known bytes");
        let dword = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(dword(UPPER_AT[0]), 50_000);
        assert_eq!(dword(UPPER_AT[1]), 50_000);
        assert_eq!(dword(LOWER_AT), 10_000);
        assert_eq!(dword(ABOVE_LOWER_AT), 10_001);
        for i in 0..SITE_LEN {
            let limit = [UPPER_AT[0], UPPER_AT[1], LOWER_AT, ABOVE_LOWER_AT].iter().any(|&at| (at..at + 4).contains(&i));
            assert!(limit || bytes[i] == was[i], "byte {i} is not a limit's");
        }
        // The largest factor still fits the immediates.
        let most = scaled(&known, &was, 200).expect("the known bytes");
        assert_eq!(u32::from_le_bytes(most[1..5].try_into().unwrap()), 250_000);
    }

    /// With any byte another, or fewer or more of them, there is nothing to write.
    #[test]
    fn other_bytes_give_nothing_to_write() {
        let (was, known) = ours();
        assert!(scaled(&known, &was, 40).is_some());
        for i in 0..SITE_LEN {
            let mut other = was;
            other[i] ^= 1;
            assert_eq!(scaled(&known, &other, 40), None, "byte {i} is not looked at");
        }
        assert_eq!(scaled(&known, &was[1..], 40), None);
        assert_eq!(scaled(&known, &[&was[..], &[0]].concat(), 40), None);
        // And ours are not the title's.
        assert_eq!(scaled(&SITE, &was, 40), None);
    }
}
