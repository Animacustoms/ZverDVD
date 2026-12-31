//! The camera turned by the mouse's own motion.
//!
//! Each camera of the title's has a block of look input that one function
//! fills once a frame from the right stick (its turn of heading and pitch in
//! radians at +0 and +4). After it, the motion since the last frame is added
//! to those two, scaled by the zoom the title itself keeps beside them
//! (+0x30, +0x34), and the block marked as the title marks one the stick
//! moved. From Florida v0.10.2 (`camera_look.rs`), which has it from Darner
//! by TrustNo1; both GPL-3.0-or-later.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use super::{Place, bytes, screens};

/// `(block, how)`: fills a camera's look input. Its first instructions push
/// registers only.
const LOOK: Place = Place {
    name: "the camera's look input",
    rva: 0xe4_e3d0,
    len: 8,
    hash: "76d1e71ce9e45ded",
};

/// Radians a point of the mouse turns the camera at `VICTORY_MOUSE_SENS=1`.
const RADIANS: f32 = 0.003;
/// A camera is there while its look was filled this lately (µs): slow frames
/// must not lose the mouse.
const LIVE: u64 = 500_000;
/// Two cameras filled this close together (µs) are one frame's: the title
/// blends from one to the other, and both turn alike.
const TOGETHER: u64 = 1_500;

/// The function as it was.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// For the tests that write [`ORIGINAL`].
#[cfg(test)]
pub(super) static HOOKED: Mutex<()> = Mutex::new(());
static STATE: Mutex<Look> = Mutex::new(Look::NEW);

/// Whether every camera of a frame had its look switched off by the title (a
/// scene, a mini-game). One that has not ends it at once.
struct Tick {
    us: u64,
    ms: u32,
    all: bool,
    locked: bool,
}

impl Tick {
    /// Whether `now` (`ms` on the title's clock) is still the frame that
    /// began at `us` and `then`.
    fn same(us: u64, then: u32, now: u64, ms: u32) -> bool {
        let since = now.saturating_sub(us);
        since < TOGETHER || (ms != 0 && ms == then && since < 50_000)
    }

    fn record(&mut self, now: u64, ms: u32, locked: bool) {
        if self.us == 0 || !Self::same(self.us, self.ms, now, ms) {
            self.locked = self.all;
            (self.us, self.ms, self.all) = (now, ms, true);
        }
        self.all &= locked;
        self.locked &= locked;
    }
}

/// What the mouse gave and where it went.
struct Look {
    /// The title has the mouse, and the motion is the camera's.
    captured: bool,
    camera: bool,
    motion: (f64, f64),
    tick: Tick,
    /// When a camera's look was last filled (µs; 0: never).
    seen: u64,
    /// The block, time (µs and the title's ms) and motion last given.
    given: Option<(usize, u64, u32, (f32, f32))>,
}

impl Look {
    const NEW: Look = Look {
        captured: false,
        camera: false,
        motion: (0.0, 0.0),
        tick: Tick {
            us: 0,
            ms: 0,
            all: false,
            locked: false,
        },
        seen: 0,
        given: None,
    };

    fn live(&self, now: u64) -> bool {
        self.seen != 0 && now.saturating_sub(self.seen) < LIVE && !self.tick.locked
    }

    /// The motion for the camera of `block`, whose look the title has
    /// switched off if `locked`.
    fn take(&mut self, block: usize, locked: bool, now: u64, ms: u32) -> Option<(f32, f32)> {
        let live = self.seen != 0 && now.saturating_sub(self.seen) < LIVE;
        self.tick.record(now, ms, locked);
        self.seen = now;
        if locked {
            if self.tick.locked {
                self.motion = (0.0, 0.0);
            }
            return None;
        }
        if !self.captured || !self.camera {
            self.motion = (0.0, 0.0);
            return None;
        }
        if let Some((last, us, then, motion)) = self.given
            && last != block
            && Tick::same(us, then, now, ms)
        {
            return Some(motion);
        }
        let (x, y) = std::mem::take(&mut self.motion);
        // (What came in while no camera was there is no turn of this one.)
        let motion = if live {
            (x as f32, y as f32)
        } else {
            (0.0, 0.0)
        };
        self.given = Some((block, now, ms, motion));
        Some(motion)
    }
}

fn state() -> MutexGuard<'static, Look> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a camera takes the mouse now; the title may have switched its
/// look off, or show none.
pub(crate) fn live() -> bool {
    state().live(screens::now())
}

/// Whether the title has switched the look of every camera off.
pub(crate) fn locked() -> bool {
    state().tick.locked
}

