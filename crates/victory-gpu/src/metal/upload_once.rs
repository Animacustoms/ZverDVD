//! mac (`VICTORY_METAL_UPLOAD_ONCE=1|2`, off by default): a texture the title
//! wrote again is read and hashed once, not twice. From WinMac's pull request
//! 874 (Coderunner07, 24ed89f9, 4c4ed30d, c5884ded, 05e9e8af;
//! GPL-3.0-or-later), changed.
//!
//! A look at a tracked texture hashes the pages written since the last one, to
//! see whether they changed (`super::texture`, `detile_dirty_inner`). For
//! those that did, the upload read the same bytes again and hashed the whole
//! subresource again, only to learn whether it differs from the last upload.
//!
//! - `1`: a changed page that lies wholly inside a subresource is proof enough
//!   that it differs, and it is not hashed (its hash is kept as 2, "not known",
//!   as after an upload of some rows). One that shares a page with its
//!   neighbour keeps its hash: that says next time that only the neighbour
//!   changed. And the bytes of the compare are used where it left them in the
//!   look's buffer. It does so only for pages read through the kernel: with
//!   `VICTORY_METAL_DIRECT_READ=1` pages are hashed where they are, so there
//!   the second read stays and the hash alone goes.
//! - `2`: `1`, and only subresources of 8 MiB and more are detiled in parts by
//!   the helper threads, not those from 512 KiB: with every core busy the
//!   author's thread waited longer for the helpers than the work takes.
//!
//! Changed against WinMac: there pages the title let go are kept apart from
//! the changed ones; here they are among them (they hash as zeros), and
//! nothing put zeros into the buffer for them. They never count as read
//! ([`Compared::of`]).
//!
//! The line, beside "metal streaming split", per frame: what was not hashed and
//! not read again, and what was hashed all the same. Log only.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// A changed page of a look: its index, its first byte and the one after its
/// last in the texture, its hash.
pub(crate) type Page = (usize, usize, usize, u64);

fn level_of(value: Option<&str>) -> u8 {
    match value {
        Some("1") => 1,
        Some("2") => 2,
        _ => 0,
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: this thread's level, whatever the environment says.
    static TEST: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}

/// Tests: runs `f` with the switch at `level` on this thread.
#[cfg(test)]
pub(crate) fn with_level<T>(level: u8, f: impl FnOnce() -> T) -> T {
    struct Back(Option<u8>);
    impl Drop for Back {
        fn drop(&mut self) {
            TEST.set(self.0);
        }
    }
    let _back = Back(TEST.replace(Some(level)));
    f()
}

/// What `VICTORY_METAL_UPLOAD_ONCE` asks for (read once, said once).
fn level() -> u8 {
    #[cfg(test)]
    if let Some(level) = TEST.get() {
        return level;
    }
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let value = std::env::var("VICTORY_METAL_UPLOAD_ONCE").ok();
        let level = level_of(value.as_deref());
        if level > 0 {
            tracing::info!(
                level,
                "VICTORY_METAL_UPLOAD_ONCE (from WinMac #874): a texture written again is not hashed a second time where a \
                 changed page says that it differs, nor read a second time where the look read it through the kernel; 2: and \
                 only subresources of 8 MiB and more are detiled in parts"
            );
        } else if value.as_deref().is_some_and(|v| !v.is_empty() && v != "0") {
            tracing::warn!(value, "VICTORY_METAL_UPLOAD_ONCE: not 0, 1 or 2: off");
        }
        level
    })
}

/// The least bytes of a subresource that is detiled in parts.
pub(crate) fn split_from() -> usize {
    if level() >= 2 { 8 << 20 } else { 512 << 10 }
}

/// Of the changed pages, in order: whether they cover all of `[a, b)`, and
/// whether one lies wholly inside it. Only the pages that reach into `[a, b)`
/// are looked at.
fn changed_pages_hold(pages: &[Page], a: usize, b: usize) -> (bool, bool) {
    let (mut at, mut inside) = (a, false);
    let first = pages.partition_point(|&(_, _, hi, _)| hi <= a);
    for &(_, lo, hi, _) in pages[first..].iter().take_while(|p| p.1 < b) {
        if lo <= at && at < hi {
            at = hi;
        }
        inside |= lo < hi && a <= lo && hi <= b;
    }
    (at >= b, inside)
}

/// What the compare of one look found, for the upload after it. Without the
/// switch it knows nothing: everything is read and hashed as before.
pub(crate) struct Compared<'a> {
    /// The changed pages.
    changed: &'a [Page],
    /// Those of them whose bytes the compare left in the look's buffer.
    read: Vec<Page>,
    /// The texture's start in title memory, and its bytes.
    memory: usize,
    len: usize,
}

impl<'a> Compared<'a> {
    /// `in_buffer`: the compare copied the pages into the look's buffer (they
    /// were not hashed where they are). `gone` says of a page's index whether
    /// the title let it go: its bytes in the buffer are of something else.
    pub(crate) fn of(changed: &'a [Page], in_buffer: bool, memory: usize, len: usize, gone: impl Fn(usize) -> bool) -> Self {
        if level() == 0 {
            return Self { changed: &[], read: Vec::new(), memory, len };
        }
        let read = if in_buffer { changed.iter().copied().filter(|p| !gone(p.0)).collect() } else { Vec::new() };
        Self { changed, read, memory, len }
    }

