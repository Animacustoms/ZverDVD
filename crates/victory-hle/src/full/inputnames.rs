//! Names for the values the title's input mapper reads a source by, for the
//! list of keys and the logs: the keyboard's are Windows' virtual keys
//! (`KEY_W`), then the mouse, the pointer and the pad (`MOUSE_LEFT`,
//! `CURSOR_X`, `PAD_L1`). Only what the code and a list of keys use; any other
//! value is shown in hex.
//!
//! The keys' values: Microsoft's "Virtual-Key Codes"
//! (learn.microsoft.com/windows/win32/inputdev/virtual-key-codes), by way of
//! `windows-sys`. The spelling of the names is the one larp-macos' lists have
//! (`crates/larp-hle/src/inputnames.rs`, GPL-3.0-or-later).

use std::sync::LazyLock;

use windows_sys::Win32::UI::Input::KeyboardAndMouse as vk;

/// The keys that are no letter, digit, function or number pad digit key.
const KEYS: [(u16, &str); 43] = [
    (vk::VK_BACK, "BACK"),
    (vk::VK_TAB, "TAB"),
    (vk::VK_RETURN, "RETURN"),
    (vk::VK_CAPITAL, "CAPITAL"),
    (vk::VK_ESCAPE, "ESCAPE"),
    (vk::VK_SPACE, "SPACE"),
    (vk::VK_PRIOR, "PAGEUP"),
    (vk::VK_NEXT, "PAGEDOWN"),
    (vk::VK_END, "END"),
    (vk::VK_HOME, "HOME"),
    (vk::VK_LEFT, "LEFT"),
    (vk::VK_UP, "UP"),
    (vk::VK_RIGHT, "RIGHT"),
    (vk::VK_DOWN, "DOWN"),
    (vk::VK_INSERT, "INSERT"),
    (vk::VK_DELETE, "DELETE"),
    (vk::VK_MULTIPLY, "MULTIPLY"),
    (vk::VK_ADD, "ADD"),
    (vk::VK_SUBTRACT, "SUBTRACT"),
    (vk::VK_DECIMAL, "DECIMAL"),
    (vk::VK_DIVIDE, "DIVIDE"),
    (vk::VK_LSHIFT, "LSHIFT"),
    (vk::VK_RSHIFT, "RSHIFT"),
    (vk::VK_LCONTROL, "LCONTROL"),
    (vk::VK_RCONTROL, "RCONTROL"),
    (vk::VK_LMENU, "LMENU"),
    (vk::VK_RMENU, "RMENU"),
    (vk::VK_OEM_1, "SEMICOLON"),
    (vk::VK_OEM_PLUS, "EQUALS"),
    (vk::VK_OEM_COMMA, "COMMA"),
    (vk::VK_OEM_MINUS, "MINUS"),
    (vk::VK_OEM_PERIOD, "PERIOD"),
    (vk::VK_OEM_2, "SLASH"),
    (vk::VK_OEM_3, "GRAVE"),
    (vk::VK_OEM_4, "LBRACKET"),
    (vk::VK_OEM_5, "BACKSLASH"),
    (vk::VK_OEM_6, "RBRACKET"),
    (vk::VK_OEM_7, "APOSTROPHE"),
    (vk::VK_OEM_102, "OEM_102"),
    (vk::VK_SNAPSHOT, "SNAPSHOT"),
    (vk::VK_SCROLL, "SCROLL"),
    (vk::VK_PAUSE, "PAUSE"),
    // Windows has no key of its own for the number pad's Enter; the title does.
    (0xfd, "NUMPADENTER"),
];

/// The title's own sources: a first value and the names from it on.
const SOURCES: [(u32, &str, &[&str]); 3] = [
    (
        0x1000,
        "MOUSE",
        &[
            "LEFT",
            "RIGHT",
            "MIDDLE",
            "EXTRABTN1",
            "EXTRABTN2",
            "EXTRABTN3",
            "EXTRABTN4",
            "EXTRABTN5",
            "WHEEL_UP",
            "WHEEL_DOWN",
            "X",
            "Y",
        ],
    ),
    (0x2000, "CURSOR", &["X", "Y"]),
    (
        0x3000,
        "PAD",
        &[
            "LUP", "LRIGHT", "LDOWN", "LLEFT", "RUP", "RRIGHT", "RDOWN", "RLEFT", "L1", "L2", "L3",
            "R1", "R2", "R3", "SELECT", "START", "LX", "LY", "RX", "RY",
        ],
    ),
];

