//! mac (`VICTORY_SLEEP_ZERO_SKIP=1` or `2`, off by default): the title's
//! `Sleep(0)` in the middle of a recording task returns at once; with `2`
//! the one at a second such place too.
//!
//! from vodka-macos d16acab (`crates/larp-hle/src/modules/waits.rs` and
//! `apps/larp/src/subrender.rs`, GPL-3.0-or-later; there
//! `LARP_SUBRENDER_SKIP_YIELD`): the first place, the title's code checked
//! there and that this one `Sleep(0)` may be left out. What it is and what it
//! costs is told, and counted, by `sleep_zero`. The second place is by a
//! review of the image of 22 December, not from the source: the same taking
//! of a flag (flag 0), whose caller has no way back to it, so that it is no
//! loop that waits.
//!
//! A `Sleep(0)` is left out where all of this holds:
//!
//! - it returns to a place of [`PLACES`] of the title's image that the
//!   switch's value names;
//! - the title's code there is the one known (the call, [`FLAG`]: the
//!   flag's taking that jumps on, and [`SLEEP`]: the `Sleep(0)` it jumps to). It is looked
//!   at once a place, at the first call that returns there; any other code,
//!   and every call from that place goes to the host as without the switch,
//!   which the log says;
//! - with `VICTORY_METAL_AB=yield`, the frame is of half B.
//!
//! The source also asks that its hook of the recording task's start is under
//! way. We have no such hook: the place alone decides (in the run of 22
//! December every call from the first came from the recording threads, one a
//! frame). The flag is taken and what follows runs as the title wrote it;
//! every other `Sleep(0)` stays, as threads that spin on one would hold a
//! core.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

use victory_loader::title_code::Code;

use super::sleep_zero::YIELDS;

/// The switch.
pub(crate) const SWITCH: &str = "VICTORY_SLEEP_ZERO_SKIP";

/// The places (where the call returns to, from the title's base) with the
/// call before each: both `call 0x11fa20`.
const PLACES: [(usize, [u8; 5]); 2] = [(YIELDS[0], [0xe8, 0x1d, 0x8f, 0x79, 0xff]), (YIELDS[1], [0xe8, 0x78, 0xa0, 0xe6, 0xfc])];

/// The title's code that makes those calls a `Sleep(0)`: the end of 0x11fa20,
/// which takes the flag and jumps on to [`SLEEP`] where it is taken already.
const FLAG: Code = Code { at: 0x0011_fa40, len: 13, hash: "c6d06bd785a4f57f" };
/// By offset in its image: xor ecx, ecx; jmp [the import slot of Sleep]
const SLEEP: (usize, &[u8]) = (0x04fb_0e90, &[0x31, 0xc9, 0x48, 0xff, 0x25, 0xff, 0x2c, 0x7e, 0x01]);

/// How many of [`PLACES`] the switch's value names, and whether they go by
/// halves.
fn parse(value: Option<&str>, ab: Option<&str>) -> (usize, bool) {
    let places = match value.map(str::trim) {
        Some("1") => 1,
        Some("2") => 2,
        _ => 0,
    };
    (places, places > 0 && ab.map(str::trim) == Some("yield"))
}

fn mode() -> (usize, bool) {
    static MODE: OnceLock<(usize, bool)> = OnceLock::new();
    *MODE.get_or_init(|| {
        let (value, ab) = (std::env::var(SWITCH).ok(), std::env::var("VICTORY_METAL_AB").ok());
        let mode = parse(value.as_deref(), ab.as_deref());
        match (mode, value.as_deref().map(str::trim)) {
            ((0, _), None | Some("" | "0")) => {}
            ((0, _), Some(other)) => tracing::warn!("{SWITCH}={other}: unknown (1, 2): off"),
            ((places, halves), _) => tracing::info!(
                halves,
                "{SWITCH}={places}: the title's Sleep(0) that returns to {} returns at once (halves: in half B of VICTORY_METAL_AB=yield alone)",
                PLACES[..places].iter().map(|p| format!("title+{:#x}", p.0)).collect::<Vec<_>>().join(" or ")
            ),
        }
        if mode.0 == 0 && ab.as_deref().map(str::trim) == Some("yield") {
            tracing::warn!("VICTORY_METAL_AB=yield does nothing: its switch ({SWITCH}=1 or 2) is off");
        }
        mode
    })
}

