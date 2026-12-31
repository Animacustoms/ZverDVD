//! mac (log only): the title's texture copies the recorder could not make:
//! which, and why.
//!
//! `CopyTextureRegion` and `CopyResource` leave out what they cannot copy.
//! The first was counted without a word on what it was, the second not at
//! all: on Series X one copy a frame went so (28 December 2026) and the log
//! did not tell of what. The reason is worked out here, after the copy was
//! refused, from the two places alone: nothing is made for it, and what is
//! copied and what is not stays as it was.
//!
//! A line for the first 16, for every 1024th after, and for the first of
//! each kind (the call, the reason and both sides' formats and sizes; 64
//! kinds at most). A copy whose size comes out as nothing counts as made.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::super::CopyLocation;
use super::depth_planes;
use crate::metal::format;
use crate::resource::PlacedFootprint;

/// `D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT`.
const FOOTPRINT: u32 = 1;
/// Kinds of lost copies kept apart.
const KINDS: usize = 64;

/// A subresource a copy names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    /// The title's texture: `DXGI_FORMAT`, level 0's size, layers (a 3D
    /// texture's depth), levels, samples, `D3D12_RESOURCE_FLAGS`.
    format: u32,
    width: u64,
    height: u32,
    layers: u32,
    mips: u32,
    samples: u32,
    flags: u32,
    level: u32,
    slice: u32,
    plane: u32,
    /// Its Metal texture as it is now, if there is one.
    metal: Option<Made>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Made {
    format: u64,
    /// Levels left out (`VICTORY_METAL_TEX_MIP_DROP`).
    drop: u32,
    /// 8 bits kept as 32 (`crate::metal::wide_r8`).
    wide: bool,
}

/// One side of a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// No resource, or a buffer named as a texture.
    Nothing,
    /// Rows in a buffer.
    Rows(PlacedFootprint),
    Texture(Place),
}

impl std::fmt::Display for Side {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Side::Nothing => f.write_str("no texture"),
            Side::Rows(r) => write!(f, "rows of format {} {}x{}x{} pitch {}", r.format, r.width, r.height, r.depth, r.row_pitch),
            Side::Texture(t) => {
                write!(f, "texture of format {} {}x{}x{} mips {} samples {} flags {:#x}", t.format, t.width, t.height, t.layers, t.mips, t.samples, t.flags)?;
                write!(f, ", level {} slice {} plane {}, ", t.level, t.slice, t.plane)?;
                match t.metal {
                    Some(m) => write!(f, "Metal format {} levels left out {} wide {}", m.format, m.drop, m.wide),
                    None => f.write_str("no Metal texture"),
                }
            }
        }
    }
}

/// What `at` names, and where in title memory its resource starts (0: not
/// told). No Metal texture is made for it.
fn side(at: &CopyLocation) -> (Side, usize) {
    const TEXTURE_3D: u32 = 4;
    if at.kind == FOOTPRINT {
        return (Side::Rows(at.footprint), crate::resource::buffer_bytes(at.resource).map_or(0, |(start, _)| start as usize));
    }
    let Some((memory, desc)) = crate::resource::texture_memory(at.resource) else { return (Side::Nothing, 0) };
    let layers = u32::from(desc.depth_or_array_size).max(1);
    // (As `texture_at` takes the index apart: a 3D texture has one slice.)
    let (mips, slices) = (crate::resource::mip_count(&desc).max(1), if desc.dimension == TEXTURE_3D { 1 } else { layers });
    let index = at.footprint.offset as u32;
    let place = Place {
        format: desc.format,
        width: desc.width,
        height: desc.height,
        layers,
        mips,
        samples: desc.sample_count.max(1),
        flags: desc.flags,
        level: index % mips,
        slice: index / mips % slices,
        plane: index / mips / slices,
        metal: crate::metal::texture::known(at.resource).map(|t| Made { format: t.format, drop: t.drop, wide: t.wide_r8() }),
    };
    (Side::Texture(place), memory as usize)
}

