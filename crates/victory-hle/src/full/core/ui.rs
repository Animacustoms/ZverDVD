//! What the input core asks of the parts that draw or drive the title's
//! screens (menus, key page, prompts). Each of them registers its functions
//! once, when its hooks are in ([`super::Part::placed`]); until then the core gets the
//! answer of a title without that part. The core never depends on them.
//!
//! From larp-macos (`crates/larp-hle/src/nativekbm/ui.rs`, GPL-3.0-or-later).

use std::sync::OnceLock;

/// `(the record is on, its source and value)` of one action.
pub(crate) type ReelAction = Option<(bool, Option<(u32, f32)>)>;

/// The key table's way into the title's mapper.
pub(crate) struct Mappings {
    /// The key table changed and is to be compiled into the mapper.
    pub recompile_pending: fn() -> bool,
    /// Compiles it: at the start of the mapper's update, under its lock.
    pub recompile_at_update_start: fn() -> bool,
    /// The mapper's update after that compile is done.
    pub after_update_rebuild: fn(),
    /// The reel's five actions as the title reads them now.
    pub reel_readback: fn() -> Option<[ReelAction; 5]>,
}

/// Whose a press of the left button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeftPress {
    Titles,
    /// The menus' pointer has yet to say whether it clicked something.
    Undecided,
    /// It did: the title hears nothing of the button until it is up.
    Pointers,
}

/// What of one poll of the mouse is not the title's keys'.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Taken {
    /// These buttons, each until it is up.
    pub buttons: u32,
    /// The notches; the pointer hands back what it cannot use
    /// (`crate::full::input::add_notches`).
    pub wheel: bool,
    /// Where the mouse is: on the open map, whose pointer is moved directly.
    pub place: bool,
}

/// The mouse in the title's menus.
pub(crate) struct Cursor {
    /// One poll of the Metal bridge (`None`: the mouse is the system's now),
    /// and the notches its wheel turned, up as positive.
    pub poll: fn(Option<&victory_gpu::MousePoll>, i32) -> Taken,
    /// The open weapon wheel's pointer owns the mouse buttons; any of them is
    /// down now or not.
    pub wheel_owns_buttons: fn(bool) -> bool,
    /// Whose the left button's last press is, asked once per update of the
    /// device.
    pub left_press: fn() -> LeftPress,
    /// Why the mouse is let go now (a menu that reads it), if it is.
    pub free_reason: fn() -> Option<&'static str>,
}

/// The page where the player sets the keys.
pub(crate) struct KeyPage {
    /// The page has the keys now: the title must get no input.
    pub capturing: fn() -> bool,
}

/// The prompts on the screen.
pub(crate) struct Prompts {
    /// The action of an interaction option on Esc the title tests now.
    pub esc_option_now: fn() -> Option<u32>,
    /// The title tested this action's option within so many frames.
    pub option_tested_within: fn(u32, u64) -> bool,
    /// The reel's own prompt icon can be drawn, so its mouse circle is shown.
    pub reel_icon_ready: fn() -> bool,
    /// The prompts show the keyboard now.
    pub keyboard_shown: fn() -> bool,
    /// Other keys are in the mapper: the icons are to be looked up again.
    pub keys_changed: fn(),
}

pub(crate) static MAPPINGS: OnceLock<Mappings> = OnceLock::new();
pub(crate) static CURSOR: OnceLock<Cursor> = OnceLock::new();
pub(crate) static KEY_PAGE: OnceLock<KeyPage> = OnceLock::new();
pub(crate) static PROMPTS: OnceLock<Prompts> = OnceLock::new();

pub(crate) fn free_reason() -> Option<&'static str> {
    CURSOR.get().and_then(|c| (c.free_reason)())
}

pub(crate) fn poll(mouse: Option<&victory_gpu::MousePoll>, notches: i32) -> Taken {
    CURSOR
        .get()
        .map_or_else(Taken::default, |c| (c.poll)(mouse, notches))
}

pub(crate) fn wheel_owns_buttons(down: bool) -> bool {
    CURSOR.get().is_some_and(|c| (c.wheel_owns_buttons)(down))
}

pub(crate) fn left_press() -> LeftPress {
    CURSOR.get().map_or(LeftPress::Titles, |c| (c.left_press)())
}

/// The key page waits for a key: the title gets no key, button or notch.
pub(crate) fn key_page_captures() -> bool {
    KEY_PAGE.get().is_some_and(|k| (k.capturing)())
}

pub(crate) fn esc_option_now() -> Option<u32> {
    PROMPTS.get().and_then(|p| (p.esc_option_now)())
}

pub(crate) fn option_tested_within(action: u32, frames: u64) -> bool {
    PROMPTS
        .get()
        .is_some_and(|p| (p.option_tested_within)(action, frames))
}

pub(crate) fn recompile_pending() -> bool {
    MAPPINGS.get().is_some_and(|m| (m.recompile_pending)())
}

pub(crate) fn recompile_at_update_start() -> bool {
    MAPPINGS
        .get()
        .is_some_and(|m| (m.recompile_at_update_start)())
}

pub(crate) fn after_update_rebuild() {
    if let Some(m) = MAPPINGS.get() {
        (m.after_update_rebuild)();
    }
}

pub(crate) fn reel_readback() -> Option<[ReelAction; 5]> {
    MAPPINGS.get().and_then(|m| (m.reel_readback)())
}

/// The mapper has other keys now (`crate::full::keymap::note_in_mapper`).
pub(crate) fn keys_changed() {
    if let Some(p) = PROMPTS.get() {
        (p.keys_changed)();
    }
}

/// The reel's prompt can show the mouse's circle.
pub(crate) fn reel_icon_ready() -> bool {
    PROMPTS.get().is_some_and(|p| (p.reel_icon_ready)())
}

/// The prompts show the keyboard now; without a prompts part, whether the
/// keyboard was used last.
pub(crate) fn keyboard_shown() -> bool {
    PROMPTS
        .get()
        .map_or_else(super::keyboard_mouse_in_use, |p| (p.keyboard_shown)())
}
