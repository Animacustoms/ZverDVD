//! macOS port: the menu over the game (`crate::settings`) at the input: which
//! keys and buttons work it, and that the title gets nothing meanwhile. A
//! child of `gameinput`, whose poll asks it.
//!
//! What was held when the menu shut stays the menu's until it is let go, so
//! that the button that shut it does nothing in the game. After WinMac
//! (`crates/winmac-hle/src/modules/gameinput.rs`, `MenuRelease` and
//! `menu_actions`, GPL-3.0-or-later). Ours: of View and Menu the first one
//! pressed waits a moment ([`Chord`]), else the menu would open over the
//! title's own pause screen.

use std::time::{Duration, Instant};

use super::{A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, MENU, PADS, PadState, RIGHT, RIGHT_SHOULDER, UP, VIEW, X};
use crate::settings as panel;

/// F10.
const TOGGLE_KEY: u8 = 0x79;
/// Off this a stick or a trigger is held.
const REST: f32 = 0.25;
/// So long View or Menu alone waits for the other; the title gets it then,
/// or as soon as it is let go.
const CHORD: Duration = Duration::from_millis(80);

fn held_keys(keys: &[KeyState]) -> u32 {
    // The arrows, Enter and Space, Backspace and Delete, Escape, Tab, Page Up and Down.
    const KEYS: [(u8, u32); 13] = [
        (TOGGLE_KEY, panel::TOGGLE),
        (0x26, panel::UP),
        (0x28, panel::DOWN),
        (0x25, panel::LEFT),
        (0x27, panel::RIGHT),
        (0x0D, panel::TURN),
        (0x20, panel::TURN),
        (0x08, panel::RESET),
        (0x2E, panel::RESET),
        (0x1B, panel::CLOSE),
        (0x09, panel::NEXT_PAGE),
        (0x21, panel::PREV_PAGE),
        (0x22, panel::NEXT_PAGE),
    ];
    KEYS.iter().filter(|(vk, _)| keys.iter().any(|k| k.virtual_key == *vk)).fold(0, |all, (_, action)| all | action)
}

fn held_buttons(pad: &PadState) -> u32 {
    const BUTTONS: [(u32, u32); 9] = [
        (UP, panel::UP),
        (DOWN, panel::DOWN),
        (LEFT, panel::LEFT),
        (RIGHT, panel::RIGHT),
        (A, panel::TURN),
        (X, panel::RESET),
        (B, panel::CLOSE),
        (LEFT_SHOULDER, panel::PREV_PAGE),
        (RIGHT_SHOULDER, panel::NEXT_PAGE),
    ];
    let mut held = BUTTONS.iter().filter(|(bit, _)| pad.buttons & bit != 0).fold(0, |all, (_, action)| all | action);
    if pad.buttons & (VIEW | MENU) == VIEW | MENU {
        held |= panel::TOGGLE;
    }
    // The left stick is the other d-pad.
    for (on, action) in [
        (pad.left_y > 0.6, panel::UP),
        (pad.left_y < -0.6, panel::DOWN),
        (pad.left_x < -0.6, panel::LEFT),
        (pad.left_x > 0.6, panel::RIGHT),
    ] {
        held |= if on { action } else { 0 };
    }
    held
}

/// One pad's View and Menu on their way to the title.
#[derive(Debug, Default)]
struct Chord {
    /// The one that is down, since when, and whether the title has it.
    down: Option<(u32, Instant, bool)>,
    /// One let go: the title has it for as long after as it waited for it, so that a press keeps its length.
    late: Option<(u32, Instant)>,
}

impl Chord {
    fn filter(&mut self, pad: &mut PadState, now: Instant) {
        let both = VIEW | MENU;
        let held = pad.buttons & both;
        let mut give = 0;
        if held == both {
            // The menu's; the title gets neither until both are up.
            if self.down.is_none_or(|(_, _, given)| !given) {
                (self.down, self.late) = (Some((both, now, false)), None);
            }
        } else if held != 0 {
            match &mut self.down {
                Some((which, _, _)) if *which == both => {}
                Some((which, since, given)) if *which == held => {
                    *given |= now.duration_since(*since) >= CHORD;
                    give = if *given { held } else { 0 };
                }
                _ => self.down = Some((held, now, false)),
            }
        } else if let Some((which, _, _)) = self.down.take() {
            if which != both {
                self.late = Some((which, now + CHORD));
            }
        }
        if held == both && self.down.is_some_and(|(which, _, _)| which != both) {
            // The first of them the title has already: it keeps it.
            give = self.down.map_or(0, |(which, _, _)| which);
        }
        if let Some((which, until)) = self.late {
            if now < until { give |= which } else { self.late = None }
        }
        pad.buttons = pad.buttons & !both | give;
    }
}

