//! mac: `VICTORY_SHADOW_FAR=<third>,<fourth>` (off by default): how large a thing must be to be drawn into the third and
//! the fourth of the title's sun shadow maps, and a line with where the maps begin.
//!
//! The title draws the sun's shadows into four maps, each for a farther part of the picture. Each time it lays the maps out
//! it works out for each the size below which a thing is left out: 12 points of the map, as metres, squared, four floats.
//! They go two ways, and both must be told:
//!
//! - the third and the fourth into the record of the maps (+0x2EB0), at +0x97F13F;
//! - all four onto the stack, at +0x97F37F, and by `r8` into the call of +0x981680 at +0x97F3AD, which stores them (at
//!   +0x981906) where the processor's choosing of what to draw reads them, at +0x25FAF4C and +0x3AF373.
//!
//! That call goes through a routine of ours that multiplies the third and the fourth in both places by the switch's
//! numbers: a number `n` makes the size `sqrt(n)` times as large. No jump in the title's code leads to the call past the
//! store at +0x97F13F. `1,1` changes nothing and has the line alone.
//!
//! WinMac's #677 takes one `n` and multiplies the third by `n` and the fourth by `2n`: its 4 is `4,8` here, its 12 is
//! `12,24`; it changes the first place alone. Lada worked out (from the code, not measured) that the third map begins 13 to 30 m from the camera, so there
//! people lose their shadow near by; `1,2` leaves the third as it is.
//!
//! Where the title has not laid out four maps the two may mean something else: they are left alone, and the line says how
//! often. The code from +0x97F0B0 on, with the call in it, is compared by its hash before anything is written. Every 5 s a
//! line says where the maps begin, their radius, and both sizes, the title's and those set, in metres; and how often the
//! two places did not hold the same limits, where nothing was changed (0 is right).
//!
//! The idea from WinMac (#677, c805a42, GPL-3.0-or-later); the places are from the title's code, the second found by Lada.
//! Only offsets and a hash of the build are stored here (docs/asset-policy.md).

/// The switch.
pub const SWITCH: &str = "VICTORY_SHADOW_FAR";

/// The code that is compared (build 1.0.2.1); the call is in it.
const CODE: usize = 0x97_F0B0;
const CODE_LEN: usize = 0x497;
/// [`fnv1a`] of it.
const HASH: u64 = 0x4FE6_A5A9_FD05_0398;
/// The call, and what it calls.
const SITE: usize = 0x97_F3AD;
const TARGET: usize = 0x98_1680;

/// In the record of the maps: each map's row, its radius the fourth float; the two limits; where each map begins, times 0.7.
const ROWS: usize = 0x2D80;
const LIMITS: usize = 0x2EB0;
const BEGINS: usize = 0x3200;
const BEGINS_TIMES: f32 = 0.7;
/// On the stack at the call: how many maps there are.
const MAPS_AT: usize = 0xE0;

const _: () = assert!(CODE <= SITE && SITE + 5 <= CODE + CODE_LEN);

/// The FNV-1a hash of `bytes`.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The two numbers the switch asks for. `None`: not set. `Err`: what does not read.
fn wanted(value: Option<&str>) -> Option<Result<[f32; 2], String>> {
    let value = value.map(str::trim).filter(|v| !matches!(*v, "" | "0"))?;
    let number = |s: &str| s.trim().parse::<f32>().ok().filter(|n| (1.0..=1000.0).contains(n));
    Some(match value.split_once(',').and_then(|(third, fourth)| Some([number(third)?, number(fourth)?])) {
        Some(numbers) => Ok(numbers),
        None => Err(format!("{value:?} is not two numbers from 1 to 1000, as 1,2")),
    })
}

/// What one laying out of the maps had.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Maps {
    begins: [f32; 4],
    radius: [f32; 4],
    /// The title's limits, squares.
    limits: [f32; 2],
}

/// Why nothing was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    /// There are not four maps.
    Alone,
    /// The two places do not hold the same limits.
    Apart,
}

