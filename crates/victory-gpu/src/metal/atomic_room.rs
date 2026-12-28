//! mac (`VICTORY_METAL_ATOMIC_ROOM=1|2`, off by default): memory of nobody's
//! behind a texture of 8 or 16 bits a texel that shaders write.
//!
//! From HybridMac by bobaknabe (a678c62, GPL-3.0-or-later,
//! crates/winmac-gpu/src/atomic_room.rs and metal/room.rs), changed: one
//! module, `VICTORY_METAL_RT_LAZY_USAGE` and `VICTORY_METAL_R8_ATOMICS` minded.
//!
//! The title's programs do whole-number atomics on flat textures. Metal has
//! them for 32 bits a texel only, and nothing stops a program on a smaller
//! one. On an M1 Max most of the bits are lost and some are written past the
//! texture's end (`super::wide_r8`); on an M4 the address of a texel was
//! reported to be that of a texture of 32 bits a texel at the same place. What
//! lies there is another texture, or what the GPU runs from.
//!
//! The switch changes no format, no program and no contents, so the lost bits
//! stay lost (`super::wide_r8` keeps them, for one kind of texture). It gives
//! such a texture room behind it ([`behind`]) that is asked of Metal with it
//! and holds nothing, so that a wrong address stays inside.
//!
//! **How far a wrong address can be.** It is made of a base and an offset, and
//! both only add. The base is the texture's start, or the start of a level or
//! a slice in its own layout: inside the texture. The offset is one inside the
//! same texture with 32 bits a texel, laid out as such, or the texel's place
//! in the texture's own layout times 32 bits. So it stays below the texture's
//! own size and the larger of the two ([`room`]), and never lies before the
//! texture. (A model, checked in the tests here; what an M1 Max does is not
//! known beyond the test on the GPU.)
//!
//! **Which textures** ([`per_word`]): every one of the title's of 8 or 16 bits
//! a texel with shader write, not only those of whole numbers: one Metal
//! texture stands for all the title's textures of one size and shape at one
//! address, and a view of whole numbers can be made of any of them. With `2`
//! also the writable planes of depth textures (`super::texture::DepthTwin`):
//! hundreds of MiB, for planes nothing is known to do atomics on.
//!
//! **Where.** In the render targets' pool the room is part of what a target
//! takes: the packing keeps it clear of every target that shares no memory
//! with this one, and the heap holds it at its end too (`super::poolheap`). A
//! target that does share may lie over the room as over the texture itself:
//! the title does not use the two at one time. Outside the pool such a texture
//! is the only thing in a placement heap of its own ([`Apart`]), at its start.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::format::mtl;
use super::{Handle, Metal, Object, TextureArgs};

/// `MTLTextureUsageShaderWrite`.
const SHADER_WRITE: u64 = 2;

#[cfg(test)]
thread_local! {
    /// The level for the textures this thread makes, over the environment's.
    pub(crate) static FORCED: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}

/// What `VICTORY_METAL_ATOMIC_ROOM` asks for: 0 nothing, 1 room behind the
/// title's textures, 2 behind the writable planes of depth textures too;
/// anything else is nothing, and said.
fn asked(value: Option<&str>) -> Option<u8> {
    match value.map(str::trim) {
        None | Some("" | "0") => Some(0),
        Some("1") => Some(1),
        Some("2") => Some(2),
        Some(_) => None,
    }
}

fn level() -> u8 {
    #[cfg(test)]
    if let Some(forced) = FORCED.get() {
        return forced;
    }
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let value = std::env::var("VICTORY_METAL_ATOMIC_ROOM").ok();
        let Some(level) = asked(value.as_deref()) else {
            tracing::warn!(value, "VICTORY_METAL_ATOMIC_ROOM: not 0, 1 or 2: off");
            return 0;
        };
        if level != 0 {
            tracing::info!(
                level,
                "VICTORY_METAL_ATOMIC_ROOM: textures of 8 and 16 bits a texel that shaders write get memory of nobody's behind them, as much as they would take with 32 bits a texel or more"
            );
        }
        level
    })
}

/// Whether textures get room at all.
pub(super) fn on() -> bool {
    level() != 0
}

