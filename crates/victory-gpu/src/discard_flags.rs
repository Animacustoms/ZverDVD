//! mac, log only (`VICTORY_DISCARD_FLAGS=count`, off by default): how often
//! the title says by a barrier that what a texture held is no longer needed.
//!
//! Every render pass of ours loads its targets unless a clear came first. The
//! title never calls `DiscardResource` (`crate::metal::discards`), but an
//! enhanced texture barrier can say the same: out of the undefined layout,
//! with `D3D12_TEXTURE_BARRIER_FLAG_DISCARD`. Nothing here ever read that
//! flag. WinMac leaves such loads out (4e1f84ef and 64538c44, its
//! `WINMAC_METAL_DISCARD_LOADS`, GPL-3.0-or-later; the rule for a record is
//! from there) and did not measure it, nor whether the title sets the flag at
//! all. This answers that and nothing more: what is recorded is as without it.
//!
//! Every 5 s a line, also when there is nothing to count, for that is the
//! answer looked for: the texture records read, those that throw away and go
//! into a target's layout or another, with the flag and without (`undefined
//! alone`: the layout says as much, by Microsoft's specification; WinMac's
//! mode `2`), and the most frequent targets. The MiB are of the targets'
//! first level and slice, and more than could be spared: a target cleared
//! next, or written by no pass, has no load to leave out.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::barrier_classes::{BarrierGroup, TextureBarrier};

const SWITCH: &str = "VICTORY_DISCARD_FLAGS";
/// `D3D12_BARRIER_LAYOUT`: undefined, render target, depth stencil write.
const UNDEFINED: u32 = u32::MAX;
const RENDER_TARGET: u32 = 2;
const DEPTH_WRITE: u32 = 4;
/// `D3D12_BARRIER_ACCESS_NO_ACCESS`.
const NO_ACCESS: u32 = 0x8000_0000;
/// `D3D12_TEXTURE_BARRIER_FLAG_DISCARD`.
const DISCARD: u32 = 1;
/// The targets named in a line.
const NAMED: usize = 8;

fn wanted(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "count")
}

/// The switch, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var(SWITCH).ok();
        let on = wanted(value.as_deref());
        if on {
            tracing::info!("{SWITCH}=count: the title's texture barriers that throw a texture's contents away are counted; nothing else changes");
        } else if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) {
            tracing::warn!(?value, "{SWITCH} is count or nothing: off");
        }
        on
    })
}

/// How a record throws away what its texture held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Says {
    /// By the flag.
    Flag,
    /// Only by the undefined layout, with no access before.
    Layout,
}

/// What a record says of it, if anything. (Undefined before and after is
/// about memory alone; the flag from another layout is not allowed and
/// throws nothing away.)
fn says(b: &TextureBarrier) -> Option<Says> {
    if b.layout_before != UNDEFINED || b.layout_after == UNDEFINED {
        return None;
    }
    if b.flags & DISCARD != 0 {
        Some(Says::Flag)
    } else {
        (b.access_before == NO_ACCESS).then_some(Says::Layout)
    }
}

/// The bytes of a texel of the title's (DXGI) format as a target of ours has
/// it; 0 for one that is no target's (its row says 0.0 MiB).
fn texel_bytes(dxgi: u32) -> u64 {
    match crate::metal::format::pixel(dxgi) {
        // Depth16Unorm; Depth32Float; Depth32Float_Stencil8, two planes.
        250 => 2,
        252 => 4,
        260 => 5,
        format => crate::metal::rt_usage::bytes_of(1, 1, 1, format),
    }
}

/// A target: width, height, format, whether it is depth; and by what.
type Target = (u64, u32, u32, bool, Says);

#[derive(Default)]
struct Counts {
    /// Since the last line: texture records read; those with the flag that
    /// [`says`] takes for nothing.
    records: AtomicU64,
    flag_only: AtomicU64,
    /// Those that throw away, by [`Says`]: into a target's layout, into another.
    thrown: [[AtomicU64; 2]; 2],
    targets: Mutex<Option<HashMap<Target, u64>>>,
}

impl Counts {
    const fn new() -> Counts {
        Counts {
            records: AtomicU64::new(0),
            flag_only: AtomicU64::new(0),
            thrown: [const { [const { AtomicU64::new(0) }; 2] }; 2],
            targets: Mutex::new(None),
        }
    }

