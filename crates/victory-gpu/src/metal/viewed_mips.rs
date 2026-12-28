//! mac: `VICTORY_METAL_VIEWED_MIPS=1` (log only, off by default): of the bytes uploaded from title memory, how many go into
//! levels no slot shows.
//!
//! A texture's upload begins at the finest level any view of it was ever made of (`MetalTexture::min_viewed_mip`), and a
//! copy from it makes that level 0 for good. The rule this measures lets go of it: the finest level shown is that of the
//! slots that name the texture **now**, forgotten with the last of them. Every 5 s, per class, first uploads and uploads
//! again (levels or bands of rows, and bytes as the GPU gets them):
//!
//! - shown: the level is one a slot shows, or finer views than known may be (a slot whose view's level was not seen);
//! - finer: slots name the texture, but show coarser levels alone;
//! - unnamed: no slot names the texture;
//! - copied: for a copy from the texture, which may need any level.
//!
//! "wanted later": all the finer and unnamed bytes of a texture up to when a slot showed a finer level of it than before.
//! The rule would upload some of those then: only the levels shown, and once, however often they were uploaded meanwhile. So
//! what it could save lies between finer + unnamed less this, and finer + unnamed. "Asked": looks asked for because a view of a finer level was made, and those of them whose levels
//! had all been uploaded.
//!
//! What it cannot tell: views of textures the GPU writes, writable views of depth and (with `VICTORY_SLOT_TEXTURES=1`) some
//! others do not pass by here: their slots are "not seen" and their uploads count as shown. And a list recorded before a slot went may still read the texture; the rule would show it stale.
//!
//! The rule is WinMac's (`WINMAC_TEX_MIP_HYGIENE`, #501, GPL-3.0-or-later); nothing of its code is here.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};

const SWITCH: &str = "VICTORY_METAL_VIEWED_MIPS";
/// No level.
const NONE: u8 = u8::MAX;

/// Whether the switch is on (read once; said once).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(SWITCH);
        if on {
            tracing::info!("{SWITCH}=1: uploads counted by whether a slot shows their level (log only)");
        }
        on
    })
}

/// What a texture keeps for the counts.
pub(crate) struct Viewed {
    /// The finest level shown by the slots that name it now.
    shown: AtomicU8,
    /// The finest level an upload began at.
    brought: AtomicU8,
    /// Bytes uploaded into levels no slot showed, since a slot last showed a finer level than before.
    idle: AtomicU64,
}

impl Viewed {
    pub(crate) const fn new() -> Self {
        Self { shown: AtomicU8::new(NONE), brought: AtomicU8::new(NONE), idle: AtomicU64::new(0) }
    }

    fn at(&self) -> usize {
        self as *const Self as usize
    }

