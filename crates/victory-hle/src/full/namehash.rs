//! The title's hash of an input context or action name: Jenkins'
//! one-at-a-time over the name's bytes, the 32-bit id its control data and
//! its action table use for a name.
//!
//! From larp-macos (`crates/larp-hle/src/namehash.rs`, GPL-3.0-or-later).

/// The hash of `name`, case ignored (the lower-case bytes): the id in the
/// title's control data.
pub const fn joaat(name: &str) -> u32 {
    let bytes = name.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        h = h.wrapping_add(bytes[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}
