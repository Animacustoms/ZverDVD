//! mac (`VICTORY_METAL_DEPTH_PLANE_COPY=1`, off by default): texture copies
//! of one plane of a depth texture.
//!
//! Metal copies texels between textures of one format only and makes no
//! colour view of a depth texture, so three kinds of `CopyTextureRegion`
//! D3D12 allows were left out: depth to or from a colour texture (D32_FLOAT
//! with stencil to R32_FLOAT), depth between two depth formats (with stencil
//! and without), and the stencil plane, whatever is on the other side. On
//! Series X one copy a frame was left out (28 December 2026); that it is one
//! of these is likely and not shown (`super::copy_lost` tells).
//!
//! The finding is macbox-gdk's (f387bd3, after its PR #42 by JayyBG;
//! GPL-3.0-or-later) and WinMac's (`WINMAC_METAL_DEPTH_PLANE_COPY`, GPL-3.0),
//! which take depth between D32_FLOAT with and without stencil through a
//! buffer. No code of theirs is used: here the copy goes through the colour
//! twin a depth texture has for the programs that write it
//! (`MetalTexture::depth_twin`: the depth as R32Uint or R16Uint, the stencil
//! as R8Uint), so a part of a texture, a level or a slice goes as any other
//! copy does, and the bridge has nothing new. The twin holds 16 bits where
//! the title's depth has 16, which Metal keeps as a 32-bit float beside a
//! stencil: a copy through a buffer would have given the float's bits.
//!
//! Still left out, and said: depth of 24 bits (kept as a float, and its twin
//! too: the title's bits are not there), several samples, depth or stencil
//! to or from rows in a buffer, and what would leave depth in a destination
//! of 16 bits beside a stencil that the copy does not replace ([`rounds`]). A copy of the depth plane between two
//! textures of one combined format goes as before, stencil and all.
//!
//! What it costs: the source's twin is brought up to date first, both planes
//! at their full size, unless it is; a depth destination also gets a twin of
//! its own (memory: 4 or 2 bytes a texel, and 1 for the stencil), brought up
//! to date before and copied back after, every level and slice of it for each
//! level or slice copied.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::metal::format::{self, mtl};
use crate::metal::texture::MetalTexture;

pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_DEPTH_PLANE_COPY");
        if on {
            tracing::info!("VICTORY_METAL_DEPTH_PLANE_COPY=1: texture copies of a depth or stencil plane to another format go through the depth texture's colour twin");
        }
        on
    })
}

