//! What the player does with the mouse, for the parts of the mode.
//!
//! `modules::gameinput` asks the Metal bridge at each of its polls and tells
//! it here ([`note`]); the title's threads take it from here at their own
//! pace ([`motion`], [`mouse_now`], [`take_notch`]), so that nothing done
//! between two of their updates is lost and nothing counts twice.
//!
//! Only while the title's window has the keyboard and Command is up. When
//! that ends, everything held is let go ([`let_go_asked`]) and what was
//! waiting is dropped: a key let go in another program is not down here.
//!
//! Where the mouse is let go for a menu, the pointer there hears of each poll
//! first ([`ui::poll`]), and only what it leaves is the title's keys'.
//!
//! From larp-macos (7ee22266, GPL-3.0-or-later,
//! crates/larp-hle/src/input_state.rs, and `add_motion`, `focus_lost` of
//! nativekbm.rs). There the window's messages say all this; the click that
//! only brings the window back never gets this far here (the bridge keeps it).

use std::sync::{Mutex, MutexGuard};

use victory_gpu::MousePoll;

use crate::full::core::ui::{self, LeftPress};

/// The mouse's buttons, as the bridge has them.
pub(crate) const BUTTON_LEFT: u32 = 1 << 0;
pub(crate) const BUTTON_RIGHT: u32 = 1 << 1;
pub(crate) const BUTTON_MIDDLE: u32 = 1 << 2;
#[allow(dead_code)]
pub(crate) const BUTTON_X1: u32 = 1 << 3;
#[allow(dead_code)]
pub(crate) const BUTTON_X2: u32 = 1 << 4;

/// Wheel notches one poll may count for, and that may wait for the title.
const NOTCHES_MAX: u32 = 8;
/// This many points of a trackpad's scroll are a notch (as in
/// `gameinput_mouse.rs`).
const POINTS: f64 = 18.0;

/// Whose the mouse is now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Whose {
    /// Nobody's here: the window has no keyboard, or Command is down.
    #[default]
    Systems,
    /// Held for the camera: its buttons, wheel and motion are the title's, it
    /// has no place on the screen.
    Camera,
    /// Free over the picture, at this share of it.
    Pointer([f32; 2]),
    /// Free over the open world map, which is told where directly
    /// (`crate::mouse::map`): only what buttons the map leaves are the
    /// title's.
    OnMap,
    /// Free, and not over the picture.
    Outside,
}

/// The mouse at one update of the title's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MouseNow {
    pub whose: Whose,
    /// Buttons down now, and buttons that went down since the last look: a
    /// click shorter than an update still counts.
    pub down: u32,
    pub pressed: u32,
}

#[derive(Debug, Default)]
struct State {
    now: MouseNow,
    /// Buttons that were taken from the title, until each is up: a press on
    /// the map is none in the world when the map closes under it.
    away: u32,
    /// Points the held mouse moved, not handed out yet.
    motion: [f64; 2],
    /// Notches not handed out yet, up and down.
    up: u32,
    down: u32,
    /// Everything held is to be let go at the device's next update.
    let_go: bool,
}

