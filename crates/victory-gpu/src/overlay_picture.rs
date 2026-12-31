//! mac: the menu over the game, as words. How it looks is the bridge's
//! (tools/macos/menu/draw.m, whose first lines say how its lines are
//! written): it draws the menu beside the presents, once for each change of
//! the words or of the window's size, and puts it last over every picture
//! shown, the generated ones too. With no menu a present reads one flag here
//! and one in the bridge, and nothing is added to its commands.
//!
//! After WinMac 9628ba74 (crates/winmac-gpu/src/overlay.rs; GPL-3.0-or-later),
//! which draws its panels on this side.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// What the bridge is to be told: the menu's words, or that there is none.
static NEXT: Mutex<Option<Option<String>>> = Mutex::new(None);
/// The one thing a present reads while nothing changes.
static PENDING: AtomicBool = AtomicBool::new(false);

fn put(menu: Option<String>) {
    let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
    *next = Some(menu);
    PENDING.store(true, Ordering::Release);
}

/// Shows the menu that says `says` from the next present or two on, in place
/// of what it said. From any thread.
pub fn show_menu(says: &str) {
    put(Some(says.to_owned()));
}

/// Shows no menu from the next present on.
pub fn hide_menu() {
    put(None);
}

/// Whether the bridge is to be told something.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn pending() -> bool {
    PENDING.load(Ordering::Acquire)
}

/// What the bridge is to be told, once.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn take() -> Option<Option<String>> {
    let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
    PENDING.store(false, Ordering::Release);
    next.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_word_of_the_menu_is_told_once() {
        // One test owns the statics.
        assert!(!pending() && take().is_none());
        show_menu("P\tone\t1");
        show_menu("P\ttwo\t1");
        assert!(pending());
        assert_eq!(take(), Some(Some("P\ttwo\t1".to_owned())));
        assert!(!pending() && take().is_none());
        show_menu("P\tone\t1");
        hide_menu();
        assert_eq!(take(), Some(None));
    }
}
