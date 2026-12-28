//! The places of build 1.0.2.1 the menu pointer relies on (offsets in the
//! image): functions it calls, by the hash of their first bytes, vtables, and
//! where the title keeps its own ids. No byte and no id of the title's is
//! here; the ids are read from the image ([`super::title::Ui::id`]).
//!
//! From larp-macos (7ee22266, `crates/larp-hle/src/menupointer/title.rs`,
//! GPL-3.0-or-later).

use victory_loader::hook_set::{Hashed, HookSet};

pub(super) const FOCUS_NEAREST: usize = 0x0232_ed00;
pub(super) const FOCUS_SYNC: usize = 0x057c_eda0;
pub(super) const DROP_BRANCH: usize = 0x0232_e8a0;
pub(super) const FOCUSED_WIDGET: usize = 0x0232_f110;
pub(super) const FOCUS_SET: usize = 0x0230_b6e0;
pub(super) const NAV_OWNER: usize = 0x0160_1b90;
pub(super) const NAV_STEP: usize = 0x0232_fe90;
pub(super) const ITEM_UNFOCUSED: usize = 0x0230_b540;
pub(super) const ITEM_FOCUSED: usize = 0x0230_b790;
pub(super) const ITEM_KEEPS_FOCUS: usize = 0x0230_b170;
pub(super) const SET_HOVERED: usize = 0x02a2_fb80;
pub(super) const WIDGET_RECT: usize = 0x0108_abf0;
pub(super) const WIDGET_CHILDREN: usize = 0x02a2_95e0;
pub(super) const ITEM_FOCUSABLE: usize = 0x00c8_0b90;
pub(super) const NAV_FOCUSABLE: usize = 0x0232_f250;
pub(super) const FUNCTOR_MANAGER: usize = 0x022e_66b0;
pub(super) const EMPTY_FUNCTION: usize = 0x0000_4380;
pub(super) const AS_WIDGET: usize = 0x0535_9d40;
pub(super) const ACTIVATE: usize = 0x0232_cc00;
pub(super) const RANGED_SET: usize = 0x0233_6600;
pub(super) const ADJUST_TYPE: usize = 0x0233_3060;
pub(super) const TAB_APPLY: usize = 0x0232_be50;
pub(super) const TAB_PREV: usize = 0x0232_be00;
pub(super) const TAB_NEXT: usize = 0x0232_bdb0;
pub(super) const HEADER_SELECT: usize = 0x02a2_eb70;
pub(super) const HEADER_NEXT: usize = 0x02a2_ea40;
pub(super) const HEADER_PREV: usize = 0x02a2_ead0;

/// The handlers (vtable slot 21) that take a message of ours: selectable,
/// hotkey, tab, adjustable, scrolled panel, the tab bar's input object.
pub(super) const SELECTABLE_HANDLER: usize = 0x0232_c680;
pub(super) const HOTKEY_HANDLER: usize = 0x0233_1730;
pub(super) const TAB_HANDLER: usize = 0x0232_9b40;
pub(super) const ADJUSTABLE_HANDLER: usize = 0x0233_2a60;
pub(super) const PANEL_HANDLER: usize = 0x0232_d0d0;
pub(super) const BAR_HANDLER: usize = 0x02a2_6ce0;
pub(super) const HANDLER_SLOT: usize = 21;

/// Its slots are noted by [`super::plan`].
pub(super) const NAV_CLASS: usize = 0x061b_9f10;
pub(super) const MAP_CURSOR_VTABLE: usize = 0x061b_ae50;
pub(super) const HOTKEY_VTABLE: usize = 0x061b_ea00;
pub(super) const CONTROL_VTABLE: usize = 0x061b_a3e0;
pub(super) const PANEL_VTABLE: usize = 0x061b_ebd0;
pub(super) const BAR_INPUT_VTABLE: usize = 0x0631_4fe0;
pub(super) const CONTEXT_VTABLE: usize = 0x0619_e180;
pub(super) const RADIAL_VTABLE: usize = 0x0631_0820;
pub(super) const SECTOR_VTABLE: usize = 0x0631_6b60;
pub(super) const STEP_VTABLE: usize = 0x0631_79f0;
pub(super) const ANALOG_VTABLE: usize = 0x0631_8b90;

