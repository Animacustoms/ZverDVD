//! mac: `VICTORY_STEP_OVER=stream`, `=release` (off by default; build 1.0.2.1): two stops of the title's for a debugger,
//! gone on behind.
//!
//! Both are an `int3` that ends the title where no debugger is, and both have a way on behind them:
//!
//! - `stream`: while the title holds the game until the streaming around a point is in, it looks each frame whether that
//!   still moves. With its pool refused at the highest pressure and the requests as they were at the last look it takes the
//!   wait for deadlocked and stops (+0x2279DAA). Behind the stop its function only returns, and the title waits on. **What
//!   it waits for still has to come**: larp lends the pool 256 MB each time as well, which is not taken here, so a wait
//!   that never ends holds the game instead of ending it. The line's count says so: it goes up by one a look.
//! - `release`: the release of a texture whose description has flag 0x40 and which has a memory field stops (+0x4FB0508),
//!   for example when a script gives a picture back. Behind the stop it is released as any other.
//!
//! The two words stand in the same list as `pool` and the hex offsets ([`crate::crash`]). An offset steps over whatever
//! stop is there; a word only where the code around it is the code known.
//!
//! Lines: at start one for each word, and one when a stop is passed (the 1st, 2nd, 4th, 8th time and so on).
//!
//! After larp (2c2f3ef3, `crates/larp-loader/src/stream_stop.rs`, and c469b9a1, `apps/larp/src/mips.rs`,
//! GPL-3.0-or-later), changed: off by default, one list for both; the second in the title's own function, which is not
//! replaced here; no loan to the pool.

#[cfg(windows)]
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicU64, AtomicUsize};

use crate::more_guards::Known;

/// The switch, shared with [`crate::crash`].
pub const SWITCH: &str = "VICTORY_STEP_OVER";

/// A stop of the title's: its word, where it is, and the code from its test to the way on behind it.
struct Stop {
    word: &'static str,
    at: usize,
    known: &'static [Known],
    says: &'static str,
}

const STOPS: [Stop; 2] = [
    Stop {
        word: "stream",
        at: 0x227_9DAA,
        // The test, the stop, and `jmp` to the function's way out, which is the second.
        known: &[(0x227_9D93, 0x1A, 0x39E1_9612_8B6C_E0A5), STREAM_OUT],
        says: "a wait for the streaming that stands still goes on",
    },
    Stop {
        word: "release",
        at: 0x4FB_0508,
        // The test; the stop, and `jmp` behind the test.
        known: &[(0x4FB_0460, 0x19, 0x192D_69A1_14AD_80E5), (0x4FB_0508, 6, 0xA5FB_3D6A_53C7_D36E)],
        says: "a texture with flag 0x40 is released as any other",
    },
];
/// The rest of an epilogue and `ret`: nothing else is done behind the stop.
const STREAM_OUT: Known = (0x227_9D41, 0x20, 0x2214_C4F8_F11D_E5FB);

/// The stops' addresses, 0 for one that is left to the title; and how often each was passed.
static AT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static PASSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Which of `stops` a breakpoint reported at `address` is, and where it goes on: it is reported at the instruction or just
/// behind it.
fn passes(stops: [usize; 2], address: usize) -> Option<(usize, usize)> {
    let n = stops.iter().position(|&stop| stop != 0 && (address == stop || address == stop + 1))?;
    Some((n, stops[n] + 1))
}

/// For the exception handler: where a breakpoint reported at `address` goes on, if it is one of the stops; counted.
#[cfg(windows)]
pub(crate) fn pass(address: usize) -> Option<usize> {
    // Acquire: with `at_start`, for the code it compared.
    let (n, on) = passes(AT.each_ref().map(|at| at.load(Acquire)), address)?;
    let times = PASSED[n].fetch_add(1, Relaxed) + 1;
    if times.is_power_of_two() {
        tracing::warn!(times, "{SWITCH}={}: the title's stop at title+{:#x} is passed: {} (times: since the start)", STOPS[n].word, STOPS[n].at, STOPS[n].says);
    }
    Some(on)
}

