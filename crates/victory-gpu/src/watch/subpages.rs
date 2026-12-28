//! mac: writes beside a texture, in the same 64 KiB block (`VICTORY_WATCH_SUBPAGES=1`, off by default).
//!
//! A block is read-only as soon as one texture has bytes in it. A write to the rest of the block faults, the whole block is
//! opened and the texture counts as changed: it is looked at again for bytes nobody wrote. With the switch such a write opens
//! only the pieces of the block no texture has a byte of (4 KiB each) and marks nobody; the block stays guarded.
//!
//! What must hold of an open piece at every moment, or a write goes unseen: at every address showing the block, its trackers
//! are textures' alone, none has a byte in the piece, and shaders write none of them. Then every take that finds the block
//! guarded is right as it is. It is held up by those who could break it, each under the guard lock of the block:
//! - a tracker added at one of those addresses (`super::track_as`), a texture's bytes armed (`Tracked::arm`), a link to
//!   another address (`super::title_memory_aliased`) close the pieces first;
//! - whoever opens the whole block forgets its pieces with it (`Guards::unguard`).
//!
//! Whether 4 KiB can be guarded apart is not asked of Windows, whose answer is Wine's own table: macOS has pages of 16 KiB.
//! It is tried, by writing ([`tried`]), before the first tracker is made; where 4 KiB do not hold, pieces of 16 KiB are taken,
//! and where those do not either, none. With Metal most textures lie in views of Metal's own memory, put under the title's
//! addresses past Wine (`crate::alias::MetalPhysicalHeap`): there a size must hold in such a view too, the first one made
//! ([`view_made`]), and no piece is opened anywhere before that.
//!
//! The idea is Florida's (v0.10.2, `crates/fds-gpu/src/watch.rs`, FDS_WATCH_SUBPAGES, GPL-3.0-or-later). There one piece is
//! opened a fault; here all that are free beside it, in one call: a write through the rest of the block faults once, as before.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed, Ordering::SeqCst};

use windows_sys::Win32::System::Memory::{PAGE_READONLY, PAGE_READWRITE, VirtualProtect};

use super::parts::{Kept, Sole};
use super::{Guards, PAGE, timed_protect, writable};

fn switch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_WATCH_SUBPAGES"))
}

#[cfg(test)]
thread_local! {
    /// The switch, for this test thread alone.
    static HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the switch is on. A tracker that comes asks this and not [`size`]: the size may come to be known, and a piece to be
/// opened, between its asking and its lock.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if HERE.with(std::cell::Cell::get) {
        return true;
    }
    switch()
}

/// The size of a piece, once it was tried; none where no size holds.
static SIZE: OnceLock<Option<usize>> = OnceLock::new();

/// Once the handler of write faults is there, before anything is guarded: what size a piece has. Nothing without the switch.
pub(super) fn ready() {
    if !switch() {
        return;
    }
    if crate::metal::on() && super::rosetta() {
        tracing::info!("VICTORY_WATCH_SUBPAGES: on from the title's first view of its physical pages, where it is tried what can be guarded apart");
    } else {
        say(try_sizes(None));
    }
}

/// The title's view at `at` shows Metal's memory now, and nobody but the caller knows of it yet: with the switch, the first
/// such view that is neither guarded nor read-only is where the size of a piece is tried. Its bytes stay as they are.
pub(super) fn view_made(at: usize) {
    if !switch() || SIZE.get().is_some() {
        return;
    }
    super::install();
    let page = at / PAGE;
    let g = super::guards(super::parts::Over::pages(&[page]).alone());
    if g.protected(page) || !writable(at) || SIZE.get().is_some() {
        return;
    }
    let size = try_sizes(Some(at));
    drop(g);
    say(size);
}

fn say(size: Option<usize>) {
    match size {
        Some(size) => tracing::info!(size, "VICTORY_WATCH_SUBPAGES: a write beside a texture in its 64 KiB block opens only pieces of this many bytes, and the texture stays unmarked"),
        None => tracing::warn!("VICTORY_WATCH_SUBPAGES: parts of a 64 KiB block cannot be guarded apart here: the switch does nothing"),
    }
}

/// The smallest size that holds in memory of our own, and in the block at `view` if there is one.
fn try_sizes(view: Option<usize>) -> Option<usize> {
    *SIZE.get_or_init(|| [4 << 10, 16 << 10].into_iter().find(|&size| tried(size) && view.is_none_or(|at| holds(at, size))))
}

/// The size of a piece with the switch on, else none. (Asked by the handler too: it never waits for [`try_sizes`].)
#[inline]
pub(super) fn size() -> Option<usize> {
    if on() { SIZE.get().copied().flatten() } else { None }
}

/// The block [`holds`] writes to (0: none), and the writes to it that faulted.
static TRIED: AtomicUsize = AtomicUsize::new(0);
static TRAPPED: AtomicU64 = AtomicU64::new(0);

