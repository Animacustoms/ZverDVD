//! mac: the title's own first-person view and how wide it is
//! (`VICTORY_FIRST_PERSON=1`, `VICTORY_FIRST_PERSON_ANGLE=<70 to 120>`; both
//! are the page "Camera" of the menu over the game, `crate::settings`).
//!
//! The title has such a view: its own test for it is a view mode of 2, and
//! its camera selector then picks that camera. While the switch is on the
//! mode is kept at 2 from the selector's entry; switched off, the title's own
//! is put back. The angle is changed in the title's copy of the lens just
//! before it is handed over, only where the one camera of the game itself is
//! shown: no cutscene, no blend of two, no scope. A zoom keeps its ratio.
//!
//! Only the image in memory is changed, before the title runs, and only if
//! each place is the known one, by its hash: no byte of the title is kept
//! here (docs/asset-policy.md). Otherwise nothing is placed and the menu has
//! no such rows. With both off the two hooks look at one word each and change
//! nothing. A run without the menu and without the switch has no hooks, nor
//! has one with `VICTORY_FIRST_PERSON_HOOKS=0`, whatever else it has.
//!
//! The title keeps with the distances of its camera whether the player's own
//! view is the usual one, and sets the mode by that when it takes them back
//! (its code; for its saved games, it seems). A press of its view button
//! while the mode is ours could turn that over, so it is held as well.
//!
//! From WinMac 9628ba74 (GPL-3.0-or-later): `crates/winmac-hle/src/
//! firstperson.rs`, `apps/winmac/src/first_person_fov.rs` and the places in
//! `crates/winmac-game/src/hooks.rs`.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

pub const SWITCH: &str = "VICTORY_FIRST_PERSON";
pub const ANGLE: &str = "VICTORY_FIRST_PERSON_ANGLE";
/// `0`: no hooks, and no such page in the menu.
pub const HOOKS: &str = "VICTORY_FIRST_PERSON_HOOKS";

/// The title's view mode for it.
const FIRST_PERSON: u32 = 2;

static ON: AtomicBool = AtomicBool::new(false);
/// Degrees from side to side of a 16:9 picture (`f32` bits; 0: the title's own).
static WIDE: AtomicU32 = AtomicU32::new(0);
/// The mode is ours, and what the title's was.
static HELD: AtomicBool = AtomicBool::new(false);
static SAVED: AtomicU32 = AtomicU32::new(0);
/// What the title keeps of the player's own view, as it was then.
static USUAL: AtomicU8 = AtomicU8::new(1);

pub(crate) fn set(on: bool) {
    ON.store(on, Ordering::Release);
}

pub(crate) fn set_angle(degrees: f32) {
    WIDE.store(degrees.to_bits(), Ordering::Release);
}

/// The mode to write at the selector's entry, where it is `now`; `None`: leave it.
#[cfg_attr(not(windows), allow(dead_code))]
fn selecting(on: bool, now: u32, held: &AtomicBool, saved: &AtomicU32) -> Option<u32> {
    if on {
        if now == FIRST_PERSON {
            return None;
        }
        if !held.swap(true, Ordering::Relaxed) {
            saved.store(now, Ordering::Relaxed);
        }
        return Some(FIRST_PERSON);
    }
    // (Another mode than ours by now is the title's own newer word.)
    (held.swap(false, Ordering::Relaxed) && now == FIRST_PERSON).then(|| saved.load(Ordering::Relaxed))
}

/// The same for what the title keeps of the player's view, `now`: noted when the mode becomes ours, as it was for as long
/// as that is so, and at the end of it.
#[cfg_attr(not(windows), allow(dead_code))]
fn keeping(before: bool, after: bool, now: u8, usual: &AtomicU8) -> Option<u8> {
    if !before {
        if after {
            usual.store(now, Ordering::Relaxed);
        }
        return None;
    }
    let was = usual.load(Ordering::Relaxed);
    (was != now).then_some(was)
}