static STATE: Mutex<State> = Mutex::new(State::NEW);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    const NEW: Self = Self {
        now: MouseNow {
            whose: Whose::Systems,
            down: 0,
            pressed: 0,
        },
        away: 0,
        motion: [0.0; 2],
        up: 0,
        down: 0,
        let_go: false,
    };

    /// One poll of the bridge, whose wheel turned by `notches`, and what of
    /// it was taken from the title; `None`: the mouse is the system's.
    fn note(&mut self, mouse: Option<&MousePoll>, notches: i32, taken: ui::Taken) {
        let Some(mouse) = mouse else {
            if self.now.whose != Whose::Systems {
                *self = Self {
                    let_go: true,
                    ..Self::NEW
                };
            }
            return;
        };
        self.now.whose = match mouse.cursor {
            _ if mouse.captured => Whose::Camera,
            Some(_) if taken.place => Whose::OnMap,
            Some((x, y)) => Whose::Pointer([x, y]),
            None => Whose::Outside,
        };
        self.away = (self.away | taken.buttons) & mouse.buttons;
        let down = mouse.buttons & !self.away;
        self.now.pressed |= down & !self.now.down;
        self.now.down = down;
        if mouse.captured && mouse.dx.is_finite() && mouse.dy.is_finite() {
            self.motion[0] += mouse.dx;
            self.motion[1] += mouse.dy;
        }
        if !taken.wheel {
            self.add_notches(notches);
        }
    }

    fn add_notches(&mut self, notches: i32) {
        let waiting = if notches > 0 {
            &mut self.up
        } else {
            &mut self.down
        };
        *waiting = waiting
            .saturating_add(notches.unsigned_abs())
            .min(NOTCHES_MAX);
    }

    fn take(&mut self) -> MouseNow {
        let now = self.now;
        self.now.pressed = 0;
        now
    }

    /// Presses for a later update.
    fn keep(&mut self, pressed: u32) {
        if self.now.whose != Whose::Systems {
            self.now.pressed |= pressed;
        }
    }

    fn take_notch(&mut self, up: bool) -> bool {
        let waiting = if up { &mut self.up } else { &mut self.down };
        let any = *waiting > 0;
        *waiting -= u32::from(any);
        any
    }
}

/// The left button goes to the title only when its press is the title's. One
/// that the menus' pointer has not decided on is kept (the second value): it
/// goes out later, also when the button is up by then.
fn share_left(mouse: MouseNow, whose: LeftPress) -> (MouseNow, u32) {
    let others = MouseNow {
        down: mouse.down & !BUTTON_LEFT,
        pressed: mouse.pressed & !BUTTON_LEFT,
        ..mouse
    };
    match whose {
        LeftPress::Titles => (mouse, 0),
        LeftPress::Undecided => (others, mouse.pressed & BUTTON_LEFT),
        LeftPress::Pointers => (others, 0),
    }
}

/// The notches the wheel turned in one poll, up as positive. A notch of a
/// wheel is one however slowly it was turned; a trackpad's scroll adds up to
/// notches (`rest`: a part of one), and only with the pointer free: over the
/// world two fingers at rest would change weapons.
fn notches(rest: &mut f64, mouse: &MousePoll) -> i32 {
    let by = mouse.scroll_y;
    if !by.is_finite() || by == 0.0 {
        return 0;
    }
    let notches = if !mouse.scroll_precise {
        by.signum() * by.abs().trunc().max(1.0)
    } else if mouse.captured {
        *rest = 0.0;
        0.0
    } else {
        *rest += by;
        let whole = (*rest / POINTS).trunc();
        *rest -= whole * POINTS;
        whole
    };
    let most = f64::from(NOTCHES_MAX);
    notches.clamp(-most, most) as i32
}

/// The poll, unless the mouse is the system's.
fn heard(mouse: Option<&MousePoll>, focused: bool) -> Option<&MousePoll> {
    mouse.filter(|m| focused && !m.command)
}

/// One poll of the bridge (`None`: no window yet), and whether the title's
/// window has the keyboard. One thread at a time.
pub(crate) fn note(mouse: Option<&MousePoll>, focused: bool) {
    static REST: Mutex<f64> = Mutex::new(0.0);
    let mouse = heard(mouse, focused);
    let notches = {
        let mut rest = REST.lock().unwrap_or_else(|e| e.into_inner());
        match mouse {
            Some(mouse) => notches(&mut rest, mouse),
            None => {
                *rest = 0.0;
                0
            }
        }
    };
    // The pointer first, and with no lock of ours: a press is not here
    // before the pointer has said that it is to be asked about it.
    let taken = ui::poll(mouse, notches);
    state().note(mouse, notches, taken);
}

/// The mouse now; takes the presses since the last look. Asked by the
/// device's update alone.
pub(crate) fn mouse_now() -> MouseNow {
    // Taken first, asked then: of a press that comes in between the answer
    // says nothing, and it waits for the next update.
    let mouse = state().take();
    let whose = ui::left_press();
    let (now, later) = share_left(mouse, whose);
    state().keep(later);
    if ui::wheel_owns_buttons(mouse.down != 0) {
        return MouseNow {
            down: 0,
            pressed: 0,
            ..now
        };
    }
    now
}

