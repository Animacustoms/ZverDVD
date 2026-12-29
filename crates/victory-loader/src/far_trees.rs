//! mac: `VICTORY_FAR_TREES=<levels>` (off by default): the pictures of far trees as sharp as the output, not as the render.
//!
//! Far trees are flat pictures ("imposters"). Which mip level of them is taken goes by the size they are drawn at, and the
//! title has a number that is added to it, one for each of four qualities: 0 on a Series S, -1 on a Series X. The picture
//! is drawn at 1280x720 and made 1920x1080 from several frames, and for that a texture's level is moved by
//! log2(1280 / 1920) = -0.585, or it stays about half a level too soft; for far trees the title does not do it on a Series
//! S. The switch's number, from -3 up to 0, is added to the title's. For the picture; more texels are read.
//!
//! The title's function that sets the quality (+0x5EB78D0, 49 bytes, `void(u32 quality)`) takes two numbers of that
//! quality from tables and stores them. One of ours does the same in its place, with the switch's number added to the
//! first. The function's bytes are compared by their hash before anything is written, and the four places with those its
//! instructions name. Every 5 s a thread of ours looks whether the number is
//! still what we stored, and stores it again if not (Florida stores it again at each update of the mips; whether anything
//! else of the title writes it is not known). A line when the title sets a quality, and one the first time it was changed.
//!
//! After florida-driving-sim 0.10.11 (`imposters.rs`, GPL-3.0-or-later), there after PengVIn (`mips/imposters.rs`,
//! GPL-3.0). Theirs takes the number from the two sizes. Only offsets and a hash of the build are stored here
//! (docs/asset-policy.md).

/// The switch.
pub const SWITCH: &str = "VICTORY_FAR_TREES";

/// The title's function (build 1.0.2.1), and the first 16 digits of its BLAKE3.
const FUNCTION: usize = 0x5EB_78D0;
const FUNCTION_LEN: usize = 49;
const HASH: &str = "f300f68c6ccb5a13";
const QUALITIES: usize = 4;
/// What each quality adds to the level, and the number in use.
const LEVELS: usize = 0x615_A110;
const LEVEL: usize = 0x767_6648;
/// The function's other number, of trees not seen, which stays the title's: each quality's, and the one in use.
const UNSEENS: usize = 0x5FC_6EF0;
const UNSEEN: usize = 0x68B_D134;

/// The number the switch asks for. `None`: not set. `Err`: what does not read.
fn wanted(value: Option<&str>) -> Option<Result<f32, String>> {
    let value = value.map(str::trim).filter(|v| !matches!(*v, "" | "0"))?;
    Some(match value.parse::<f32>().ok().filter(|n| (-3.0..0.0).contains(n)) {
        Some(n) => Ok(n),
        None => Err(format!("{value:?} is not a number from -3 up to 0, as -0.585")),
    })
}

/// The places in an image of `size` bytes, all of them inside.
const fn fits(size: usize) -> bool {
    FUNCTION + FUNCTION_LEN <= size && LEVELS + 4 * QUALITIES <= size && LEVEL + 4 <= size && UNSEENS + 4 * QUALITIES <= size && UNSEEN + 4 <= size
}

/// Whether `code` is the function expected.
fn known(code: &[u8]) -> bool {
    code.len() == FUNCTION_LEN && &blake3::hash(code).to_hex()[..16] == HASH
}

/// The places the function's four instructions name, by their distance from the next one: `lea` of the levels and of the
/// numbers of trees not seen, then the stores of the two in use. (Where each stands in it, its length, its displacement's.)
fn named(code: &[u8]) -> Option<[usize; 4]> {
    let mut places = [0; 4];
    for (place, (at, len, disp)) in places.iter_mut().zip([(0x07, 7, 3), (0x0E, 7, 3), (0x20, 8, 4), (0x28, 8, 4)]) {
        let far = i32::from_le_bytes(code.get(at + disp..at + disp + 4)?.try_into().ok()?);
        *place = (FUNCTION + at + len).checked_add_signed(far as isize)?;
    }
    Some(places)
}

/// What the level's number is for one the title has: never one that is no number.
fn level(title: f32, by: f32) -> f32 {
    if title.is_finite() { title + by } else { title }
}

#[cfg(windows)]
mod hook {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
    use std::time::Duration;

    use super::{LEVEL, LEVELS, QUALITIES, UNSEEN, UNSEENS};

    /// The image's base and the switch's number, set before the function is replaced.
    pub(super) static SET: OnceLock<(usize, f32)> = OnceLock::new();
    /// What we stored last, as bits, with bit 32; 0: nothing yet.
    static STORED: AtomicU64 = AtomicU64::new(0);

    /// The number in use at `at` in the image.
    fn number<'a>(base: usize, at: usize) -> &'a AtomicU32 {
        // SAFETY: four bytes of the title's data in its mapped image (`super::fits`), at an address that is a multiple of 4.
        unsafe { &*((base + at) as *const AtomicU32) }
    }