    /// Whether the buffer holds `[a, b)` as the compare read it.
    pub(crate) fn has_read(&self, a: usize, b: usize) -> bool {
        let has = a < b && !self.read.is_empty() && changed_pages_hold(&self.read, a, b).0;
        if has {
            NOT_READ.fetch_add((b - a) as u64, Ordering::Relaxed);
        }
        has
    }

    /// Whether the subresource in `[a, b)` differs from its last upload for
    /// certain, and needs no hash of its own.
    pub(crate) fn differs(&self, a: usize, b: usize) -> bool {
        if self.changed.is_empty() {
            return false;
        }
        let shares = [a, b].iter().any(|&at| at > 0 && at < self.len && !(self.memory + at).is_multiple_of(crate::watch::PAGE));
        let differs = !shares && changed_pages_hold(self.changed, a, b).1;
        let count = if differs { &NOT_HASHED } else { &HASHED };
        count.fetch_add((b - a) as u64, Ordering::Relaxed);
        differs
    }
}

/// Bytes not read again, not hashed again, and hashed all the same (a page
/// shared with a neighbour, or no page wholly inside).
static NOT_READ: AtomicU64 = AtomicU64::new(0);
static NOT_HASHED: AtomicU64 = AtomicU64::new(0);
static HASHED: AtomicU64 = AtomicU64::new(0);

/// Logs what the `frames` frames since the last call had; nothing without the
/// switch.
pub(crate) fn log(frames: f64) {
    if level() == 0 {
        return;
    }
    let per = |n: &AtomicU64| n.swap(0, Ordering::Relaxed) as f64 / 1_048_576.0 / frames.max(1.0);
    tracing::info!(
        "metal textures written again (per frame, VICTORY_METAL_UPLOAD_ONCE={}): {:.3} MB not hashed a second time, {:.3} MB hashed \
         all the same, {:.3} MB not read a second time",
        level(),
        per(&NOT_HASHED),
        per(&HASHED),
        per(&NOT_READ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_the_variable_is_1_or_2() {
        assert_eq!([None, Some(""), Some("0"), Some("1"), Some("2"), Some("3"), Some("on")].map(level_of), [0, 0, 0, 1, 2, 0, 0]);
        assert_eq!([0, 1, 2].map(|l| with_level(l, split_from)), [512 << 10, 512 << 10, 8 << 20]);
    }

    #[test]
    fn changed_pages_say_what_needs_no_second_read_or_hash() {
        let page = |i: usize| (i, i * 100, (i + 1) * 100, 9);
        let all = [page(0), page(1), page(2)];
        assert_eq!(changed_pages_hold(&all, 0, 300), (true, true));
        assert_eq!(changed_pages_hold(&all, 50, 250), (true, true));
        // Inside one page that a neighbour may have changed: read, still hashed.
        assert_eq!(changed_pages_hold(&all, 120, 180), (true, false));
        // A gap, a missing start, a missing end: read again.
        assert_eq!(changed_pages_hold(&[page(0), page(2)], 0, 300), (false, true));
        assert_eq!(changed_pages_hold(&all[1..], 0, 300), (false, true));
        assert_eq!(changed_pages_hold(&all, 0, 301), (false, true));
        assert_eq!(changed_pages_hold(&[], 0, 100), (false, false));
    }

    #[test]
    fn a_page_let_go_or_hashed_in_place_was_not_read_and_a_shared_one_is_hashed() {
        const P: usize = crate::watch::PAGE;
        let page = |i: usize| (i, i * P, (i + 1) * P, 9);
        let all = [page(0), page(1), page(2)];
        let len = 3 * P;
        with_level(1, || {
            let c = Compared::of(&all, true, 16 * P, len, |_| false);
            assert!(c.has_read(0, len) && c.differs(0, len) && !c.has_read(P, P));
            // The title let the second go: nothing of it is in the buffer, but it did change.
            let c = Compared::of(&all, true, 16 * P, len, |pi| pi == 1);
            assert!(!c.has_read(0, len) && !c.has_read(P, 2 * P) && c.has_read(0, P) && c.has_read(2 * P, len));
            assert!(c.differs(0, len));
            // Hashed where they are: none is in the buffer.
            let c = Compared::of(&all, false, 16 * P, len, |_| false);
            assert!(!c.has_read(0, len) && c.differs(0, len));
            // A subresource that ends inside a page shares it with the next one.
            assert!(!c.differs(0, 2 * P + 256) && !c.differs(2 * P + 256, len) && c.differs(P, len));
            // The texture's own ends are nobody else's part of the plan.
            let c = Compared::of(&all, true, 16 * P + 256, len, |_| false);
            assert!(c.differs(0, len));
        });
        with_level(0, || {
            let c = Compared::of(&all, true, 16 * P, len, |_| false);
            assert!(!c.has_read(0, len) && !c.differs(0, len), "without the switch it knows nothing");
        });
    }
}