/// What of a pad was held when the menu shut, and is not let go yet.
#[derive(Debug, Default)]
struct Held {
    buttons: u32,
    triggers: [bool; 2],
    sticks: [bool; 2],
}

impl Held {
    fn of(pad: &PadState) -> Held {
        Held {
            buttons: pad.buttons,
            triggers: [pad.left_trigger > REST, pad.right_trigger > REST],
            sticks: [
                pad.left_x.abs() > REST || pad.left_y.abs() > REST,
                pad.right_x.abs() > REST || pad.right_y.abs() > REST,
            ],
        }
    }

    fn filter(&mut self, pad: &mut PadState) {
        let now = Held::of(pad);
        self.buttons &= now.buttons;
        pad.buttons &= !self.buttons;
        for (i, trigger) in [&mut pad.left_trigger, &mut pad.right_trigger].into_iter().enumerate() {
            self.triggers[i] &= now.triggers[i];
            if self.triggers[i] {
                *trigger = 0.0;
            }
        }
        for (i, (x, y)) in [(&mut pad.left_x, &mut pad.left_y), (&mut pad.right_x, &mut pad.right_y)].into_iter().enumerate() {
            self.sticks[i] &= now.sticks[i];
            if self.sticks[i] {
                (*x, *y) = (0.0, 0.0);
            }
        }
    }
}

/// The menu at the input's poll.
#[derive(Debug, Default)]
pub(super) struct Panel {
    chords: [Chord; PADS],
    keys: Vec<u8>,
    pads: [Held; PADS],
}