#[cfg(test)]
thread_local! {
    /// Tests: the switch on this thread, whatever the process's is.
    pub(super) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The bits a texel of `plane` has for the title, and whether it is a depth
/// texture's (the texture made in Metal's format `made` for the title's
/// `console` one). `None`: not a plane this carries.
fn bits(made: u64, console: u32, plane: u32) -> Option<(u32, bool)> {
    use mtl::*;
    if format::has_depth(made) {
        // (The widths `MetalTexture::depth_twin` gives its planes.)
        return match (plane, console) {
            (0, 44..=47) => None,
            (0, 53 | 55 | 118..=120) => Some((16, true)),
            (0, 19..=22 | 39..=41) => Some((32, true)),
            (0, _) if made == DEPTH16_UNORM => Some((16, true)),
            (1, _) if made == DEPTH32_FLOAT_STENCIL8 => Some((8, true)),
            _ => None,
        };
    }
    if plane != 0 || crate::metal::wide_r8::is(made, console) {
        return None;
    }
    match made {
        R32_UINT | R32_SINT | R32_FLOAT => Some((32, false)),
        R16_UINT | R16_SINT | R16_UNORM | R16_SNORM | R16_FLOAT => Some((16, false)),
        R8_UINT | R8_SINT | R8_UNORM | R8_SNORM => Some((8, false)),
        _ => None,
    }
}

/// A plane of a texture: Metal's format, the title's, the plane.
type Plane = (u64, u32, u32);

/// Whether a copy from `from` to `to` is one of these: texels of one width,
/// a depth texture's on one side at least, and not what Metal copies itself
/// (the depth plane between two textures of one format).
pub(super) fn carried(from: Plane, to: Plane) -> bool {
    let (Some((a, deep_a)), Some((b, deep_b))) = (bits(from.0, from.1, from.2), bits(to.0, to.1, to.2)) else {
        return false;
    };
    a == b && (deep_a || deep_b) && !(from.0 == to.0 && from.2 == 0 && to.2 == 0)
}

/// Whether a copy into `to` would round depth it does not replace: 16-bit
/// depth is a 32-bit float beside a stencil and 16 bits in the twin, and all
/// of the texture goes there and back. A later pass testing the same geometry
/// for EQUAL might miss what was rounded. `all`: the copy fills the plane, of
/// a texture of one level and slice.
fn rounds(to: Plane, all: bool) -> bool {
    to.0 != mtl::DEPTH16_UNORM && bits(to.0, to.1, 0) == Some((16, true)) && !(to.2 == 0 && all)
}

/// [`carried`] of two textures' planes, of one sample each, and nothing else
/// of the destination [`rounds`]; `fills`: the copy is of the whole level.
pub(super) fn takes(from: (&MetalTexture, u32), to: (&MetalTexture, u32), fills: bool) -> bool {
    let plane = |(t, plane): (&MetalTexture, u32)| (t.format, t.console_format, plane);
    let all = fills && to.0.mips <= 1 && to.0.depth_or_layers <= 1;
    from.0.samples <= 1 && to.0.samples <= 1 && carried(plane(from), plane(to)) && !rounds(plane(to), all)
}

/// The colour texture `plane` of `t` is copied through: its twin's of a
/// depth texture (made if it has none), else `t` itself.
pub(super) fn colour(t: &MetalTexture, plane: u32) -> Option<&MetalTexture> {
    if format::has_depth(t.format) { t.depth_twin()?.planes.get(plane as usize).map(|p| &**p) } else { Some(t) }
}

/// Counts a copy made and says the first 16 and every 1024th.
pub(super) fn made(from: (&MetalTexture, u32), to: (&MetalTexture, u32), size: [u32; 3]) {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let n = MADE.fetch_add(1, Relaxed);
    if n < 16 || n.is_multiple_of(1024) {
        tracing::info!(
            n,
            from_format = from.0.console_format,
            from_metal = from.0.format,
            from_plane = from.1,
            to_format = to.0.console_format,
            to_metal = to.0.format,
            to_plane = to.1,
            width = size[0],
            height = size[1],
            "metal: a copy of a depth or stencil plane went through its twin (VICTORY_METAL_DEPTH_PLANE_COPY)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtl::*;

    #[test]
    fn copies_of_one_plane_are_carried_where_the_texels_are_as_wide() {
        let both = |plane| (DEPTH32_FLOAT_STENCIL8, 19, plane);
        let small = |plane| (DEPTH32_FLOAT_STENCIL8, 118, plane);
        let (depth, shadow) = ((DEPTH32_FLOAT, 39, 0), (DEPTH16_UNORM, 53, 0));
        let (float, half, byte) = ((R32_FLOAT, 41, 0), (R16_UNORM, 56, 0), (R8_UINT, 62, 0));
        for (a, b) in [
            (both(0), depth), (both(0), float), (depth, float), (both(1), byte), (small(1), byte), (small(0), half),
            (small(0), shadow), (shadow, half), (both(1), small(1)),
        ] {
            assert!(carried(a, b) && carried(b, a), "{a:?} {b:?}");
        }
        assert!(carried(both(1), both(1)), "the stencil alone");
        for (a, b, what) in [
            (both(0), both(0), "Metal's own copy"),
            (depth, depth, "Metal's own copy"),
            (small(0), both(0), "Metal's own copy, of one format"),
            (float, float, "no depth"),
            (both(0), half, "other widths"),
            (small(0), float, "16 bits kept as a float"),
            (both(0), both(1), "another plane"),
            ((DEPTH32_FLOAT_STENCIL8, 45, 0), float, "24 bits"),
            (both(0), (RGBA8_UNORM, 28, 0), "four channels"),
            (both(1), (R32_UINT, 62, 0), "R8 kept as 32 bits"),
            (both(2), byte, "no such plane"),
            (float, (R32_FLOAT, 41, 1), "no such plane"),
        ] {
            assert!(!carried(a, b) && !carried(b, a), "{what}");
        }
        assert!(carried((DEPTH32_FLOAT_STENCIL8, 45, 1), byte), "a 24-bit depth's stencil is there");
    }

    #[test]
    fn a_copy_that_would_round_other_depth_is_left_out() {
        let small = |plane| (DEPTH32_FLOAT_STENCIL8, 118, plane);
        assert!(!rounds(small(0), true), "all of the depth is new");
        assert!(rounds(small(0), false), "a part of the depth");
        assert!(rounds(small(1), true) && rounds(small(1), false), "the stencil alone");
        for exact in [(DEPTH32_FLOAT_STENCIL8, 19, 0), (DEPTH32_FLOAT_STENCIL8, 19, 1), (DEPTH32_FLOAT, 39, 0), (DEPTH16_UNORM, 53, 0), (R16_UNORM, 56, 0)] {
            assert!(!rounds(exact, false), "{exact:?}");
        }
    }
}