    /// Counts the records of `groups`; `texture` gives a resource's width,
    /// height and format.
    fn note(&self, groups: &[BarrierGroup], texture: impl Fn(crate::object::This) -> Option<(u64, u32, u32)>) {
        for g in groups.iter().filter(|g| g.kind == 1 && g.count != 0 && !g.barriers.is_null()) {
            self.records.fetch_add(u64::from(g.count), Relaxed);
            // SAFETY: a texture group has `count` texture barriers.
            for b in unsafe { std::slice::from_raw_parts(g.barriers.cast::<TextureBarrier>(), g.count as usize) } {
                let Some(says) = says(b) else {
                    self.flag_only.fetch_add(u64::from(b.flags & DISCARD != 0), Relaxed);
                    continue;
                };
                let target = matches!(b.layout_after, RENDER_TARGET | DEPTH_WRITE);
                self.thrown[says as usize][usize::from(!target)].fetch_add(1, Relaxed);
                if target && let Some((width, height, format)) = texture(b.resource) {
                    let mut targets = self.targets.lock().unwrap_or_else(|e| e.into_inner());
                    let key = (width, height, format, b.layout_after == DEPTH_WRITE, says);
                    *targets.get_or_insert_default().entry(key).or_default() += 1;
                }
            }
        }
    }

    /// The line of `frames` frames; what it says is let go.
    fn line(&self, frames: u64) -> String {
        let per = |n: u64| n as f64 / frames.max(1) as f64;
        let take = |n: &AtomicU64| per(n.swap(0, Relaxed));
        let [flag, layout] = self.thrown.each_ref().map(|by| by.each_ref().map(take));
        let mut targets: Vec<_> = self.targets.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default().into_iter().collect();
        let mib = |&((width, height, format, _, _), n): &(Target, u64)| {
            per(n) * (width * u64::from(height) * texel_bytes(format)) as f64 / f64::from(1 << 20)
        };
        // (The sum of nothing is -0.0, and says so in the line.)
        let all = |by: Says| targets.iter().filter(|t| t.0.4 == by).map(mib).sum::<f64>() + 0.0;
        let mut line = format!(
            "discard flags ({SWITCH}=count; {frames} frames, per frame): texture records {:.1}; thrown away by the flag: {:.2} into a \
             target's layout ({:.1} MiB), {:.2} into another; by the undefined layout alone: {:.2} into a target's ({:.1} MiB), {:.2} into \
             another; the flag from another layout {:.2}",
            take(&self.records),
            flag[0],
            all(Says::Flag),
            flag[1],
            layout[0],
            all(Says::Layout),
            layout[1],
            take(&self.flag_only)
        );
        targets.sort_by(|a, b| mib(b).total_cmp(&mib(a)).then(b.1.cmp(&a.1)).then(a.0.cmp(&b.0)));
        for t in targets.iter().take(NAMED) {
            let ((width, height, format, depth, says), n) = *t;
            let (kind, by) = (if depth { "depth" } else { "colour" }, if says == Says::Flag { "flag" } else { "layout" });
            line.push_str(&format!("; {width}x{height} format {format} {kind}, {by}: {:.2}, {:.1} MiB", per(n), mib(t)));
        }
        if targets.len() > NAMED {
            line.push_str(&format!("; {} other kinds", targets.len() - NAMED));
        }
        line
    }
}

static COUNTS: Counts = Counts::new();

/// The title's enhanced barrier call, before it is recorded.
///
/// # Safety
/// `groups` is `count` groups as the title passes them, each with its
/// `count` records at `barriers`.
#[cfg(windows)]
pub(crate) unsafe fn note(count: u32, groups: *const u8) {
    if count == 0 || groups.is_null() {
        return;
    }
    // SAFETY: the caller's.
    let groups = unsafe { std::slice::from_raw_parts(groups.cast::<BarrierGroup>(), count as usize) };
    COUNTS.note(groups, |resource| {
        crate::resource::is_resource(resource).then(|| {
            let (_, width, height, format, _) = crate::resource::brief(resource);
            (width, height, format)
        })
    });
}

