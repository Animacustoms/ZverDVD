//! macOS port: single-strength rumble with the PS5 build's motor curve, while
//! a PlayStation pad is read over HID (`VICTORY_DS_RUMBLE=1` with
//! `VICTORY_DUALSENSE=1`, off by default). From vodka-macos e64c6ae
//! (`crates/larp-loader/src/ps5_rumble.rs`, GPL-3.0 like this crate).
//!
//! The title's pad manager holds two rumble emitters: one with a level per
//! motor and one with a single strength that it splits between the motors.
//! Both builds keep the first as it is. They split the single strength
//! differently: the Xbox build (`0x1441c5e30`, with `0x1443a2ba0`) uses a
//! curve for its own motors, the PS5 build one for the DualSense's. With
//! strength `v` in [0, 1]:
//!
//! - PS5: below 0.1 only the small motor runs, at `5.8333 v + 0.41667`; from
//!   0.1 the large motor runs at `0.925 v + 0.075`, and from 0.9 the small
//!   motor also runs at full;
//! - Xbox: the small motor runs at `0.996 v + 0.004` (full from 0.9); from
//!   0.5 the large motor also runs, at `0.8 v + 0.2`.
//!
//! This replaces the Xbox emitter's table entry (Series 1.0.2.1 only, checked
//! before it is written): it splits the strength as the PS5 does and hands
//! the result to the title's two-motor emitter (`0x140c16170`), as the Xbox
//! emitter does with its own split. While no PlayStation pad is open it calls
//! the Xbox emitter as before.

#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The single-strength emitter's table entry and the emitter in it.
const SLOT: usize = 0x619_4e18;
const SINGLE: usize = 0x41c_5e30;
/// The two-motor emitter and its object's table (as the Xbox emitter uses).
const DUAL: usize = 0xc1_6170;
const DUAL_TABLE: usize = 0x65b_4c68;

type Single = extern "system" fn(*const u8, usize, usize) -> u64;
type Dual = extern "system" fn(*mut u8, usize, usize) -> u64;

static BASE: AtomicUsize = AtomicUsize::new(0);
/// Whether the PS5 split is on: a PlayStation pad is open.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Turns the PS5 split on or off (a PlayStation pad came or went).
pub fn set_active(on: bool) {
    ACTIVE.store(on, Ordering::Relaxed);
}

/// The PS5's split of strength `x`: (large motor, target 0; small motor,
/// target 1). Levels above 1 are full.
pub fn split(x: f32) -> (f32, f32) {
    let v = if x.is_nan() || x < 0.0 { 0.0 } else { x.min(1.0) };
    if v == 0.0 {
        (0.0, 0.0)
    } else if v < 0.1 {
        (0.0, v * 5.833_333_5 + 0.416_666_7)
    } else if v < 0.9 {
        (v * 0.925 + 0.075, 0.0)
    } else {
        (v * 0.925 + 0.075, 1.0)
    }
}

/// In place of the title's single-strength emitter. The caller gets what the
/// title's emitter answers: that one's own, or with the PS5 split on the
/// two-motor one's, which the Xbox emitter hands on to as well; 0 where neither
/// runs.
extern "system" fn single(this: *const u8, arg: usize, sink: usize) -> u64 {
    let base = BASE.load(Ordering::Relaxed);
    if !ACTIVE.load(Ordering::Relaxed) {
        // SAFETY: the Xbox single-strength emitter `SLOT` held.
        let original: Single = unsafe { std::mem::transmute(base.wrapping_add(SINGLE)) };
        return original(this, arg, sink);
    }
    if sink == 0 || this.is_null() {
        return 0;
    }
    // SAFETY: `this` is the title's single-strength emitter object (strength
    // at +0x10, its id at +8, as the Xbox emitter reads them); the object
    // built here is what the Xbox emitter builds for the two-motor emitter.
    unsafe {
        let strength = std::ptr::read_unaligned(this.add(0x10) as *const f32);
        let (large, small) = split(strength);
        let mut dual = [0u8; 0x18];
        dual[..8].copy_from_slice(&base.wrapping_add(DUAL_TABLE).to_le_bytes());
        dual[8..12].copy_from_slice(&std::ptr::read_unaligned(this.add(8) as *const [u8; 4]));
        dual[0x10..0x14].copy_from_slice(&small.to_le_bytes());
        dual[0x14..0x18].copy_from_slice(&large.to_le_bytes());
        let emit: Dual = std::mem::transmute(base.wrapping_add(DUAL));
        emit(dual.as_mut_ptr(), arg, sink)
    }
}

