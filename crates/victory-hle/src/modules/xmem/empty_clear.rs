//! mac: `VICTORY_XMEM_EMPTY_CLEAR=1` (off by default; from WinMac e47a584 by
//! froziik, GPL-3.0-or-later): the title's `XMemMapPhysicalPages` without
//! pages (an unmap) over addresses that show none returns at once.
//!
//! Without the switch such a call finds nothing to do as well: it searches
//! the views twice (`super::unmap_as`) and returns. With it, once. So little
//! time is to be won; the counter says how many of the title's unmaps are
//! such calls. Its scatter calls that go by portions
//! (`VICTORY_XMEM_BATCH`) do not come through here and are not counted.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use super::PAGE;

/// The switch, read and said once.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_XMEM_EMPTY_CLEAR").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("VICTORY_XMEM_EMPTY_CLEAR=1: unmaps of addresses that show no physical pages return at once");
        }
        on
    })
}

/// Whether no view shows anything in the `n` pages from `base`. The views do
/// not overlap, so of those that start before the range's end only the last
/// can reach into it. What is not whole pages, or no range at all, is not
/// called empty: it goes the usual way.
pub(super) fn nothing_in<T>(views: &BTreeMap<usize, (usize, T)>, base: usize, n: usize) -> bool {
    if n == 0 {
        return true;
    }
    let Some(end) = n.checked_mul(PAGE).and_then(|len| base.checked_add(len)) else {
        return false;
    };
    if base == 0 || !base.is_multiple_of(PAGE) {
        return false;
    }
    views.range(..end).next_back().is_none_or(|(&at, &(size, _))| at.checked_add(size).is_some_and(|to| to <= base))
}

/// The title's unmaps since the start, and those of them with nothing there.
static CALLS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Counts an unmap of the title's; a line at one, at most every 5 s. Not
/// under the page table's lock.
pub(super) fn note(empty: bool) {
    static START: OnceLock<Instant> = OnceLock::new();
    static DUE: AtomicU64 = AtomicU64::new(0);
    CALLS[0].fetch_add(1, Relaxed);
    CALLS[1].fetch_add(u64::from(empty), Relaxed);
    let now = START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    let due = DUE.load(Relaxed);
    if now >= due && DUE.compare_exchange(due, now + 5_000, Relaxed, Relaxed).is_ok() {
        tracing::info!(
            "xmem empty clears (VICTORY_XMEM_EMPTY_CLEAR=1): {} unmaps by XMemMapPhysicalPages since the start, {} of them of nothing",
            CALLS[0].load(Relaxed),
            CALLS[1].load(Relaxed)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same answer as looking at every view, for every range of whole pages.
    #[test]
    fn empty_ranges_are_those_no_view_touches() {
        const BASE: usize = 0x10_0000_0000;
        // Views of 2, 1 and 3 pages; the first two touch.
        let views: BTreeMap<usize, (usize, ())> =
            [(3, 2), (5, 1), (9, 3)].map(|(at, pages): (usize, usize)| (BASE + at * PAGE, (pages * PAGE, ()))).into();
        for from in 0..14 {
            for n in 0..14 {
                let (base, end) = (BASE + from * PAGE, BASE + (from + n) * PAGE);
                let touched = n > 0 && views.iter().any(|(&at, &(size, ()))| at < end && at + size > base);
                assert_eq!(nothing_in(&views, base, n), !touched, "{n} pages from page {from}");
            }
        }
        assert!(nothing_in(&BTreeMap::<usize, (usize, ())>::new(), BASE, 1));
        // No whole pages, or no range: the usual way.
        assert!(!nothing_in(&views, BASE + 1, 1));
        assert!(!nothing_in(&views, 0, 1));
        assert!(!nothing_in(&views, BASE, usize::MAX));
        assert!(!nothing_in(&views, usize::MAX - PAGE + 1, 1));
    }
}
