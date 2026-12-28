//! mac: `VICTORY_METAL_RT_LAZY_UNORDERED=1`, or `=<width>x<height>:<Metal pixel format>,...` (off unless set): render
//! targets that the title may write from a shader, and was never seen to, are made without shader write and pixel format
//! views, so that the GPU compresses them losslessly.
//!
//! `VICTORY_METAL_RT_LAZY_USAGE` ([`super::rt_usage`]) does it for targets whose resource has no unordered access. The
//! title asks for that access for most of its large targets, and takes some of them into it at no time: in two drives of
//! 23 and 24 December 2026 the shapes of [`MEASURED`] were drawn at 80 to 90 MiB a frame (a target's size once a pass) and
//! had no barrier into unordered access. `=1` takes those. Not one of the 1280x720 targets is among them: most are
//! written every frame, and a promoted target leaves the heap that the targets of the title's pool share.
//!
//! Such a target is promoted by the first unordered view or clear, clear in rectangles, view in another layout or upscale
//! into it (`super::texture::promote`), its texels kept; a mere look-up by its own resource, which names unordered access
//! each time, does not. A barrier is no proof that there is no view: whether the title makes one the log says, by the
//! promotions. A shape promoted for a write once is made as without the switch from then on ([`barred`]), so that a
//! target that is made again and again is not copied each time.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::rt_usage::{Need, bytes_of};

const NAME: &str = "VICTORY_METAL_RT_LAZY_UNORDERED";

/// A target's width, height and Metal pixel format.
type Shape = (u32, u32, u64);

/// Drawn, and never taken into unordered access in either drive (by MiB a frame, the most first).
const MEASURED: [Shape; 6] = [(3840, 2160, 70), (1920, 1080, 115), (1920, 1080, 90), (994, 624, 80), (1920, 1080, 70), (2048, 2048, 30)];

/// The shapes a value names; none for one that names none, an error with the part that cannot be read.
fn parse(value: &str) -> Result<Vec<Shape>, String> {
    let one = |part: &str| {
        let (size, format) = part.split_once(':')?;
        let (width, height) = size.split_once('x')?;
        Some((width.trim().parse().ok()?, height.trim().parse().ok()?, format.trim().parse().ok()?))
    };
    match value.trim() {
        "" | "0" => Ok(Vec::new()),
        "1" => Ok(MEASURED.to_vec()),
        list => list.split(',').map(|part| one(part.trim()).ok_or_else(|| part.to_string())).collect(),
    }
}

fn list() -> &'static [Shape] {
    static LIST: OnceLock<Vec<Shape>> = OnceLock::new();
    LIST.get_or_init(|| match parse(&std::env::var(NAME).unwrap_or_default()) {
        Ok(list) => {
            if !list.is_empty() {
                tracing::info!(targets = ?list, "{NAME}: targets of these sizes and Metal formats are made without shader write until something writes them");
            }
            list
        }
        Err(bad) => {
            tracing::warn!(bad, "{NAME}: not 1 and not a list of <width>x<height>:<format>: none");
            Vec::new()
        }
    })
}

#[cfg(test)]
thread_local! {
    /// The shape asked for on this thread, besides the process's.
    pub(super) static ASKED: std::cell::Cell<Option<Shape>> = const { std::cell::Cell::new(None) };
}

/// Whether any shape is asked for.
#[inline]
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if ASKED.with(|a| a.get()).is_some() {
        return true;
    }
    !list().is_empty()
}

fn named(shape: Shape) -> bool {
    #[cfg(test)]
    if ASKED.with(|a| a.get()) == Some(shape) {
        return true;
    }
    list().contains(&shape)
}

/// Shapes that were promoted for a write.
static BARRED: Mutex<Vec<Shape>> = Mutex::new(Vec::new());

fn barred(shape: Shape) -> bool {
    BARRED.lock().unwrap_or_else(|e| e.into_inner()).contains(&shape)
}

/// Whether a texture of D3D12 `flags`, `samples` samples, `layers` layers and Metal `format`, made with no usage taken
/// over from an earlier one of its memory (`more`), is to be made without the two flags.
pub(super) fn wanted(flags: u32, samples: u32, layers: u32, (width, height, format): Shape, more: u64) -> bool {
    const RENDER_TARGET: u32 = 1;
    const DEPTH: u32 = 2;
    const UNORDERED: u32 = 4;
    on() && flags & (RENDER_TARGET | DEPTH | UNORDERED) == RENDER_TARGET | UNORDERED
        && samples <= 1
        && layers <= 1
        && more == 0
        && named((width, height, format))
        && !barred((width, height, format))
}

/// Made and their bytes, promoted and their bytes, since the start.
static MADE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static PROMOTED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Of those, by what for ([`Need`]).
static FOR: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Passes into one not promoted, and their bytes, since the last line.
static DRAWN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

fn count(counts: &[AtomicU64; 2], bytes: u64) {
    counts[0].fetch_add(1, Relaxed);
    counts[1].fetch_add(bytes, Relaxed);
}