/// Points the single-strength emitter's table entry at [`single`]; a line
/// says whether it did.
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and nothing of it runs yet.
#[cfg(windows)]
pub unsafe fn install(base: usize, size: usize) -> Result<(), &'static str> {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    if SLOT + 8 > size {
        return Err("the image is too small (another build?)");
    }
    let at = (base + SLOT) as *mut usize;
    // SAFETY: inside the mapped image (checked above); nothing runs yet.
    unsafe {
        if at.read_unaligned() != base + SINGLE {
            return Err("the table entry is not the expected emitter (another build?)");
        }
        BASE.store(base, Ordering::Relaxed);
        let mut old = 0;
        if VirtualProtect(at as *const _, 8, PAGE_READWRITE, &mut old) == 0 {
            return Err("the table would not become writable");
        }
        at.write_unaligned(single as *const () as usize);
        VirtualProtect(at as *const _, 8, old, &mut old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ACTIVE, BASE, DUAL, Ordering, SINGLE, single, split};

    /// The caller gets what the title's emitter that ran answers.
    #[test]
    fn the_caller_gets_the_titles_answer() {
        const ANSWER: u64 = 0xA5A5_0004_0000_0000;
        extern "system" fn xbox(_: *const u8, arg: usize, sink: usize) -> u64 {
            ANSWER + (10 * arg + sink) as u64
        }
        extern "system" fn two_motors(object: *mut u8, arg: usize, sink: usize) -> u64 {
            // SAFETY: the object `single` built, 0x18 bytes.
            let large = unsafe { object.add(0x14).cast::<f32>().read_unaligned() };
            assert!((large - 0.5375).abs() < 1e-6);
            ANSWER + (100 * arg + sink) as u64
        }
        let mut object = [0u8; 0x18];
        object[0x10..0x14].copy_from_slice(&0.5f32.to_le_bytes());
        // One image cannot have both of the functions above in their places: one after the other.
        BASE.store((xbox as *const () as usize).wrapping_sub(SINGLE), Ordering::Relaxed);
        assert_eq!(single(object.as_ptr(), 2, 3), ANSWER + 23);
        BASE.store((two_motors as *const () as usize).wrapping_sub(DUAL), Ordering::Relaxed);
        ACTIVE.store(true, Ordering::Relaxed);
        assert_eq!(single(object.as_ptr(), 2, 3), ANSWER + 203);
        assert_eq!([single(object.as_ptr(), 2, 0), single(std::ptr::null(), 2, 3)], [0; 2]);
        ACTIVE.store(false, Ordering::Relaxed);
        BASE.store(0, Ordering::Relaxed);
    }

    #[test]
    fn ps5_split() {
        assert_eq!(split(0.0), (0.0, 0.0));
        assert_eq!(split(-1.0), (0.0, 0.0));
        let (l, s) = split(0.05);
        assert_eq!(l, 0.0);
        assert!((s - 0.708_333).abs() < 1e-4);
        let (l, s) = split(0.5);
        assert!((l - 0.5375).abs() < 1e-6);
        assert_eq!(s, 0.0);
        let (l, s) = split(2.0);
        assert!((l - 1.0).abs() < 1e-6);
        assert_eq!(s, 1.0);
    }
}