/// The camera has the mouse.
pub(crate) fn cameras() -> bool {
    state().now.whose == Whose::Camera
}

/// Notches the menus' pointer took and could not use, up as positive.
pub(crate) fn add_notches(notches: i32) {
    let mut state = state();
    if notches != 0 && state.now.whose != Whose::Systems {
        state.add_notches(notches);
    }
}

/// Points the held mouse moved since the last look.
#[allow(dead_code)] // The mapper's update asks it.
pub(crate) fn motion() -> [f64; 2] {
    std::mem::take(&mut state().motion)
}

/// Takes one wheel notch up (or down), if any is waiting.
#[allow(dead_code)] // The device's update asks it.
pub(crate) fn take_notch(up: bool) -> bool {
    state().take_notch(up)
}

/// Notches turned before now are nobody's.
pub(crate) fn clear_notches() {
    let mut state = state();
    (state.up, state.down) = (0, 0);
}

/// The title's window has the keyboard, and Command is up.
pub(crate) fn focused() -> bool {
    state().now.whose != Whose::Systems
}

/// Everything held is to be let go now; said once.
#[allow(dead_code)] // The device's update asks it.
pub(crate) fn let_go_asked() -> bool {
    std::mem::take(&mut state().let_go)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(buttons: u32) -> MousePoll {
        MousePoll {
            captured: true,
            buttons,
            ..MousePoll::default()
        }
    }

    const NOTHING: ui::Taken = ui::Taken {
        buttons: 0,
        wheel: false,
        place: false,
    };

    /// The title looks less often than the bridge is asked.
    #[test]
    fn nothing_between_two_updates_is_lost() {
        let mut s = State::NEW;
        for (dx, buttons) in [(2.0, 0), (0.25, BUTTON_LEFT), (0.25, 0), (1.0, 0)] {
            let mouse = MousePoll {
                dx,
                dy: -dx,
                ..held(buttons)
            };
            s.note(Some(&mouse), 0, NOTHING);
        }
        assert_eq!(s.motion, [3.5, -3.5]);
        // The click is over and still counts.
        assert_eq!((s.now.down, s.now.pressed), (0, BUTTON_LEFT));
        assert_eq!(s.now.whose, Whose::Camera);
    }

    #[test]
    fn a_button_held_is_pressed_once() {
        let mut s = State::NEW;
        s.note(Some(&held(BUTTON_LEFT)), 0, NOTHING);
        assert_eq!(s.take().pressed, BUTTON_LEFT);
        s.note(Some(&held(BUTTON_LEFT)), 0, NOTHING);
        assert_eq!((s.now.down, s.now.pressed), (BUTTON_LEFT, 0));
        assert!(!s.let_go);
    }

    /// A button taken for the map is the title's again once it was up, not
    /// as soon as the map is gone.
    #[test]
    fn a_taken_button_stays_away_until_it_is_up() {
        let mut s = State::NEW;
        let taken = ui::Taken {
            buttons: BUTTON_LEFT,
            wheel: true,
            place: true,
        };
        let on_map = MousePoll {
            captured: false,
            cursor: Some((0.5, 0.25)),
            ..held(BUTTON_LEFT | BUTTON_RIGHT)
        };
        s.note(Some(&on_map), 1, taken);
        assert_eq!(s.now.whose, Whose::OnMap);
        assert_eq!((s.now.down, s.now.pressed), (BUTTON_RIGHT, BUTTON_RIGHT));
        assert!(!s.take_notch(true));
        s.note(Some(&held(BUTTON_LEFT)), 1, NOTHING);
        assert_eq!((s.now.down, s.now.pressed), (0, BUTTON_RIGHT));
        assert!(s.take_notch(true));
        s.note(Some(&held(0)), 0, NOTHING);
        s.take();
        s.note(Some(&held(BUTTON_LEFT)), 0, NOTHING);
        assert_eq!((s.now.down, s.now.pressed), (BUTTON_LEFT, BUTTON_LEFT));
    }

    #[test]
    fn a_press_waits_for_the_menus_pointer_and_is_not_lost() {
        const BOTH: u32 = BUTTON_LEFT | BUTTON_RIGHT;
        let mouse = |down, pressed| MouseNow {
            whose: Whose::Pointer([0.5; 2]),
            down,
            pressed,
        };
        // Undecided: the right button goes out, the left one's press is kept.
        let (now, later) = share_left(mouse(BOTH, BOTH), LeftPress::Undecided);
        assert_eq!(now, mouse(BUTTON_RIGHT, BUTTON_RIGHT));
        assert_eq!(later, BUTTON_LEFT);
        let mut s = State::NEW;
        s.keep(later);
        assert_eq!(s.now.pressed, 0, "the mouse went away meanwhile");
        s.note(Some(&held(0)), 0, NOTHING);
        s.keep(later);
        // Nothing was under the mouse, and the button is up again by now.
        let (now, _) = share_left(s.take(), LeftPress::Titles);
        assert_eq!((now.down, now.pressed), (0, BUTTON_LEFT));
        // The pointer clicked: neither the press nor the hold is the title's.
        let clicked = share_left(mouse(BUTTON_LEFT, BUTTON_LEFT), LeftPress::Pointers);
        assert_eq!(clicked, (mouse(0, 0), 0));
    }

    /// Another window, or Command: what was held is let go, once, and what
    /// waited is gone.
    #[test]
    fn leaving_the_window_lets_everything_go() {
        let turned = MousePoll {
            dx: 5.0,
            scroll_y: 2.0,
            ..held(BUTTON_LEFT | BUTTON_RIGHT)
        };
        let command = MousePoll {
            command: true,
            ..turned
        };
        for (mouse, focused) in [(Some(&turned), false), (Some(&command), true), (None, true)] {
            let mut s = State::NEW;
            s.note(heard(Some(&turned), true), 2, NOTHING);
            s.note(heard(mouse, focused), 0, NOTHING);
            assert_eq!(s.now, MouseNow::default());
            assert_eq!(s.motion, [0.0; 2]);
            assert!(!s.take_notch(true));
            assert!(std::mem::take(&mut s.let_go));
            // Still away: not said again.
            s.note(heard(mouse, focused), 0, NOTHING);
            assert!(!s.let_go);
        }
    }

    #[test]
    fn the_wheel_in_notches() {
        let mut rest = 0.0;
        let mut turn = |by, precise, captured| {
            let mouse = wheel(by, precise, captured);
            notches(&mut rest, &mouse)
        };
        assert_eq!(turn(0.1, false, true), 1);
        assert_eq!(turn(-2.0, false, true), -2);
        // Two fingers: none over the world, their sum in a menu.
        assert_eq!(turn(100.0, true, true), 0);
        assert_eq!(turn(POINTS / 2.0, true, false), 0);
        assert_eq!(turn(POINTS / 2.0, true, false), 1);
        assert_eq!(turn(f64::NAN, false, true), 0);
        // No more of them than one could mean.
        assert_eq!(turn(400.0, false, true), NOTCHES_MAX as i32);

        let mut s = State::NEW;
        let mouse = wheel(1.0, false, false);
        s.note(Some(&mouse), 1, NOTHING);
        s.note(Some(&mouse), -2, NOTHING);
        assert!(s.take_notch(true) && !s.take_notch(true));
        assert!(s.take_notch(false) && s.take_notch(false) && !s.take_notch(false));
        assert_eq!(s.now.whose, Whose::Pointer([0.5, 0.25]));
        for _ in 0..5 {
            s.note(Some(&mouse), 3, NOTHING);
        }
        assert_eq!(s.up, NOTCHES_MAX);
    }

    fn wheel(by: f64, precise: bool, captured: bool) -> MousePoll {
        MousePoll {
            scroll_y: by,
            scroll_precise: precise,
            captured,
            cursor: Some((0.5, 0.25)),
            ..MousePoll::default()
        }
    }
}