/// Vtable slots that must hold these functions: (vtable, slot, function).
const SLOTS: &[(&str, usize, usize, usize)] = &[
    ("navigation", NAV_CLASS, 0, 0x0232_f510),
    ("navigation", NAV_CLASS, 1, 0x0232_f590),
    ("navigation", NAV_CLASS, 2, 0x0232_e340),
    ("hotkey", HOTKEY_VTABLE, 0, 0x0232_cec0),
    ("hotkey", HOTKEY_VTABLE, 1, 0x022f_9850),
    ("hotkey", HOTKEY_VTABLE, 2, 0x0067_f210),
    ("scrolled panel", PANEL_VTABLE, HANDLER_SLOT, PANEL_HANDLER),
    (
        "tab bar's input",
        BAR_INPUT_VTABLE,
        HANDLER_SLOT,
        BAR_HANDLER,
    ),
    ("input context", CONTEXT_VTABLE, 4, 0x0583_f9b0),
    ("wheel panel", RADIAL_VTABLE, 98, 0x02a4_2ca0),
    ("step message", STEP_VTABLE, 0, 0x02a5_43b0),
    ("step message", STEP_VTABLE, 1, 0x02a5_43f0),
    ("stick message", ANALOG_VTABLE, 0, 0x02a4_f3b0),
    ("stick message", ANALOG_VTABLE, 1, 0x02a4_f3f0),
];

/// Where the title keeps an id of its own: a class' or a message's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct IdAt(pub usize);

pub(super) const FOCUS_CLASS: IdAt = IdAt(0x0685_aaa0);
pub(super) const SELECTABLE_CLASS: IdAt = IdAt(0x0686_8c70);
pub(super) const TAB_CLASS: IdAt = IdAt(0x0686_9000);
pub(super) const RANGED_CLASS: IdAt = IdAt(0x0686_7658);
pub(super) const CONTROL_CLASS: IdAt = IdAt(0x0686_8fb8);
pub(super) const ADJUSTABLE_CLASS: IdAt = IdAt(0x0686_7ff0);
pub(super) const HEADER_CLASS: IdAt = IdAt(0x0697_5dc8);
pub(super) const HEADER_TAB_CLASS: IdAt = IdAt(0x0697_5b80);

/// Messages: the pad's A, "reset this option", the D-pad right on the map,
/// back out of the map's index, the right stick over a panel, a tab bar's
/// step.
pub(super) const ACCEPT: IdAt = IdAt(0x0696_97a0);
pub(super) const RESET_ONE: IdAt = IdAt(0x0696_9860);
pub(super) const MENU_OPTION: IdAt = IdAt(0x0696_98a0);
pub(super) const PRE_ACCEPT: IdAt = IdAt(0x0696_9780);
pub(super) const PANEL_STICK: IdAt = IdAt(0x0696_9c58);
pub(super) const BAR_STEP: IdAt = IdAt(0x0696_9bb8);
/// The messages of the weapon wheel's "use" prompt and of the way out of
/// changing a weapon.
pub(super) const USE: IdAt = IdAt(0x0684_b4f0);
pub(super) const LEAVE_CHANGE: IdAt = IdAt(0x0684_b6f0);
/// Those of the title's own step and stick, which only the functions we call
/// ask for.
const STEP: IdAt = IdAt(0x0696_9c18);
const STICK: IdAt = IdAt(0x0696_9c78);

