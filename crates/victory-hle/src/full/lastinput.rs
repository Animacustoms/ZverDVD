//! The title's "last input" (its device in use) follows the keyboard and
//! mouse: the last device with real input wins (build 1.0.2.1).
//!
//! - `[0x9ab14c0]` is the input system's last input `{param << 8 | device}`.
//!   The title writes it once (`0x439e080`: no source, no device) and never
//!   again.
//! - Each frame `0x2232ff0` (the mapper's update) copies it to the device in
//!   use, `[0xab7b114]`, and puts the previous one back when the new one is
//!   not valid. Prompts and settings rows follow that copy.
//! - Without this module the device in use is the pad for good, since
//!   attaching the user's pad is the only other writer.
//!
//! A detour on the mapper's listener `0x41c94d0(mapper, event)` writes the
//! source of each real input there. A pad's counts only while a pad of the
//! host is in use: the keyboard's stand-in pad shares the title's pad
//! device, and nothing in the event tells them apart.
//!
//! From larp-macos (`crates/larp-hle/src/lastinput.rs`, GPL-3.0-or-later).

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::{Event, Image, KBM_DEVICE, Part, guarded, plays};

/// The mapper's listener: `(mapper, event)`.
const LISTENER: usize = 0x041c_94d0;
/// `push rsi; push rdi; push rbx; sub rsp, 0x20`.
const LISTENER_PROLOGUE: Hashed = Hashed::new(7, "b5f350944d522a79");
/// The input system's last input.
const LAST_INPUT: usize = 0x09ab_14c0;
/// `mov [rip -> 0x9ab14c0], edi` in `0x439e080`, the only write.
const LAST_INPUT_INIT: usize = 0x0439_e0ba;
const LAST_INPUT_INIT_CODE: Hashed = Hashed::new(6, "9a7cd4a3cb4d4918");
/// `mov ecx, [0x9ab14c0]; mov [0xab7b118], eax; mov [0xab7b114], ecx`.
const COPY: usize = 0x0223_3021;
const COPY_CODE: Hashed = Hashed::new(18, "714b263bc10cc89f");
/// The device list: 32 pointers.
const DEVICES: usize = 0x09ab_14c8;
const DEVICE_COUNT: u32 = 0x20;
/// The title's "no input": no source, no device.
const NONE: u32 = 0x00f0_00ff;
const PRESSED: u32 = 4;
const CURSOR_X: u32 = 0x2000;
const CURSOR_Y: u32 = 0x2001;
const MOUSE_X: u32 = 0x100a;
const MOUSE_Y: u32 = 0x100b;
const PAST_HALF: f32 = 0.5;
/// While the pad is in use, the mouse's motion counts as input from this
/// many raw counts in [`WINDOW_US`]: a sensor's jitter gives about one per
/// event, a move of 1 mm at 800 DPI about 31.
const MOUSE_COUNTS: u32 = 3;
const WINDOW_US: u64 = 100_000;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// The start on the keyboard is done, or not wanted.
static STARTED: AtomicBool = AtomicBool::new(false);
/// The keyboard and mouse device's place in the list (`u32::MAX`: not found yet).
static KBM_INDEX: AtomicU32 = AtomicU32::new(u32::MAX);
static WINDOW_START_US: AtomicU64 = AtomicU64::new(0);
static WINDOW_COUNTS: AtomicU32 = AtomicU32::new(0);

fn now_us() -> u64 {
    static CLOCK: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    CLOCK.elapsed().as_micros() as u64
}

/// Every raw relative motion of the mouse: the counts of the current window.
pub(crate) fn note_raw_motion(dx: i32, dy: i32) {
    let counts = dx.unsigned_abs().saturating_add(dy.unsigned_abs());
    let now = now_us();
    if now.saturating_sub(WINDOW_START_US.load(Ordering::Relaxed)) > WINDOW_US {
        WINDOW_START_US.store(now, Ordering::Relaxed);
        WINDOW_COUNTS.store(counts, Ordering::Relaxed);
    } else {
        let _ = WINDOW_COUNTS.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |c| {
            Some(c.saturating_add(counts))
        });
    }
}