/// How many texels of Metal pixel format `format` go into 32 bits: 4 or 2 for
/// the formats of 8 and 16 bits a shader can write, 0 for every other.
fn per_word(format: u64) -> u64 {
    match format {
        mtl::R8_UNORM | mtl::R8_SNORM | mtl::R8_UINT | mtl::R8_SINT => 4,
        mtl::R16_UNORM | mtl::R16_SNORM | mtl::R16_UINT | mtl::R16_SINT | mtl::R16_FLOAT => 2,
        mtl::RG8_UNORM | mtl::RG8_SNORM | mtl::RG8_UINT | mtl::RG8_SINT => 2,
        _ => 0,
    }
}

/// The bytes kept free behind a texture that takes `own` bytes, as `wide` would
/// be taken with 32 bits a texel, [`per_word`] texels of its own to 32 bits.
fn room(own: u64, wide: u64, per_word: u64) -> u64 {
    wide.max(own.saturating_mul(per_word))
}

fn small_and_written(args: &TextureArgs) -> bool {
    per_word(args.format) != 0 && args.usage & SHADER_WRITE != 0
}

/// The bytes to keep free behind a texture of `args` that takes `own` bytes
/// in a heap; 0 for one that needs none, and without the switch.
pub(super) fn behind(m: &Metal, args: &TextureArgs, own: u64) -> u64 {
    if !on() || !small_and_written(args) {
        return 0;
    }
    let wide = m.heap_texture_size(&TextureArgs { format: mtl::R32_UINT, ..*args }).map_or(0, |(size, _)| size);
    room(own, wide, per_word(args.format))
}

/// The placement heap one texture lies in alone, with its room. Dropped after
/// the texture's handle was buried, so that it goes after it.
pub(crate) struct Apart {
    heap: Handle,
    room: u64,
}

impl Apart {
    #[cfg(test)]
    pub(super) fn room(&self) -> u64 {
        self.room
    }
}

impl Drop for Apart {
    fn drop(&mut self) {
        APART[ALIVE].fetch_sub(1, Relaxed);
        APART[ROOM].fetch_sub(self.room, Relaxed);
        super::memory::bury(self.heap);
    }
}

// Textures in heaps of their own: alive now, and their room; those Metal gave no such heap (made without room, since the
// start).
const ALIVE: usize = 0;
const ROOM: usize = 1;
const REFUSED: usize = 2;
static APART: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Of the pool's last layout: targets with room, the room of all, and the bytes it packs to with it and without.
static POOL: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// A texture of `args`: alone in a heap with its room behind it.
fn apart(m: &Metal, args: &TextureArgs) -> Option<(Object, Apart)> {
    let (own, _) = m.heap_texture_size(args)?;
    let room = behind(m, args, own);
    let (heap, _) = m.placement_heap(own.checked_add(room)?)?;
    let Some((made, size)) = m.placed_texture(heap, 0, args) else {
        super::memory::bury(heap);
        return None;
    };
    super::ledger::texture_made(made.handle, size + room);
    APART[ALIVE].fetch_add(1, Relaxed);
    APART[ROOM].fetch_add(room, Relaxed);
    Some((made, Apart { heap, room }))
}

/// `super::texture`'s making of a title texture outside the pool: with room
/// behind it if it needs any, else (or if Metal gives no such heap) as ever.
pub(super) fn texture(m: &Metal, args: TextureArgs) -> Option<(Object, Option<Apart>)> {
    if on() && small_and_written(&args) {
        if let Some((made, apart)) = apart(m, &args) {
            return Some((made, Some(apart)));
        }
        let n = APART[REFUSED].fetch_add(1, Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::warn!(
                n,
                format = args.format,
                width = args.width,
                height = args.height,
                "VICTORY_METAL_ATOMIC_ROOM: no heap for a texture and the room behind it: it is made without"
            );
        }
    }
    m.texture(args).map(|made| (made, None))
}

/// `super::texture`'s making of a writable plane of a depth texture.
pub(super) fn plane(m: &Metal, args: TextureArgs) -> Option<(Object, Option<Apart>)> {
    if level() >= 2 { texture(m, args) } else { m.texture(args).map(|made| (made, None)) }
}