/// A frame was presented: the line, every 5 s.
pub(crate) fn presented() {
    if !on() {
        return;
    }
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let frames = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let (since, frames) = last.get_or_insert_with(|| (Instant::now(), 0));
        *frames += 1;
        if since.elapsed() < Duration::from_secs(5) {
            return;
        }
        let frames = *frames;
        *last = Some((Instant::now(), 0));
        frames
    };
    tracing::info!("{}", COUNTS.line(frames));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::This;

    fn record(before: u32, after: u32, access_before: u32, flags: u32, resource: usize) -> TextureBarrier {
        TextureBarrier {
            sync_before: 0,
            sync_after: 0,
            access_before,
            access_after: 0,
            layout_before: before,
            layout_after: after,
            resource: resource as This,
            subresources: [0; 6],
            flags,
        }
    }

    #[test]
    fn only_count_asks_for_it() {
        assert!(wanted(Some("count")) && wanted(Some(" count ")));
        for off in [None, Some(""), Some("0"), Some("1"), Some("2")] {
            assert!(!wanted(off), "{off:?}");
        }
    }

    #[test]
    fn a_record_throws_away_only_out_of_the_undefined_layout() {
        use windows::Win32::Graphics::Direct3D12::*;
        // The numbers here are those of the interface.
        assert_eq!(UNDEFINED, D3D12_BARRIER_LAYOUT_UNDEFINED.0 as u32);
        assert_eq!(RENDER_TARGET, D3D12_BARRIER_LAYOUT_RENDER_TARGET.0 as u32);
        assert_eq!(DEPTH_WRITE, D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE.0 as u32);
        assert_eq!(NO_ACCESS, D3D12_BARRIER_ACCESS_NO_ACCESS.0 as u32);
        assert_eq!(DISCARD, D3D12_TEXTURE_BARRIER_FLAG_DISCARD.0 as u32);
        let of = |before, after, access, flags| says(&record(before, after, access, flags, 0));
        assert_eq!(of(UNDEFINED, RENDER_TARGET, NO_ACCESS, DISCARD), Some(Says::Flag));
        assert_eq!(of(UNDEFINED, RENDER_TARGET, 0, DISCARD), Some(Says::Flag));
        assert_eq!(of(UNDEFINED, DEPTH_WRITE, NO_ACCESS, 0), Some(Says::Layout));
        assert_eq!(of(UNDEFINED, DEPTH_WRITE, 0, 0), None, "something wrote it, by its access");
        assert_eq!(of(UNDEFINED, UNDEFINED, NO_ACCESS, DISCARD), None, "about memory alone");
        assert_eq!(of(RENDER_TARGET, DEPTH_WRITE, NO_ACCESS, DISCARD), None);
    }

    #[test]
    fn the_line_says_how_many_and_of_what() {
        let counts = Counts::new();
        let nothing = counts.line(10);
        assert!(nothing.contains("texture records 0.0; thrown away by the flag: 0.00 into a target's layout (0.0 MiB), 0.00"), "{nothing}");
        let records = [
            record(UNDEFINED, RENDER_TARGET, NO_ACCESS, DISCARD, 1),
            record(UNDEFINED, RENDER_TARGET, NO_ACCESS, DISCARD, 1),
            record(UNDEFINED, DEPTH_WRITE, NO_ACCESS, 0, 2),
            record(UNDEFINED, 0, NO_ACCESS, DISCARD, 1),
            record(RENDER_TARGET, 0, NO_ACCESS, DISCARD, 1),
            record(RENDER_TARGET, 0, 0, 0, 1),
        ];
        let group = |kind| BarrierGroup { kind, count: records.len() as u32, barriers: records.as_ptr().cast() };
        // (A group of another kind is not read, nor one with no records.)
        let none = BarrierGroup { kind: 1, count: 3, barriers: std::ptr::null() };
        // R8G8B8A8_UNORM, 4 bytes a texel: 4 MiB; D32_FLOAT, half as high: 2 MiB.
        counts.note(&[group(1), group(2), none], |r| Some(if r as usize == 1 { (1024, 1024, 28) } else { (1024, 512, 40) }));
        assert_eq!(
            counts.line(2),
            "discard flags (VICTORY_DISCARD_FLAGS=count; 2 frames, per frame): texture records 3.0; thrown away by the flag: 1.00 into a \
             target's layout (4.0 MiB), 0.50 into another; by the undefined layout alone: 0.50 into a target's (1.0 MiB), 0.00 into another; \
             the flag from another layout 0.50; 1024x1024 format 28 colour, flag: 1.00, 4.0 MiB; 1024x512 format 40 depth, layout: 0.50, \
             1.0 MiB"
        );
        assert!(counts.line(2).ends_with("the flag from another layout 0.00"), "let go");
    }
}