/// The lens, in degrees from top to bottom, where the title's own is `native`
/// and its usual one of 54 is to be `wide` from side to side. The same
/// magnification for every lens, so that a zoom stays the zoom it was.
#[cfg_attr(not(windows), allow(dead_code))]
fn lens(native: f32, wide: f32) -> Option<f32> {
    // (1 to 130 is what the title's own copy of the frame takes.)
    if !(70.0..=120.0).contains(&wide) || !(1.0..=130.0).contains(&native) {
        return None;
    }
    let half = |degrees: f32| (f64::from(degrees).to_radians() * 0.5).tan();
    let scale = half(wide) * (9.0 / 16.0) / half(54.0);
    let new = (2.0 * (half(native) * scale).atan()).to_degrees() as f32;
    (1.0..=130.0).contains(&new).then_some(new)
}

/// Whether a run is to have the hooks: with the menu, or asked by the switch.
#[cfg_attr(not(windows), allow(dead_code))]
fn wanted(menu: bool, switch: Option<&str>, hooks: Option<&str>) -> bool {
    hooks.map(str::trim) != Some("0") && (menu || switch.is_some_and(|v| !matches!(v.trim(), "" | "0")))
}

#[cfg(windows)]
pub use hooks::at_start;

#[cfg(windows)]
mod hooks {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use victory_loader::callhook::{Regs, hook_entry, redirect_call};
    use victory_loader::title_code::Code;

    use super::{ANGLE, FIRST_PERSON, HELD, HOOKS, ON, SAVED, SWITCH, USUAL, WIDE, keeping, lens, selecting, wanted};
    use crate::full::memcheck::{read, write};

    /// How the BLAKE3 (hex) of the executable the offsets are for starts.
    const BUILD: &str = "b99f876b74d4a77f";

    /// The camera selector's first five pushes, which the hook moves aside.
    const SELECT: Code = Code { at: 0x83_17a0, len: 7, hash: "784017362c961645" };
    const SELECT_CODE: Code = Code { at: 0x83_17a0, len: 32, hash: "eaa45ca9da6fa376" };
    /// `() -> the view state`, or null.
    const VIEW_STATE: Code = Code { at: 0x507_3c20, len: 29, hash: "31340b0f1df3fc5d" };
    const VIEW_MODE: usize = 0x98;
    /// A byte: the player's own view is the usual one. This is what the title keeps.
    const VIEW_USUAL: usize = 0xd8;

    /// The one call that hands the frame's camera over, with the load of its
    /// argument (a frame on the caller's stack) before it.
    const HAND_OVER: Code = Code { at: 0xc6_cb18, len: 13, hash: "af1943ac090e37a9" };
    const HAND_OVER_CALL: usize = 0xc6_cb20;
    const TAKES: Code = Code { at: 0xf5_1cb0, len: 32, hash: "1f43769b257afd92" };
    /// In it the copy of the frame, and in that the lens stored at [`LENS`].
    const COPY: Code = Code { at: 0xf5_202a, len: 5, hash: "1b27f4a1a0022a6e" };
    const STORE: Code = Code { at: 0x53a_fac5, len: 5, hash: "05daec707f4d02dc" };
    /// Where the frame is on the caller's stack, and the lens in a frame.
    const STACK_FRAME: usize = 0x1d0;
    const LENS: usize = 0x50;

    // The title's data: what the camera's update has just chosen.
    const VIEW_CLASS: usize = 0x65b_7d70;
    const GAMEPLAY_CLASS: usize = 0x65b_6020;
    const GAMEPLAY: usize = 0x99f_ece8;
    const DIRECTOR: usize = 0x98c_14e8;
    const DIRECTORS: usize = 0x98c_14f4;
    const CAMERA: usize = 0x98c_1580;
    const CAMERA_KIND: usize = 0x98c_1590;
    const CAMERAS: usize = 0x98c_15b4;
    /// The two kinds of camera a game's own picture comes from.
    const KINDS: [u32; 2] = [0x1f13_c983, 0xa2e9_2989];

