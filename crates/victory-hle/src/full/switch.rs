//! The mode's own variables (`VICTORY_*`) as switches and numbers.

/// Whether a switch is on; `None` where it is not set to `0` or `1`.
pub(crate) fn asked(name: &str) -> Option<bool> {
    match std::env::var(name).ok()?.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// A number; `None` where there is none, or something else.
pub(crate) fn number<T: std::str::FromStr>(name: &str) -> Option<T> {
    std::env::var(name).ok()?.trim().parse().ok()
}
