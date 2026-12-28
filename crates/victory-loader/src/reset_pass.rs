//! mac: `VICTORY_RESET_PASS=1` (off by default; build 1.0.2.1): a pass whose objects are not there is left out of the
//! title's making anew of its renderer.
//!
//! When an option that needs it is changed, the title makes its targets, pools and passes again: a loop of 48 functions at
//! a frame's end. One of them (+0x577D3C0) makes a pass's four states from its render target and its effect, and reads
//! through both pointers without a look; with either missing the title ends (0xC0000005 at +0x577D480).
//!
//! With the switch the function is left out while either is missing. The pass keeps the states its last run made, which
//! depend on the target's format and not on its size.
//!
//! larp's change has a second half that has no place here: it holds back the reset that its own settings menu asks for on
//! the wrong thread, and we have no such menu. The title's own asking is left as it is, there and here.
//!
//! Lines: at start whether it is in place, and one when the function is left out (the 1st, 2nd, 4th, 8th time and so on).
//!
//! After larp (b8022984, `crates/larp-gpu/src/framereset.rs` `pass_may_run`, `apps/larp/src/hooks.rs`, GPL-3.0-or-later),
//! changed: off by default, counted, this half alone, no bytes of the build stored.

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_RESET_PASS";

/// The function, whole; the two that lead it to its target's pointer.
pub(crate) const KNOWN: [Known; 3] =
    [(PASS, 0x1A9, 0x62D7_FE3A_3F77_D134), (0x577_D570, 0x11, 0x5CCF_6243_19BC_5B30), (0x577_D590, 8, 0x0DAF_DAF5_E10D_237E)];
/// Takes nothing and, as far as is known, gives nothing.
const PASS: usize = 0x577_D3C0;
/// Its first four instructions, all `push`.
#[cfg(windows)]
const ENTRY: usize = 5;
/// The pointers to the pass's render target and to its effect.
const TARGET: usize = 0x7B9_7610;
const EFFECT: usize = 0x861_5FE8;

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed};

    use super::{EFFECT, ENTRY, KNOWN, PASS, SWITCH, TARGET};
    use crate::detour::detour;
    use crate::more_guards::{bytes, holds};

    /// Written before the function is hooked.
    pub(super) static POINTERS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
    pub(super) static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    /// Runs left out.
    pub(super) static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

    /// In front of the function: its caller gets what it answers, and 0 where it is left out.
    pub(super) extern "system" fn pass() -> u64 {
        // SAFETY: two aligned words of the title's data, there for as long as it is mapped.
        let there = POINTERS.each_ref().map(|at| unsafe { &*(at.load(Relaxed) as *const AtomicUsize) }.load(Acquire) != 0);
        if there != [true; 2] {
            let times = LEFT_OUT.fetch_add(1, Relaxed) + 1;
            if times.is_power_of_two() {
                tracing::warn!(times, target_there = there[0], effect_there = there[1], "{SWITCH}: the title makes its renderer anew and a pass's objects are not there: the pass keeps its old states (times: since the start)");
            }
            return 0;
        }
        // SAFETY: the title's function as it was, stored before the first call can come here.
        unsafe {
            let original: extern "system" fn() -> u64 = std::mem::transmute(ORIGINAL.load(Acquire));
            original()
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
        if TARGET.max(EFFECT) + 8 > size {
            return Some("not applied: the pointers are outside the image".into());
        }
        POINTERS[0].store(base + TARGET, Relaxed);
        POINTERS[1].store(base + EFFECT, Relaxed);
        // SAFETY: a whole function just compared, whose first instructions name no address and which no branch of its own
        // enters again.
        let placed = unsafe { detour(base + PASS, &bytes::<ENTRY>(base + PASS), &[], pass as *const () as usize, &ORIGINAL) };
        Some(match placed {
            Ok(()) => "on: a pass whose target or effect is not there is left out when the renderer is made anew".into(),
            Err(why) => format!("not applied: {why}"),
        })
    }
}

/// The pushes and the two pointers, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    crate::more_guards::same(&KNOWN, code);
    let mut decoder = iced_x86::Decoder::with_ip(64, code(PASS, ENTRY), PASS as u64, 0);
    let entry: Vec<_> = decoder.iter().map(|i| i.mnemonic()).collect();
    assert_eq!(entry, [iced_x86::Mnemonic::Push; 4]);
    // `mov rax, [target]`; `mov rsi, [effect]`.
    for (at, pointer) in [(0x577_D590, TARGET), (0x577_D44D, EFFECT)] {
        let i = iced_x86::Decoder::with_ip(64, code(at, 7), at as u64, 0).decode();
        assert_eq!((i.mnemonic(), i.memory_displacement64()), (iced_x86::Mnemonic::Mov, pointer as u64), "{at:#x}");
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    use super::hook::{LEFT_OUT, ORIGINAL, POINTERS, pass};

    /// Under Wine: the function runs only with both there.
    #[test]
    fn the_pass_runs_only_with_its_target_and_its_effect() {
        static THERE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        const ANSWER: u64 = 0xA5A5_0004_0000_0005;
        extern "system" fn title() -> u64 {
            RUNS.fetch_add(1, Relaxed);
            ANSWER
        }
        for (pointer, there) in POINTERS.iter().zip(&THERE) {
            pointer.store(there.as_ptr() as usize, Relaxed);
        }
        ORIGINAL.store(title as *const () as usize, Relaxed);
        for (target, effect, runs, left_out) in [(0, 0, 0, 1), (8, 0, 0, 2), (0, 8, 0, 3), (8, 8, 1, 3)] {
            THERE[0].store(target, Relaxed);
            THERE[1].store(effect, Relaxed);
            assert_eq!(pass(), if target != 0 && effect != 0 { ANSWER } else { 0 });
            assert_eq!((RUNS.load(Relaxed), LEFT_OUT.load(Relaxed) as usize), (runs, left_out), "{target} {effect}");
        }
    }
}