/// Why `Recording::copy_region_inner` leaves out a copy of `from` to `to`:
/// its own questions in its own order, asked again.
fn why(from: &Side, to: &Side) -> &'static str {
    let deep = |m: Made| format::has_depth(m.format) || format::has_stencil(m.format);
    // What keeps one texture from being copied at all.
    let alone = |t: &Place| -> Result<Made, &'static str> {
        let Some(m) = t.metal else { return Err("a texture with no Metal texture") };
        if t.plane == 1 && format::has_stencil(m.format) {
            return Err("the stencil plane");
        }
        if t.plane != 0 {
            return Err("a plane its format has not");
        }
        if t.level < m.drop {
            return Err("a level VICTORY_METAL_TEX_MIP_DROP left out");
        }
        Ok(m)
    };
    match (from, to) {
        (Side::Nothing, _) | (_, Side::Nothing) => "no texture where one is named",
        (Side::Rows(_), Side::Rows(_)) => "rows to rows",
        (Side::Texture(a), Side::Texture(b)) => {
            // Both planes of a combined format go with the copy of plane 0.
            if let (Some(x), Some(y)) = (a.metal, b.metal)
                && (a.plane, b.plane) == (1, 1)
                && x.format == y.format
                && format::has_stencil(x.format)
            {
                return "the stencil plane alone, between textures of one format (a copy of their depth plane takes it along)";
            }
            match (alone(a), alone(b)) {
                (Err(why), _) | (_, Err(why)) => why,
                (Ok(x), Ok(y)) if x.wide != y.wide => "R8 texels kept as 32 bits on one side",
                (Ok(x), Ok(y)) if x.format != y.format && (deep(x) || deep(y)) => "depth between two formats",
                (Ok(x), Ok(y)) if x.format != y.format => "two formats with no view from one to the other",
                _ => "no memory for it",
            }
        }
        (Side::Rows(rows), Side::Texture(t)) | (Side::Texture(t), Side::Rows(rows)) => match alone(t) {
            Err(why) => why,
            Ok(m) if m.wide => "R8 texels kept as 32 bits on one side",
            Ok(_) if crate::resource::element(rows.format).is_none() => "rows of a format not known",
            Ok(m) if deep(m) => "depth or stencil to or from rows",
            Ok(_) => "no buffer, or no memory for it",
        },
    }
}

/// Whether a copy is of the kinds `VICTORY_METAL_DEPTH_PLANE_COPY` carries.
fn of_a_twin(from: &Side, to: &Side) -> bool {
    let plane = |side: &Side| match side {
        Side::Texture(t) => t.metal.map(|m| (m.format, t.format, t.plane)),
        _ => None,
    };
    matches!((plane(from), plane(to)), (Some(a), Some(b)) if depth_planes::carried(a, b))
}

