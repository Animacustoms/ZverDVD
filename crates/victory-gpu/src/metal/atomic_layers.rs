//! mac (`VICTORY_METAL_ATOMIC_LAYERS=1`, off by default): the GPU's atomics
//! on 32-bit textures reach every slice and level.
//!
//! From HybridMac by bobaknabe (e6d74b9, GPL-3.0-or-later,
//! crates/winmac-gpu/src/atomic_layers.rs and metal/texture.rs), changed: off
//! unless set and on every chip then, without its hair, and our lazily made
//! textures minded.
//!
//! An Apple GPU before family 10 has no such instruction for a texture. Apple's
//! compiler works out where the texel lies in memory, and takes the way to its
//! slice and level from the lower half of the texture's resource ID. That is 0
//! unless the texture was made with `MTLTextureUsageShaderAtomic` (so the author
//! read the drivers). Measured outside the game on an M1 Max, macOS 27.3, 29
//! December 2026, each texel of a texture marked once: without the usage none of
//! the texels of a volume of 8x8x40 or of 40x23x192 came out right, 1 in 85 of
//! one of 80x46x68, none of a flat texture's level 2, 1 in 16 of a volume's
//! level 1; with it all of them did, alone and in a heap. An array of 64x64x8 was
//! right either way.
//!
//! The title does atomics on volumes of these three shapes, and on one of
//! 64x64x64 (`VICTORY_ATOMIC_TEXTURES`, eight journals of December: programs
//! 76c35de1c2444e67, c3f65a5eb6b8cbb3 and 15c34c906ac8b908 on the three). Its
//! own format is R32_UINT for all four, so they ask for the usage.
//!
//! **Which textures** ([`takes`]): Metal has 32-bit atomics on `R32Uint` and
//! `R32Sint` alone and ends the process where the usage is asked for with any
//! other format, so it is asked for only where the title's own format is one of
//! these. An RGB9E5 texture is made in `R32Uint` too and never asks, nor does one
//! of 32 bits without a type (39), which is made in `R32Float`: the log names
//! such a one, atomics through a view of it are lost as before. A flat texture of
//! one level is right without.
//!
//! No program changes, and no key of one.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use super::format::mtl;

/// `MTLTextureUsageShaderAtomic`.
pub(super) const ATOMIC: u64 = 0x20;

/// Most textures the log tells of.
const TOLD: usize = 64;

#[cfg(test)]
thread_local! {
    /// Whether this thread's textures ask, over the environment's.
    pub(crate) static FORCED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

fn on() -> bool {
    #[cfg(test)]
    if let Some(forced) = FORCED.get() {
        return forced;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_ATOMIC_LAYERS");
        if on {
            tracing::info!(
                "VICTORY_METAL_ATOMIC_LAYERS=1: textures of 32-bit whole numbers with slices or levels that the title's programs \
                 write are made for the GPU's atomics (before the M5 they reach the first slice alone without)"
            );
        }
        on
    })
}

/// Metal made a texture without the usage that it had not made with it.
static REFUSED: AtomicBool = AtomicBool::new(false);

/// Whether a texture made in Metal format `format`, for a title's whose own
/// format is `own`, can have the usage and has a use for it: `layered`, more
/// than one slice or level.
pub(super) fn takes(own: u64, format: u64, samples: u32, layered: bool) -> bool {
    matches!(format, mtl::R32_UINT | mtl::R32_SINT) && own == format && samples <= 1 && layered
}

/// The usage a title's texture of Metal format `own` asks for beyond the
/// usual: [`ATOMIC`] or nothing.
pub(super) fn usage(own: u64, unordered: bool, samples: u32, layered: impl FnOnce() -> bool) -> u64 {
    // Asked at every look for a texture: the cheap part first.
    if unordered && takes(own, own, samples, true) && on() && layered() && !REFUSED.load(Relaxed) { ATOMIC } else { 0 }
}

/// `usage` as a texture may be made with: the atomics only where Metal takes
/// them (it may come from the texture before it at its memory).
pub(super) fn kept(usage: u64, own: u64, format: u64, samples: u32, layered: bool) -> u64 {
    if takes(own, format, samples, layered) { usage } else { usage & !ATOMIC }
}

/// The usage a texture of `args` may come to have besides the one it is asked
/// for with: with the atomics where that is without, and the other way round.
/// `None`: it is never made with them (and always, without the switch or once
/// Metal has refused one).
pub(super) fn other(args: &super::TextureArgs) -> Option<u64> {
    let layered = args.depth.max(args.layers) > 1 || args.levels > 1;
    (takes(args.format, args.format, args.samples as u32, layered) && on() && !REFUSED.load(Relaxed))
        .then(|| if args.usage & ATOMIC != 0 { args.usage & !ATOMIC } else { args.usage | ATOMIC | 2 })
}