/// The ids whose value the image holds from the start.
const IDS: &[(&str, IdAt, Hashed)] = &[
    (
        "tab bar class",
        HEADER_CLASS,
        Hashed::new(4, "01be3e6a80884289"),
    ),
    (
        "tab class",
        HEADER_TAB_CLASS,
        Hashed::new(4, "9c72e50943b5e898"),
    ),
    ("accept message", ACCEPT, Hashed::new(4, "b8972a11762d31ae")),
    (
        "reset message",
        RESET_ONE,
        Hashed::new(4, "75373df4b9e17439"),
    ),
    (
        "option message",
        MENU_OPTION,
        Hashed::new(4, "671e59f24fa369eb"),
    ),
    (
        "back message",
        PRE_ACCEPT,
        Hashed::new(4, "79b70a8d5cb9c828"),
    ),
    (
        "panel message",
        PANEL_STICK,
        Hashed::new(4, "95860abb5e4eff90"),
    ),
    (
        "tab bar message",
        BAR_STEP,
        Hashed::new(4, "80b9b6c1da297b85"),
    ),
    ("step message", STEP, Hashed::new(4, "24a371c0d4b63967")),
    ("stick message", STICK, Hashed::new(4, "a6edfe23b74200ef")),
    ("use message", USE, Hashed::new(4, "09492786d9815c86")),
    (
        "leave message",
        LEAVE_CHANGE,
        Hashed::new(4, "5a9eab573f02673e"),
    ),
];