impl Panel {
    /// One poll. `scripted`: keys nobody pressed (`VICTORY_KEYS`), which are
    /// the title's alone. `menu` is told what is held and says whether the
    /// title gets nothing of this poll; then nothing is left in `pads` and
    /// `keys`, and every pad stays where it is, at rest.
    pub(super) fn poll(
        &mut self,
        pads: &mut [Option<PadState>; PADS],
        keys: &mut Vec<KeyState>,
        scripted: &[KeyState],
        playstation: bool,
        now: Instant,
        menu: impl FnOnce(u32, Option<panel::Hand>) -> bool,
    ) -> bool {
        let pressed: Vec<KeyState> =
            keys.iter().filter(|k| !scripted.iter().any(|s| s.virtual_key == k.virtual_key)).copied().collect();
        let by_key = held_keys(&pressed);
        let by_pad = pads.iter().flatten().fold(0, |all, pad| all | held_buttons(pad));
        let hand = match (by_key, by_pad) {
            (0, 0) => None,
            (_, 0) => Some(panel::Hand::Keyboard),
            _ if playstation => Some(panel::Hand::PlayStation),
            _ => Some(panel::Hand::Xbox),
        };
        let taken = menu(by_key | by_pad, hand);
        if taken {
            self.keys = pressed.iter().map(|k| k.virtual_key).collect();
            keys.clear();
            for (slot, pad) in pads.iter_mut().enumerate() {
                self.chords[slot] = Chord::default();
                self.pads[slot] = pad.as_ref().map(Held::of).unwrap_or_default();
                if let Some(pad) = pad {
                    *pad = PadState::default();
                }
            }
            return true;
        }
        // (F10 is the menu's always.)
        keys.retain(|k| k.virtual_key != TOGGLE_KEY);
        if !self.keys.is_empty() {
            self.keys.retain(|vk| pressed.iter().any(|k| k.virtual_key == *vk));
            keys.retain(|k| !self.keys.contains(&k.virtual_key));
        }
        for (slot, pad) in pads.iter_mut().enumerate() {
            match pad {
                Some(pad) => {
                    self.pads[slot].filter(pad);
                    self.chords[slot].filter(pad, now);
                }
                None => (self.pads[slot], self.chords[slot]) = Default::default(),
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u8) -> KeyState {
        KeyState { virtual_key: vk, ..Default::default() }
    }

    /// One poll of pad 0 with `buttons` and of `keys`, `ms` after `start`: what the title gets.
    fn poll(p: &mut Panel, start: Instant, ms: u64, buttons: u32, keys: &[u8], menu: impl FnOnce(u32) -> bool) -> (u32, Vec<u8>) {
        let mut pads = [Some(PadState { buttons, left_trigger: 1.0, ..Default::default() }), None, None, None];
        let mut keys: Vec<KeyState> = keys.iter().copied().map(key).collect();
        p.poll(&mut pads, &mut keys, &[], false, start + Duration::from_millis(ms), |held, _| menu(held));
        (pads[0].unwrap().buttons, keys.iter().map(|k| k.virtual_key).collect())
    }

    #[test]
    fn what_shut_the_menu_does_nothing_in_the_game() {
        let (mut p, t) = (Panel::default(), Instant::now());
        assert_eq!(poll(&mut p, t, 0, A, &[0x57], |held| { assert_eq!(held, panel::TURN); false }), (A, vec![0x57]));
        assert_eq!(poll(&mut p, t, 8, B, &[0x57, 0x1B], |held| { assert_eq!(held, panel::CLOSE); true }), (0, vec![]));
        // Shut; B, Escape and W are still down, and A is new.
        assert_eq!(poll(&mut p, t, 16, A | B, &[0x57, 0x1B, 0x44], |_| false), (A, vec![0x44]));
        assert_eq!(poll(&mut p, t, 24, 0, &[0x1B], |_| false), (0, vec![]));
        assert_eq!(poll(&mut p, t, 32, B, &[0x57, 0x1B], |_| false), (B, vec![0x57]));
        // F10 is never the title's.
        assert_eq!(poll(&mut p, t, 40, 0, &[0x79, 0x57], |held| { assert_eq!(held, panel::TOGGLE); false }).1, [0x57]);
    }

    #[test]
    fn a_trigger_held_through_the_menu_is_let_go_first() {
        let mut p = Panel::default();
        let mut trigger = |value: f32, taken: bool| {
            let mut pads = [Some(PadState { right_trigger: value, right_x: value, ..Default::default() }), None, None, None];
            p.poll(&mut pads, &mut Vec::new(), &[], false, Instant::now(), |_, _| taken);
            (pads[0].unwrap().right_trigger, pads[0].unwrap().right_x)
        };
        assert_eq!(trigger(1.0, true), (0.0, 0.0));
        assert_eq!(trigger(1.0, false), (0.0, 0.0));
        assert_eq!(trigger(0.0, false), (0.0, 0.0));
        assert_eq!(trigger(0.9, false), (0.9, 0.9));
    }

    #[test]
    fn view_and_menu_together_reach_the_menu_and_one_alone_the_title() {
        let (mut p, t) = (Panel::default(), Instant::now());
        let shut = |_: u32| false;
        // Held: the title's after the wait, and as long after it is let go: 90 ms of it, as pressed.
        assert_eq!(poll(&mut p, t, 0, MENU, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 60, MENU, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 80, MENU | A, &[], shut).0, MENU | A);
        assert_eq!(poll(&mut p, t, 90, 0, &[], shut).0, MENU);
        assert_eq!(poll(&mut p, t, 169, 0, &[], shut).0, MENU);
        assert_eq!(poll(&mut p, t, 170, 0, &[], shut).0, 0);
        // A short press comes whole, a little late.
        assert_eq!(poll(&mut p, t, 200, VIEW, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 230, 0, &[], shut).0, VIEW);
        assert_eq!(poll(&mut p, t, 300, 0, &[], shut).0, VIEW);
        assert_eq!(poll(&mut p, t, 311, 0, &[], shut).0, 0);
        // Together: neither.
        assert_eq!(poll(&mut p, t, 500, VIEW, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 540, VIEW | MENU, &[], |held| { assert_eq!(held, panel::TOGGLE); true }).0, 0);
        assert_eq!(poll(&mut p, t, 900, VIEW, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 990, VIEW, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 1000, 0, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 1100, VIEW, &[], shut).0, 0);
        assert_eq!(poll(&mut p, t, 1190, VIEW, &[], shut).0, VIEW);
    }

    #[test]
    fn a_scripted_key_is_the_titles_and_the_last_hand_is_told() {
        let mut p = Panel::default();
        let mut keys = vec![key(0x0D)];
        let mut none = [None; PADS];
        p.poll(&mut none, &mut keys, &[key(0x0D)], false, Instant::now(), |held, hand| {
            assert_eq!((held, hand), (0, None));
            false
        });
        assert_eq!(keys.len(), 1);
        let mut pads = [Some(PadState { left_y: 0.9, ..Default::default() }), None, None, None];
        p.poll(&mut pads, &mut Vec::new(), &[], true, Instant::now(), |held, hand| {
            assert_eq!((held, hand), (panel::UP, Some(panel::Hand::PlayStation)));
            false
        });
    }
}