/// Counts a copy of `src` (`source_box` of it) to `dst` at `at` that `call`
/// left out, and says it (see the module).
pub(super) fn note(call: &'static str, dst: &CopyLocation, at: [u32; 3], src: &CopyLocation, source_box: Option<[u32; 6]>) {
    static LOST: AtomicU64 = AtomicU64::new(0);
    static SEEN: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());
    let ((from, from_at), (to, to_at)) = (side(src), side(dst));
    let why = if depth_planes::on() && of_a_twin(&from, &to) {
        "a depth or stencil plane VICTORY_METAL_DEPTH_PLANE_COPY could not take (other depth would be rounded to 16 bits, several samples, or no twin or view)"
    } else {
        why(&from, &to)
    };
    let n = LOST.fetch_add(1, Relaxed);
    let of_kind = {
        let kind = format!("{call}: {why}: {from} -> {to}");
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, count)) = seen.iter_mut().find(|(k, _)| *k == kind) {
            *count += 1;
            Some(*count)
        } else if seen.len() < KINDS {
            seen.push((kind, 1));
            Some(1)
        } else {
            None
        }
    };
    if n < 16 || n.is_multiple_of(1024) || of_kind == Some(1) {
        tracing::warn!(
            n,
            call,
            why,
            of_this_kind = of_kind.unwrap_or(0),
            %from,
            %to,
            ?at,
            ?source_box,
            from_at = format_args!("{from_at:#x}"),
            to_at = format_args!("{to_at:#x}"),
            "metal: a texture copy was dropped"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metal::format::mtl::{BC3_RGBA_SRGB, DEPTH32_FLOAT, DEPTH32_FLOAT_STENCIL8, R8_UINT, R32_FLOAT, R32_UINT, RGBA8_UNORM};

    fn texture(format: u32, metal: u64) -> Place {
        let metal = Some(Made { format: metal, drop: 0, wide: false });
        Place { format, width: 64, height: 64, layers: 1, mips: 1, samples: 1, flags: 0, level: 0, slice: 0, plane: 0, metal }
    }

    #[test]
    fn a_lost_copy_says_why() {
        let both = texture(19, DEPTH32_FLOAT_STENCIL8);
        let stencil = Place { plane: 1, ..both };
        let of = |a: Place, b: Place| why(&Side::Texture(a), &Side::Texture(b));
        assert_eq!(of(both, texture(41, R32_FLOAT)), "depth between two formats");
        assert_eq!(of(both, texture(40, DEPTH32_FLOAT)), "depth between two formats");
        assert_eq!(of(texture(41, R32_FLOAT), both), "depth between two formats");
        assert_eq!(of(stencil, texture(62, R8_UINT)), "the stencil plane");
        assert_eq!(of(texture(62, R8_UINT), stencil), "the stencil plane");
        assert!(of(stencil, stencil).starts_with("the stencil plane alone"));
        assert_eq!(of(Place { plane: 1, ..texture(28, RGBA8_UNORM) }, both), "a plane its format has not");
        let wide = Place { metal: Some(Made { format: R32_UINT, drop: 0, wide: true }), ..texture(62, R8_UINT) };
        assert_eq!(of(wide, texture(62, R8_UINT)), "R8 texels kept as 32 bits on one side");
        let cut = Place { metal: Some(Made { format: BC3_RGBA_SRGB, drop: 2, wide: false }), mips: 11, ..texture(78, BC3_RGBA_SRGB) };
        assert_eq!(of(cut, texture(78, BC3_RGBA_SRGB)), "a level VICTORY_METAL_TEX_MIP_DROP left out");
        assert_eq!(of(Place { metal: None, ..both }, both), "a texture with no Metal texture");
        assert_eq!(of(texture(28, RGBA8_UNORM), texture(41, R32_FLOAT)), "two formats with no view from one to the other");
        assert_eq!(why(&Side::Nothing, &Side::Texture(both)), "no texture where one is named");
        let rows = |format| Side::Rows(PlacedFootprint { offset: 0, format, width: 64, height: 64, depth: 1, row_pitch: 256 });
        assert_eq!(why(&rows(39), &Side::Texture(both)), "depth or stencil to or from rows");
        assert_eq!(why(&Side::Texture(texture(28, RGBA8_UNORM)), &rows(0)), "rows of a format not known");
        assert_eq!(why(&rows(0), &Side::Texture(both)), "rows of a format not known");
        assert!(of_a_twin(&Side::Texture(stencil), &Side::Texture(texture(62, R8_UINT))));
        assert!(!of_a_twin(&Side::Texture(both), &rows(39)));
        assert_eq!(why(&rows(28), &rows(28)), "rows to rows");
    }

    #[test]
    fn a_lost_copys_sides_are_told() {
        let said = Side::Texture(Place { plane: 1, flags: 2, ..texture(19, DEPTH32_FLOAT_STENCIL8) }).to_string();
        assert_eq!(
            said,
            "texture of format 19 64x64x1 mips 1 samples 1 flags 0x2, level 0 slice 0 plane 1, Metal format 260 levels left out 0 wide false"
        );
        assert!(Side::Texture(Place { metal: None, ..texture(28, 0) }).to_string().ends_with("no Metal texture"));
    }
}