    /// In place of the title's function.
    pub(super) extern "system" fn set_quality(quality: u32) {
        let Some(&(base, by)) = SET.get() else { return };
        let q = quality as usize;
        if q >= QUALITIES {
            return;
        }
        // SAFETY: the title's two tables of four numbers, in its mapped image.
        let [title, unseen] = [LEVELS, UNSEENS].map(|at| unsafe { ((base + at + 4 * q) as *const u32).read_unaligned() });
        let title = f32::from_bits(title);
        let ours = super::level(title, by);
        number(base, UNSEEN).store(unseen, Relaxed);
        number(base, LEVEL).store(ours.to_bits(), Relaxed);
        STORED.store(1 << 32 | u64::from(ours.to_bits()), Relaxed);
        tracing::info!(quality, title, ours, "{}: the far trees' level", super::SWITCH);
    }

    /// Stores our number again wherever something else has written another.
    pub(super) fn hold() {
        let mut told = false;
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let (Some(&(base, _)), stored) = (SET.get(), STORED.load(Relaxed)) else { continue };
            let is = number(base, LEVEL).load(Relaxed);
            // (Compared with what was stored before the look: a quality set in between is no change of another's.)
            if stored == 0 || is == stored as u32 || STORED.load(Relaxed) != stored {
                continue;
            }
            number(base, LEVEL).store(stored as u32, Relaxed);
            if !std::mem::replace(&mut told, true) {
                tracing::warn!(found = f32::from_bits(is), ours = f32::from_bits(stored as u32), "{}: the number was changed; ours is stored again, every 5 s", super::SWITCH);
            }
        }
    }
}

/// With `value` (of [`SWITCH`]) a number, puts our function in place of the title's in the image of `size` bytes at `base`:
/// the start-up line, `None` without the switch.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
    let by = match wanted(value)? {
        Ok(by) => by,
        Err(why) => return Some(format!("not applied: {why}")),
    };
    // SAFETY: inside the image, checked first.
    let code = fits(size).then(|| unsafe { std::slice::from_raw_parts((base + FUNCTION) as *const u8, FUNCTION_LEN) });
    let Some(code) = code.filter(|code| known(code)) else {
        return Some(format!("not applied: title+{FUNCTION:#x} is not the code expected (another build?)"));
    };
    if named(code) != Some([LEVELS, UNSEENS, LEVEL, UNSEEN]) {
        return Some(format!("not applied: title+{FUNCTION:#x} names other places than expected"));
    }
    let mut first = [0; 5];
    first.copy_from_slice(&code[..5]);
    let _ = hook::SET.set((base, by));
    // SAFETY: the caller's promises; the function was compared whole, ours has its signature and does what it did.
    if let Err(why) = unsafe { crate::detour::replace(base + FUNCTION, &first, hook::set_quality as *const () as usize) } {
        return Some(format!("not applied: {why}"));
    }
    let held = std::thread::Builder::new().name("victory far trees".into()).spawn(hook::hold).is_ok();
    Some(format!("on: {by} is added to the level of far trees{}", if held { "" } else { " (no thread to look after it)" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_below_nothing_or_nothing() {
        for value in [None, Some(""), Some(" "), Some("0")] {
            assert_eq!(wanted(value), None, "{value:?}");
        }
        assert_eq!(wanted(Some(" -0.585 ")), Some(Ok(-0.585)));
        assert_eq!(wanted(Some("-3")), Some(Ok(-3.0)));
        for value in ["1", "0.5", "-3.1", "-0", "0.0", "NaN", "-inf", "on", "-0,5"] {
            assert!(wanted(Some(value)).unwrap().is_err(), "{value:?}");
        }
    }

    #[test]
    fn the_number_is_added() {
        assert_eq!(level(0.0, -0.5), -0.5);
        assert_eq!(level(-1.0, -0.5), -1.5);
        assert!(level(f32::NAN, -0.5).is_nan());
        assert_eq!(level(f32::INFINITY, -0.5), f32::INFINITY);
    }

    /// A stand-in of the function: the four distances alone.
    #[test]
    fn the_places_are_read_from_the_code() {
        let mut code = [0u8; FUNCTION_LEN];
        for (at, next, place) in [(0x0A, 0x0E, LEVELS), (0x11, 0x15, UNSEENS), (0x24, 0x28, LEVEL), (0x2C, 0x30, UNSEEN)] {
            let far = place as i64 - (FUNCTION + next) as i64;
            code[at..at + 4].copy_from_slice(&i32::try_from(far).unwrap().to_le_bytes());
        }
        assert_eq!(named(&code), Some([LEVELS, UNSEENS, LEVEL, UNSEEN]));
        code[0x24] ^= 0x10;
        assert_ne!(named(&code), Some([LEVELS, UNSEENS, LEVEL, UNSEEN]));
        assert_eq!(named(&code[..0x20]), None);
    }

    #[test]
    fn other_code_or_a_smaller_image_is_left_alone() {
        assert!(!known(&[0; FUNCTION_LEN]) && !known(&[]));
        assert!(fits(LEVEL + 4) && !fits(LEVEL + 3) && !fits(0));
        for at in [LEVELS, LEVEL, UNSEENS, UNSEEN] {
            assert_eq!(at % 4, 0, "{at:#x}");
        }
    }
}