/// The mouse as it is now: whether the title has it, and whether `motion`
/// (points, right and down) is the camera's.
pub(crate) fn give(captured: bool, camera: bool, motion: (f64, f64)) {
    let mut look = state();
    (look.captured, look.camera) = (captured, camera);
    if !captured || !camera {
        look.motion = (0.0, 0.0);
    } else if motion.0.is_finite() && motion.1.is_finite() {
        look.motion.0 += motion.0;
        look.motion.1 += motion.1;
    }
}

/// `VICTORY_MOUSE_SENS` (1 by default), as for the stick.
pub(crate) fn sensitivity() -> f32 {
    if let Some(speed) = crate::settings::mouse_speed() {
        return speed;
    }
    static SENS: OnceLock<f32> = OnceLock::new();
    *SENS.get_or_init(|| {
        let asked = std::env::var("VICTORY_MOUSE_SENS")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok());
        asked.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0)
    })
}

/// `VICTORY_MOUSE_INVERT=1`: the mouse away from the player looks down.
pub(crate) fn inverted() -> bool {
    static INVERTED: OnceLock<bool> = OnceLock::new();
    *INVERTED.get_or_init(|| std::env::var("VICTORY_MOUSE_INVERT").is_ok_and(|v| v.trim() == "1"))
}

/// Whether the title has switched this block's look off: nothing to look
/// with, or no turn at all for the stick.
///
/// # Safety
/// `block` is a camera's look input.
unsafe fn switched_off(block: *const u8) -> bool {
    // SAFETY: fields of the block.
    unsafe {
        let f = |at: usize| block.add(at).cast::<f32>().read_unaligned();
        block.add(0x34c).cast::<u32>().read_unaligned() == 0
            || (f(0x20) == 0.0 && f(0x24) == 0.0)
            || (f(0x30) == 0.0 && f(0x34) == 0.0)
    }
}

/// Turns the camera of `block` by `motion` points at `radians` a point; `ms`
/// is the title's clock.
///
/// # Safety
/// As [`switched_off`], and only this thread writes it now.
unsafe fn turn(block: *mut u8, motion: (f32, f32), radians: f32, inverted: bool, ms: u32) {
    // SAFETY: fields of the block.
    unsafe {
        let zoom = |at: usize| {
            let zoom = block.add(at).cast::<f32>().read_unaligned();
            if (0.02..=2.0).contains(&zoom) {
                zoom
            } else {
                1.0
            }
        };
        let add = |at: usize, by: f32| {
            let field = block.add(at).cast::<f32>();
            let was = field.read_unaligned();
            field.write_unaligned(if was.is_finite() { was + by } else { by });
        };
        // Heading grows to the left, pitch upwards; the mouse's y downwards.
        let up = if inverted { motion.1 } else { -motion.1 };
        let (heading, pitch) = (-motion.0 * radians * zoom(0x30), up * radians * zoom(0x34));
        add(0, heading);
        add(4, pitch);
        block.add(0x8c).cast::<f32>().write_unaligned(1.0);
        block.add(0x90).cast::<u32>().write_unaligned(ms);
        block.add(0x94).write(1);
    }
}

/// The caller gets the title's answer, though its two callers are known not to
/// use one.
unsafe extern "C" fn look(block: *mut u8, how: u32) -> u64 {
    // SAFETY: the function as it was, with its arguments; `detour` stored it
    // before the first call could come here.
    let answer = unsafe {
        let original: unsafe extern "C" fn(*mut u8, u32) -> u64 =
            std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
        original(block, how)
    };
    let Some(ms) = screens::title_ms() else {
        return answer;
    };
    // SAFETY: the block the title has just had filled, on its thread.
    unsafe {
        let motion = state().take(block as usize, switched_off(block), screens::now(), ms);
        if let Some(motion) = motion.filter(|&m| m != (0.0, 0.0)) {
            turn(block, motion, RADIANS * sensitivity(), inverted(), ms);
        }
    }
    answer
}

/// # Safety
/// As [`super::at_start`].
pub(super) unsafe fn check(base: usize, size: usize) -> Result<Vec<u8>, String> {
    // SAFETY: the caller's promise.
    unsafe { bytes(&LOOK, base, size) }
}