/// Reads the record, and multiplies the limits of the third and the fourth map by `by` in it and in `four`, the limits of
/// all four, if there are four maps: what it had.
///
/// # Safety
/// `record` is the title's record of the maps, or memory laid out as it is, and `four` is four floats; no other thread uses
/// either meanwhile.
unsafe fn apply(record: *mut u8, four: *mut f32, maps: i32, by: [f32; 2]) -> Result<Maps, Left> {
    if maps != 4 {
        return Err(Left::Alone);
    }
    // SAFETY: the caller's promise; all of it lies in the record and in the four.
    unsafe {
        let float = |at: usize| record.add(at).cast::<f32>().read_unaligned();
        let had = Maps {
            begins: std::array::from_fn(|i| float(BEGINS + 4 * i) / BEGINS_TIMES),
            radius: std::array::from_fn(|i| float(ROWS + 16 * i + 12)),
            limits: [float(LIMITS), float(LIMITS + 4)],
        };
        if (0..2).any(|i| four.add(2 + i).read_unaligned().to_bits() != had.limits[i].to_bits()) {
            return Err(Left::Apart);
        }
        for (i, by) in by.into_iter().enumerate().filter(|(_, by)| *by != 1.0) {
            record.add(LIMITS + 4 * i).cast::<f32>().write_unaligned(had.limits[i] * by);
            four.add(2 + i).write_unaligned(had.limits[i] * by);
        }
        Ok(had)
    }
}

/// The line: `laid` times the maps were laid out since the last one, `alone` and `apart` of them left alone ([`Left`]).
/// `had`: what the last of them had, if it was changed.
fn line(by: [f32; 2], had: Option<Maps>, [laid, alone, apart]: [u64; 3]) -> String {
    let metres = |n: [f32; 4]| n.map(|n| format!("{n:.1}")).join(" / ");
    let maps = had.map_or_else(
        || "nothing changed the last time".to_owned(),
        |had| {
            let [third, fourth] = had.limits.map(f32::sqrt);
            format!(
                "the sun's four shadow maps begin at {} m and have a radius of {} m; things under {third:.2} m are left out of the third (now {:.2}), \
                 under {fourth:.2} m out of the fourth (now {:.2})",
                metres(had.begins),
                metres(had.radius),
                third * by[0].sqrt(),
                fourth * by[1].sqrt()
            )
        },
    );
    format!(
        "{SWITCH}={},{}: {maps}; laid out {laid} times since the last line, {alone} of them not in four maps and left alone, \
         {apart} with other limits in the second place and left alone",
        by[0], by[1]
    )
}

#[cfg(windows)]
mod hook {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use crate::callhook::Regs;

    /// The switch's numbers, set before the call is redirected.
    pub(super) static BY: OnceLock<[f32; 2]> = OnceLock::new();
    static LAID: AtomicU64 = AtomicU64::new(0);
    static ALONE: AtomicU64 = AtomicU64::new(0);
    static APART: AtomicU64 = AtomicU64::new(0);

    /// Before the title's call, with its `rsi`, the record; its `r8` is the four limits.
    ///
    /// # Safety
    /// From a thunk of [`crate::callhook::redirect_call_rsi`] at [`super::SITE`], or at a call laid out as that one.
    pub(super) unsafe extern "C" fn before(regs: *mut Regs, record: *mut u8) {
        let Some(&by) = BY.get() else { return };
        // SAFETY: the stack as it was at the call begins past the return address; the title keeps the number of maps there.
        let maps = unsafe { (&raw const (*regs).ret).cast::<u8>().add(8 + super::MAPS_AT).cast::<i32>().read_unaligned() };
        // SAFETY: the saved registers.
        let four = unsafe { (*regs).r8 } as *mut f32;
        LAID.fetch_add(1, Relaxed);
        // SAFETY: the record and the four limits on its stack, which the title has just written on this thread.
        let had = unsafe { super::apply(record, four, maps, by) }
            .inspect_err(|left| {
                let left = if *left == super::Left::Alone { &ALONE } else { &APART };
                left.fetch_add(1, Relaxed);
            })
            .ok();
        static SAID: Mutex<Option<Instant>> = Mutex::new(None);
        let Ok(mut said) = SAID.try_lock() else { return };
        let now = Instant::now();
        if said.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(5)) {
            *said = Some(now);
            tracing::info!("{}", super::line(by, had, [&LAID, &ALONE, &APART].map(|n| n.swap(0, Relaxed))));
        }
    }
}

