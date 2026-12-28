//! When the mouse is let go for a menu, and who gets what it does there.
//!
//! In the native keyboard and mouse mode the mouse belongs to the camera
//! until a screen that reads a cursor is up (`crate::full::inputcontexts`
//! knows from the title's own list of input contexts) or the weapon wheel's
//! pointer is on. `modules::gameinput` tells the Metal bridge so at each of
//! its polls ([`crate::full::pointer_wanted`]); the bridge lets the mouse go,
//! draws the arrow and takes the mouse back.
//!
//! This reads and writes nothing of the title. From larp-macos (7ee22266,
//! `crates/larp-hle/src/menucursor.rs`, GPL-3.0-or-later); the mouse handling
//! it belongs to is ported from Darner (GPL-3.0, TrustNo1, release
//! v2026.12.04.01).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;

use victory_gpu::MousePoll;
use victory_loader::hook_set::HookSet;

use crate::full::core::ui;
use crate::full::mapmouse::{self, Gestures};
use crate::full::{Image, Part, inputcontexts, menupointer, pads};
use crate::mouse::map;

/// The cursor's context goes away for a few frames when a menu changes its
/// page; the mouse stays let go for this long after it.
const KEEP_FREE_MS: u64 = 300;

/// The mouse in the title's menus: this module, and the pointer's hooks.
pub(crate) const PART: Part = Part {
    name: "mouse in the menus",
    plan,
    placed,
};

fn plan(image: &Image, set: &mut HookSet) -> Result<(), String> {
    map::expect_clicks(image.base, set);
    menupointer::plan(image, set)
}

fn placed(image: &Image) {
    menupointer::placed(image);
    let _ = ui::CURSOR.set(ui::Cursor {
        poll,
        wheel_owns_buttons: menupointer::wheel_owns_buttons,
        left_press: menupointer::left_press,
        free_reason,
    });
}

/// Whether the mouse is still let go `now` for a context last seen at `last`
/// (both in ms, 0: never seen).
fn still_free(last: u64, now: u64) -> bool {
    last != 0 && now.saturating_sub(last) < KEEP_FREE_MS
}

/// Milliseconds since the first call, never 0.
fn now_ms() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_millis() as u64 + 1
}

/// A menu that reads the mouse is on, or was a moment ago: changing its page
/// takes the context away for a few frames. Takes no lock.
pub(crate) fn in_a_menu() -> bool {
    static LAST_SEEN_MS: AtomicU64 = AtomicU64::new(0);
    if inputcontexts::cursor_context_active() {
        LAST_SEEN_MS.store(now_ms(), Ordering::Relaxed);
        return true;
    }
    still_free(LAST_SEEN_MS.load(Ordering::Relaxed), now_ms())
}

/// Why the mouse is to be let go now, if it is. Takes no lock.
fn free_reason() -> Option<&'static str> {
    if menupointer::wheel_cursor_on() {
        return Some("the weapon wheel");
    }
    in_a_menu().then_some("a menu")
}

/// The mouse on the open map; `None` while there is none.
static MAP: Mutex<Option<Gestures>> = Mutex::new(None);

/// One poll of the bridge (`None`: the mouse is the system's), and the
/// notches the wheel turned. What of it is not the title's.
fn poll(mouse: Option<&MousePoll>, notches: i32) -> ui::Taken {
    let mut gestures = MAP.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mouse) = mouse else {
        *gestures = None;
        map::forget();
        menupointer::away();
        return ui::Taken::default();
    };
    let at = mouse.cursor.map(|(x, y)| [x, y]);
    let on_map = !mouse.captured && map::open();
    if on_map {
        // (Not the title's own word on the device in use: it hears nothing of
        // a mouse on the map.)
        if pads::recent() {
            map::leave_to_pad();
        }
        if let Some(gestures) = &mut *gestures {
            let on_bar = at.is_some_and(menupointer::map_ui_at);
            let asked = gestures.step(mouse, notches, on_bar);
            if let Some(at) = asked.point {
                map::point(at);
            }
            if let Some((from, to)) = asked.drag {
                map::drag(from, to);
            }
            if asked.zoom != 0 {
                map::wheel(asked.zoom);
            }
            if let Some((what, at)) = asked.click {
                map::click(what, at);
            }
        } else {
            *gestures = Some(Gestures::new(mouse));
        }
    } else {
        *gestures = None;
        map::forget();
    }
    drop(gestures);
    let wheel = menupointer::poll(at, mouse.captured, mouse.buttons, notches, on_map);
    ui::Taken {
        buttons: if on_map { mapmouse::BUTTONS } else { 0 },
        wheel: wheel || on_map,
        place: on_map,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mouse_stays_free_while_a_menu_changes_its_page() {
        assert!(!still_free(0, 10), "no menu seen yet");
        assert!(still_free(1000, 1000));
        assert!(still_free(1000, 1299));
        assert!(!still_free(1000, 1300));
        assert!(still_free(1000, 999), "another thread's newer time");
    }

    #[test]
    fn without_a_menu_the_mouse_is_the_games() {
        assert_eq!(free_reason(), None);
        let mouse = MousePoll {
            captured: true,
            buttons: 1,
            ..MousePoll::default()
        };
        assert_eq!(poll(Some(&mouse), 1), ui::Taken::default());
        assert_eq!(poll(None, 0), ui::Taken::default());
    }
}