/// In the handler, for a write fault at `at`: whether it is one of [`holds`]'s. Its block is writable then.
#[inline]
pub(super) fn trial(at: usize) -> bool {
    let block = TRIED.load(Relaxed);
    if block == 0 || at / PAGE * PAGE != block {
        return false;
    }
    TRAPPED.fetch_add(1, SeqCst);
    protect(block, PAGE, true)
}

fn protect(at: usize, len: usize, open: bool) -> bool {
    let mut old = 0;
    // SAFETY: a block of ours, or title memory we guard; only its protection changes, and it fails harmlessly if it is gone.
    unsafe { VirtualProtect(at as *const _, len, if open { PAGE_READWRITE } else { PAGE_READONLY }, &mut old) != 0 }
}

/// [`holds`] in a block of its own.
fn tried(size: usize) -> bool {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};
    // (windows-sys has no name for it.)
    const MEM_WRITE_WATCH: u32 = 0x20_0000;
    // SAFETY: a fresh allocation, as the title's pools are made; let go below.
    let block = unsafe { VirtualAlloc(std::ptr::null(), PAGE, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
    if block == 0 {
        return false;
    }
    let holds = block.is_multiple_of(PAGE) && holds(block, size);
    // SAFETY: the allocation above.
    unsafe { VirtualFree(block as *mut _, 0, MEM_RELEASE) };
    holds
}

/// Whether one open piece of `size` bytes leaves the rest of the block at `block` guarded, and closes again: by writing to
/// every piece. The block is writable, nobody guards it, and it is so after; its bytes stay as they are.
fn holds(block: usize, size: usize) -> bool {
    // (One trial at a time: the handler knows one block. In the game there is but one.)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    TRIED.store(block, SeqCst);
    // Whether a write to piece `k` faults.
    let faults = |k: usize| {
        let before = TRAPPED.load(SeqCst);
        // SAFETY: committed memory; read-only, the handler opens it. Nothing is added, in one step, so another thread's write
        // is not undone. (Not `fetch_add(0)`: the compiler makes that a read.)
        #[cfg(target_arch = "x86_64")]
        unsafe { std::arch::asm!("lock add qword ptr [{at}], {none}", at = in(reg) block + k * size + 8, none = in(reg) 0u64) };
        // (ARM64EC: the word is stored back as it was read, in one exclusive step; the store faults on a guarded page.)
        #[cfg(target_arch = "arm64ec")]
        unsafe {
            std::arch::asm!("2:", "ldxr {t}, [{at}]", "stxr {s:w}, {t}, [{at}]", "cbnz {s:w}, 2b", at = in(reg) block + k * size + 8, t = out(reg) _, s = out(reg) _, options(nostack))
        };
        TRAPPED.load(SeqCst) != before
    };
    // (Not at the block's border, nor at one of 16 KiB.)
    let open = PAGE / size / 2 + usize::from(size < 16 << 10);
    let holds = (0..PAGE / size).all(|k| protect(block, PAGE, false) && protect(block + open * size, size, true) && faults(k) == (k != open))
        && protect(block, PAGE, false)
        && protect(block + open * size, size, true)
        && protect(block, PAGE, false)
        && faults(open);
    protect(block, PAGE, true);
    TRIED.store(0, SeqCst);
    holds
}

/// The pieces of block `page` with a byte of `[start, end)`, a bit each.
fn pieces_of(page: usize, (start, end): (usize, usize), size: usize) -> u16 {
    let at = page * PAGE;
    let (a, b) = (start.max(at), end.min(at + PAGE));
    if a >= b {
        return 0;
    }
    let (first, last) = ((a - at) / size, (b - 1 - at) / size);
    (((1u32 << (last + 1)) - 1) & !((1u32 << first) - 1)) as u16
}

/// The pieces of block `page` that may be open: none where somebody but textures watches it at an address that shows it,
/// where shaders write one of them, and where nobody watches it.
fn free(g: &Sole, page: usize, size: usize) -> u16 {
    let (mut held, mut theirs) = (false, 0);
    for &shown in std::iter::once(&page).chain(g.links(page)) {
        for c in g.at(shown).holders.get(&shown).into_iter().flatten() {
            if c.5 != crate::nmt_pages::Kind::Texture || c.1.lock().unwrap_or_else(|e| e.into_inner()).armed(shown) {
                return 0;
            }
            held = true;
            theirs |= pieces_of(shown, c.6, size);
        }
    }
    let all = ((1u32 << (PAGE / size)) - 1) as u16;
    if held { all & !theirs } else { 0 }
}

/// The run of set bits of `free` around bit `k`, which is set: (first, end).
fn run_around(free: u16, k: usize) -> (usize, usize) {
    let set = |k: usize| free >> k & 1 != 0;
    let first = (0..k).rev().take_while(|&k| set(k)).last().unwrap_or(k);
    let end = (k..16).take_while(|&k| set(k)).last().unwrap_or(k) + 1;
    (first, end)
}

thread_local! {
    /// The write that found its piece open last, and how often in a row.
    static MET_AT: std::cell::Cell<(usize, u8)> = const { std::cell::Cell::new((0, 0)) };
}

/// A write fault at `at`, the guard lock of its block held: whether the write may go on with only pieces of the block open and
/// nobody marked. Otherwise nothing has changed.
pub(super) fn open_beside(g: &mut Sole, at: usize) -> bool {
    let Some(size) = size() else { return false };
    let (page, k) = (at / PAGE, at % PAGE / size);
    if !g.protected(page) {
        return false;
    }
    let open = g.at(page).exempt.get(&page).copied().unwrap_or(0);
    if open >> k & 1 != 0 {
        // Another thread's fault opened it. (Not writable all the same: whatever closed it, the whole block is opened. So it
        // is when the same write is back a fourth time in a row: a write over the piece's end could fault in the next one.)
        let again = MET_AT.with(|met| {
            let (last, n) = met.get();
            let n = if last == at { n + 1 } else { 1 };
            // (The fourth time the count begins anew: a thread that often comes second to a piece at one address opens
            // the whole block once in four, not each time from then on.)
            met.set(if n > 3 { (0, 0) } else { (at, n) });
            n
        });
        let there = again <= 3 && writable(at);
        COUNTS[MET].fetch_add(u64::from(there), Relaxed);
        return there;
    }
    let free = free(g, page, size) & !open;
    if free >> k & 1 == 0 {
        return false;
    }
    MET_AT.with(|met| met.set((0, 0)));
    let (first, end) = run_around(free, k);
    if !timed_protect(|| protect(page * PAGE + first * size, (end - first) * size, true)) {
        return false;
    }
    let now = (((1u32 << end) - 1) & !((1u32 << first) - 1)) as u16;
    let part = g.at_mut(page);
    if part.exempt.insert(page, open | now).is_none() {
        BLOCKS.fetch_add(1, Relaxed);
    }
    COUNTS[OPENED].fetch_add(1, Relaxed);
    COUNTS[PIECES].fetch_add((end - first) as u64, Relaxed);
    true
}

/// Block `page` (its lock held) is guarded whole again, if pieces of it are open. Nobody is marked: what was written there is
/// no tracker's, and who comes to watch it takes it first.
pub(super) fn close(g: &mut Sole, page: usize) {
    if g.at_mut(page).forget_pieces(page) {
        COUNTS[CLOSED].fetch_add(1, Relaxed);
        if !timed_protect(|| protect(page * PAGE, PAGE, false)) {
            // It cannot be guarded: open and changed, as any such block.
            super::changed(g, page, page + 1, false);
        }
    }
}

/// [`close`] of `pages` and of the blocks showing the same memory, whose locks are all held.
pub(super) fn close_shown(g: &mut Sole, pages: impl Iterator<Item = usize>) {
    // (Stepped under the lock of the block: with it held, one of these blocks with an open piece is counted.)
    if BLOCKS.load(Relaxed) == 0 {
        return;
    }
    for page in pages {
        close(g, page);
        for shown in g.links(page).to_vec() {
            close(g, shown);
        }
    }
}

impl Guards {
    /// `page` is not guarded any more, nor any piece of it open; whether it was guarded.
    pub(super) fn unguard(&mut self, page: usize) -> bool {
        self.forget_pieces(page);
        self.protected.remove(&page)
    }

    fn forget_pieces(&mut self, page: usize) -> bool {
        let some = !self.exempt.is_empty() && self.exempt.remove(&page).is_some();
        if some {
            BLOCKS.fetch_sub(1, Relaxed);
        }
        some
    }

    /// An address in guarded block `page` that is read-only if the block is guarded in truth.
    pub(super) fn closed_at(&self, page: usize) -> usize {
        let open = self.exempt.get(&page).map_or(0, |open| open.trailing_ones() as usize);
        page * PAGE + open * SIZE.get().copied().flatten().unwrap_or(0)
    }
}

const OPENED: usize = 0;
const PIECES: usize = 1;
const MET: usize = 2;
const CLOSED: usize = 3;
/// Since the last [`line`]: write faults that opened pieces alone, those pieces, faults on a piece another thread had opened,
/// blocks guarded whole again.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Guarded blocks with an open piece now.
static BLOCKS: AtomicUsize = AtomicUsize::new(0);

/// The switch's part of the guards' frame line; empty without it.
pub(super) fn line(frames: f64) -> String {
    let Some(size) = size() else { return String::new() };
    text(size, frames.max(1.0), COUNTS.each_ref().map(|n| n.swap(0, Relaxed)), BLOCKS.load(Relaxed))
}

fn text(size: usize, frames: f64, counts: [u64; 4], blocks: usize) -> String {
    let [opened, pieces, met, closed] = counts.map(|n| n as f64 / frames);
    format!(
        "; writes beside textures (VICTORY_WATCH_SUBPAGES, pieces of {} KiB): {opened:.1} faults a frame marked nobody and opened {pieces:.1} pieces, {met:.1} found theirs open, {closed:.1} blocks guarded whole again, {blocks} blocks with open pieces now",
        size >> 10
    )
}

#[cfg(test)]
#[path = "subpages_tests.rs"]
mod tests;