/// One was made.
pub(super) fn made((width, height, format): Shape) {
    count(&MADE, bytes_of(width, height, 1, format));
}

/// One was promoted for `need`.
pub(super) fn promoted(shape: Shape, need: Need) {
    let (width, height, format) = shape;
    count(&PROMOTED, bytes_of(width, height, 1, format));
    FOR[need as usize].fetch_add(1, Relaxed);
    if need == Need::View {
        return;
    }
    let mut barred = BARRED.lock().unwrap_or_else(|e| e.into_inner());
    if !barred.contains(&shape) {
        barred.push(shape);
        tracing::info!(width, height, format, ?need, "{NAME}: a target was promoted for a write: others of its size and format are made as without the switch");
    }
}

/// A pass draws into colour target `t` (asked only with the switch).
pub(crate) fn drawn(t: &super::texture::MetalTexture) {
    if t.compressed_unordered() {
        count(&DRAWN, bytes_of(t.width, t.height, 1, t.format));
    }
}

/// The line, every 5 s; nothing without the switch.
pub(super) fn log(frames: f64) {
    static SINCE: Mutex<Option<(Instant, f64)>> = Mutex::new(None);
    if !on() {
        return;
    }
    let Ok(mut since) = SINCE.try_lock() else { return };
    let (at, before) = *since.get_or_insert((Instant::now(), 0.0));
    let frames = before + frames;
    if at.elapsed() < Duration::from_secs(5) {
        *since = Some((at, frames));
        return;
    }
    *since = Some((Instant::now(), 0.0));
    let of = |counts: &[AtomicU64; 2]| counts.each_ref().map(|n| n.load(Relaxed));
    let drawn = DRAWN.each_ref().map(|n| n.swap(0, Relaxed));
    tracing::info!("{}", line(of(&MADE), drawn, of(&PROMOTED), FOR.each_ref().map(|n| n.load(Relaxed)), frames.max(1.0)));
}

fn line(made: [u64; 2], drawn: [u64; 2], promoted: [u64; 2], by: [u64; 4], frames: f64) -> String {
    let mib = |bytes: u64| bytes as f64 / 1048576.0;
    format!(
        "{NAME}: {} targets made to be compressed ({:.1} MiB) since the start; drawn into compressed {:.1} passes and {:.1} MiB a frame; \
         promoted {} ({:.1} MiB) since the start: for another resource {}, a write by a shader {}, a view of another layout {}, made again {}",
        made[0],
        mib(made[1]),
        drawn[0] as f64 / frames,
        mib(drawn[1]) / frames,
        promoted[0],
        mib(promoted[1]),
        by[Need::AliasedUav as usize],
        by[Need::Uav as usize],
        by[Need::View as usize],
        by[Need::Remade as usize],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_names_shapes() {
        assert_eq!(parse(""), Ok(vec![]));
        assert_eq!(parse(" 0 "), Ok(vec![]));
        assert_eq!(parse("1"), Ok(MEASURED.to_vec()));
        assert_eq!(parse("3840x2160:70, 994x624:80"), Ok(vec![(3840, 2160, 70), (994, 624, 80)]));
        for bad in ["yes", "3840x2160", "3840:70", "3840x2160:70,", "-1x5:70"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(MEASURED.iter().all(|&(width, height, _)| (width, height) != (1280, 720)));
    }

    #[test]
    fn only_a_plain_target_of_a_named_shape_with_unordered_access_is_wanted() {
        // (A shape no list and no other test names.)
        let shape = (4242, 17, 70);
        assert!(!wanted(5, 1, 1, shape, 0), "not named");
        ASKED.with(|a| a.set(Some(shape)));
        assert!(wanted(5, 1, 1, shape, 0));
        for (flags, samples, layers, more, what) in [
            (1, 1, 1, 0, "no unordered access: the other switch's"),
            (4, 1, 1, 0, "no render target"),
            (7, 1, 1, 0, "a depth target"),
            (5, 4, 1, 0, "samples"),
            (5, 1, 6, 0, "layers"),
            (5, 1, 1, 2, "usage taken over"),
        ] {
            assert!(!wanted(flags, samples, layers, shape, more), "{what}");
        }
        assert!(!wanted(5, 1, 1, (4242, 18, 70), 0) && !wanted(5, 1, 1, (4242, 17, 80), 0));
        promoted(shape, Need::View);
        assert!(wanted(5, 1, 1, shape, 0), "a view in another layout is no write");
        promoted(shape, Need::Uav);
        assert!(!wanted(5, 1, 1, shape, 0), "written once");
        ASKED.with(|a| a.set(None));
    }

    #[test]
    fn the_line_is_by_the_frame() {
        let line = line([6, 120 << 20], [500, 9000 << 20], [2, 40 << 20], [0, 1, 1, 0], 100.0);
        assert!(line.contains("6 targets made to be compressed (120.0 MiB)") && line.contains("5.0 passes and 90.0 MiB a frame"), "{line}");
        assert!(line.contains("promoted 2 (40.0 MiB)") && line.contains("a write by a shader 1, a view of another layout 1, made again 0"), "{line}");
    }
}