pub(crate) fn on() -> bool {
    mode().0 > 0
}

/// Whether the switch goes by halves.
pub(crate) fn halves() -> bool {
    mode().1
}

/// Whether it does and the frame now is of half B.
pub(crate) fn half_b() -> bool {
    halves() && victory_gpu::ab_half_b()
}

/// Whether the title's code at place `k` is the one known, its flag's taking
/// `flag` ([`FLAG`]); `read` gives the byte at an offset in its image, `None`
/// past the end. The offset it differs at; for the flag's taking, known by its
/// hash, the offset it starts at.
fn check(k: usize, flag: &Code, read: impl Fn(usize) -> Option<u8>) -> Result<(), usize> {
    let same = |at: usize, code: &[u8]| code.iter().enumerate().find(|&(i, byte)| read(at + i) != Some(*byte)).map_or(Ok(()), |(i, _)| Err(at + i));
    let (back, call) = &PLACES[k];
    same(back - call.len(), call)?;
    let found: Option<Vec<u8>> = (flag.at..flag.at + flag.len).map(&read).collect();
    if !found.is_some_and(|found| flag.is(&found)) {
        return Err(flag.at);
    }
    same(SLEEP.0, SLEEP.1)
}

/// What is known of a place: nothing yet, its address, or that the title's
/// code there is another.
const UNKNOWN: usize = 0;
const OTHER_CODE: usize = 1;

/// Whether a call that returns to `caller` is the one of the place at
/// offset `back`. `find` looks at the title's image (once, for the first
/// `caller` that can be the place).
fn is_yield(place: &AtomicUsize, back: usize, caller: usize, find: impl FnOnce(usize) -> Option<bool>) -> bool {
    match place.load(Relaxed) {
        // An image lies at a multiple of 64 KiB: the offset's low bits are the address's.
        UNKNOWN if (caller ^ back) & 0xffff == 0 => match find(caller) {
            Some(known) => {
                place.store(if known { caller } else { OTHER_CODE }, Relaxed);
                known
            }
            None => false,
        },
        UNKNOWN | OTHER_CODE => false,
        known => known == caller,
    }
}

/// Whether `caller` is place `k` in the title's image, and the code there
/// the one known; `None` where it is another place.
fn find(k: usize, caller: usize) -> Option<bool> {
    let back = PLACES[k].0;
    if victory_loader::title_offset(caller) != Some(back) {
        return None;
    }
    let base = caller - back;
    // SAFETY: a byte of the title's image, mapped for the life of the process, at an offset the image holds.
    let read = |at: usize| (victory_loader::title_offset(base + at) == Some(at)).then(|| unsafe { ((base + at) as *const u8).read() });
    Some(match check(k, &FLAG, read) {
        Ok(()) => {
            tracing::info!("sleep yield: met at title+{back:#x}, the title's code there is the one known: it is left out from here on ({SWITCH})");
            true
        }
        Err(at) => {
            tracing::warn!("sleep yield: the title's code differs at title+{at:#x}: the Sleep(0) that returns to title+{back:#x} stays ({SWITCH} does nothing there)");
            false
        }
    })
}