fn recent_counts() -> u32 {
    let over = now_us().saturating_sub(WINDOW_START_US.load(Ordering::Relaxed)) > WINDOW_US;
    if over {
        0
    } else {
        WINDOW_COUNTS.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    KeyboardMouse,
    Pad,
}

/// The kind of a real input: a key or button pressed, the mouse moved or
/// turned, a stick or trigger past half way. `None`: released, at rest, or
/// no input of a player's.
fn real(param: u32, flags: u32, value: f32) -> Option<Kind> {
    let pressed = flags & PRESSED != 0;
    match param {
        0..=0xff | 0x1000..=0x1007 => pressed.then_some(Kind::KeyboardMouse),
        0x1008..=0x100b => (value != 0.0).then_some(Kind::KeyboardMouse),
        CURSOR_X | CURSOR_Y => Some(Kind::KeyboardMouse),
        0x3000..=0x3013 => (pressed || value.abs() >= PAST_HALF).then_some(Kind::Pad),
        _ => None,
    }
}

/// `{param << 8 | device}` names a pad source.
fn is_pad(last: u32) -> bool {
    (last >> 8) & 0xf000 == 0x3000
}

/// What else decides whether an input counts.
#[derive(Clone, Copy, Debug)]
struct Now {
    /// The cursor's events only tell the title where the cursor is.
    cursor_sync: bool,
    /// The mouse's raw counts of the window.
    counts: u32,
    /// A pad of the host pressed something in the last moments.
    host_pad: bool,
}

/// What the title's last input becomes with one real input of `kind` from
/// `source`, while it is `last`; `None`: it stays.
fn next_last_input(last: u32, source: u32, kind: Kind, now: Now) -> Option<u32> {
    let counts = match source >> 8 {
        CURSOR_X | CURSOR_Y => !now.cursor_sync,
        MOUSE_X | MOUSE_Y => !is_pad(last) || now.counts >= MOUSE_COUNTS,
        _ => kind != Kind::Pad || now.host_pad,
    };
    (counts && last != source).then_some(source)
}

/// The device pointer at `index` of the title's list.
fn device_at(base: usize, index: u32) -> usize {
    if index >= DEVICE_COUNT {
        return 0;
    }
    // SAFETY: one of the 32 pointers of the list, inside the image (`plan`).
    unsafe { ((base + DEVICES + index as usize * 8) as *const usize).read_volatile() }
}

/// The keyboard and mouse device's place in the device list.
fn keyboard_device(base: usize) -> Option<u32> {
    let known = KBM_INDEX.load(Ordering::Relaxed);
    if known != u32::MAX {
        return Some(known);
    }
    let found = (0..DEVICE_COUNT).find(|&i| device_at(base, i) == base + KBM_DEVICE)?;
    KBM_INDEX.store(found, Ordering::Relaxed);
    Some(found)
}

fn last_input(base: usize) -> u32 {
    // SAFETY: the title's aligned `u32` inside the image (`plan`).
    unsafe { ((base + LAST_INPUT) as *const u32).read_volatile() }
}

fn write(base: usize, value: u32) {
    // SAFETY: the title's own `u32`, whose one writer and one reader `plan`
    // compared; an aligned store.
    unsafe { ((base + LAST_INPUT) as *mut u32).write_volatile(value) };
}

/// Starts the title on the keyboard and mouse once their device is attached,
/// unless a pad of the host was just used: the first screen draws its
/// prompts once and does not ask again when the device changes.
pub(crate) fn start_on_keyboard() {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 || STARTED.load(Ordering::Relaxed) {
        return;
    }
    if crate::full::pads::recent() {
        STARTED.store(true, Ordering::Relaxed);
        return;
    }
    if !crate::full::input_state::keyboard_attached() {
        return;
    }
    let Some(device) = keyboard_device(base) else {
        return;
    };
    if !STARTED.swap(true, Ordering::Relaxed) && last_input(base) == NONE {
        write(base, (CURSOR_X << 8) | device);
    }
}

type ListenerFn = unsafe extern "C" fn(usize, *const Event) -> u64;

/// In place of `LISTENER`: the title's, then the last input. Every event of
/// every device comes by here, so a key that is nobody's stops here (and
/// answers 0). The caller gets the title's answer.
unsafe extern "C" fn listener_hook(mapper: usize, event: *const Event) -> u64 {
    // SAFETY: the sender's event, valid for the call.
    let source = (!event.is_null()).then(|| unsafe { event.read_unaligned() }.id >> 8);
    if source.is_some_and(|s| !crate::full::core::mapper_hears(s)) {
        return 0;
    }
    // SAFETY: the detour stored the original before the hook could be
    // reached; the title's arguments.
    let answer = unsafe {
        std::mem::transmute::<usize, ListenerFn>(ORIGINAL.load(Ordering::Acquire))(mapper, event)
    };
    if !plays() {
        return answer;
    }
    guarded(|| {
        if !event.is_null() {
            // SAFETY: the sender's event, valid for the call.
            note(unsafe { event.read_unaligned() });
        }
    });
    answer
}

fn note(event: Event) {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    start_on_keyboard();
    let param = event.id >> 8;
    let Some(kind) = real(param, event.flags, event.value) else {
        return;
    };
    // The mouse's events may carry the pad's device byte.
    let source = match (kind, keyboard_device(base)) {
        (Kind::KeyboardMouse, Some(kbm)) => (param << 8) | kbm,
        _ => event.id,
    };
    if device_at(base, source & 0xff) == 0 {
        return;
    }
    let now = Now {
        cursor_sync: crate::full::core::cursor_sync_now(),
        counts: recent_counts(),
        host_pad: crate::full::pads::recent(),
    };
    if let Some(value) = next_last_input(last_input(base), source, kind, now) {
        write(base, value);
    }
}

pub(crate) const PART: Part = Part {
    name: "last input",
    plan,
    placed,
};

fn plan(_: &Image, set: &mut HookSet) -> Result<(), String> {
    set.expect(
        "the only write of the last input",
        LAST_INPUT_INIT,
        LAST_INPUT_INIT_CODE,
    );
    set.expect("the copy to the device in use", COPY, COPY_CODE);
    set.within("the last input", LAST_INPUT, 4);
    set.within("the device list", DEVICES, DEVICE_COUNT as usize * 8);
    set.detour(
        "the mapper's listener",
        LISTENER,
        LISTENER_PROLOGUE,
        &[],
        listener_hook as *const () as usize,
        &ORIGINAL,
    );
    Ok(())
}

fn placed(image: &Image) {
    BASE.store(image.base, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_W: u32 = 0x0000_5700;
    const MOVE: u32 = MOUSE_X << 8;
    /// The left stick on device 1 (the title's pad: the host's or the stand-in).
    const PAD_LY: u32 = 0x0030_1101;
    const STILL: Now = Now {
        cursor_sync: false,
        counts: 0,
        host_pad: false,
    };
    const MOVED: Now = Now {
        counts: 31,
        ..STILL
    };
    const HOST_PAD: Now = Now {
        host_pad: true,
        ..STILL
    };

    /// The device attached anew after the mode ended has the title's listener:
    /// its keys would do their actions beside the stand-in pad.
    #[test]
    fn without_the_mode_the_listener_hears_no_key() {
        static HEARD: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
        const ANSWER: u64 = 0xA5A5_0004_0000_0000;
        unsafe extern "C" fn title(_: usize, event: *const Event) -> u64 {
            // SAFETY: an event of this test.
            let source = unsafe { (*event).id >> 8 };
            HEARD.lock().unwrap().push(source);
            ANSWER + u64::from(source)
        }
        let _lock = crate::full::testtitle::test_lock();
        ORIGINAL.store(title as *const () as usize, Ordering::Release);
        let say = |sources: &[u32]| {
            for &source in sources {
                let event = Event {
                    id: source << 8 | 3,
                    flags: 7,
                    zero: 0,
                    value: 1.0,
                };
                // SAFETY: an event of this frame; the original is the above.
                let answer = unsafe { listener_hook(0, &event) };
                let heard = HEARD.lock().unwrap().last() == Some(&source);
                assert_eq!(answer, if heard { ANSWER + u64::from(source) } else { 0 }, "{source:#x}");
            }
            std::mem::take(&mut *HEARD.lock().unwrap())
        };
        let all = [0x57, 0x1000, CURSOR_X, 0x1020, 0x2208, 0x3006, 0x3011];
        assert_eq!(say(&all), [0x1020, 0x2208, 0x3006, 0x3011]);
        let on = crate::full::on_in_this_test();
        assert_eq!(say(&all), all);
        drop(on);
    }

    #[test]
    fn the_stand_in_pad_does_not_take_the_device() {
        assert_eq!(
            next_last_input(MOVE, KEY_W, Kind::KeyboardMouse, STILL),
            Some(KEY_W)
        );
        assert_eq!(next_last_input(KEY_W, PAD_LY, Kind::Pad, STILL), None);
        assert_eq!(next_last_input(MOVE, 0x0030_0b01, Kind::Pad, MOVED), None);
    }

    #[test]
    fn a_host_pad_takes_the_device_and_the_mouse_takes_it_back() {
        assert_eq!(
            next_last_input(KEY_W, PAD_LY, Kind::Pad, HOST_PAD),
            Some(PAD_LY)
        );
        assert_eq!(
            next_last_input(PAD_LY, MOVE, Kind::KeyboardMouse, MOVED),
            Some(MOVE)
        );
        assert_eq!(
            next_last_input(PAD_LY, KEY_W, Kind::KeyboardMouse, STILL),
            Some(KEY_W)
        );
    }

    #[test]
    fn jitter_and_a_cursor_sync_are_no_input() {
        let jitter = Now {
            counts: MOUSE_COUNTS - 1,
            ..STILL
        };
        assert_eq!(
            next_last_input(PAD_LY, MOVE, Kind::KeyboardMouse, jitter),
            None
        );
        assert_eq!(
            next_last_input(KEY_W, MOVE, Kind::KeyboardMouse, jitter),
            Some(MOVE),
            "the pad is not in use"
        );
        let cursor = CURSOR_X << 8;
        let sync = Now {
            cursor_sync: true,
            ..MOVED
        };
        assert_eq!(
            next_last_input(PAD_LY, cursor, Kind::KeyboardMouse, sync),
            None
        );
        assert_eq!(
            next_last_input(PAD_LY, cursor, Kind::KeyboardMouse, STILL),
            Some(cursor)
        );
    }

    #[test]
    fn presses_moves_and_sticks_past_half_way_are_real_input() {
        assert_eq!(real(0x52, 7, 1.0), Some(Kind::KeyboardMouse));
        assert_eq!(real(0x52, 11, 0.0), None);
        assert_eq!(real(0x1001, 7, 1.0), Some(Kind::KeyboardMouse));
        assert_eq!(real(MOUSE_X, 3, 0.0), None);
        assert_eq!(real(MOUSE_X, 3, 0.01), Some(Kind::KeyboardMouse));
        assert_eq!(real(CURSOR_X, 3, 0.4), Some(Kind::KeyboardMouse));
        assert_eq!(real(0x2003, 3, 1.0), None);
        assert_eq!(real(0x3006, 7, 1.0), Some(Kind::Pad));
        assert_eq!(real(0x3011, 3, 0.2), None);
        assert_eq!(real(0x3011, 3, -0.8), Some(Kind::Pad));
        assert_eq!(real(0xf000, 7, 1.0), None);
    }
}