    static BASE: AtomicUsize = AtomicUsize::new(0);

    fn view_state(base: usize) -> usize {
        // SAFETY: the title's accessor (its code was compared), which takes
        // nothing, on the camera's thread as the title calls it.
        unsafe { std::mem::transmute::<usize, unsafe extern "C" fn() -> usize>(base + VIEW_STATE.at)() }
    }

    unsafe extern "C" fn before_select(_: *mut Regs) {
        let on = ON.load(Ordering::Acquire);
        if !on && !HELD.load(Ordering::Relaxed) {
            return;
        }
        let state = view_state(BASE.load(Ordering::Acquire));
        if state == 0 {
            return;
        }
        // SAFETY: the live view state's mode, on the thread that reads it next; guarded.
        unsafe {
            let (Some(now), Some(usual)) = (read::<u32>(state + VIEW_MODE), read::<u8>(state + VIEW_USUAL)) else { return };
            let before = HELD.load(Ordering::Relaxed);
            if let Some(mode) = selecting(on, now, &HELD, &SAVED) {
                write(state + VIEW_MODE, mode);
            }
            if let Some(usual) = keeping(before, HELD.load(Ordering::Relaxed), usual, &USUAL) {
                write(state + VIEW_USUAL, usual);
            }
        }
    }

    /// The title's own lens of this frame, if the game's own camera alone is
    /// shown and it is the first-person one.
    ///
    /// # Safety
    /// On the camera's thread, between its choice and the hand-over.
    unsafe fn native(base: usize) -> Option<f32> {
        // SAFETY: guarded reads of the title's data and of the objects it
        // names, which it keeps alive here (the caller's promise).
        unsafe {
            let director = read::<usize>(base + DIRECTOR)?;
            let camera = read::<usize>(base + CAMERA)?;
            let alone = director != 0
                && camera != 0
                && read::<usize>(base + GAMEPLAY)? == director
                && read::<u32>(base + DIRECTORS)? == 1
                && read::<u32>(base + CAMERAS)? == 1
                && KINDS.contains(&read::<u32>(base + CAMERA_KIND)?);
            let whole = alone
                && read::<usize>(director)? == base + GAMEPLAY_CLASS
                && read::<u32>(director + 0x258)? == 1
                && read::<u8>(director + 0x25e)? == 0
                && read::<usize>(director + 0x238)? == camera
                && read::<usize>(director + 0x910)? == camera;
            if !whole {
                return None;
            }
            // (The mode there is, not the one asked for.)
            let view = view_state(base);
            if view == 0 || read::<usize>(view)? != base + VIEW_CLASS || read::<u32>(view + VIEW_MODE)? != FIRST_PERSON {
                return None;
            }
            read::<f32>(director + 0x180 + LENS)
        }
    }

    unsafe extern "C" fn before_hand_over(regs: *mut Regs) {
        let wide = f32::from_bits(WIDE.load(Ordering::Acquire));
        if wide == 0.0 || !ON.load(Ordering::Acquire) {
            return;
        }
        let base = BASE.load(Ordering::Acquire);
        // SAFETY: the registers the thunk saved, ours until it goes on.
        let (back, frame, stack) = unsafe { ((*regs).ret as usize, (*regs).rcx as usize, &raw const (*regs).ret as usize + 8) };
        if base == 0 || back != base + HAND_OVER_CALL + 5 || frame != stack + STACK_FRAME {
            return;
        }
        // SAFETY: the camera's thread, at the call compared at the start; the
        // frame is the caller's own, on its stack.
        unsafe {
            // (Another value in the frame is a later word of the title's: left.)
            if let Some(own) = native(base)
                && read::<f32>(frame + LENS).is_some_and(|now| now.to_bits() == own.to_bits())
                && let Some(new) = lens(own, wide)
            {
                write(frame + LENS, new);
            }
        }
    }