/// A function of the title's the pointer relies on.
type Known = (&'static str, usize, Hashed);

#[rustfmt::skip] // A table.
const CODE: &[Known] = &[
    ("focus nearest", FOCUS_NEAREST, Hashed::new(19, "fbc8468c1bb688aa")),
    ("focus sync", FOCUS_SYNC, Hashed::new(16, "3bea5df22a223ff7")),
    ("branch loses focus", DROP_BRANCH, Hashed::new(13, "1774d55603e5e339")),
    ("focused widget", FOCUSED_WIDGET, Hashed::new(13, "1774d55603e5e339")),
    ("focus set", FOCUS_SET, Hashed::new(14, "005139fa8805e82c")),
    ("navigation's owner", NAV_OWNER, Hashed::new(12, "4b4fbeb1d584f534")),
    ("step", NAV_STEP, Hashed::new(24, "e03606618f98cc74")),
    // The step compares its message's id and reads the direction at +0x10 and +0x11.
    ("step's message id", 0x0232_feef, Hashed::new(5, "893f9b77be78d172")),
    ("step's direction", 0x0232_ff3e, Hashed::new(9, "7663c1bd4e28bf38")),
    // The step with a stick message goes on only while the navigation is ready.
    ("step's stick gate", 0x0232_ffa0, Hashed::new(9, "26a01845b1fa7b29")),
    ("wheel's pick", 0x02a4_2ca0, Hashed::new(12, "40ce05de5a20fe76")),
    ("item loses focus", ITEM_UNFOCUSED, Hashed::new(12, "c59e61c4cb97ac7a")),
    ("item gets focus", ITEM_FOCUSED, Hashed::new(11, "586eacdbdbc264c2")),
    ("item keeps focus", ITEM_KEEPS_FOCUS, Hashed::new(11, "ec786e83c65d0f80")),
    ("set hovered", SET_HOVERED, Hashed::new(12, "dc71a126382f724a")),
    ("widget rect", WIDGET_RECT, Hashed::new(14, "291a63f2afa70c0d")),
    ("widget children", WIDGET_CHILDREN, Hashed::new(13, "bb096a76eb179899")),
    ("item focusable", ITEM_FOCUSABLE, Hashed::new(15, "a911c22bab95d6d7")),
    ("navigation focusable", NAV_FOCUSABLE, Hashed::new(14, "4488a4f724e16a48")),
    ("functor manager", FUNCTOR_MANAGER, Hashed::new(9, "2a7264dc80ff47ff")),
    ("empty function", EMPTY_FUNCTION, Hashed::new(1, "189a74b37b4c29fe")),
    ("as widget", AS_WIDGET, Hashed::new(25, "4a90879408131aa3")),
    ("behaviour lookup", 0x00c8_0c30, Hashed::new(9, "d0108e45606229da")),
    ("activate", ACTIVATE, Hashed::new(12, "261135a8c0f47024")),
    ("range set", RANGED_SET, Hashed::new(12, "029d8a5670d092d9")),
    ("adjust message", ADJUST_TYPE, Hashed::new(10, "abb86f2158583fe9")),
    ("tab apply", TAB_APPLY, Hashed::new(12, "a953b230dda74b8c")),
    ("tab before", TAB_PREV, Hashed::new(12, "5f62cc825c579709")),
    ("tab after", TAB_NEXT, Hashed::new(12, "289f670bedf621ce")),
    ("tab bar select", HEADER_SELECT, Hashed::new(19, "c397528cb93e9b12")),
    ("tab bar after", HEADER_NEXT, Hashed::new(15, "048524257af1ac3b")),
    ("tab bar before", HEADER_PREV, Hashed::new(15, "86a93712d737c1d3")),
    ("selectable's handler", SELECTABLE_HANDLER, Hashed::new(8, "76d1e71ce9e45ded")),
    ("hotkey's handler", HOTKEY_HANDLER, Hashed::new(8, "4d7656420b51c866")),
    ("tab's handler", TAB_HANDLER, Hashed::new(8, "4d7656420b51c866")),
    ("adjustable's handler", ADJUSTABLE_HANDLER, Hashed::new(8, "94eb525c34a4d456")),
    ("panel's handler", PANEL_HANDLER, Hashed::new(16, "a8c9c45576a659b0")),
    ("panel's speed", 0x0232_d1c0, Hashed::new(16, "bc1eafda54a1e070")),
    ("tab bar's handler", BAR_HANDLER, Hashed::new(15, "805566921b36dc06")),
    // The getters of the ids above: which place each of them reads.
    ("focus class", 0x00c8_0c20, Hashed::new(9, "b99a4aa05d3d1070")),
    ("selectable class", 0x0232_ccd0, Hashed::new(9, "f3c186df107d3e4e")),
    ("tab class getter", 0x0232_a000, Hashed::new(9, "db09e57a9d986146")),
    ("range class", 0x0233_67c0, Hashed::new(9, "d4dba716958ca493")),
    ("tab control class", 0x0232_c380, Hashed::new(9, "f669876a8beb7224")),
    ("adjustable class", 0x0233_30c0, Hashed::new(9, "02afa2579efecdd2")),
    ("widget class", 0x0066_a3d0, Hashed::new(9, "74a6a108a9e676c3")),
    ("tab bar class getter", 0x02a2_fd10, Hashed::new(9, "2227666308a23327")),
    ("tab bar's tab class getter", 0x02a2_c1c0, Hashed::new(9, "41e3e7f63a752b3e")),
    ("accept getter", 0x02a5_06f0, Hashed::new(9, "b508c3aa4ba2728c")),
    ("panel message getter", 0x02a4_f500, Hashed::new(9, "ac5d3d78495a6864")),
];

/// The widget class' own class test (its shape is checked, not its bytes).
pub(super) const WIDGET_ISA: usize = 0x02a2_c600;

/// The two shapes of the title's class test (vtable slot 3) up to its first
/// call: it reads its class' id with a getter, compares, and else asks the
/// parent class. A call has no other effect.
pub(super) const ISA_SHAPES: [Hashed; 2] = [
    Hashed::new(18, "5fdd181390902e3a"),
    Hashed::new(22, "0b502d3b92e8f4bf"),
];

/// Names every byte the pointer relies on.
pub(super) fn expect(base: usize, set: &mut HookSet) {
    for &(what, at, code) in CODE {
        set.expect(what, at, code);
    }
    for &(what, IdAt(at), value) in IDS {
        set.expect(what, at, value);
    }
    for &(what, vtable, slot, function) in SLOTS {
        set.expect(
            what,
            vtable + slot * 8,
            &((base + function) as u64).to_le_bytes(),
        );
    }
    for IdAt(class) in [
        FOCUS_CLASS,
        SELECTABLE_CLASS,
        TAB_CLASS,
        RANGED_CLASS,
        CONTROL_CLASS,
        ADJUSTABLE_CLASS,
    ] {
        set.within("class id", class, 4);
    }
    set.within("widget class test", WIDGET_ISA, 0x40);
}

/// The vtables of a copy of the title, as the loader leaves them.
#[cfg(test)]
pub(super) fn put_slots(title: &crate::full::testtitle::Title) {
    for &(_, vtable, slot, function) in SLOTS {
        title.put(vtable + slot * 8, title.base + function);
    }
}