static NAMES: LazyLock<Vec<(u32, String)>> = LazyLock::new(|| {
    let key = |value: u32, name: String| (value, format!("KEY_{name}"));
    let run = |first: u16, count: u32| (0..count).map(move |i| (u32::from(first) + i, i));
    let mut names: Vec<(u32, String)> = Vec::new();
    names.extend(KEYS.iter().map(|&(v, n)| key(v.into(), n.to_owned())));
    names.extend(run(vk::VK_0, 10).map(|(v, i)| key(v, i.to_string())));
    let letter = |i: u32| char::from(b'A' + i as u8).to_string();
    names.extend(run(vk::VK_A, 26).map(|(v, i)| key(v, letter(i))));
    names.extend(run(vk::VK_F1, 12).map(|(v, i)| key(v, format!("F{}", i + 1))));
    names.extend(run(vk::VK_NUMPAD0, 10).map(|(v, i)| key(v, format!("NUMPAD{i}"))));
    for (first, kind, of) in SOURCES {
        names.extend((first..).zip(of).map(|(v, n)| (v, format!("{kind}_{n}"))));
    }
    names
});

/// The source's name (`KEY_W`, `MOUSE_LEFT`, `PAD_RDOWN`).
pub fn param_name(param: u32) -> Option<&'static str> {
    let of = NAMES.iter().find(|(value, _)| *value == param);
    of.map(|(_, name)| name.as_str())
}

/// The source's name, else its value in hex.
pub fn param_label(param: u32) -> String {
    param_name(param).map_or_else(|| format!("{param:#x}"), str::to_owned)
}

/// The source named `name`.
pub fn param_by_name(name: &str) -> Option<u32> {
    let of = NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name));
    of.map(|&(value, _)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_parse_to_the_virtual_keys_and_sources() {
        for (name, value) in [
            ("KEY_W", 0x57),
            ("key_escape", 0x1b),
            ("KEY_9", 0x39),
            ("KEY_F12", 0x7b),
            ("KEY_NUMPAD9", 0x69),
            ("KEY_PAGEUP", 0x21),
            ("MOUSE_LEFT", 0x1000),
            ("MOUSE_WHEEL_DOWN", 0x1009),
            ("MOUSE_X", 0x100a),
            ("CURSOR_X", 0x2000),
            ("PAD_RDOWN", 0x3006),
            ("PAD_L1", 0x3008),
            ("PAD_LY", 0x3011),
        ] {
            assert_eq!(param_by_name(name), Some(value), "{name}");
        }
        assert_eq!(param_by_name("KEY_NOT_A_KEY"), None);
    }

    #[test]
    fn a_source_without_a_name_is_shown_in_hex() {
        assert_eq!(param_label(0x57), "KEY_W");
        assert_eq!(param_label(0x0e), "0xe");
        assert_eq!(param_name(0x0e), None);
    }

    /// One name to a value and one value to a name.
    #[test]
    fn every_name_is_there_once() {
        for (value, name) in NAMES.iter() {
            assert_eq!(param_by_name(name), Some(*value), "{name}");
            assert_eq!(param_name(*value), Some(name.as_str()), "{value:#x}");
        }
    }

    /// The player's list names no key that is missing here.
    #[test]
    fn the_sample_list_has_only_known_keys() {
        let Some(sample) = crate::full::sample::sample() else {
            eprintln!("SKIPPED: VICTORY_TEST_KEY_TABLES is not set");
            return;
        };
        for line in sample.keys.lines().filter(|l| !l.starts_with('#')) {
            for key in line.split('\t').skip(2).take(2).filter(|k| !k.is_empty()) {
                assert!(param_by_name(key).is_some(), "{key}");
            }
        }
    }
}