/// With `value` (of [`SWITCH`]) two numbers, puts the routine before the title's call in the image of `size` bytes at
/// `base`: the start-up line, `None` without the switch.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
    let by = match wanted(value)? {
        Ok(by) => by,
        Err(why) => return Some(format!("not applied: {why}")),
    };
    let known = CODE + CODE_LEN <= size && {
        // SAFETY: inside the image, just checked.
        fnv1a(unsafe { std::slice::from_raw_parts((base + CODE) as *const u8, CODE_LEN) }) == HASH
    };
    if !known {
        return Some(format!("not applied: title+{CODE:#x} is not the code expected (another build?)"));
    }
    let _ = hook::BY.set(by);
    // SAFETY: the caller's promises; the call was compared with all before it.
    Some(match unsafe { crate::callhook::redirect_call_rsi(base + SITE, base + TARGET, hook::before) } {
        Ok(()) => format!("on: the third map's limit (a square) times {}, the fourth's times {}", by[0], by[1]),
        Err(why) => format!("not applied: {why}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_numbers_or_nothing() {
        for value in [None, Some(""), Some(" "), Some("0")] {
            assert_eq!(wanted(value), None, "{value:?}");
        }
        assert_eq!(wanted(Some(" 1, 2 ")), Some(Ok([1.0, 2.0])));
        assert_eq!(wanted(Some("12,24")), Some(Ok([12.0, 24.0])));
        for value in ["4", "4,", "0,2", "1,0.5", "1,2,3", "1,NaN", "1,inf", "1,1001", "on"] {
            assert!(wanted(Some(value)).unwrap().is_err(), "{value:?}");
        }
    }

    fn record() -> Vec<u8> {
        let mut r = vec![0u8; 0x3300];
        let mut put = |at: usize, v: f32| r[at..at + 4].copy_from_slice(&v.to_le_bytes());
        for i in 0..4 {
            put(BEGINS + 4 * i, [0.0, 13.0, 44.0, 177.0][i] * BEGINS_TIMES);
            put(ROWS + 16 * i + 12, 10.0 * (i + 1) as f32);
        }
        put(LIMITS, 1.44);
        put(LIMITS + 4, 25.0);
        r
    }

    fn limits(r: &[u8]) -> [f32; 2] {
        [LIMITS, LIMITS + 4].map(|at| f32::from_le_bytes(r[at..at + 4].try_into().unwrap()))
    }

    /// The limits of all four maps as the title has them on its stack.
    const FOUR: [f32; 4] = [0.01, 0.09, 1.44, 25.0];

    #[test]
    fn the_limits_of_the_third_and_the_fourth_alone_are_multiplied_in_both_places() {
        for by in [[1.0, 1.0], [1.0, 2.0], [4.0, 8.0]] {
            let (was, mut r, mut four) = (record(), record(), FOUR);
            // SAFETY: a record's bytes and four floats of our own.
            let had = unsafe { apply(r.as_mut_ptr(), four.as_mut_ptr(), 4, by) }.expect("four maps");
            assert_eq!(had.limits, [1.44, 25.0]);
            assert_eq!(had.radius, [10.0, 20.0, 30.0, 40.0]);
            assert!((had.begins[2] - 44.0).abs() < 1e-3, "{:?}", had.begins);
            assert_eq!(limits(&r), [1.44 * by[0], 25.0 * by[1]]);
            assert_eq!(four, [0.01, 0.09, 1.44 * by[0], 25.0 * by[1]]);
            r[LIMITS..LIMITS + 8].copy_from_slice(&was[LIMITS..LIMITS + 8]);
            assert!(r == was, "{by:?}: something else was written");
        }
        for maps in [0, 1, 3, 5, -1] {
            let (mut r, mut four) = (record(), FOUR);
            // SAFETY: as above.
            assert_eq!(unsafe { apply(r.as_mut_ptr(), four.as_mut_ptr(), maps, [4.0, 8.0]) }, Err(Left::Alone));
            assert!(r == record() && four == FOUR, "{maps} maps");
        }
        // Other limits in the second place: it is not what it is taken for.
        let other = [0.01, 0.09, 1.44, 24.0];
        let (mut r, mut four) = (record(), other);
        // SAFETY: as above.
        assert_eq!(unsafe { apply(r.as_mut_ptr(), four.as_mut_ptr(), 4, [4.0, 8.0]) }, Err(Left::Apart));
        assert!(r == record() && four == other);
    }

    #[test]
    fn the_line_has_metres() {
        // SAFETY: as above.
        let had = unsafe { apply(record().as_mut_ptr(), FOUR.clone().as_mut_ptr(), 4, [1.0, 4.0]) }.unwrap();
        assert!(line([1.0, 4.0], None, [9, 0, 9]).starts_with("VICTORY_SHADOW_FAR=1,4: nothing changed the last time; laid out 9 times"));
        let line = line([1.0, 4.0], Some(had), [300, 2, 1]);
        assert!(line.starts_with("VICTORY_SHADOW_FAR=1,4: the sun's four shadow maps begin at 0.0 / 13.0 / 44.0 / 177.0 m and have a radius of 10.0 / 20.0 / 30.0 / 40.0 m"), "{line}");
        assert!(line.contains("under 1.20 m are left out of the third (now 1.20), under 5.00 m out of the fourth (now 10.00)"), "{line}");
        assert!(line.contains("laid out 300 times since the last line, 2 of them not in four maps and left alone, 1 with other limits"), "{line}");
    }

    /// Under Wine: a call laid out as the title's (the record in `rsi`, the four limits by `r8`, the number of maps at
    /// `[rsp+0xE0]`) goes through the thunk; the function called sees the limits multiplied in both places and the
    /// registers as they were.
    #[cfg(windows)]
    #[test]
    fn a_call_laid_out_as_the_titles_sees_the_limits_multiplied() {
        let _ = hook::BY.set([4.0, 8.0]);
        let mut code = vec![
            0x56, // push rsi
            0x48, 0x89, 0xCE, // mov rsi, rcx
            0x48, 0x81, 0xEC, 0x00, 0x01, 0x00, 0x00, // sub rsp, 0x100
            0x89, 0x94, 0x24, 0xE0, 0x00, 0x00, 0x00, // mov [rsp+0xE0], edx
        ];
        let call = code.len();
        code.extend([0xE8, 0x0B, 0, 0, 0]); // call the function below
        code.extend([0x48, 0x81, 0xC4, 0x00, 0x01, 0x00, 0x00, 0x5E, 0xC3]); // add rsp, 0x100; pop rsi; ret
        code.extend([0xCC, 0xCC]);
        let function = code.len();
        assert_eq!(function, call + 5 + 0x0B);
        // mov rax, [r8+8]; xor rax, rcx; xor rax, rsi; ret: the third and the fourth limit by r8, and that rcx and rsi are
        // both the record.
        code.extend([0x49, 0x8B, 0x40, 0x08, 0x48, 0x31, 0xC8, 0x48, 0x31, 0xF0, 0xC3]);
        let at = crate::callhook::place(hook::before as *const () as usize, &code).expect("a page");
        // SAFETY: the code just written, which takes and gives what this says.
        let run: unsafe extern "system" fn(*mut u8, i32, *mut f32) -> u64 = unsafe { std::mem::transmute(at) };
        let bits = |l: [f32; 2]| u64::from(l[1].to_bits()) << 32 | u64::from(l[0].to_bits());
        let (mut r, mut four) = (record(), FOUR);
        // SAFETY: as above; `r` is laid out as the record.
        assert_eq!(unsafe { run(r.as_mut_ptr(), 4, four.as_mut_ptr()) }, bits([1.44, 25.0]));
        // SAFETY: our own code, which no thread runs now.
        unsafe { crate::callhook::redirect_call_rsi(at + call, at + function, hook::before) }.expect("redirected");
        // SAFETY: as above.
        assert_eq!(unsafe { run(r.as_mut_ptr(), 4, four.as_mut_ptr()) }, bits([1.44 * 4.0, 25.0 * 8.0]));
        assert_eq!(limits(&r), [1.44 * 4.0, 25.0 * 8.0], "the record");
        assert_eq!(four, [0.01, 0.09, 1.44 * 4.0, 25.0 * 8.0], "the four");
        let (mut r, mut four) = (record(), FOUR);
        // SAFETY: as above.
        assert_eq!(unsafe { run(r.as_mut_ptr(), 3, four.as_mut_ptr()) }, bits([1.44, 25.0]), "three maps: left alone");
        assert!(r == record() && four == FOUR);
        // SAFETY: as above; the call goes to the thunk now.
        assert!(unsafe { crate::callhook::redirect_call_rsi(at + call, at + function, hook::before) }.is_err(), "taken for the title's call twice");
    }
}