/// The pool was laid out: the room behind each of its targets, and the bytes it packs to with it and without.
pub(super) fn laid_out(rooms: impl Iterator<Item = u64>, with: u64, without: u64) {
    let (targets, bytes) = rooms.filter(|&r| r != 0).fold((0, 0), |(n, sum), r| (n + 1, sum + r));
    for (to, n) in POOL.iter().zip([targets, bytes, with, without]) {
        to.store(n, Relaxed);
    }
}

/// With the frame line: how many textures have room and what it takes, if that changed since the last.
pub(super) fn log() {
    if !on() {
        return;
    }
    static SAID: std::sync::Mutex<[u64; 7]> = std::sync::Mutex::new([u64::MAX; 7]);
    let [alive, room, refused] = APART.each_ref().map(|n| n.load(Relaxed));
    let [targets, bytes, with, without] = POOL.each_ref().map(|n| n.load(Relaxed));
    let now = [alive, room, refused, targets, bytes, with, without];
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if *said == now {
            return;
        }
        *said = now;
    }
    tracing::info!(
        pool_targets = targets,
        pool_room_kib = bytes >> 10,
        pool_packed_mib = with >> 20,
        pool_packed_without_mib = without >> 20,
        alone = alive,
        alone_room_kib = room >> 10,
        refused,
        "metal atomic room: small textures that shaders write, with memory of nobody's behind them"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_asked_for() {
        for off in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert_eq!(asked(off), Some(0), "{off:?}");
        }
        assert_eq!((asked(Some("1")), asked(Some(" 2 ")), asked(Some("3")), asked(Some("on"))), (Some(1), Some(2), None, None));
    }

    #[test]
    fn room_is_the_wide_texture_and_the_multiple_of_its_own() {
        const K: u64 = 1 << 10;
        // 8 bits: never less than four times its own; 16 bits: twice.
        assert_eq!(room(96 * K, 240 * K, per_word(mtl::R8_UINT)), 384 * K);
        assert_eq!(room(144 * K, 240 * K, per_word(mtl::R16_UINT)), 288 * K);
        // The wide one takes more than the multiple (small ones, and where a layout rounds up).
        assert_eq!(room(16 * K, 80 * K, 4), 80 * K);
        assert_eq!(room(u64::MAX / 2, 1, 4), u64::MAX, "no wrap round");
    }

    /// Every format of 8 or 16 bits a texel that a shader can write is known here, and none of another size.
    #[test]
    fn every_small_format_a_shader_can_write_gets_room() {
        let mut small = 0;
        for dxgi in 1..=191 {
            let Some((bytes, texels)) = crate::resource::element(crate::resource::pc_format(dxgi)) else { continue };
            let made = super::super::format::pixel(crate::resource::pc_format(dxgi));
            let wanted = if texels == 1 && bytes < 4 && super::super::format::shader_writable(made) { 4 / u64::from(bytes) } else { 0 };
            assert_eq!(per_word(made), wanted, "DXGI {dxgi}, Metal {made}");
            small += u32::from(wanted != 0);
        }
        assert!(small >= 15, "{small} formats");
    }

    /// A model of the GPU's layout: tiles of 16 KiB, square or twice as wide as
    /// high, in rows; inside a tile the bits of x and y in turn. Each level
    /// starts at a tile, and each slice holds all levels.
    struct Layout {
        tile: (u64, u64),
        /// By level: where it starts in a slice, its size, its tiles a row.
        levels: Vec<(u64, (u64, u64), u64)>,
        slice: u64,
        slices: u64,
    }

    const TILE: u64 = 16 << 10;

    impl Layout {
        fn new(bytes: u64, (w, h): (u64, u64), levels: u32, slices: u64) -> Layout {
            let tile = match bytes {
                1 => (128, 128),
                2 => (128, 64),
                _ => (64, 64),
            };
            let mut at = 0;
            let levels = (0..levels)
                .map(|l| {
                    let size = ((w >> l).max(1), (h >> l).max(1));
                    let row = size.0.div_ceil(tile.0);
                    let level = (at, size, row);
                    at += row * size.1.div_ceil(tile.1) * TILE;
                    level
                })
                .collect();
            Layout { tile, levels, slice: at, slices }
        }

        fn size(&self) -> u64 {
            self.slice * self.slices
        }

        fn base(&self, level: usize, slice: u64) -> u64 {
            slice * self.slice + self.levels[level].0
        }

        /// The texel's place in its level, in texels.
        fn texel(&self, level: usize, x: u64, y: u64) -> u64 {
            let (tw, th) = self.tile;
            let (mut place, mut at) = (0, 0);
            for bit in 0..7 {
                for (v, side) in [(x % tw, tw), (y % th, th)] {
                    if 1 << bit < side {
                        place |= (v >> bit & 1) << at;
                        at += 1;
                    }
                }
            }
            (y / th * self.levels[level].2 + x / tw) * tw * th + place
        }
    }

    /// The words written behind a texture of `bytes` a texel by one atomic on every
    /// texel, and the end of the last, when the GPU takes it for one of 32 bits.
    fn past(bytes: u64, w: u64, h: u64) -> (u64, u64) {
        let (own, wide) = (Layout::new(bytes, (w, h), 1, 1), Layout::new(4, (w, h), 1, 1));
        let ends = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| wide.texel(0, x, y) * 4 + 4);
        let past: Vec<u64> = ends.filter(|&end| end > own.size()).map(|end| end - own.size()).collect();
        (past.len() as u64, past.iter().copied().max().unwrap_or(0))
    }

    /// What a small test program outside any title is reported to have counted on an M4 (HybridMac's a678c62) comes out
    /// of the model: the address is the 32-bit one, from the texture's start.
    #[test]
    fn the_model_gives_the_published_counts() {
        assert_eq!([1, 2, 4].map(|bytes| Layout::new(bytes, (320, 180), 1, 1).size() >> 10), [96, 144, 240]);
        let kib = |(words, end): (u64, u64)| (words, end.div_ceil(1 << 10));
        assert_eq!(kib(past(1, 320, 180)), (33024, 144));
        assert_eq!(kib(past(2, 320, 180)), (20736, 96));
        assert_eq!(kib(past(4, 320, 180)), (0, 0));
    }

    /// Whatever the base (the texture, a level, a slice, both) and whichever way the offset is made, a wrong address
    /// ends inside the texture and its room.
    #[test]
    fn no_wrong_address_leaves_the_room() {
        let shapes = [(1, 1), (7, 300), (64, 64), (65, 65), (128, 128), (129, 1), (320, 180), (513, 257), (1000, 30)];
        for (w, h) in shapes {
            for (levels, slices) in [(1, 1), (1, 6), (3, 1), (5, 4)] {
                for bytes in [1, 2] {
                    let own = Layout::new(bytes, (w, h), levels, slices);
                    let wide = Layout::new(4, (w, h), levels, slices);
                    let end = own.size() + room(own.size(), wide.size(), 4 / bytes);
                    let mut far = 0;
                    for level in 0..levels as usize {
                        let (_, (lw, lh), _) = own.levels[level];
                        // The last texel of a tile or of the level is the farthest of its tile.
                        let last = |n: u64| (0..n).filter(move |v| v % 64 == 63 || *v == n - 1);
                        for (y, x) in last(lh).flat_map(|y| last(lw).map(move |x| (y, x))) {
                            for slice in [0, slices - 1] {
                                let (as_wide, as_own) = (wide.texel(level, x, y) * 4, own.texel(level, x, y) * 4);
                                far = [
                                    // All of it as a 32-bit texture.
                                    wide.base(level, slice) + as_wide,
                                    // The level's and slice's start as they are, the texel as in a 32-bit one.
                                    own.base(level, slice) + as_wide,
                                    // The slice's start as it is, the level and texel as in a 32-bit one.
                                    slice * own.slice + wide.base(level, 0) + as_wide,
                                    // The texel's own place, times 32 bits.
                                    own.base(level, slice) + as_own,
                                    // The byte offset of the whole, times 32 bits.
                                    own.base(level, slice) * (4 / bytes) + as_own,
                                ]
                                .into_iter()
                                .fold(far, u64::max);
                            }
                        }
                    }
                    assert!(far + 4 <= end, "{w}x{h}, {levels} levels, {slices} slices, {bytes} bytes: {far} of {end}");
                }
            }
        }
    }
}