/// Whether the title's `Sleep(0)` that returns to `caller` is left out now
/// (it is then counted); `half_b`: [`half_b`] at its beginning.
pub(crate) fn skip(caller: usize, half_b: bool) -> bool {
    static AT: [AtomicUsize; 2] = [const { AtomicUsize::new(UNKNOWN) }; 2];
    static SKIPPED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let (places, halves) = mode();
    // (The place first: it is looked at in half A too, so the log says early whether the switch can do anything.)
    let Some(k) = (0..places).find(|&k| is_yield(&AT[k], PLACES[k].0, caller, |caller| find(k, caller))) else { return false };
    if halves && !half_b {
        return false;
    }
    let n = SKIPPED[k].fetch_add(1, Relaxed) + 1;
    if n == 1 || (n >= 512 && n.is_power_of_two()) {
        tracing::info!("sleep yield: {n} that return to title+{:#x} left out so far ({SWITCH})", PLACES[k].0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_asked_for_and_by_halves_only_with_the_switch() {
        for value in [None, Some(""), Some("0"), Some("on"), Some("3")] {
            assert_eq!(parse(value, Some("yield")), (0, false), "{value:?}");
        }
        assert_eq!(parse(Some(" 1 "), None), (1, false));
        assert_eq!(parse(Some("1"), Some("record")), (1, false));
        assert_eq!(parse(Some("1"), Some(" yield ")), (1, true));
        assert_eq!(parse(Some("2"), Some("yield")), (2, true));
    }

    fn rel(rva: usize, code: &[u8], k: usize) -> usize {
        (rva + k + 4).wrapping_add_signed(i32::from_le_bytes(code[k..k + 4].try_into().unwrap()) as isize)
    }

    /// The pieces of code lead from one to the next (the flag's taking in the
    /// user's copy of the image).
    #[test]
    fn the_code_leads_from_the_call_to_the_sleep() {
        for (back, call) in PLACES {
            assert_eq!((call[0], rel(back - 5, &call, 1)), (0xe8, 0x0011_fa20), "the call goes to the flag's taking");
        }
        assert!(FLAG.at > 0x0011_fa20);
        if let Some(flag) = crate::title_image::known("the flag's taking", &FLAG) {
            assert_eq!((rel(FLAG.at, &flag, 8), flag[12]), (SLEEP.0, 0xc3), "which jumps on to the Sleep, or returns");
        }
    }

    /// Any other byte in the pieces, or an image too short, is found (bytes of
    /// our own for the flag's taking).
    #[test]
    fn the_code_checked_is_the_calls_the_flag_and_the_sleep() {
        let ours: Vec<u8> = (0..FLAG.len as u8).map(|i| 0x40 ^ i.wrapping_mul(37)).collect();
        let flag = crate::title_image::of(FLAG.at, &ours);
        for (k, (back, call)) in PLACES.iter().enumerate() {
            let pieces = [(back - 5, &call[..]), (FLAG.at, &ours[..]), SLEEP];
            let byte = |at: usize| pieces.iter().find_map(|(rva, code)| code.get(at.checked_sub(*rva)?).copied());
            assert_eq!(check(k, &flag, byte), Ok(()));
            assert_eq!(check(k, &FLAG, byte), Err(FLAG.at), "ours is not the title's");
            assert_eq!(check(1 - k, &flag, byte), Err(PLACES[1 - k].0 - 5), "the other place's call is not there");
            for (rva, code) in pieces {
                for at in rva..rva + code.len() {
                    let told = if rva == FLAG.at { rva } else { at };
                    assert_eq!(check(k, &flag, |a| byte(a).map(|b| if a == at { b ^ 1 } else { b })), Err(told));
                    assert_eq!(check(k, &flag, |a| byte(a).filter(|_| a != at)), Err(told));
                }
            }
        }
    }

    /// The image is looked at once; after that only the place found counts,
    /// or none where the code is another.
    #[test]
    fn only_the_place_is_the_yield() {
        const BASE: usize = 0x1_4000_0000;
        for back in YIELDS {
            let at = BASE + back;
            let place = AtomicUsize::new(UNKNOWN);
            assert!(!is_yield(&place, back, at + 4, |_| panic!("cannot be the place")));
            assert!(!is_yield(&place, back, at + 0x1_0000, |_| None), "the same low bits elsewhere");
            assert_eq!(place.load(Relaxed), UNKNOWN);
            assert!(is_yield(&place, back, at, |c| Some(c == at)));
            let never = |_: usize| -> Option<bool> { panic!("known") };
            assert!(is_yield(&place, back, at, never));
            assert!(!is_yield(&place, back, at + 0x1_0000, never));
            assert!(!is_yield(&place, back, at - 5, never));

            let place = AtomicUsize::new(UNKNOWN);
            assert!(!is_yield(&place, back, at, |_| Some(false)));
            assert!(!is_yield(&place, back, at, never), "other code: the host's for good");
        }
        assert_ne!(YIELDS[0] & 0xffff, YIELDS[1] & 0xffff, "one caller is never taken for the other");
    }

    /// A caller outside the title's image is never the place.
    #[test]
    fn a_caller_outside_the_title_is_not_looked_at() {
        assert_eq!(find(0, 0x1_0000 + YIELDS[0]), None);
        assert_eq!(find(1, 0x1_0000 + YIELDS[1]), None);
    }
}