/// # Safety
/// As [`super::at_start`]; `entry` is from [`check`].
pub(super) unsafe fn hook(base: usize, entry: &[u8]) -> Result<(), String> {
    // SAFETY: whole instructions that push registers (the disassembly), which
    // no branch enters; the hook has the function's two arguments, and its
    // two callers use no result.
    unsafe {
        victory_loader::detour::detour(
            base + LOOK.rva,
            entry,
            &[],
            look as *const () as usize,
            &ORIGINAL,
        )
    }
    .map_err(|e| format!("{}: {e}", LOOK.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caller_gets_the_titles_answer() {
        const ANSWER: u64 = 0xA5A5_0004_0000_0000;
        unsafe extern "C" fn title(block: *mut u8, how: u32) -> u64 {
            assert!(block.is_null());
            ANSWER + u64::from(how)
        }
        let _alone = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(screens::title_ms(), None, "no test has the hooks look at a title");
        let was = ORIGINAL.swap(title as *const () as usize, Ordering::AcqRel);
        // SAFETY: the original is the above, and without a title nothing else reads the block.
        let answer = unsafe { look(std::ptr::null_mut(), 3) };
        ORIGINAL.store(was, Ordering::Release);
        assert_eq!(answer, ANSWER + 3);
    }

    const FRAME: u64 = 33_000;

    fn captured() -> Look {
        Look {
            captured: true,
            camera: true,
            seen: 1_000_000,
            ..Look::NEW
        }
    }

    #[test]
    fn the_motion_goes_to_the_camera_once() {
        let mut look = captured();
        look.motion = (1.25, -0.5);
        assert_eq!(
            look.take(1, false, 1_000_000 + FRAME, 33),
            Some((1.25, -0.5))
        );
        assert_eq!(
            look.take(1, false, 1_000_000 + 2 * FRAME, 66),
            Some((0.0, 0.0))
        );
    }

    #[test]
    fn a_second_camera_of_the_frame_turns_alike() {
        let mut look = captured();
        look.motion = (3.0, 0.0);
        let at = 1_000_000 + FRAME;
        assert_eq!(look.take(1, false, at, 33), Some((3.0, 0.0)));
        look.motion = (9.0, 0.0);
        // The same frame by the title's clock, however long it takes.
        assert_eq!(look.take(2, false, at + 8_000, 33), Some((3.0, 0.0)));
        // The next frame's gets what has come in since.
        assert_eq!(look.take(2, false, at + FRAME, 66), Some((9.0, 0.0)));
    }

    #[test]
    fn what_no_camera_took_is_dropped() {
        // No camera for a second (a loading screen): not a jump after it.
        let mut look = captured();
        look.motion = (500.0, 0.0);
        assert!(!look.live(1_000_000 + LIVE));
        assert_eq!(look.take(1, false, 2_000_000, 33), Some((0.0, 0.0)));
        // Not captured: the camera is as the title left it.
        look.captured = false;
        look.motion = (500.0, 0.0);
        assert_eq!(look.take(1, false, 2_000_000 + FRAME, 66), None);
        assert_eq!(look.motion, (0.0, 0.0));
    }

    #[test]
    fn only_a_frame_with_every_camera_switched_off_is_locked() {
        let mut look = captured();
        let mut at = 1_000_000;
        // One of two cameras off: the look stays.
        look.take(1, true, at, 100);
        look.take(2, false, at + 500, 100);
        at += FRAME;
        look.take(1, true, at, 133);
        assert!(look.live(at));
        // That whole frame was off, and the next begins so.
        at += FRAME;
        look.take(1, true, at, 166);
        assert!(!look.live(at));
        // A camera that looks ends it in the same frame.
        look.take(2, false, at + 400, 166);
        assert!(look.live(at + 400));
    }

    #[test]
    fn the_turn_is_the_motion_by_the_titles_zoom() {
        let mut block = [0u8; 0x350];
        let at = block.as_mut_ptr();
        let put = |to: usize, v: f32| {
            // SAFETY: inside the block.
            unsafe { at.add(to).cast::<f32>().write_unaligned(v) }
        };
        // SAFETY: inside the block.
        let get = |from: usize| unsafe { at.add(from).cast::<f32>().read_unaligned() };
        // SAFETY: the test's own block.
        unsafe {
            assert!(switched_off(at));
            put(0x20, 1.0);
            put(0x30, 0.5);
            put(0x34, 7.0); // no zoom: as 1
            assert!(switched_off(at), "nothing to look with");
            at.add(0x34c).cast::<u32>().write_unaligned(1);
            assert!(!switched_off(at));
            put(0, 0.25);
            put(4, f32::NAN);
            turn(at, (100.0, 50.0), 0.003, false, 77);
        }
        assert!(
            (get(0) - (0.25 - 0.15)).abs() < 1e-6,
            "right turns the heading down"
        );
        assert!((get(4) + 0.15).abs() < 1e-6, "down lowers the pitch");
        assert_eq!((get(0x8c), block[0x94]), (1.0, 1));
        assert_eq!(block[0x90..0x94], 77u32.to_le_bytes());
        // SAFETY: as above.
        unsafe { turn(at, (0.0, 50.0), 0.003, true, 78) };
        assert!(get(4).abs() < 1e-6, "inverted");
    }
}