/// Metal made that texture only without: none is asked for it from here on
/// (one that lacks it would be made again at every look).
pub(super) fn refused(format: u64, shape: Shape) {
    if !REFUSED.swap(true, Relaxed) {
        tracing::error!(
            format,
            ?shape,
            "VICTORY_METAL_ATOMIC_LAYERS: Metal makes no such texture for atomics: from here on textures are made without, as before"
        );
    }
}

/// Width, height, slices (of a volume or an array) and levels.
pub(super) type Shape = [u32; 4];

/// The title's texture of DXGI format `dxgi` and this shape was made for
/// unordered access, a volume or not: with the switch told once a shape, with
/// whether it has the usage.
pub(super) fn made(dxgi: u32, volume: bool, shape: Shape, usage: u64, pooled: bool) {
    let [width, height, slices, levels] = shape;
    if !matches!(dxgi, 39 | 41 | 42 | 43) || slices <= 1 && levels <= 1 || !on() {
        return;
    }
    static SEEN: Mutex<BTreeSet<(u32, bool, Shape, bool)>> = Mutex::new(BTreeSet::new());
    let atomics = usage & ATOMIC != 0;
    if first(&mut SEEN.lock().unwrap_or_else(|e| e.into_inner()), (dxgi, volume, shape, atomics)) {
        tracing::info!(
            dxgi,
            volume,
            width,
            height,
            slices,
            levels,
            atomics,
            pooled,
            "VICTORY_METAL_ATOMIC_LAYERS: a texture of one 32-bit number with slices or levels that the title's programs write"
        );
    }
}

/// Whether `one` is new, and one of the first [`TOLD`].
fn first<T: Ord>(seen: &mut BTreeSet<T>, one: T) -> bool {
    seen.len() < TOLD && seen.insert(one)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_numbers_of_32_bits_with_slices_or_levels_take_it() {
        for format in 0..=600 {
            assert_eq!(takes(format, format, 1, true), format == 53 || format == 54, "Metal format {format}");
        }
        assert!(takes(53, 53, 0, true), "no number of samples is one sample");
        assert!(!takes(53, 53, 4, true) && !takes(54, 54, 2, true));
        assert!(!takes(53, 53, 1, false), "one slice of one level");
        // RGB9E5 (93) stands in R32Uint, and one of no type in R32Float (55).
        assert!(!takes(93, 53, 1, true) && !takes(55, 55, 1, true));
        // Made again in another's format, with the usage it had.
        assert_eq!((kept(0x33, 53, 53, 1, true), kept(0x33, 70, 70, 1, true), kept(0x33, 93, 53, 1, true)), (0x33, 0x13, 0x13));
    }

    #[test]
    fn it_is_asked_for_with_the_switch_and_unordered_access_alone() {
        FORCED.set(Some(false));
        assert_eq!(usage(53, true, 1, || true), 0);
        FORCED.set(Some(true));
        assert_eq!([usage(53, true, 1, || true), usage(53, true, 1, || false), usage(53, false, 1, || true), usage(55, true, 1, || true)], [ATOMIC, 0, 0, 0]);
        FORCED.set(None);
    }

    #[test]
    fn a_place_in_the_pool_is_measured_both_ways() {
        let flat = super::super::TextureArgs { format: 53, depth: 1, layers: 1, levels: 1, samples: 1, usage: 0x17, ..Default::default() };
        let volume = super::super::TextureArgs { depth: 192, ..flat };
        FORCED.set(Some(true));
        assert_eq!(other(&volume), Some(0x37));
        assert_eq!(other(&super::super::TextureArgs { usage: 0x33, ..volume }), Some(0x13));
        // Never the atomics without the shader's write.
        assert_eq!(other(&super::super::TextureArgs { usage: 0x15, ..volume }), Some(0x37));
        assert_eq!((other(&flat), other(&super::super::TextureArgs { format: 55, ..volume })), (None, None));
        FORCED.set(Some(false));
        assert_eq!(other(&volume), None);
        FORCED.set(None);
    }

    #[test]
    fn the_log_tells_of_each_shape_once_and_ends() {
        let mut seen = BTreeSet::new();
        assert!(first(&mut seen, 7) && !first(&mut seen, 7) && first(&mut seen, 8));
        let more = (100..1000).filter(|&n| first(&mut seen, n)).count();
        assert_eq!(more + 2, TOLD);
    }
}
