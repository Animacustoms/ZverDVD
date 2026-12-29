//! mac (`VICTORY_DEPTH_TWIN_GROUPS=1`, off by default; from WinMac 78110c5b,
//! its #652, by bgrishin, GPL-3.0-or-later): the title's enhanced barrier calls
//! bring depth textures written by a dispatch up to date.
//!
//! A compute program writes a depth texture through its writable twin
//! (`MetalTexture::depth_twin`). The twin is copied back where a list sees
//! the texture used (in a table, as a target, in a copy) or where a plain
//! barrier takes it out of unordered access. The enhanced call made one
//! barrier for everything and no copy. A program that takes a shadow map by
//! an index into the view heap is seen by no list, so it read what the map
//! held before: in WinMac the shadows of lamps indoors went out, or jumped to
//! another lamp's, as the camera moved. Not looked at in this port yet.
//!
//! With the switch the call's texture records are read ([`left`]) and the
//! copies are recorded behind its barrier, as a plain barrier's are. Beyond
//! theirs: a record from no access to a read counts too (this title takes a
//! resource from its writer to its readers in two records, each with no sync
//! on one side: `barrier_filter`), and only a twin that was made is asked
//! for, none is made for it. A texture whose depth side is the newer costs no
//! copy.
//!
//! A line every 5 s: the calls that named such textures, how many textures,
//! and the copies recorded there and then (one of a twin written in an earlier
//! part of the list or another list is recorded where the parts are put in order,
//! and not counted).

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::barrier_classes::{BarrierGroup, TextureBarrier};
use crate::metal::format;
use crate::metal::texture::MetalTexture;
use crate::object::This;

pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_DEPTH_TWIN_GROUPS");
        if on {
            tracing::info!("VICTORY_DEPTH_TWIN_GROUPS=1: enhanced barrier calls bring depth textures written by a dispatch up to date");
        }
        on
    })
}

#[cfg(test)]
thread_local! {
    /// Tests: the switch on this thread, whatever the process's is.
    pub(super) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether a record with these accesses (`D3D12_BARRIER_ACCESS`) hands what
/// was written unordered on to something else: out of unordered access, or
/// from no access to reads (the second of two records).
fn hands_on(before: u32, after: u32) -> bool {
    const UNORDERED: u32 = 0x10;
    const NO_ACCESS: u32 = 0x8000_0000;
    // Depth read, shader resource, copy source, resolve source.
    const READS: u32 = 0x40 | 0x80 | 0x800 | 0x2000;
    if after & UNORDERED != 0 || after == NO_ACCESS {
        return false;
    }
    before & UNORDERED != 0 || before == NO_ACCESS && after & READS != 0
}

/// The resources the texture records of `groups` hand on ([`hands_on`]), once each.
///
/// # Safety
/// Each group's `barriers` is null or `count` records of its kind.
unsafe fn left(groups: &[BarrierGroup]) -> Vec<This> {
    let mut out: Vec<This> = Vec::new();
    for g in groups.iter().filter(|g| g.kind == 1 && g.count != 0 && !g.barriers.is_null()) {
        // SAFETY: `g.count` texture barriers.
        for b in unsafe { std::slice::from_raw_parts(g.barriers.cast::<TextureBarrier>(), g.count as usize) } {
            if hands_on(b.access_before, b.access_after) && !b.resource.is_null() && !out.contains(&b.resource) {
                out.push(b.resource);
            }
        }
    }
    out
}

/// The depth textures a call's groups hand on that have a twin, for
/// `Recording::barrier_recorded` (`true`: into the depth texture). None
/// without the switch.
///
/// # Safety
/// `groups` is null or `count` groups as the title passes them, each with its
/// records; the textures they name are live.
pub(super) unsafe fn syncs(count: u32, groups: *const u8) -> Vec<(Arc<MetalTexture>, bool)> {
    if !on() || count == 0 || groups.is_null() {
        return Vec::new();
    }
    // SAFETY: the caller's.
    let named = unsafe { left(std::slice::from_raw_parts(groups.cast::<BarrierGroup>(), count as usize)) };
    named
        .into_iter()
        .filter_map(crate::metal::texture::texture)
        .filter(|t| format::has_depth(t.format) && t.twin_newer().is_some())
        .map(|t| (t, true))
        .collect()
}

/// Calls that named such textures; the textures; the copies recorded with them.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A call's `textures` were brought up to date with `copies` recorded for it.
pub(super) fn note(textures: usize, copies: u64) {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add(textures as u64, Relaxed);
    COUNTS[2].fetch_add(copies, Relaxed);
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
    let next = NEXT.load(Relaxed);
    if now < next || NEXT.compare_exchange(next, now + 5, Relaxed, Relaxed).is_err() {
        return;
    }
    let [calls, named, copies] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    tracing::info!(
        "depth textures written by a dispatch (5 s; VICTORY_DEPTH_TWIN_GROUPS=1): {calls} barrier calls hand on {named} of them, {copies} copies \
         recorded there"
    );
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const WRITTEN: u32 = 0x10;
    const READ: u32 = 0x80;
    const NO_ACCESS: u32 = 0x8000_0000;

    /// A texture's record with these accesses, in a dispatch on both sides.
    pub(in super::super) fn record(resource: This, accesses: (u32, u32)) -> TextureBarrier {
        TextureBarrier {
            sync_before: 0x80,
            sync_after: 0x80,
            access_before: accesses.0,
            access_after: accesses.1,
            layout_before: 0,
            layout_after: 0,
            resource,
            subresources: [0; 6],
            flags: 0,
        }
    }

    pub(in super::super) fn group(kind: u32, records: &[TextureBarrier]) -> BarrierGroup {
        BarrierGroup { kind, count: records.len() as u32, barriers: records.as_ptr().cast() }
    }

    /// The textures taken out of unordered access, in one record or in two,
    /// once each: not those that go into it, stay in it, are let go of, or
    /// were only read.
    #[test]
    fn a_call_names_the_textures_it_hands_on() {
        let at = |n: usize| n as This;
        let records = [
            record(at(0x1000), (WRITTEN, READ)),
            record(at(0x2000), (READ, WRITTEN)),
            record(at(0x3000), (WRITTEN, WRITTEN)),
            record(at(0x4000), (WRITTEN, NO_ACCESS)),
            record(at(0x5000), (WRITTEN, 0x20)), // then a depth target
            record(at(0x1000), (WRITTEN, READ)),
            record(at(0), (WRITTEN, READ)),
            record(at(0x6000), (READ, 0x40)),
            record(at(0x7000), (NO_ACCESS, READ)), // the second of two records
            record(at(0x8000), (NO_ACCESS, 0x20)), // written anew
            record(at(0x9000), (WRITTEN, 0)),
        ];
        let empty = BarrierGroup { kind: 1, count: 0, barriers: std::ptr::null() };
        // (A buffers' group of no records of its own kind here: it is not read.)
        let groups = [group(2, &records[..1]), group(1, &records), empty];
        // SAFETY: the records above.
        assert_eq!(unsafe { left(&groups) }, [0x1000, 0x5000, 0x7000, 0x9000].map(at));
        // SAFETY: as above.
        assert!(unsafe { left(&[group(2, &records)]) }.is_empty(), "a buffers' group");
    }
}