/// Whether `word` is in the list `value`.
fn asked(value: Option<&str>, word: &str) -> bool {
    value.is_some_and(|v| v.split(',').any(|w| w.trim().eq_ignore_ascii_case(word)))
}

/// Has the stops passed whose words are in the switch's `value`, in the image of `size` bytes at `base`: the start-up line,
/// `None` without a word of these.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
    let mut said = Vec::new();
    for (stop, at) in STOPS.iter().zip(&AT).filter(|(stop, _)| asked(value, stop.word)) {
        // SAFETY: the caller's promise.
        said.push(match unsafe { crate::more_guards::holds(stop.known, base, size) } {
            Ok(()) => {
                at.store(base + stop.at, Release);
                format!("{} on: {}", stop.word, stop.says)
            }
            Err(why) => format!("{} not applied: {why}", stop.word),
        });
    }
    (!said.is_empty()).then(|| said.join("; "))
}

/// Where each stop leads, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    for stop in &STOPS {
        crate::more_guards::same(stop.known, code);
        assert_eq!(code(stop.at, 1), [0xCC], "{}", stop.word);
    }
    // `jmp` with an 8-bit displacement to the way out; with a 32-bit one to behind the test.
    let short = code(STOPS[0].at + 1, 2);
    assert_eq!((short[0], (STOPS[0].at + 3).wrapping_add_signed(isize::from(short[1] as i8))), (0xEB, STREAM_OUT.0));
    let long = code(STOPS[1].at + 1, 5);
    let to = i32::from_le_bytes(long[1..].try_into().unwrap()) as isize;
    assert_eq!((long[0], (STOPS[1].at + 6).wrapping_add_signed(to)), (0xE9, STOPS[1].known[0].0 + 0x19));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_stop_that_is_to_be_passed_goes_on() {
        let stops = [0x1000, 0x2000];
        assert_eq!(passes(stops, 0x1000), Some((0, 0x1001)));
        assert_eq!(passes(stops, 0x1001), Some((0, 0x1001)), "reported behind it");
        assert_eq!(passes(stops, 0x2000), Some((1, 0x2001)));
        assert_eq!((passes(stops, 0xFFF), passes(stops, 0x1002)), (None, None));
        // One left to the title.
        assert_eq!((passes([0, 0x2000], 0), passes([0, 0x2000], 1), passes([0, 0x2000], 0x1000)), (None, None, None));
    }

    #[test]
    fn the_words_stand_beside_the_others_of_the_list() {
        for list in ["stream", "pool, Stream ,5149aec", "release,stream"] {
            assert!(asked(Some(list), "stream"), "{list}");
        }
        for list in ["", "pool", "2279daa", "streams"] {
            assert!(!asked(Some(list), "stream"), "{list}");
        }
        assert!(!asked(None, "stream"));
    }

    /// Under Wine, the whole way: a function with a stop in it, run with the crash handler there. Without the pass the
    /// test's process ends.
    #[cfg(windows)]
    #[test]
    fn a_function_goes_on_behind_its_stop_and_is_counted() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        // mov eax, 5; int3; jmp +2; ud2; add eax, 2; ret.
        const CODE: [u8; 14] = [0xB8, 5, 0, 0, 0, 0xCC, 0xEB, 2, 0x0F, 0x0B, 0x83, 0xC0, 2, 0xC3];
        // SAFETY: memory of the test's own (left to the process), a whole function written into it.
        let function = unsafe {
            let page = VirtualAlloc(std::ptr::null(), CODE.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
            assert!(!page.is_null());
            page.copy_from_nonoverlapping(CODE.as_ptr(), CODE.len());
            page
        };
        crate::report_crashes();
        AT[1].store(function as usize + 5, Release);
        // SAFETY: the function above, whose stop is passed.
        let run = unsafe { std::mem::transmute::<*mut u8, extern "system" fn() -> u32>(function) };
        assert_eq!((run(), run()), (7, 7));
        assert_eq!(PASSED[1].load(Relaxed), 2);
        AT[1].store(0, Release);
    }
}
