//! macOS port: a key of its own for the frame-rate counter, F9 (fn+F9 on a
//! Mac's keyboard), while the title runs and with no menu (DeniShatalov,
//! issue #22). `VICTORY_COUNTER_KEY=F7`, `F8`, `F11` or `F12` is another one,
//! `0` none. The title's keymap has F1 to F6, and F10 is the menu's. A child
//! of `gameinput`, whose poll of the keyboard gives the keys held; the title
//! never gets this one. The counter begins as `VICTORY_METAL_FPS_OVERLAY`
//! says, or as it was left: the key is the menu's row by another way
//! (`crate::settings::turn_counter`).

/// The key `value` (`VICTORY_COUNTER_KEY`) names; the second is whether it was
/// understood.
fn key_of(value: Option<&str>) -> (Option<u8>, bool) {
    const F9: u8 = 0x78;
    match value.map(str::trim) {
        None | Some("") => (Some(F9), true),
        Some("0") => (None, true),
        Some(v) => match v.to_ascii_uppercase().strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
            Some(n @ (7..=9 | 11 | 12)) => (Some(0x6F + n), true),
            _ => (Some(F9), false),
        },
    }
}

/// The key, read once.
#[cfg(windows)]
pub(super) fn key() -> Option<u8> {
    static KEY: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    *KEY.get_or_init(|| {
        let value = std::env::var("VICTORY_COUNTER_KEY").ok();
        let (key, known) = key_of(value.as_deref());
        if !known {
            tracing::warn!(?value, "VICTORY_COUNTER_KEY is F7, F8, F9, F11, F12 or 0: the counter's key is F9");
        }
        key
    })
}

/// Whether the key was down at the last poll.
#[derive(Debug, Default)]
pub(super) struct Counter {
    down: bool,
}

impl Counter {
    /// Takes `key` out of what is `held` (nothing without the window's
    /// focus) and says whether it was pressed since the last poll.
    pub(super) fn pressed(&mut self, key: Option<u8>, held: &mut Vec<u8>) -> bool {
        let Some(key) = key else { return false };
        let before = held.len();
        held.retain(|&vk| vk != key);
        let down = held.len() != before;
        std::mem::replace(&mut self.down, down) != down && down
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_f9_unless_another_free_one_is_named() {
        assert_eq!([None, Some(""), Some("F9"), Some(" f9 ")].map(key_of), [(Some(0x78), true); 4]);
        assert_eq!(["F7", "F8", "F11", "F12"].map(|v| key_of(Some(v)).0), [Some(0x76), Some(0x77), Some(0x7A), Some(0x7B)]);
        assert_eq!(key_of(Some("0")), (None, true));
        for bad in ["F10", "F1", "F13", "F", "9", "Enter", "F300"] {
            assert_eq!(key_of(Some(bad)), (Some(0x78), false), "{bad}");
        }
    }

    #[test]
    fn a_press_counts_once_and_the_title_never_gets_the_key() {
        let mut counter = Counter::default();
        let mut poll = |held: &[u8], key| {
            let mut held = held.to_vec();
            let pressed = counter.pressed(key, &mut held);
            (pressed, held)
        };
        const F9: Option<u8> = Some(0x78);
        assert_eq!(poll(&[0x57], F9), (false, vec![0x57]));
        assert_eq!(poll(&[0x57, 0x78, 0xA0], F9), (true, vec![0x57, 0xA0]));
        assert_eq!(poll(&[0x78], F9), (false, vec![]), "held");
        assert_eq!(poll(&[], F9), (false, vec![]));
        assert_eq!(poll(&[0x78], F9), (true, vec![]), "again");
        assert_eq!(poll(&[], F9), (false, vec![]));
        assert_eq!(poll(&[0x78], None), (false, vec![0x78]), "no key: all is the title's");
    }
}