    /// Places the hooks if this run is to have them, and tells the menu which
    /// rows it has. The line to log.
    ///
    /// # Safety
    /// The image of `size` bytes at `base` is mapped and stays so; no thread
    /// runs its code yet.
    pub unsafe fn at_start(build: &str, base: usize, size: usize) -> Option<String> {
        let (switch, angle) = (std::env::var(SWITCH).ok(), std::env::var(ANGLE).ok());
        if !wanted(crate::settings::present(), switch.as_deref(), std::env::var(HOOKS).ok().as_deref()) {
            return None;
        }
        super::set(wanted(false, switch.as_deref(), None));
        super::set_angle(angle.and_then(|a| a.trim().parse::<f32>().ok()).filter(|a| a.is_finite()).unwrap_or(0.0));
        let none = |why: &str| Some(format!("NOT AVAILABLE, the title's cameras are as ever: {why}"));
        if !build.get(..BUILD.len()).is_some_and(|b| b.eq_ignore_ascii_case(BUILD)) {
            return none("not the build it was written for");
        }
        let all = [SELECT, SELECT_CODE, VIEW_STATE, HAND_OVER, TAKES, COPY, STORE];
        if all.iter().any(|c| c.at + c.len > size) || [VIEW_CLASS, GAMEPLAY, CAMERAS].iter().any(|&at| at + 8 > size) {
            return none("the image is too small");
        }
        // SAFETY: inside the mapped image, which nobody writes.
        let known = |c: &Code| unsafe { c.is_in(base) };
        if let Some(c) = [SELECT_CODE, VIEW_STATE].iter().find(|c| !known(c)) {
            return none(&format!("other code at title+{:#x}", c.at));
        }
        // SAFETY: as above.
        let Some(moved) = (unsafe { SELECT.bytes_in(base) }) else {
            return none("other code at the selector");
        };
        BASE.store(base, Ordering::Release);
        // SAFETY: the known code, not run yet; whole pushes are moved.
        if let Err(e) = unsafe { hook_entry(base + SELECT.at, &moved, before_select) } {
            return none(&format!("{e}"));
        }
        crate::settings::camera_rows(1);
        if let Some(c) = [HAND_OVER, TAKES, COPY, STORE].iter().find(|c| !known(c)) {
            return Some(format!("first person, without its angle: other code at title+{:#x}", c.at));
        }
        // SAFETY: as above; the call's target is compared again.
        if let Err(e) = unsafe { redirect_call(base + HAND_OVER_CALL, base + TAKES.at, before_hand_over) } {
            return Some(format!("first person, without its angle: {e}"));
        }
        crate::settings::camera_rows(2);
        Some(format!("first person: {}", if ON.load(Ordering::Relaxed) { "on" } else { "off" }))
    }

    #[cfg(test)]
    mod tests {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

        use super::*;