    fn show(&self, level: u8, counts: &Counts) {
        if level < self.shown.fetch_min(level, Relaxed) {
            counts.wanted.fetch_add(self.idle.swap(0, Relaxed), Relaxed);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Shown,
    Finer,
    Unnamed,
    Copied,
}
const CLASSES: usize = 4;

struct Counts {
    /// By class, a first upload and one again: how many, their bytes.
    uploads: [[[AtomicU64; 2]; 2]; CLASSES],
    wanted: AtomicU64,
    asked: AtomicU64,
    asked_known: AtomicU64,
    /// Slots whose view's level was not seen.
    unseen: AtomicU64,
}

impl Counts {
    const fn new() -> Self {
        Self {
            uploads: [const { [const { [const { AtomicU64::new(0) }; 2] }; 2] }; CLASSES],
            wanted: AtomicU64::new(0),
            asked: AtomicU64::new(0),
            asked_known: AtomicU64::new(0),
            unseen: AtomicU64::new(0),
        }
    }
}

static COUNTS: Counts = Counts::new();

thread_local! {
    /// The last view this thread made: whose, and its finest level. Its slot is named next, on the same thread.
    static LAST: Cell<(usize, u8)> = const { Cell::new((0, NONE)) };
    static COPYING: Cell<bool> = const { Cell::new(false) };
}

/// A view of `v`'s texture was made, of `level` and coarser, with `live` slots naming the texture; `asks`: it asked for a
/// look at the texture for that.
pub(crate) fn view_made(v: &Viewed, level: u8, live: usize, asks: bool) {
    if on() {
        view_made_in(v, level, live, asks, &COUNTS);
    }
}

fn view_made_in(v: &Viewed, level: u8, live: usize, asks: bool, counts: &Counts) {
    LAST.set((v.at(), level));
    // (A slot written over with another view of the same texture is not named anew.)
    if live > 0 {
        v.show(level, counts);
    }
    if asks {
        counts.asked.fetch_add(1, Relaxed);
        counts.asked_known.fetch_add(u64::from(level >= v.brought.load(Relaxed)), Relaxed);
    }
}

/// A slot names `v`'s texture from now on.
pub(crate) fn named(v: &Viewed) {
    if on() {
        named_in(v, &COUNTS);
    }
}

fn named_in(v: &Viewed, counts: &Counts) {
    let (whose, level) = LAST.get();
    let seen = whose == v.at();
    counts.unseen.fetch_add(u64::from(!seen), Relaxed);
    v.show(if seen { level } else { 0 }, counts);
}

/// The last slot that named `v`'s texture is gone.
pub(crate) fn unnamed(v: &Viewed) {
    if on() {
        v.shown.store(NONE, Relaxed);
    }
}

/// A look at `v`'s texture uploads from `level` on.
pub(crate) fn brought(v: &Viewed, level: u32) {
    if on() {
        v.brought.fetch_min(level.min(u32::from(NONE)) as u8, Relaxed);
    }
}

/// `f`, whose uploads are for a copy from the texture.
pub(crate) fn for_copy<R>(f: impl FnOnce() -> R) -> R {
    let before = COPYING.replace(true);
    let r = f();
    COPYING.set(before);
    r
}

/// Whether this thread's uploads are for a copy from the texture ([`for_copy`]).
pub(crate) fn copying() -> bool {
    COPYING.get()
}

/// `bytes` of level `mip` of `v`'s texture go to the GPU, for the first time or again, with `live` slots naming it.
pub(crate) fn uploaded(v: &Viewed, live: usize, mip: u32, bytes: u64, first: bool) {
    if on() {
        uploaded_in(v, live, mip, bytes, first, &COUNTS);
    }
}

fn uploaded_in(v: &Viewed, live: usize, mip: u32, bytes: u64, first: bool, counts: &Counts) {
    let shown = v.shown.load(Relaxed);
    let class = if COPYING.get() {
        Class::Copied
    } else if live == 0 {
        Class::Unnamed
    } else if shown != NONE && mip < u32::from(shown) {
        Class::Finer
    } else {
        Class::Shown
    };
    if matches!(class, Class::Finer | Class::Unnamed) {
        v.idle.fetch_add(bytes, Relaxed);
    }
    let [n, sum] = &counts.uploads[class as usize][usize::from(!first)];
    n.fetch_add(1, Relaxed);
    sum.fetch_add(bytes, Relaxed);
}

/// With the frame line (every 5 s), with the switch only.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let take = |n: &AtomicU64| n.swap(0, Relaxed);
    let class = |c: Class| {
        let [[fnum, fbytes], [anum, abytes]] = COUNTS.uploads[c as usize].each_ref().map(|k| k.each_ref().map(take));
        format!("first {fnum} ({:.2} MB) again {anum} ({:.2} MB)", fbytes as f64 / 1e6, abytes as f64 / 1e6)
    };
    tracing::info!(
        "metal viewed mips ({SWITCH}, {frames:.0} frames): shown {}; finer {}; unnamed {}; copied {}; wanted later {:.2} MB; \
         asked {}, of levels uploaded before {}; slots of views not seen {}",
        class(Class::Shown),
        class(Class::Finer),
        class(Class::Unnamed),
        class(Class::Copied),
        take(&COUNTS.wanted) as f64 / 1e6,
        take(&COUNTS.asked),
        take(&COUNTS.asked_known),
        take(&COUNTS.unseen),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(c: &Counts) -> [[u64; 2]; CLASSES] {
        c.uploads.each_ref().map(|k| k.each_ref().map(|n| n[1].load(Relaxed)))
    }

    #[test]
    fn uploads_are_told_by_the_level_the_slots_show() {
        let (c, v) = (Counts::new(), Viewed::new());
        uploaded_in(&v, 0, 0, 1, true, &c);
        assert_eq!(read(&c), [[0; 2], [0; 2], [1, 0], [0; 2]], "no slot");
        // A slot shows level 2 and coarser.
        view_made_in(&v, 2, 0, false, &c);
        named_in(&v, &c);
        assert_eq!((c.wanted.load(Relaxed), c.unseen.load(Relaxed)), (1, 0));
        uploaded_in(&v, 1, 1, 10, false, &c);
        uploaded_in(&v, 1, 2, 100, false, &c);
        assert_eq!(read(&c), [[0, 100], [0, 10], [1, 0], [0; 2]]);
        // Another view of the same texture in that slot, finer: what was uploaded idly was wanted after all.
        view_made_in(&v, 1, 1, false, &c);
        assert_eq!(c.wanted.load(Relaxed), 11);
        uploaded_in(&v, 1, 1, 1000, false, &c);
        assert_eq!(read(&c)[0], [0, 1100]);
        // The last slot goes, and one that shows level 3 comes.
        v.shown.store(NONE, Relaxed);
        view_made_in(&v, 3, 0, false, &c);
        named_in(&v, &c);
        uploaded_in(&v, 1, 1, 20, false, &c);
        assert_eq!(read(&c)[1], [0, 30], "level 1 is not shown any more");
        for_copy(|| uploaded_in(&v, 1, 0, 5, false, &c));
        assert_eq!(read(&c)[3], [0, 5]);
        assert!(!COPYING.get());
    }

    /// A slot of a view this thread did not make last may show any level.
    #[test]
    fn a_view_not_seen_shows_every_level() {
        let (c, v, other) = (Counts::new(), Viewed::new(), Viewed::new());
        view_made_in(&other, 4, 0, false, &c);
        named_in(&v, &c);
        uploaded_in(&v, 1, 0, 7, true, &c);
        assert_eq!((read(&c)[0], c.unseen.load(Relaxed)), ([7, 0], 1));
    }

    #[test]
    fn a_look_asked_for_levels_uploaded_before_is_told() {
        let (c, v) = (Counts::new(), Viewed::new());
        v.brought.store(2, Relaxed);
        view_made_in(&v, 1, 0, true, &c);
        view_made_in(&v, 2, 0, true, &c);
        assert_eq!((c.asked.load(Relaxed), c.asked_known.load(Relaxed)), (2, 1));
    }
}
