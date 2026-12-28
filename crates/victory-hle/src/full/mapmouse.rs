//! What the free mouse asks of the open world map in the native keyboard and
//! mouse mode: a click sets the destination, one of the middle button a
//! marker, a drag with either moves the map, the wheel zooms.
//!
//! [`Gestures`] only tells them apart; the map itself is moved by
//! `crate::mouse::map`, on the title's thread. The right button and the side
//! ones stay the title's keys. As `modules::gameinput_mouse` has it for
//! `VICTORY_MOUSE=direct`, where a click is a pad's button; the clicks after
//! larp-macos (7ee22266, `crates/larp-hle/src/mapmouse.rs`,
//! GPL-3.0-or-later).

use victory_gpu::MousePoll;

use crate::full::input::{BUTTON_LEFT, BUTTON_MIDDLE};
use crate::mouse::map::{Click, NOTCH};

type Point = [f32; 2];

/// The buttons that are the map's while it is open.
pub(super) const BUTTONS: u32 = BUTTON_LEFT | BUTTON_MIDDLE;
/// Closer than this (of the picture) a press is a click.
const CLICK: f32 = 0.004;

/// What the map is to do after one poll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Asked {
    pub point: Option<Point>,
    pub drag: Option<(Point, Point)>,
    /// In 120ths of a notch, up to zoom in.
    pub zoom: i32,
    pub click: Option<(Click, Point)>,
}

/// The mouse on the map since it opened.
#[derive(Debug)]
pub(super) struct Gestures {
    at: Option<Point>,
    /// Buttons since the last poll; those held as the map opened do nothing
    /// until let go.
    buttons: u32,
    ignored: u32,
    /// The button that may drag: which, where it went down, how far the map
    /// has followed.
    grip: Option<(u32, Point, Option<Point>)>,
    scroll: f64,
}

impl Gestures {
    pub(super) fn new(mouse: &MousePoll) -> Self {
        Self {
            at: mouse.cursor.map(|(x, y)| [x, y]),
            buttons: 0,
            ignored: mouse.buttons,
            grip: None,
            scroll: 0.0,
        }
    }

    /// One poll; `notches`: how far a wheel turned, `on_bar`: the mouse is on
    /// the screen's tab bar or side bar, which are not the map.
    pub(super) fn step(&mut self, mouse: &MousePoll, notches: i32, on_bar: bool) -> Asked {
        let mut asked = Asked::default();
        self.ignored &= mouse.buttons;
        let held = mouse.buttons & !self.ignored;
        let new = held & !std::mem::replace(&mut self.buttons, held);
        if let Some((x, y)) = mouse.cursor
            && (self.at != Some([x, y]) || new != 0)
        {
            self.at = Some([x, y]);
            asked.point = self.at;
        }
        let at = self.at.unwrap_or([0.5; 2]);
        if self.grip.is_none()
            && !on_bar
            && mouse.cursor.is_some()
            && let Some(button) = [BUTTON_LEFT, BUTTON_MIDDLE]
                .into_iter()
                .find(|b| new & b != 0)
        {
            self.grip = Some((button, at, None));
        }
        if let Some((button, from, followed)) = &mut self.grip {
            let far = (at[0] - from[0]).hypot(at[1] - from[1]) >= CLICK;
            if held & *button == 0 {
                if followed.is_none() {
                    let click = if *button == BUTTON_LEFT {
                        Click::Waypoint
                    } else {
                        Click::Marker
                    };
                    asked.click = Some((click, *from));
                }
                self.grip = None;
            } else if followed.is_some_and(|f| f != at) || followed.is_none() && far {
                asked.drag = Some((followed.unwrap_or(*from), at));
                *followed = Some(at);
            }
        }
        if on_bar {
            self.scroll = 0.0;
        } else if !mouse.scroll_precise {
            asked.zoom = notches * NOTCH;
        } else if mouse.scroll_y.is_finite() {
            // Two fingers: smooth, ten points a notch.
            self.scroll += mouse.scroll_y * f64::from(NOTCH) / 10.0;
            if self.scroll.abs() >= 20.0 {
                asked.zoom = self.scroll.clamp(-1440.0, 1440.0) as i32;
                self.scroll = 0.0;
            }
        }
        asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(at: Point, buttons: u32) -> MousePoll {
        MousePoll {
            cursor: Some((at[0], at[1])),
            buttons,
            ..MousePoll::default()
        }
    }

    #[test]
    fn a_press_at_rest_is_a_click_and_one_that_moves_a_drag() {
        for (button, click) in [
            (BUTTON_LEFT, Click::Waypoint),
            (BUTTON_MIDDLE, Click::Marker),
        ] {
            let mut g = Gestures::new(&mouse([0.5; 2], 0));
            assert_eq!(g.step(&mouse([0.5; 2], button), 0, false).click, None);
            let up = g.step(&mouse([0.501, 0.5], 0), 0, false);
            assert_eq!((up.click, up.drag), (Some((click, [0.5; 2])), None));

            g.step(&mouse([0.5; 2], button), 0, false);
            let pulled = g.step(&mouse([0.6, 0.5], button), 0, false);
            assert_eq!(pulled.drag, Some(([0.5; 2], [0.6, 0.5])));
            let further = g.step(&mouse([0.7, 0.5], button), 0, false);
            assert_eq!(further.drag, Some(([0.6, 0.5], [0.7, 0.5])));
            assert_eq!(g.step(&mouse([0.7, 0.5], 0), 0, false).click, None);
        }
    }

    /// The press that opened the map is not one on it.
    #[test]
    fn a_button_held_as_the_map_opened_does_nothing() {
        let mut g = Gestures::new(&mouse([0.5; 2], BUTTON_LEFT));
        for (at, buttons) in [
            ([0.5; 2], BUTTON_LEFT),
            ([0.8; 2], BUTTON_LEFT),
            ([0.8; 2], 0),
        ] {
            let asked = g.step(&mouse(at, buttons), 0, false);
            assert_eq!((asked.drag, asked.click), (None, None));
        }
    }

    #[test]
    fn the_bars_are_not_the_map() {
        let mut g = Gestures::new(&mouse([0.1; 2], 0));
        let over = g.step(&mouse([0.1; 2], BUTTON_LEFT), 1, true);
        assert_eq!((over.zoom, over.click), (0, None));
        assert_eq!(g.step(&mouse([0.1; 2], 0), 0, true).click, None);
        assert_eq!(g.step(&mouse([0.5; 2], 0), 1, false).zoom, NOTCH);
    }

    #[test]
    fn two_fingers_zoom_smoothly() {
        let mut g = Gestures::new(&mouse([0.5; 2], 0));
        let scroll = MousePoll {
            scroll_y: 1.0,
            scroll_precise: true,
            ..mouse([0.5; 2], 0)
        };
        // (Its notches are for the menus.)
        assert_eq!(g.step(&scroll, 1, false).zoom, 0);
        assert_eq!(g.step(&scroll, 0, false).zoom, 24);
    }
}