        /// What the two hooks cost while the view is off: `cargo test -- --ignored --nocapture what_the_idle_hooks_cost`,
        /// alone on the Mac. Code of our own calls a function of our own that is hooked as the title's are.
        #[test]
        #[ignore = "a measurement: run alone"]
        fn what_the_idle_hooks_cost() {
            const CALLS: u32 = 2_000_000;
            // `ecx` times: call the function at +0x40.
            let run: [u8; 23] = [
                0x53, 0x48, 0x83, 0xec, 0x20, 0x89, 0xcb, 0xe8, 0x34, 0, 0, 0, 0xff, 0xcb, 0x75, 0xf7, 0x48, 0x83, 0xc4, 0x20, 0x5b, 0xc3, 0xcc,
            ];
            // Seven times nothing, and back.
            let called: [u8; 8] = [0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0xc3];
            super::super::set(false);
            super::super::set_angle(0.0);
            let time = |hook: Option<unsafe extern "C" fn(*mut Regs)>| {
                // SAFETY: a page of this test's own, written before it runs; the code keeps what a function has to keep.
                unsafe {
                    let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
                    assert!(!page.is_null());
                    std::ptr::copy_nonoverlapping(run.as_ptr(), page, run.len());
                    std::ptr::copy_nonoverlapping(called.as_ptr(), page.add(0x40), called.len());
                    if let Some(hook) = hook {
                        hook_entry(page as usize + 0x40, &called[..7], hook).unwrap();
                    }
                    let run = std::mem::transmute::<*mut u8, unsafe extern "C" fn(u32)>(page);
                    run(1000);
                    let mut best = f64::MAX;
                    for _ in 0..5 {
                        let from = std::time::Instant::now();
                        run(CALLS);
                        best = best.min(from.elapsed().as_secs_f64() * 1e9 / f64::from(CALLS));
                    }
                    best
                }
            };
            let (bare, select, hand_over) = (time(None), time(Some(before_select)), time(Some(before_hand_over)));
            println!(
                "first person off, a call: {bare:.1} ns without a hook; the selector's adds {:.1} ns, the hand-over's {:.1} ns",
                select - bare,
                hand_over - bare
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_titles_own_view_comes_back() {
        let (held, saved) = (AtomicBool::new(false), AtomicU32::new(0));
        let mut mode = 1;
        let mut select = |on: bool, title: Option<u32>| {
            mode = title.unwrap_or(mode);
            mode = selecting(on, mode, &held, &saved).unwrap_or(mode);
            mode
        };
        assert_eq!((select(false, None), select(true, None), select(true, None)), (1, 2, 2));
        // The title asks for another one meanwhile: still held, and the first is what comes back.
        assert_eq!((select(true, Some(3)), select(false, None), select(false, None)), (2, 1, 1));
        // Its own first person is not ours to end.
        assert_eq!((select(true, Some(2)), select(false, None)), (2, 2));
        assert_eq!((select(true, Some(0)), select(false, Some(4))), (2, 4));
    }

    /// The title's view button pressed while the mode is ours turns its own word over: put back, then and at the end.
    #[test]
    fn what_the_title_keeps_of_the_view_stays_as_it_was() {
        let usual = AtomicU8::new(9);
        assert_eq!(keeping(false, false, 1, &usual), None);
        assert_eq!(usual.load(Ordering::Relaxed), 9, "off: not even noted");
        assert_eq!(keeping(false, true, 1, &usual), None);
        assert_eq!((keeping(true, true, 1, &usual), keeping(true, true, 0, &usual), keeping(true, false, 0, &usual)), (None, Some(1), Some(1)));
        assert_eq!(keeping(false, false, 0, &usual), None);
    }

    #[test]
    fn a_zoom_keeps_its_ratio() {
        let half = |d: f32| f64::from(d).to_radians().mul_add(0.5, 0.0).tan();
        // 54 from top to bottom is 84.3 from side to side.
        assert!((lens(54.0, 84.34).unwrap() - 54.0).abs() < 0.05);
        let (wide, zoomed) = (lens(54.0, 100.0).unwrap(), lens(20.0, 100.0).unwrap());
        assert!((half(wide) * 16.0 / 9.0 - half(100.0)).abs() < 1e-4);
        assert!((half(wide) / half(54.0) - half(zoomed) / half(20.0)).abs() < 1e-4);
        for (native, wide) in [(54.0, 0.0), (54.0, 69.0), (54.0, 121.0), (0.5, 90.0), (f32::NAN, 90.0), (54.0, f32::NAN), (129.0, 120.0)] {
            assert_eq!(lens(native, wide), None, "{native} {wide}");
        }
    }

    #[test]
    fn without_the_menu_and_the_switch_nothing_is_placed() {
        assert!(wanted(true, None, None) && wanted(false, Some("1"), None) && wanted(true, None, Some("1")));
        assert!(!wanted(false, None, None) && !wanted(false, Some("0"), None) && !wanted(false, Some(""), None));
        assert!(!wanted(true, None, Some("0")) && !wanted(true, Some("1"), Some("0")));
    }
}
