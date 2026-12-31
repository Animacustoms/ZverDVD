//! mac: title textures as Metal textures (`VICTORY_GPU=metal`).
//!
//! One Metal texture per texture memory (`crate::resource::memory_key`), as
//! the D3D12 path has one host texture per memory: title textures at the
//! same memory with the same shape share it, each viewing it in its own
//! format. Render targets, depth targets and textures shaders write live
//! on the GPU only. What the title writes into a texture's memory itself
//! (streamed pages, glyph atlases) is detiled from its console layout into
//! staging memory of ours, wrapped for the GPU, and copied in by a blit:
//! at first use, and again when the memory changed ([`MetalTexture::refresh`],
//! looked at once a frame): as the write watch says (`crate::watch`, as the
//! D3D12 path's staging asks it), which costs nothing while nobody writes,
//! else, for memory it does not track, as a sampled checksum says.
//!
//! shortcut: textures are kept for the run; a change the sampled checksum
//! misses (untracked memory) is not uploaded.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use rayon::prelude::*;

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

use super::format::{self, mtl};
use super::memory_count::{Arrays, Counted};
use super::upload_stats::C as Stat;
use super::{Handle, Object, Stream, TextureArgs, ViewArgs};
use crate::object::This;
use crate::resource::{MemoryKey, ResourceDesc};

// mac (`VICTORY_METAL_TARGET_EVICT`; after WinMac 3b1ecba, d662b0c): the targets the title has done with.
pub(crate) mod dead_targets;

/// `D3D12_RESOURCE_FLAGS` the texture's uses come from.
const RENDER_TARGET: u32 = 1;
const DEPTH_FLAG: u32 = 2;
const UNORDERED: u32 = 4;

/// D3D12 resource dimensions.
const TEXTURE_1D: u32 = 2;
const TEXTURE_2D: u32 = 3;
const TEXTURE_3D: u32 = 4;

/// `MTLTextureType` values.
#[allow(dead_code)]
pub(crate) mod kind {
    pub(crate) const ONE: u64 = 0;
    pub(crate) const ONE_ARRAY: u64 = 1;
    pub(crate) const TWO: u64 = 2;
    pub(crate) const TWO_ARRAY: u64 = 3;
    pub(crate) const TWO_MULTISAMPLE: u64 = 4;
    pub(crate) const CUBE: u64 = 5;
    pub(crate) const CUBE_ARRAY: u64 = 6;
    pub(crate) const THREE: u64 = 7;
    pub(crate) const TWO_MULTISAMPLE_ARRAY: u64 = 8;
}

/// A view's place in its texture: format, `MTLTextureType`, first level,
/// levels, first slice, slices, and packed `ViewArgs.swizzle` (0: identity).
pub(crate) type ViewKey = (u64, u64, u32, u32, u32, u32, u64);

/// Which side of a depth/stencil texture and its compute twin is newer.
pub(crate) const BOTH: u8 = 0;
pub(crate) const DEPTH: u8 = 1;
pub(crate) const TWIN: u8 = 2;

/// Compute-writable colour planes for a depth/stencil texture that shaders
/// write via UAV (matching `crate::twin` on D3D12): plane 0 holds 16-bit or
/// 32-bit raw depth bits (`R16_UINT` / `R32_UINT`), and plane 1 (when stencil
/// is present) holds 8-bit stencil (`R8_UINT`).
pub(crate) struct DepthTwin {
    pub(crate) planes: Vec<Arc<MetalTexture>>,
    pub(crate) is_u16: bool,
    pub(crate) newer: AtomicU8,
}

/// A title texture memory on Metal.
pub(crate) struct MetalTexture {
    pub(crate) handle: Handle,
    pub(crate) resource_id: u64,
    pub(crate) format: u64,
    pub(crate) console_format: u32,
    pub(crate) kind: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Depth of a 3D texture, else array slices.
    pub(crate) depth_or_layers: u32,
    pub(crate) mips: u32,
    pub(crate) samples: u32,
    /// The GPU writes it (render target, depth, unordered access): never
    /// uploaded from title memory.
    pub(crate) target: bool,
    /// Set if an aliased resource later uses this texture as a GPU target/UAV.
    gpu_written: AtomicBool,
    /// Its `MTLTextureUsage`: render targets and shader writes need theirs.
    pub(crate) usage: u64,
    pub(crate) memory: usize,
    layout: Option<victory_formats::texture::Layout>,
    /// Per-subresource byte spans `(start, end)` in tiled memory (`slice * mips + mip`).
    spans: Vec<(usize, usize)>,
    /// The memory a look asks the write watch about (or sums), start and
    /// length: all of the layout's, or less of it with
    /// `VICTORY_METAL_DETILE_FAST=1` ([`watched_span`]). Length 0 without a layout.
    watched: (usize, usize),
    /// Per-subresource content hash last uploaded (0: never, 1: all zeros) and
    /// 64 KiB page numbers known unmapped from `take_split`.
    state: Mutex<RefreshState>,
    /// Frame of the last change check, and the checksum of the memory last
    /// uploaded (0: not yet).
    checked: AtomicU64,
    sum: AtomicU64,
    uploading: AtomicBool,
    /// In [`VIEWED`], and how many live descriptor-heap slots currently name it.
    listed: AtomicBool,
    /// mac (`VICTORY_METAL_UPLOAD_QUEUE=1`): in [`UNTRIED`] now, so that the
    /// other slots that name it do not queue it again.
    queued_untried: AtomicBool,
    live_slots: AtomicUsize,
    /// mac (`VICTORY_METAL_VIEWED_MIPS=1`, log only).
    viewed: super::viewed_mips::Viewed,
    /// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): the levels its slots show now,
    /// which its uploads go by; none without the switch, and for a texture
    /// they do not apply to.
    follow: Option<super::follow_mips::Follow>,
    /// Last frame this texture was looked up or bound (`evict_unused` LRU).
    last_used: AtomicU64,
    /// Estimated GPU memory footprint in bytes (for cache budgeting).
    est_bytes: u64,
    /// The same with every level (`VICTORY_METAL_TEX_MIP_DROP` leaves some out).
    full_bytes: u64,
    /// The write watch on its memory, attached lazily while viewed (detached
    /// when `live_slots == 0` or `gpu_written` so dead textures leave `GUARDS`).
    tracked: Mutex<Option<crate::watch::Tracked>>,
    /// `0` = unattached, `1` = attached to write watch, `2` = untracked memory.
    tracked_state: AtomicU8,
    /// Dense dirty bit in `crate::watch` (`u32::MAX` if none).
    tracked_bit: AtomicU32,
    /// An upload was tried (made, or failed: not tried again until the
    /// memory changes).
    tried: AtomicBool,
    /// Lowest mip level viewed by any SRV (or 0 once copied/default-viewed;
    /// `u8::MAX` before any view). Mips finer than this are skipped until viewed.
    min_viewed_mip: AtomicU8,
    /// Set when a new SRV lowers `min_viewed_mip` after initial upload so the
    /// newly exposed finer mips upload without waiting for a memory write.
    needs_mip_upload: AtomicBool,
    /// mac (`VICTORY_METAL_BG_WAIT_REWRITTEN=1`): the last frame a look found its memory rewritten after an upload,
    /// times 256, and how many such frames there were in a row, each within [`REWRITE_GAP`] frames of the one before.
    rewrites: AtomicU64,
    views: RwLock<HashMap<ViewKey, Object>>,
    /// Finest mip levels the title has that this texture leaves out
    /// (`VICTORY_METAL_TEX_MIP_DROP`, memory on small Macs): level `n` of the
    /// title is level `n - drop` here. `width`, `height` and `mips` stay the
    /// title's.
    pub(crate) drop: u32,
    /// Compute-writable twin for depth/stencil textures written through UAVs.
    twin: OnceLock<Option<DepthTwin>>,
    /// The frame the GPU last wrote it in, as a target or a copy's
    /// destination (`u64::MAX`: never).
    pub(crate) written: AtomicU64,
    /// mac (`VICTORY_METAL_MESH_PULL`, [`MetalTexture::depth_alone`]): how
    /// passes have used it as their depth attachment: 0 never, `u64::MAX`
    /// in a pass with a colour target, else one more than the frame of the
    /// first pass without.
    depth_use: AtomicU64,
    /// mac: its bits in the census of render targets that could go without
    /// shader write and pixel format views (`super::rt_usage`).
    pub(crate) census: AtomicU8,
    /// mac (`VICTORY_METAL_RT_LAZY_USAGE`): made without shader write and
    /// pixel format views, to be promoted at the first use that needs
    /// either ([`promote`]).
    lazy: Option<Lazy>,
    /// The texture it was promoted to: its views are that one's from then on.
    successor: OnceLock<Arc<MetalTexture>>,
    /// mac (`VICTORY_SLOT_TEXTURES`): it left [`TEXTURES`], or another took
    /// its place there; set under its map's lock, taken back only by
    /// [`MetalTexture::leave`] ([`MetalTexture::still_found`]).
    left: AtomicBool,
    /// `VICTORY_MIPS_ON_CARD`: a mip handle's texture ([`for_handle`]), fed by
    /// the handles' uploads alone.
    pub(crate) card: bool,
    /// mac (`VICTORY_METAL_ALIAS_SHARE`): the heap of the render targets'
    /// pool it is placed in, which it holds, and which placement of the
    /// pool that was (`super::poolheap`).
    pool: Option<(Arc<super::poolheap::PoolHeap>, u64)>,
    /// mac (`VICTORY_METAL_ATOMIC_ROOM`): outside the pool, the heap it lies
    /// in alone, with room behind it. Let go after the texture's handle (the
    /// fields go after [`Drop`]).
    #[cfg_attr(not(test), allow(dead_code))]
    apart: Option<super::atomic_room::Apart>,
}

#[cfg(test)]
thread_local! {
    /// Tests make lazy render targets on their own thread without the switch.
    static TEST_LAZY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests leave out mip levels on their own thread without `VICTORY_METAL_TEX_MIP_DROP`.
    static TEST_DROP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Tests: what `f` makes on this thread is made as with
/// `VICTORY_METAL_RT_LAZY_USAGE=1`.
#[cfg(test)]
pub(crate) fn lazily<T>(f: impl FnOnce() -> T) -> T {
    TEST_LAZY.with(|c| c.set(true));
    let made = f();
    TEST_LAZY.with(|c| c.set(false));
    made
}

/// Whether candidates are made lazily (`super::rt_usage::lazy`).
fn lazy_on() -> bool {
    #[cfg(test)]
    if TEST_LAZY.with(|c| c.get()) {
        return true;
    }
    super::rt_usage::lazy()
}

/// Where a lazily made texture is in `TEXTURES`, and the description its
/// promoted texture is made from.
struct Lazy {
    key: (MemoryKey, u64),
    desc: ResourceDesc,
}

#[derive(Default)]
struct RefreshState {
    hashes: Vec<u64>,
    /// Per-64 KiB page content hash within `[memory, memory + len)` (0: unknown,
    /// 1: all zeros / unmapped, >= 4: non-zero `hash_bytes`).
    page_hashes: Vec<u64>,
    unmapped: BTreeSet<usize>,
    /// mac (`VICTORY_METAL_EMPTY_LEVELS`; empty without it): the levels'
    /// subresources passed over since their memory was filled.
    emptied: Vec<usize>,
}

// SAFETY: the texture's memory address is only read; the handles are
// retained Metal objects.
unsafe impl Send for MetalTexture {}
// SAFETY: as above.
unsafe impl Sync for MetalTexture {}

impl MetalTexture {
    /// mac: its bytes for the "metal textures held" line: the estimate it
    /// was made with, else (made with none) width x height x depth or
    /// layers x samples x 4 bytes; mips not counted.
    fn bytes_guess(&self) -> u64 {
        if self.est_bytes != 0 {
            return self.est_bytes;
        }
        u64::from(self.width.max(1))
            * u64::from(self.height.max(1))
            * u64::from(self.depth_or_layers.max(1))
            * u64::from(self.samples.max(1))
            * 4
    }

    /// mac (`VICTORY_METAL_MESH_PULL`): notes a pass with this texture as its
    /// depth attachment, with colour targets (`colours`) or without, and
    /// says whether the pass's mesh draws may be pulled: only where the
    /// texture has never been the depth of a pass with a colour target, and
    /// was first a depth attachment two frames ago or more (a frame's
    /// depth-only pass comes before its colour passes).
    ///
    /// A pulled draw's positions are computed by a compute program, a mesh
    /// draw's by a mesh program converted with position invariance
    /// (`metal-bridge.sh` `msc_compat_flags`, 16), which on an M1 Max fuses
    /// a multiply and its add where the compute program rounds both: the
    /// depths differ by a unit in the last place (measured: 25,183 of
    /// 65,536 pixels of one triangle). A depth pre-pass drawn one way and
    /// its colour passes the other fail their depth tests in stripes. A
    /// depth target that only depth-only passes draw to (a shadow map) is
    /// read with a bias and takes either.
    pub(crate) fn depth_alone(&self, colours: bool) -> bool {
        if colours {
            self.depth_use.store(u64::MAX, Ordering::Relaxed);
            return false;
        }
        let now = crate::frame::current() + 1;
        match self.depth_use.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) | Err(u64::MAX) => false,
            Err(first) => now >= first + 2,
        }
    }
}

impl Drop for MetalTexture {
    fn drop(&mut self) {
        if self.census.load(Ordering::Relaxed) & super::rt_usage::CANDIDATE != 0 {
            super::rt_usage::note_gone(self.handle);
        }
        if let Ok(mut views) = self.views.write() {
            for (_, v) in views.drain() {
                if v.handle != 0 {
                    super::memory::bury(v.handle);
                }
            }
        }
        if self.handle != 0 {
            super::memory::bury(self.handle);
        }
    }
}

/// Textures by memory key and, for compressed ones, the format class: the
/// title reads one memory in block formats Metal makes no views between.
///
/// mac (from macbox-gdk 68188b2): in [`TEXTURE_SHARDS`] maps, each with a
/// lock of its own, by the 64 KiB page the memory starts in
/// ([`texture_shard`]). A key holds its memory's address, so every key is in
/// one map only, and what is in the maps together is what the one map held.
/// The threads syncing a heap look textures up side by side
/// ([`texture_of`]); with one lock each of them wrote the same lock word.
static TEXTURES: [RwLock<Option<TextureMap>>; TEXTURE_SHARDS] = [const { RwLock::new(None) }; TEXTURE_SHARDS];
const TEXTURE_SHARDS: usize = 64;
type TextureMap = HashMap<(MemoryKey, u64), Arc<MetalTexture>, crate::fast_keys::Keys>;
/// Secondary index from base memory address to `TEXTURES` keys for O(1) eviction.
static BY_MEMORY: Mutex<Option<HashMap<usize, Vec<(MemoryKey, u64)>>>> = Mutex::new(None);

/// mac (`VICTORY_RECORD_PASS`): what has the view of a resource id ([`viewed_as`]).
pub(crate) enum Viewed {
    Texture(Arc<MetalTexture>, ViewKey),
    /// One of the colour planes a depth texture is written through ([`DepthTwin`]): which of the two holds the newer
    /// values is the depth texture's to say, so a plane by itself is not a texture a record can have.
    Plane,
}

/// mac (`VICTORY_RECORD_PASS`): which texture has the view of resource id `id`, among them all. Slow, and asked only for a
/// dispatch that is recorded. A view heap keeps the texture of a slot only when the CPU feeds it (`descriptor::metal`,
/// `texture_entry_of`): the views of targets, of depth textures and of textures shaders write are found here, whatever
/// the switches. One lock at a time: a map's textures are taken out of it before they are asked. (No twin is made for
/// the asking.)
pub(crate) fn viewed_as(id: u64) -> Option<Viewed> {
    for shard in &TEXTURES {
        let all: Vec<Arc<MetalTexture>> = shard.read().unwrap_or_else(|e| e.into_inner()).iter().flat_map(|m| m.values()).cloned().collect();
        for t in all {
            let t = t.promoted().unwrap_or(t);
            if let Some(key) = t.key_of(id) {
                return Some(Viewed::Texture(t, key));
            }
            let twin = t.twin.get().and_then(Option::as_ref);
            if twin.is_some_and(|twin| twin.planes.iter().any(|p| p.key_of(id).is_some())) {
                return Some(Viewed::Plane);
            }
        }
    }
    None
}

/// mac (`VICTORY_MEMORY_LEDGER`, `super::ledger`): the textures in the maps.
pub(crate) fn map_len() -> usize {
    TEXTURES.iter().map(|m| m.read().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, HashMap::len)).sum()
}

/// The map of [`TEXTURES`] with the textures of the memory at `memory`.
#[inline]
fn texture_shard(memory: usize) -> &'static RwLock<Option<TextureMap>> {
    &TEXTURES[(memory >> 16) & (TEXTURE_SHARDS - 1)]
}

/// Evicts non-target `MetalTexture`s at `memory` from `TEXTURES` when no live
/// title `Resource` or placed texture remains at that address. Any live
/// descriptor heap slot or in-flight command buffer keeps its `Arc<MetalTexture>`
/// alive until overwritten or finished, and `Drop` defers Metal handle release
/// via `memory::bury`.
pub(crate) fn forget_at(memory: u64) {
    let keys = {
        let mut by = BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner());
        by.as_mut().and_then(|m| m.remove(&(memory as usize)))
    };
    let Some(keys) = keys else {
        return;
    };
    let mut kept = Vec::new();
    let mut evicted = Vec::new();
    {
        let mut map = texture_shard(memory as usize).write().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = map.as_mut() {
            for k in keys {
                if m.get(&k).is_some_and(|t| t.target) {
                    kept.push(k);
                } else if let Some(t) = m.remove(&k) {
                    t.left.store(true, Ordering::Release);
                    evicted.push(t);
                }
            }
        }
    }
    if !kept.is_empty() {
        let mut by = BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner());
        by.get_or_insert_with(HashMap::new).entry(memory as usize).or_default().extend(kept);
    }
    drop(evicted);
}

/// mac: a "metal textures held" line at most every 5 s (from
/// [`evict_unused`]'s walk, so it costs a lock of [`REMADE`] and a sum):
/// what [`TEXTURES`] holds, the targets (render targets, depth, unordered
/// access: neither [`forget_at`] nor [`evict_unused`] lets them go) apart,
/// and what [`REMADE`] keeps (never emptied). Bytes are estimates: a
/// texture's tiled size, else width x height x depth or layers x samples x
/// 4 (`bytes_guess`). Log only, always on.
fn say_held(frame: u64, all_n: u64, target_n: u64, target_b: u64, live_b: u64, unused_b: u64, cold: usize) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed().as_secs() < 5) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    let (remade_n, remade_b, remade_target) = {
        let r = REMADE.lock().unwrap_or_else(|e| e.into_inner());
        (r.len(), r.iter().map(|t| t.bytes_guess()).sum::<u64>(), r.iter().filter(|t| t.target).count())
    };
    let mib = |b: u64| b as f64 / 1048576.0;
    tracing::info!(
        "metal textures held (frame {frame}): in the map {all_n}, of them targets {target_n} ({:.0} MiB, kept for good), \
         others with live slots {:.0} MiB, others unused {:.0} MiB ({cold} cold); remade and kept {remade_n} ({:.0} MiB, {remade_target} targets)",
        mib(target_b),
        mib(live_b),
        mib(unused_b),
        mib(remade_b)
    );
}

/// The textures are looked through once in so many frames.
pub(crate) const SWEEP: u64 = 15;

/// mac (`VICTORY_METAL_SWEEP_SPREAD=1`, off by default; from WinMac's pull
/// request 620 by 2vv22mchg6-star, its `WINMAC_METAL_SWEEP_SPREAD`,
/// GPL-3.0-or-later): the look through the textures for [`evict_unused`] is
/// spread over [`SWEEP`] frames, a part of [`TEXTURES`]' maps in each, in
/// place of all of them in one frame, on the submitting thread.
pub(crate) fn sweep_spread_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_SWEEP_SPREAD");
        if on {
            tracing::info!("VICTORY_METAL_SWEEP_SPREAD=1: the textures are looked through a part a frame");
        }
        on
    })
}

/// The part to look through now: each in its turn, whatever the frame's
/// number, so that none is left out where numbers are.
pub(crate) fn next_sweep_part() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed) % SWEEP
}

/// The maps of [`TEXTURES`] a call of [`evict_unused`] looks through.
fn sweep_maps(part: Option<u64>) -> impl Iterator<Item = usize> {
    (0..TEXTURE_SHARDS).filter(move |&i| part.is_none_or(|p| i as u64 % SWEEP == p))
}

/// What the look through the textures has found so far.
#[derive(Default)]
struct Sweep {
    /// Whether any map was there.
    any: bool,
    /// The textures, and of them the targets with their bytes, for the
    /// "metal textures held" line.
    all_n: u64,
    target_n: u64,
    target_b: u64,
    /// The bytes of the others with live slots, and without.
    live_b: u64,
    unused_b: u64,
    /// Those unused for long.
    cands: Vec<Cold>,
    /// How long all its parts took, in microseconds (log only).
    look_us: u64,
}

/// mac (log only): the longest a look took in one frame, all the parts of
/// one together, and a letting go, since the last line, in microseconds.
/// Without the switch the first two are the same.
static SWEEP_US: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Every 40 rounds of [`SWEEP`] frames, the line of [`SWEEP_US`], with the
/// switch or without it.
fn say_sweep(frame: u64, spread: bool, textures: u64) {
    static ROUNDS: AtomicU64 = AtomicU64::new(0);
    if !(ROUNDS.fetch_add(1, Ordering::Relaxed) + 1).is_multiple_of(40) {
        return;
    }
    let [look, whole, go] = SWEEP_US.each_ref().map(|us| us.swap(0, Ordering::Relaxed) as f64 / 1000.0);
    tracing::info!(
        "texture sweep (frame {frame}, {}): {textures} textures; the longest of the last 40 rounds: \
         looking through them {look:.2} ms in one frame, {whole:.2} ms all of them, letting go {go:.2} ms",
        if spread { "a part a frame" } else { "all in one frame" }
    );
}

/// Evicts cold, unreferenced non-target `MetalTexture`s (`live_slots == 0`) from
/// `TEXTURES`, releasing their backing slots in `tex_heaps` back to Metal.
///
/// `part` ([`next_sweep_part`]): only this one of [`SWEEP`] parts of the maps
/// is looked through, and what to let go is decided with the last, by the
/// same rules; each texture is asked again before it goes, so one used since
/// its part was looked at stays. `None`: all of it now.
pub(crate) fn evict_unused(frame: u64, part: Option<u64>) {
    let last = part.is_none_or(|p| p + 1 == SWEEP);
    // mac: 256/64 MiB unused, 3 GiB in all, 30 frames, unless `VICTORY_TEX_EVICT_*` say otherwise.
    let super::evict_limits::Limits {
        unused_high,
        total_high,
        min_age,
        ..
    } = super::evict_limits::get();
    let watch = super::evict_watch::on();
    // (Spread, this has a frame of its own, away from the letting go.)
    if part.is_none_or(|p| p == SWEEP / 2) {
        if watch {
            super::evict_watch::report();
        }
        // mac (`VICTORY_METAL_ALIAS_SHARE`; one load each without it): the
        // textures of a placement of the pool the title gave back, and the line.
        evict_stale_pool(frame, min_age);
        // mac (`VICTORY_METAL_TARGET_EVICT`; one load without it).
        dead_targets::look(frame);
    }
    // (In every frame when spread: it goes by the frame's number.)
    super::poolheap::frame(frame);
    // What was found by the parts before.
    static FOUND: Mutex<Option<Sweep>> = Mutex::new(None);
    let began = std::time::Instant::now();
    let mut found = match part {
        Some(p) if p != 0 => FOUND.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default(),
        _ => Sweep::default(),
    };
    // Map by map: a texture made or dropped meanwhile is counted in the next round.
    for i in sweep_maps(part) {
        let map = TEXTURES[i].read().unwrap_or_else(|e| e.into_inner());
        let Some(m) = map.as_ref() else { continue };
        found.any = true;
        for (&k, t) in m {
            found.all_n += 1;
            if t.target {
                found.target_n += 1;
                found.target_b += t.bytes_guess();
                continue;
            }
            if t.live_slots.load(Ordering::Acquire) > 0 {
                found.live_b += t.est_bytes;
            } else {
                found.unused_b += t.est_bytes;
                let lu = t.last_used.load(Ordering::Relaxed);
                if frame.saturating_sub(lu) >= min_age {
                    found.cands.push((lu, k, t.memory, t.est_bytes));
                }
            }
        }
    }
    let took = began.elapsed().as_micros() as u64;
    found.look_us += took;
    SWEEP_US[0].fetch_max(took, Ordering::Relaxed);
    if !last {
        *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
        return;
    }
    let Sweep { any, all_n, target_n, target_b, live_b, unused_b, mut cands, look_us } = found;
    if !any {
        return;
    }
    SWEEP_US[1].fetch_max(look_us, Ordering::Relaxed);
    let began = std::time::Instant::now();
    if std::env::var_os("VICTORY_METAL_MEMLOG").is_some() && (part.is_some() || frame.is_multiple_of(60)) {
        tracing::info!(frame, live_mb = live_b >> 20, unused_mb = unused_b >> 20, cold = cands.len(), "metal textures: live slots / unused (evict_unused)");
    }
    super::memory_count::textures_in_the_map(all_n);
    say_held(frame, all_n, target_n, target_b, live_b, unused_b, cands.len());
    // (While a letting go in portions is under way, what it goes by is what was decided when it began.)
    let under_way = GOING.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    let usual = unused_b > unused_high || live_b + unused_b > total_high;
    if !under_way && !cands.is_empty() {
        // (mac, `VICTORY_METAL_GOVERNOR`: or the device's use is past its target; one load without it, and then 0.)
        let cold = || (cands.len() as u64, cands.iter().map(|&(_, _, _, bytes)| bytes).sum());
        let need = super::governor::wanted(frame, usual, cold);
        if usual || need > 0 {
            cands.sort_unstable_by_key(|&(lu, _, _, _)| lu);
            // (For the target always in portions: it may be all the cold ones, some 37,000 in a run of 26 December.)
            let mut going = LettingGo::new(cands, unused_b, live_b, let_go_spread() || need > 0).and_for_target(usual, need);
            if going.spread {
                *GOING.lock().unwrap_or_else(|e| e.into_inner()) = Some(going);
            } else {
                going.portion(frame, usize::MAX, super::evict_limits::get());
                going.say(frame);
            }
        }
    }
    SWEEP_US[2].fetch_max(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    say_sweep(frame, part.is_some(), all_n);
}

/// mac: `VICTORY_METAL_LET_GO_SPREAD=1` (off by default): the textures
/// [`evict_unused`] has decided to let go of go [`PORTION`] a frame, from the
/// next frame on, in place of all of them in one frame (some 16,000 took 35
/// to 42 ms of the submitting thread). Which, in what order and down to what
/// is as without it; each is asked again in the frame it goes, so one used
/// meanwhile stays, and nothing new is decided until they are through.
fn let_go_spread() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_LET_GO_SPREAD");
        if on {
            tracing::info!("VICTORY_METAL_LET_GO_SPREAD=1: textures unused for long are let go {PORTION} a frame at most");
        }
        on
    })
}

/// The textures looked at for letting go in one frame, with the switch.
const PORTION: usize = 512;

/// A letting go in portions under way ([`let_go_portion`]).
static GOING: Mutex<Option<LettingGo>> = Mutex::new(None);

/// A texture unused for long: last use, key, memory, bytes.
type Cold = (u64, (MemoryKey, u64), usize, u64);

/// What one decision of [`evict_unused`] lets go of.
struct LettingGo {
    /// Those not looked at yet, the longest unused first.
    cold: std::vec::IntoIter<Cold>,
    /// The bytes of unused textures left, and of those with live slots.
    rem_unused: u64,
    live_b: u64,
    spread: bool,
    /// Whether the marks are what it goes down to, and the bytes that are to
    /// go whatever they say (`VICTORY_METAL_GOVERNOR`; without it true and 0).
    usual: bool,
    need: u64,
    /// For the line: textures and bytes gone, the frames it took, and its
    /// longest and whole time in microseconds.
    gone: (u64, u64),
    frames: u64,
    longest_us: u64,
    all_us: u64,
}

impl LettingGo {
    fn new(cold: Vec<Cold>, unused_b: u64, live_b: u64, spread: bool) -> Self {
        Self { cold: cold.into_iter(), rem_unused: unused_b, live_b, spread, usual: true, need: 0, gone: (0, 0), frames: 0, longest_us: 0, all_us: 0 }
    }

    /// mac (`super::governor`): `need` bytes at least are to go, and down to
    /// the marks only where `usual`.
    fn and_for_target(self, usual: bool, need: u64) -> Self {
        Self { usual, need, ..self }
    }

    /// Lets go of the next, `most` looked at; whether it is through.
    fn portion(&mut self, frame: u64, most: usize, limits: super::evict_limits::Limits) -> bool {
        let began = std::time::Instant::now();
        let watch = super::evict_watch::on();
        let mut evicted = Vec::new();
        let mut by_remove: Vec<(usize, (MemoryKey, u64))> = Vec::new();
        let mut through = false;
        // Gone for the target alone (`super::governor`).
        let mut for_target = (0, 0);
        // In the order of their last use, each under the lock of its memory's map.
        for _ in 0..most {
            let marks = !self.usual || (self.rem_unused <= limits.unused_low && self.live_b + self.rem_unused <= limits.total_high);
            if marks && self.need == 0 {
                through = true;
                break;
            }
            let Some((_, k, mem, sz)) = self.cold.next() else {
                through = true;
                break;
            };
            let mut map = texture_shard(mem).write().unwrap_or_else(|e| e.into_inner());
            let Some(m) = map.as_mut() else { continue };
            let Some(t) = m.get(&k) else {
                // (Forgotten since the decision, its memory given back: its bytes are not there to let go.)
                if self.spread {
                    self.rem_unused = self.rem_unused.saturating_sub(sz);
                }
                continue;
            };
            let ok = !t.target
                && t.live_slots.load(Ordering::Acquire) == 0
                && frame.saturating_sub(t.last_used.load(Ordering::Relaxed)) >= limits.min_age
                && t.leave(frame, limits.min_age);
            if ok && let Some(t) = m.remove(&k) {
                if watch {
                    super::evict_watch::evicted(k, t.gpu_written.load(Ordering::Relaxed), t.watch_info(frame));
                }
                self.rem_unused = self.rem_unused.saturating_sub(sz);
                self.need = self.need.saturating_sub(sz);
                self.gone = (self.gone.0 + 1, self.gone.1 + sz);
                if marks {
                    for_target = (for_target.0 + 1, for_target.1 + sz);
                }
                by_remove.push((mem, k));
                evicted.push(t);
            }
        }
        if !by_remove.is_empty() {
            let mut by = BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(bm) = by.as_mut() {
                for (mem, k) in by_remove {
                    if let Some(v) = bm.get_mut(&mem) {
                        v.retain(|x| *x != k);
                        if v.is_empty() {
                            bm.remove(&mem);
                        }
                    }
                }
            }
        }
        drop(evicted);
        super::governor::gone(frame, for_target.0, for_target.1);
        let us = began.elapsed().as_micros() as u64;
        self.frames += 1;
        self.longest_us = self.longest_us.max(us);
        self.all_us += us;
        through
    }

    /// Log only: the line of one that let go of a portion or more, with the
    /// switch or without it.
    fn say(&self, frame: u64) {
        let (n, bytes) = self.gone;
        if n < PORTION as u64 {
            return;
        }
        tracing::info!(
            "textures let go (frame {frame}, {}): {n} textures, {:.0} MiB, in {} frames; {:.2} ms at most in one frame, {:.2} ms all of them",
            if self.spread { "a portion a frame" } else { "all in one frame" },
            bytes as f64 / 1048576.0,
            self.frames,
            self.longest_us as f64 / 1000.0,
            self.all_us as f64 / 1000.0
        );
    }
}

/// mac (`VICTORY_METAL_LET_GO_SPREAD=1`): once a frame, the next portion of
/// what [`evict_unused`] decided to let go of; nothing without the switch.
/// (With `VICTORY_METAL_GOVERNOR=1` too: what goes for the target.)
pub(crate) fn let_go_portion(frame: u64) {
    if !let_go_spread() && !super::governor::lets_go() {
        return;
    }
    let Some(mut going) = GOING.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let began = std::time::Instant::now();
    if going.portion(frame, PORTION, super::evict_limits::get()) {
        going.say(frame);
    } else {
        *GOING.lock().unwrap_or_else(|e| e.into_inner()) = Some(going);
    }
    SWEEP_US[2].fetch_max(began.elapsed().as_micros() as u64, Ordering::Relaxed);
}

/// A viewed texture's place in [`VIEWED`].
///
/// mac (`VICTORY_METAL_VIEWED_FAST=1`, from macbox-gdk 9344fd0): with a copy
/// of its tracker's write-watch bit, kept while a look may pass the texture
/// over as long as the bit is clean: it was uploaded before, no finer mip
/// waits, and its memory has a tracker with a bit. A look then asks the bit
/// alone ([`ViewedEntry::kept_clean`]) and reads nothing of the texture (each
/// is somewhere else in memory; the reference counts over 30,000 viewed). The
/// bit is forgotten ([`ViewedEntry::keep`]) at the next look that reads the
/// texture and finds one of the three no longer so; a look reads it when the
/// kept bit says written, when none is kept, and every texture in the walk
/// that takes entries out ([`scan_all`]).
struct ViewedEntry {
    tex: Arc<MetalTexture>,
    /// `u32::MAX`: none kept.
    bit: AtomicU32,
}

impl ViewedEntry {
    fn new(tex: Arc<MetalTexture>) -> Self {
        Self { tex, bit: AtomicU32::new(u32::MAX) }
    }

    /// Keeps `bit` (its texture's tracker's now, `u32::MAX` for none) if a
    /// look may pass the entry over while it is clean (`passable`), else
    /// forgets the one kept.
    fn keep(&self, passable: bool, bit: u32) {
        let bit = if passable { bit } else { u32::MAX };
        if self.bit.load(Ordering::Relaxed) != bit {
            self.bit.store(bit, Ordering::Relaxed);
        }
    }

    /// What the kept bit says, asked of `clean` (`crate::watch::clean_bit`):
    /// `Some(true)` to pass the entry over, `Some(false)` written since its
    /// pages were taken, `None` with no bit kept.
    fn kept_clean(&self, clean: impl Fn(u32) -> bool) -> Option<bool> {
        match self.bit.load(Ordering::Relaxed) {
            u32::MAX => None,
            bit => Some(clean(bit)),
        }
    }
}

/// Textures a heap views: brought up to date before the frame's first
/// submission ([`refresh_viewed`]).
static VIEWED: RwLock<Vec<ViewedEntry>> = RwLock::new(Vec::new());
/// mac (`VICTORY_METAL_VIEWED_FAST=1`): the frame of the last walk through
/// [`VIEWED`] that took entries out, and the frames from one to the next.
static VIEWED_SWEPT: AtomicU64 = AtomicU64::new(0);
const SWEEP_FRAMES: u64 = 8;
/// mac (`VICTORY_METAL_VIEWED_FAST=1`, from macbox-gdk 9344fd0, c6b97b8): the
/// frames a texture no slot views keeps its place in [`VIEWED`] and its
/// tracker after its last use (a texture that leaves the heaps and comes back
/// within them costs no tracker made again and no first take of all its
/// pages), and the trackers dropped in one frame at most
/// ([`PENDING_DETACH`]).
const DETACH_AGE: u64 = 30;
const DETACHES_A_FRAME: usize = 32;
/// mac (`VICTORY_METAL_VIEWED_FAST=1`, from macbox-gdk c6b97b8): the trackers
/// of textures taken out of [`VIEWED`], waiting to be dropped
/// ([`DETACHES_A_FRAME`] a frame: each drop holds the guard lock and gives
/// its pages write access back, which the title's write faults wait for).
static PENDING_DETACH: Mutex<VecDeque<crate::watch::Tracked>> = Mutex::new(VecDeque::new());

/// Puts the drop of the trackers of `gone` (textures taken out of
/// [`VIEWED`]) off, and drops the [`DETACHES_A_FRAME`] waiting longest: how
/// many were put off and how many dropped.
fn detach_paced(gone: Vec<Arc<MetalTexture>>) -> (usize, usize) {
    let taken: Vec<crate::watch::Tracked> = gone.iter().filter_map(|t| t.take_tracked()).collect();
    // The textures go now (their Metal objects are buried); only the trackers wait.
    drop(gone);
    let deferred = taken.len();
    let dropping: Vec<crate::watch::Tracked> = {
        let mut waiting = PENDING_DETACH.lock().unwrap_or_else(|e| e.into_inner());
        waiting.extend(taken);
        let n = waiting.len().min(DETACHES_A_FRAME);
        waiting.drain(..n).collect()
    };
    let dropped = dropping.len();
    // With the queue's lock let go: each drop takes the guard lock.
    drop(dropping);
    super::streaming::add(super::streaming::C::DetachDeferred, deferred as u64);
    super::streaming::add(super::streaming::C::DetachDropped, dropped as u64);
    (deferred, dropped)
}
/// Newly bound CPU-fed textures that have not been uploaded yet, so a mid-frame
/// `sync_heaps` uploads them before the submission that first references them.
static HAS_UNTRIED: AtomicBool = AtomicBool::new(false);
static UNTRIED: Mutex<Vec<Arc<MetalTexture>>> = Mutex::new(Vec::new());
/// mac (from macbox-gdk 960466e; `VICTORY_METAL_UPLOAD_QUEUE=1`, off by
/// default, `super::streaming`): textures a slot views for the first time,
/// to join [`VIEWED`] at the next look through it ([`list_new_viewed`]), so
/// that the threads syncing a heap do not take `VIEWED`'s lock for writing
/// (which a look holds while it goes through the list).
static HAS_NEW_VIEWED: AtomicBool = AtomicBool::new(false);
static NEW_VIEWED: Mutex<Vec<Arc<MetalTexture>>> = Mutex::new(Vec::new());

/// Whether newly bound CPU-fed textures are waiting for their first upload.
pub(crate) fn has_untried() -> bool {
    HAS_UNTRIED.load(Ordering::Acquire)
}

/// Queues `t` for the upload before the next submission ([`refresh_untried`]).
/// With `VICTORY_METAL_UPLOAD_QUEUE=1` once, however many slots ask: a
/// texture the world streams in is named by several slots in one sync, and
/// each took the queue's lock and a place in it.
fn queue_untried(t: &Arc<MetalTexture>) {
    use super::streaming::{self, C, Switch};
    if streaming::on(Switch::UploadQueue) && t.queued_untried.swap(true, Ordering::AcqRel) {
        streaming::tick(C::QueuedAlready);
        return;
    }
    streaming::tick(C::Queued);
    UNTRIED.lock().unwrap_or_else(|e| e.into_inner()).push(t.clone());
    HAS_UNTRIED.store(true, Ordering::Release);
}

/// The queue's textures are taken (or given up for a whole look): each may
/// be queued again from here on. One queued between the taking and this is
/// in `taken` too, and is looked at with it.
fn unqueued(taken: &[Arc<MetalTexture>]) {
    for t in taken {
        t.queued_untried.store(false, Ordering::Release);
    }
}

/// `VICTORY_METAL_UPLOAD_QUEUE=1`: the textures viewed for the first time
/// since the last look join `viewed` (the caller holds its lock).
fn list_new_viewed(viewed: &mut Vec<ViewedEntry>) {
    if HAS_NEW_VIEWED.swap(false, Ordering::AcqRel) {
        viewed.extend(NEW_VIEWED.lock().unwrap_or_else(|e| e.into_inner()).drain(..).map(ViewedEntry::new));
    }
}

/// Records that an SRV (or copy/default view, `level = 0`) views mip `level`
/// and coarser on `t`. If a previously uploaded texture gains a finer viewed
/// mip, queues it for immediate upload before the next submission.
pub(crate) fn note_viewed_mip(t: &Arc<MetalTexture>, level: u32) {
    if t.target || t.card || t.gpu_written.load(Ordering::Relaxed) {
        return;
    }
    let lvl = level.min(255) as u8;
    let prev = t.min_viewed_mip.fetch_min(lvl, Ordering::AcqRel);
    let asks = prev != u8::MAX && lvl < prev && t.tried.load(Ordering::Acquire);
    super::viewed_mips::view_made(&t.viewed, lvl, t.live_slots.load(Ordering::Relaxed), asks);
    if asks {
        t.needs_mip_upload.store(true, Ordering::Release);
        t.checked.store(u64::MAX, Ordering::Relaxed);
        queue_untried(t);
    }
}

/// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): a level the slots showed no more and
/// whose memory changed since its upload, in [`RefreshState::hashes`]: the
/// next look that begins there uploads it whole.
const BEHIND: u64 = 3;

/// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): a slot shows a view of `t` that begins
/// with `level`. If the last look left that level out, the texture is looked
/// at before the next submission, as for a view finer than any before
/// ([`note_viewed_mip`]).
pub(crate) fn enter_level(t: &Arc<MetalTexture>, level: u8) {
    let Some(follow) = &t.follow else { return };
    if follow.enter(level) && !t.gpu_written.load(Ordering::Relaxed) {
        t.needs_mip_upload.store(true, Ordering::Release);
        t.checked.store(u64::MAX, Ordering::Relaxed);
        queue_untried(t);
    }
}

/// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): a slot that showed `t` from `level` on
/// does so no more.
pub(crate) fn leave_level(t: &MetalTexture, level: u8) {
    if let Some(follow) = &t.follow {
        follow.leave(level);
    }
}

/// Records that a live descriptor-heap slot now views `t` (and lists `t` in
/// [`VIEWED`] once if it is CPU-fed).
pub(crate) fn add_slot(t: &Arc<MetalTexture>) {
    if !t.target && !t.card {
        let f = crate::frame::current();
        if t.last_used.load(Ordering::Relaxed) != f {
            t.last_used.store(f, Ordering::Relaxed);
        }
        t.live_slots.fetch_add(1, Ordering::Relaxed);
        super::viewed_mips::named(&t.viewed);
        // mac (`VICTORY_METAL_UPLOAD_QUEUE=1`): a listed texture's flag is only
        // read, and one newly viewed waits for the next look in `NEW_VIEWED`.
        let later = super::streaming::on(super::streaming::Switch::UploadQueue);
        if !(later && t.listed.load(Ordering::Relaxed)) && !t.listed.swap(true, Ordering::Relaxed) {
            // mac: how long after its view was made (`super::upload_stats`, log only).
            if !t.tried.load(Ordering::Relaxed) && !t.gpu_written.load(Ordering::Relaxed) {
                super::upload_stats::first_bound(t.memory);
            }
            if later {
                NEW_VIEWED.lock().unwrap_or_else(|e| e.into_inner()).push(t.clone());
                HAS_NEW_VIEWED.store(true, Ordering::Release);
                super::streaming::add(super::streaming::C::ListedAtLook, 1);
            } else {
                VIEWED.write().unwrap_or_else(|e| e.into_inner()).push(ViewedEntry::new(t.clone()));
                super::streaming::add(super::streaming::C::ListedAtSlot, 1);
            }
        }
        if !t.tried.load(Ordering::Relaxed) && !t.gpu_written.load(Ordering::Relaxed) {
            queue_untried(t);
        }
    }
}

/// Records that a live descriptor-heap slot stopped viewing `t`.
pub(crate) fn remove_slot(t: &MetalTexture) {
    if !t.target && !t.card {
        let f = crate::frame::current();
        if t.last_used.load(Ordering::Relaxed) != f {
            t.last_used.store(f, Ordering::Relaxed);
        }
        if t.live_slots.fetch_sub(1, Ordering::Relaxed) == 1 {
            super::viewed_mips::unnamed(&t.viewed);
        }
    }
}

struct UploadCmd {
    buf: Handle,
    offset: u64,
    row: u64,
    image: u64,
    tex: Handle,
    mip: u32,
    slice: u32,
    origin: [u32; 3],
    size: [u32; 3],
}

/// Dirty pages/checksum taken for one texture in Phase 1 before parallel detiling.
struct DirtyWork {
    tex: Arc<MetalTexture>,
    tracked: bool,
    tried: bool,
    copy: Vec<(usize, usize)>,
    zero: Vec<(usize, usize)>,
    sum: u64,
}

/// Viewed textures of untracked memory whose checksum is taken in one
/// frame, in turn.
const CHECKS_PER_FRAME: usize = 64;
static NEXT_CHECK: AtomicU64 = AtomicU64::new(0);

/// What a look at a texture's memory begins with
/// ([`MetalTexture::look_begin`]): the memory, whether an upload was tried
/// before, and whether a finer mip waits for its upload.
#[derive(Clone, Copy)]
struct Look {
    memory: usize,
    len: usize,
    tried: bool,
    mip_needed: bool,
}

/// mac (from macbox-gdk 25076a8, 60c3ac4; `VICTORY_METAL_TAKE_DIRTY_BATCH=1`,
/// off by default, `super::streaming`): [`MetalTexture::take_dirty`] of the
/// textures `todo` in frame `frame`, the work in `todo`'s order, with the
/// dirty pages of the tracked ones taken together
/// (`crate::watch::Tracked::take_many`): one hold of the guard lock for up to
/// 1,024 pages, a page several textures hold guarded once, and pages next to
/// each other in one protection call, where each texture's take holds the
/// lock and protects its pages on its own (in the world 400-900 textures a
/// frame, 8-10 microseconds each).
///
/// Each texture goes through its own take's steps in their order: the look
/// begun, its tracker made, nothing for a tracker that is clean, its pages
/// taken, nothing if none changed, then `uploading` claimed, the pages put
/// back if another upload of it runs. Only the takes are made in one call.
///
/// Taken one by one all the same (counted, `streaming::C::TakeAlone`):
///
/// - every texture, where another switch decides something per take
///   (`crate::watch::take_many_allowed`: `VICTORY_HOT_OPEN`,
///   `VICTORY_NMT_PAGES`), or the look is of one texture;
/// - a texture of memory with no write watch (its checksum is taken);
/// - a texture whose tracker another thread holds now (a copy's source
///   refreshed while a list records, [`MetalTexture::refresh_now`]): this
///   thread holds the trackers of the batch until its takes are made, and
///   never waits for one more with them held, so that two looks cannot wait
///   for each other. It is taken after the batch.
fn take_dirty_batch(frame: u64, todo: &[&Arc<MetalTexture>]) -> Vec<DirtyWork> {
    use super::streaming::{self, C};
    let alone = |reason: C| -> Vec<DirtyWork> {
        streaming::add(C::TakeAlone, todo.len() as u64);
        streaming::add(reason, todo.len() as u64);
        todo.iter().filter_map(|t| t.take_dirty(frame)).collect()
    };
    if !crate::watch::take_many_allowed() {
        return alone(C::TakeAloneSwitch);
    }
    if todo.len() < 2 {
        return alone(C::TakeAloneOne);
    }
    // Each look begun and its tracker made with no texture's lock held.
    let looks: Vec<Option<(Look, bool)>> = todo
        .iter()
        .map(|t| {
            let look = t.look_begin(frame, false)?;
            Some((look, t.ensure_tracked()))
        })
        .collect();
    let mut work: Vec<Option<DirtyWork>> = todo.iter().map(|_| None).collect();
    let mut later: Vec<(usize, C)> = Vec::new();
    {
        let mut asked: Vec<(usize, Look, std::sync::MutexGuard<'_, Option<crate::watch::Tracked>>)> = Vec::new();
        for (at, looked) in looks.iter().enumerate() {
            let Some((look, tracked)) = *looked else { continue };
            if !tracked {
                later.push((at, C::TakeAloneUntracked));
                continue;
            }
            let guard = match todo[at].tracked.try_lock() {
                Ok(guard) => guard,
                Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {
                    later.push((at, C::TakeAloneBusy));
                    continue;
                }
            };
            // As its own take: nothing with no tracker (detached since), or with a clean one.
            let Some(tracker) = guard.as_ref() else { continue };
            if look.tried && !look.mip_needed && tracker.clean() {
                continue;
            }
            asked.push((at, look, guard));
        }
        let mut reqs: Vec<(&crate::watch::Tracked, usize, usize)> = Vec::with_capacity(asked.len());
        let mut which: Vec<usize> = Vec::with_capacity(asked.len());
        for (k, (_, look, guard)) in asked.iter().enumerate() {
            // (There: seen above under this lock, held since.)
            if let Some(tracker) = guard.as_ref() {
                reqs.push((tracker, look.memory, look.memory + look.len));
                which.push(k);
            }
        }
        if !reqs.is_empty() {
            let taken = crate::watch::Tracked::take_many(&reqs);
            streaming::add(C::TakeBatches, 1);
            streaming::add(C::TakeBatched, reqs.len() as u64);
            for (k, (copy, zero)) in which.into_iter().zip(taken) {
                let (at, look, guard) = &asked[k];
                let t = todo[*at];
                if look.tried && !look.mip_needed && copy.is_empty() && zero.is_empty() {
                    continue;
                }
                if t.uploading.swap(true, Ordering::Acquire) {
                    if look.mip_needed {
                        t.needs_mip_upload.store(true, Ordering::Release);
                    }
                    if let Some(tracker) = guard.as_ref() {
                        tracker.retry(&copy);
                        tracker.retry(&zero);
                    }
                    continue;
                }
                work[*at] = Some(DirtyWork { tex: t.clone(), tracked: true, tried: look.tried, copy, zero, sum: 0 });
            }
        }
    }
    // The rest with no tracker held: a wait for one is a wait for its holder alone.
    for (at, reason) in later {
        streaming::add(C::TakeAlone, 1);
        streaming::add(reason, 1);
        let Some((look, _)) = &looks[at] else { continue };
        if let Some((tracked, tried, copy, zero, sum)) = todo[at].take_dirty_looked(look) {
            work[at] = Some(DirtyWork { tex: todo[at].clone(), tracked, tried, copy, zero, sum });
        }
    }
    work.into_iter().flatten().collect()
}

/// Records into `stream` the uploads viewed textures need in frame `frame`:
/// every currently-bound texture never tried, every one the write watch saw
/// written, and of the rest (untracked memory) the next [`CHECKS_PER_FRAME`]
/// in turn whose checksum changed; the staging memory to keep until the GPU
/// has run it.
/// Uploads any newly bound CPU-fed textures queued by mid-frame `sync_heaps`
/// that have not been tried yet in `frame`.
pub(crate) fn refresh_untried(frame: u64, stream: &mut Stream) -> Vec<Staging> {
    if !HAS_UNTRIED.swap(false, Ordering::AcqRel) {
        return Vec::new();
    }
    // mac: its time and textures, for the upload split's line (`super::upload_stats`).
    let started = std::time::Instant::now();
    let stagings = refresh_untried_taken(frame, stream);
    super::upload_stats::since(Stat::UntriedNs, started);
    stagings
}

fn refresh_untried_taken(frame: u64, stream: &mut Stream) -> Vec<Staging> {
    let todo: Vec<Arc<MetalTexture>> = {
        let mut q = UNTRIED.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *q)
    };
    if super::streaming::on(super::streaming::Switch::UploadQueue) {
        unqueued(&todo);
    }
    // mac (`VICTORY_METAL_BG_NO_WAIT=1`): a background look the submission
    // left running takes its pages first if it goes through one of these.
    background::wait_if_shared(&todo);
    let mut work: Vec<DirtyWork> = Vec::new();
    if super::streaming::on(super::streaming::Switch::TakeDirtyBatch) {
        // mac (`VICTORY_METAL_TAKE_DIRTY_BATCH=1`): the same textures, their dirty pages taken together.
        let picked: Vec<&Arc<MetalTexture>> = todo
            .iter()
            .filter(|t| {
                (!t.tried.load(Ordering::Relaxed) || t.needs_mip_upload.load(Ordering::Acquire))
                    && !t.gpu_written.load(Ordering::Relaxed)
            })
            .collect();
        work = take_dirty_batch(frame, &picked);
    } else {
        for t in todo {
            if (!t.tried.load(Ordering::Relaxed) || t.needs_mip_upload.load(Ordering::Acquire)) && !t.gpu_written.load(Ordering::Relaxed) {
                if let Some(dw) = t.take_dirty(frame) {
                    work.push(dw);
                }
            }
        }
    }
    if work.is_empty() {
        return Vec::new();
    }
    // mac: a video's planes, first uploaded here, belong among those looked at before each submission from now on.
    note_rewritten(&work, frame);
    super::upload_stats::add(Stat::UntriedTextures, work.len() as u64);
    super::upload_stats::add(Stat::UntriedFirst, work.iter().filter(|dw| !dw.tried).count() as u64);
    detile_in_turn(&work, stream)
}

/// The second phase of a look at the queued textures: `work` detiled, each
/// thread's share in turn, the uploads recorded into `stream`.
fn detile_in_turn(work: &[DirtyWork], stream: &mut Stream) -> Vec<Staging> {
    if work.len() >= 2 {
        let workers = work.len().min(rayon::current_num_threads().clamp(2, 8));
        let mut buckets: Vec<Vec<&DirtyWork>> = (0..workers).map(|_| Vec::new()).collect();
        for (i, dw) in work.iter().enumerate() {
            buckets[i % workers].push(dw);
        }
        let results: Vec<(Vec<UploadCmd>, Option<Staging>)> = buckets
            .into_par_iter()
            .map(|slice| {
                let mut cmds = Vec::new();
                let mut batch = StagingBatch::default();
                detile_bucket(&slice, &mut cmds, &mut batch);
                (cmds, batch.finish())
            })
            .collect();
        let mut stagings = Vec::new();
        for (cmds, staging) in results {
            super::upload_stats::add(Stat::Commands, cmds.len() as u64);
            for c in cmds {
                stream.upload(c.buf, c.offset, c.row, c.image, c.tex, c.mip, c.slice, c.origin, c.size);
            }
            if let Some(s) = staging {
                stagings.push(s);
            }
        }
        stagings
    } else {
        let mut cmds = Vec::new();
        let mut batch = StagingBatch::default();
        detile_bucket(&work.iter().collect::<Vec<_>>(), &mut cmds, &mut batch);
        super::upload_stats::add(Stat::Commands, cmds.len() as u64);
        for c in cmds {
            stream.upload(c.buf, c.offset, c.row, c.image, c.tex, c.mip, c.slice, c.origin, c.size);
        }
        batch.finish().into_iter().collect()
    }
}

/// The second phase for the textures one of its threads goes through
/// (`works`): each detiled into `batch`, its uploads added to `cmds`.
///
/// mac (`VICTORY_METAL_DIRECT_READ=1`, from macbox-gdk 9344fd0, 960466e,
/// `detile_dirty_with_map` and `wrapped_spans_batch`): inside one
/// `crate::watch::with_metal_physical_read` for all of them, the
/// reservations looked up once and the wraps over the textures that lie in
/// one taken under one hold of the wraps' lock; each texture then reads
/// itself what a wrap holds ([`copy_title_bytes`]). A texture outside every
/// reservation gets no wraps: all of it is read through the kernel.
fn detile_bucket(works: &[&DirtyWork], cmds: &mut Vec<UploadCmd>, batch: &mut StagingBatch) {
    if !super::streaming::on(super::streaming::Switch::DirectRead) {
        for dw in works {
            dw.tex.detile_dirty(dw, cmds, batch);
        }
        return;
    }
    crate::watch::with_metal_physical_read(|reserved| {
        let ranges: Vec<(usize, usize)> = works
            .iter()
            .map(|dw| {
                let len = dw.tex.layout.as_ref().map_or(0, |l| l.size as usize);
                if reserved.holds(dw.tex.memory, len) { (dw.tex.memory, dw.tex.memory + len) } else { (0, 0) }
            })
            .collect();
        let wraps = super::memory::wrapped_spans_batch(&ranges);
        for (dw, wraps) in works.iter().zip(&wraps) {
            dw.tex.detile_dirty_inner(dw.tracked, dw.tried, &dw.copy, &dw.zero, dw.sum, cmds, batch, Some(wraps));
        }
    });
}

/// `VICTORY_METAL_UPLOAD_BUDGET_MB` in bytes; 0 when unset.
fn upload_budget() -> u64 {
    static B: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *B.get_or_init(|| {
        let mb = std::env::var("VICTORY_METAL_UPLOAD_BUDGET_MB").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        if mb > 0 {
            tracing::info!(mb, "metal: texture uploads looked at a frame capped (VICTORY_METAL_UPLOAD_BUDGET_MB)");
        }
        mb << 20
    })
}

/// The walk through the viewed textures (`viewed`, its lock held for
/// writing) in frame `frame` that takes out the entries no slot views and
/// those the GPU writes (`detach`: the ones with a tracker to drop), and
/// adds to `out` the textures to look at: never tried, written as the write
/// watch says, and of those with no write watch the next
/// [`CHECKS_PER_FRAME`] in turn.
///
/// mac (`fast`: `VICTORY_METAL_VIEWED_FAST=1`): a texture no slot views
/// keeps its place for [`DETACH_AGE`] frames after its last use (not looked
/// at meanwhile; its tracker goes on marking what the title writes), unless
/// only this list still holds it; and each entry's bit is kept or forgotten
/// as the texture is found ([`ViewedEntry::keep`]).
fn scan_all(viewed: &mut Vec<ViewedEntry>, frame: u64, fast: bool, out: &mut Vec<Arc<MetalTexture>>, detach: &mut Vec<Arc<MetalTexture>>) {
    let mut untracked_indices = Vec::new();
    let mut i = 0usize;
    while i < viewed.len() {
        let t = &viewed[i].tex;
        let unviewed = t.live_slots.load(Ordering::Relaxed) == 0;
        let gpu_written = t.gpu_written.load(Ordering::Relaxed);
        if fast
            && unviewed
            && !gpu_written
            && frame.saturating_sub(t.last_used.load(Ordering::Relaxed)) < DETACH_AGE
            && Arc::strong_count(t) > 1
        {
            i += 1;
            continue;
        }
        if unviewed || gpu_written {
            let t = viewed.swap_remove(i).tex;
            t.listed.store(false, Ordering::Release);
            // Re-check in case `add_slot` raced before `listed` cleared.
            if t.live_slots.load(Ordering::Acquire) > 0 && !t.gpu_written.load(Ordering::Relaxed) {
                if !t.listed.swap(true, Ordering::AcqRel) {
                    viewed.push(ViewedEntry::new(t));
                }
            } else if t.tracked_state.load(Ordering::Relaxed) == 1 {
                detach.push(t);
            }
            continue;
        }
        let e = &viewed[i];
        let tried = t.tried.load(Ordering::Relaxed) && !t.needs_mip_upload.load(Ordering::Acquire);
        match t.tracked_state.load(Ordering::Relaxed) {
            0 => {
                e.keep(false, u32::MAX);
                out.push(t.clone());
            }
            1 => {
                let bit = t.tracked_bit.load(Ordering::Relaxed);
                let clean = bit != u32::MAX && crate::watch::clean_bit(Some(bit));
                e.keep(fast && tried, bit);
                if !tried || !clean {
                    out.push(t.clone());
                }
            }
            _ => {
                e.keep(false, u32::MAX);
                if !tried {
                    out.push(t.clone());
                } else {
                    untracked_indices.push(i);
                }
            }
        }
        i += 1;
    }
    check_untracked(viewed, &untracked_indices, out);
}

/// mac (`VICTORY_METAL_VIEWED_FAST=1`, from macbox-gdk 9344fd0): the walk
/// through the viewed textures (`viewed`, its lock held for reading) between
/// two of [`scan_all`]: an entry whose kept bit is clean is passed over,
/// nothing of its texture read; the others are read as [`scan_all`] reads
/// them, but that none is taken out: a texture no slot views or the GPU
/// writes is left where it is, not looked at.
fn scan_kept(viewed: &[ViewedEntry], out: &mut Vec<Arc<MetalTexture>>) {
    let mut untracked_indices = Vec::new();
    let mut passed = 0u64;
    for (i, e) in viewed.iter().enumerate() {
        if e.kept_clean(|bit| crate::watch::clean_bit(Some(bit))) == Some(true) {
            passed += 1;
            continue;
        }
        let t = &e.tex;
        if t.live_slots.load(Ordering::Relaxed) == 0 || t.gpu_written.load(Ordering::Relaxed) {
            continue;
        }
        let tried = t.tried.load(Ordering::Relaxed) && !t.needs_mip_upload.load(Ordering::Acquire);
        match t.tracked_state.load(Ordering::Relaxed) {
            0 => {
                e.keep(false, u32::MAX);
                out.push(t.clone());
            }
            1 => {
                let bit = t.tracked_bit.load(Ordering::Relaxed);
                let clean = bit != u32::MAX && crate::watch::clean_bit(Some(bit));
                e.keep(tried, bit);
                if !tried || !clean {
                    out.push(t.clone());
                }
            }
            _ => {
                e.keep(false, u32::MAX);
                if !tried {
                    out.push(t.clone());
                } else {
                    untracked_indices.push(i);
                }
            }
        }
    }
    super::streaming::add(super::streaming::C::ViewedPassed, passed);
    check_untracked(viewed, &untracked_indices, out);
}

/// The viewed textures with no write watch at the last look, and the most
/// since [`untracked_line`] (log only).
static UNTRACKED: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

/// How long a change of such a texture may wait to be seen.
pub(crate) fn untracked_line() -> String {
    let (now, most) = (UNTRACKED[0].load(Ordering::Relaxed), UNTRACKED[1].swap(0, Ordering::Relaxed));
    format!(
        "{now} at the last look, {most} at most; {CHECKS_PER_FRAME} are checked a look, so each every {} looks",
        most.div_ceil(CHECKS_PER_FRAME)
    )
}

/// Of the viewed textures with no write watch (`untracked`, their places in
/// `viewed`), the next [`CHECKS_PER_FRAME`] in turn join `out`: their
/// checksum is taken this frame.
fn check_untracked(viewed: &[ViewedEntry], untracked: &[usize], out: &mut Vec<Arc<MetalTexture>>) {
    UNTRACKED[0].store(untracked.len(), Ordering::Relaxed);
    UNTRACKED[1].fetch_max(untracked.len(), Ordering::Relaxed);
    if untracked.is_empty() {
        return;
    }
    let start = NEXT_CHECK.fetch_add(CHECKS_PER_FRAME as u64, Ordering::Relaxed) as usize;
    for k in 0..CHECKS_PER_FRAME.min(untracked.len()) {
        out.push(viewed[untracked[(start + k) % untracked.len()]].tex.clone());
    }
}

/// mac (`VICTORY_METAL_LATE_TEXTURES=1`, log only): the viewed textures
/// uploaded before whose memory the write watch says was written since a look
/// last took it join `out`. Nothing is marked or taken.
pub(crate) fn written_since_look(out: &mut Vec<Arc<MetalTexture>>) {
    written_since(&VIEWED.read().unwrap_or_else(|e| e.into_inner()), out);
}

fn written_since(viewed: &[ViewedEntry], out: &mut Vec<Arc<MetalTexture>>) {
    for e in viewed {
        if e.kept_clean(|bit| crate::watch::clean_bit(Some(bit))) == Some(true) {
            continue;
        }
        let t = &e.tex;
        let bit = t.tracked_bit.load(Ordering::Relaxed);
        if t.late_counted() && bit != u32::MAX && !crate::watch::clean_bit(Some(bit)) {
            out.push(t.clone());
        }
    }
}

/// mac (`VICTORY_METAL_LATE_TEXTURES=1`, log only): how many viewed textures
/// that go by the title's memory have a write watch and how many have none,
/// then the same of those `size` wide and high.
pub(crate) fn viewed_with_watch(size: (u32, u32)) -> [usize; 4] {
    let mut out = [0; 4];
    for e in VIEWED.read().unwrap_or_else(|e| e.into_inner()).iter() {
        let t = &e.tex;
        if t.live_slots.load(Ordering::Relaxed) == 0 || t.gpu_written.load(Ordering::Relaxed) {
            continue;
        }
        let without = usize::from(t.tracked_state.load(Ordering::Relaxed) != 1);
        out[without] += 1;
        if (t.width, t.height) == size {
            out[2 + without] += 1;
        }
    }
    out
}

/// mac: the most frames between two rewritings of a texture the title keeps rewriting (a video of 30 frames a second
/// over three textures at 60 fps: 6).
const REWRITE_GAP: u64 = 12;

/// mac: [`MetalTexture::rewrites`] once more, in frame `frame`.
fn rewritten_again(was: u64, frame: u64) -> u64 {
    let (last, row) = (was >> 8, was & 0xff);
    let row = if row != 0 && frame.saturating_sub(last) <= REWRITE_GAP { (row + 1).min(0xff) } else { 1 };
    frame << 8 | row
}

/// mac: whether `rewrites` says so in frame `frame`: twice in a row or more, and lately.
fn often(rewrites: u64, frame: u64) -> bool {
    rewrites & 0xff >= 2 && frame.saturating_sub(rewrites >> 8) <= REWRITE_GAP
}

/// mac: the textures the title keeps rewriting ([`often`]), for [`refresh_rewritten`].
static REWRITTEN: Mutex<Vec<Arc<MetalTexture>>> = Mutex::new(Vec::new());

/// mac (`VICTORY_METAL_BG_WAIT_REWRITTEN=1`): a look in frame `frame` found the memory of these rewritten.
fn note_rewritten(work: &[DirtyWork], frame: u64) {
    if !background::wait_rewritten() {
        return;
    }
    for t in work.iter().filter(|dw| dw.tried || dw.tex.like_a_video()).map(|dw| &dw.tex) {
        let was = t.rewrites.load(Ordering::Relaxed);
        if was >> 8 == frame && was != 0 {
            continue;
        }
        // (A video's from its first upload on: that may be of the zeros before its first frame.)
        let now = if t.like_a_video() { frame << 8 | 2 } else { rewritten_again(was, frame) };
        t.rewrites.store(now, Ordering::Relaxed);
        if often(now, frame) {
            let mut listed = REWRITTEN.lock().unwrap_or_else(|e| e.into_inner());
            if !listed.iter().any(|l| Arc::ptr_eq(l, t)) {
                static SAID: AtomicU64 = AtomicU64::new(0);
                if SAID.fetch_add(1, Ordering::Relaxed) < 24 {
                    tracing::info!(
                        frame,
                        format = t.console_format,
                        w = t.width,
                        h = t.height,
                        mips = t.mips,
                        video = t.like_a_video(),
                        "VICTORY_METAL_BG_WAIT_REWRITTEN: a texture the title keeps rewriting (the first 24 said)"
                    );
                }
                listed.push(t.clone());
            }
        }
    }
}

/// mac (`VICTORY_METAL_BG_WAIT_REWRITTEN=1`): before a submission, the textures the title keeps rewriting are looked
/// at once more: what it wrote since the frame's look walked by goes in front of the submission that shows it. A video's
/// planes are done some time in the frame, now before that walk and now after it, and showed the video's frame before
/// in the second case. (After the frame's look was taken: two uploads of one texture go in the order of their pages.)
pub(crate) fn refresh_rewritten(frame: u64, stream: &mut Stream) -> Vec<Staging> {
    if !background::wait_rewritten() {
        return Vec::new();
    }
    let listed: Vec<Arc<MetalTexture>> = {
        let mut listed = REWRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        listed.retain(|t| often(t.rewrites.load(Ordering::Relaxed), frame));
        listed.clone()
    };
    if listed.is_empty() {
        return Vec::new();
    }
    background::wait_if_shared(&listed);
    let work: Vec<DirtyWork> = listed
        .iter()
        .filter_map(|t| {
            let (tracked, tried, copy, zero, sum) = t.take_dirty_inner(frame, true)?;
            Some(DirtyWork { tex: t.clone(), tracked, tried, copy, zero, sum })
        })
        .collect();
    if work.is_empty() {
        return Vec::new();
    }
    note_rewritten(&work, frame);
    detile_in_turn(&work, stream)
}

pub(crate) fn refresh_viewed(frame: u64, stream: &mut Stream) -> Vec<Staging> {
    refresh_viewed_as(frame, stream, false)
}

/// [`refresh_viewed`]; `background` for the look begun at a present
/// (`VICTORY_METAL_BG_REFRESH=1`, [`background`]): the textures bound since
/// stay listed for the next submission's own look ([`refresh_untried`]), which
/// a thread syncing the heaps meanwhile adds to.
fn refresh_viewed_as(frame: u64, stream: &mut Stream, background: bool) -> Vec<Staging> {
    let queue_once = super::streaming::on(super::streaming::Switch::UploadQueue);
    // mac (`VICTORY_METAL_VIEWED_FAST=1`, `super::streaming`).
    let fast = super::streaming::on(super::streaming::Switch::ViewedFast);
    // mac (`VICTORY_METAL_VIEWED_FAST=1`): the textures of the queue given up
    // below that a walk by the kept bits may pass over.
    let mut waiting: Vec<Arc<MetalTexture>> = Vec::new();
    if !background && HAS_UNTRIED.swap(false, Ordering::AcqRel) {
        if queue_once || fast {
            // Before the newly viewed are listed below: a texture queued before
            // this was listed (or set to be) before it was queued (`add_slot`),
            // so the look finds it in `VIEWED`.
            let given_up = std::mem::take(&mut *UNTRIED.lock().unwrap_or_else(|e| e.into_inner()));
            if queue_once {
                unqueued(&given_up);
            }
            if fast {
                // But a texture uploaded before that waits for a finer mip
                // (`note_viewed_mip`): its entry may keep a clean bit, and the
                // walk reads nothing more of it. It is looked at from here. (One
                // never uploaded has no bit kept: the walk reads it.)
                waiting = given_up
                    .into_iter()
                    .filter(|t| {
                        t.tried.load(Ordering::Relaxed)
                            && t.needs_mip_upload.load(Ordering::Acquire)
                            && !t.gpu_written.load(Ordering::Relaxed)
                    })
                    .collect();
            }
        } else {
            UNTRIED.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }
    // mac: its parts' times and counts, for the upload split's line (`super::upload_stats`).
    let scanned = std::time::Instant::now();
    // mac (`VICTORY_METAL_VIEWED_FAST=1`): every `SWEEP_FRAMES` frames the walk
    // that takes entries out, under the list's lock for writing as without the
    // switch; in the frames between, the walk by the kept bits under the lock
    // for reading, which the threads syncing a heap do not wait for.
    let sweep = !fast || {
        let last = VIEWED_SWEPT.load(Ordering::Relaxed);
        let due = frame < last || frame - last >= SWEEP_FRAMES;
        if due {
            VIEWED_SWEPT.store(frame, Ordering::Relaxed);
        }
        due
    };
    let (todo, to_detach): (Vec<Arc<MetalTexture>>, Vec<Arc<MetalTexture>>) = if sweep {
        let mut viewed = VIEWED.write().unwrap_or_else(|e| e.into_inner());
        if queue_once {
            list_new_viewed(&mut viewed);
        }
        // (With the switch the look goes on: trackers may wait to be dropped.)
        if viewed.is_empty() && !fast {
            return Vec::new();
        }
        let mut out = waiting;
        let mut detach = Vec::new();
        scan_all(&mut viewed, frame, fast, &mut out, &mut detach);
        (out, detach)
    } else {
        if queue_once && HAS_NEW_VIEWED.load(Ordering::Acquire) {
            list_new_viewed(&mut VIEWED.write().unwrap_or_else(|e| e.into_inner()));
        }
        let viewed = VIEWED.read().unwrap_or_else(|e| e.into_inner());
        let mut out = waiting;
        scan_kept(&viewed, &mut out);
        (out, Vec::new())
    };
    if fast {
        // mac (`VICTORY_METAL_VIEWED_FAST=1`): their trackers wait their turn,
        // and those waiting longest are dropped (every frame, not only the
        // ones that took entries out).
        detach_paced(to_detach);
    } else {
        // Drop write-watch trackers for textures no longer viewed or now GPU-written
        // outside all descriptor/VIEWED locks so dead textures leave `GUARDS`.
        for t in to_detach {
            t.detach_tracked();
        }
    }
    super::upload_stats::since(Stat::ScanNs, scanned);
    super::upload_stats::add(Stat::Looked, todo.len() as u64);
    // mac (`VICTORY_METAL_BG_NO_WAIT=1`): what a submission needs to know of
    // this look to leave it running, before any dirty page is taken.
    if background {
        super::late_textures::look(frame, &todo);
        background::scanned(&todo, frame);
    }
    let taking = std::time::Instant::now();
    // Phase 1 (single-threaded): attach trackers and take dirty pages without
    // spawning a multi-thread convoy on `watch::PROTECT_SYSCALL`.
    let mut work: Vec<DirtyWork> = Vec::with_capacity(todo.len());
    // mac: `VICTORY_METAL_UPLOAD_BUDGET_MB=<n>`: at most about n MB of texture memory is looked at a frame (whole
    // textures counted, at least one); the rest stay dirty for the next frames, taken from a rotating start so none
    // waits for ever. Spreads streaming bursts that made single frames last 300 ms or more. Off when unset.
    let budget = upload_budget();
    let start = if budget > 0 && !todo.is_empty() { (frame as usize).wrapping_mul(7) % todo.len() } else { 0 };
    let mut spent = 0u64;
    // mac (`VICTORY_METAL_TAKE_DIRTY_BATCH=1`): the same textures in the same turn, their dirty pages taken together
    // once all are picked ([`take_dirty_batch`]).
    let together = super::streaming::on(super::streaming::Switch::TakeDirtyBatch);
    let mut picked: Vec<&Arc<MetalTexture>> = Vec::new();
    for k in 0..todo.len() {
        let t = &todo[(start + k) % todo.len()];
        if budget > 0 {
            let bytes = t.layout.as_ref().map_or(0, |l| l.size as u64);
            if spent > 0 && spent + bytes > budget {
                continue;
            }
            spent += bytes;
        }
        if together {
            picked.push(t);
        } else if let Some(dw) = t.take_dirty(frame) {
            work.push(dw);
        }
    }
    if together {
        work = take_dirty_batch(frame, &picked);
    }
    super::upload_stats::since(Stat::Phase1Ns, taking);
    note_rewritten(&work, frame);
    let first = work.iter().filter(|dw| !dw.tried).count() as u64;
    super::upload_stats::add(Stat::Work, work.len() as u64);
    super::upload_stats::add(Stat::First, first);
    super::upload_stats::add(Stat::Again, work.len() as u64 - first);
    let detiling = std::time::Instant::now();
    // Phase 2 (parallel): read memory, hash/detile dirty subresources/rows with
    // zero `watch` locks held.
    let stagings: Vec<Staging> = if work.is_empty() {
        Vec::new()
    } else if work.len() >= 2 {
        let workers = work.len().min(rayon::current_num_threads().clamp(2, 8));
        // LPT greedy bin-packing by estimated pixel count so large streamed
        // textures balance across workers instead of stacking on one core.
        // mac (`VICTORY_METAL_DETILE_FAST=1`): by the bytes to read ([`detile_weight`]).
        let by_bytes = super::streaming::on(super::streaming::Switch::DetileFast);
        let mut order: Vec<(usize, u64)> = work.iter().enumerate().map(|(i, dw)| (i, detile_weight(dw, by_bytes))).collect();
        order.sort_unstable_by(|a, b| b.1.cmp(&a.1));
        let mut buckets: Vec<Vec<&DirtyWork>> = (0..workers).map(|_| Vec::new()).collect();
        let mut loads = vec![0u64; workers];
        for (idx, weight) in order {
            let best = loads
                .iter()
                .enumerate()
                .min_by_key(|&(_, &l)| l)
                .map_or(0, |(b, _)| b);
            buckets[best].push(&work[idx]);
            loads[best] = loads[best].saturating_add(weight);
        }
        let results: Vec<(Vec<UploadCmd>, Option<Staging>)> = buckets
            .into_par_iter()
            .map(|slice| {
                let mut cmds = Vec::new();
                let mut batch = StagingBatch::default();
                detile_bucket(&slice, &mut cmds, &mut batch);
                (cmds, batch.finish())
            })
            .collect();
        let mut stagings = Vec::new();
        for (cmds, staging) in results {
            super::upload_stats::add(Stat::Commands, cmds.len() as u64);
            for c in cmds {
                stream.upload(c.buf, c.offset, c.row, c.image, c.tex, c.mip, c.slice, c.origin, c.size);
            }
            if let Some(s) = staging {
                stagings.push(s);
            }
        }
        stagings
    } else {
        let mut cmds = Vec::new();
        let mut batch = StagingBatch::default();
        detile_bucket(&work.iter().collect::<Vec<_>>(), &mut cmds, &mut batch);
        super::upload_stats::add(Stat::Commands, cmds.len() as u64);
        for c in cmds {
            stream.upload(c.buf, c.offset, c.row, c.image, c.tex, c.mip, c.slice, c.origin, c.size);
        }
        batch.finish().into_iter().collect()
    };
    super::upload_stats::since(Stat::DetileNs, detiling);
    stagings
}

/// mac: `VICTORY_METAL_BG_REFRESH=1` (off by default): the frame's whole look
/// through the viewed textures ([`refresh_viewed`]) is begun at the present
/// before, on a thread of its own, and the next submission takes what it
/// recorded instead of looking itself.
///
/// Why: the look runs on the thread that calls `ExecuteCommandLists`, before
/// the frame's first submission, and costs 7.5-10 ms a frame with nothing
/// streaming (the city run of 2026-12-08, 1080p): time the GPU has nothing
/// new to run whenever the CPU side is the slower one. Between a present and
/// the next submission the title simulates and records; the look fits there.
///
/// What stays as it was: a submission still never goes before the uploads of
/// the textures it may read. Every submission first takes the background
/// look ([`background::take`], waiting for one still running) and queues its
/// uploads, then looks at the textures bound since on its own thread
/// ([`refresh_untried`]): a texture never uploaded is never left to a look
/// that has not finished. With no look to take (none asked, or one the
/// thread had not begun: it is called off), the frame's first submission
/// looks itself, as without the switch.
///
/// What changes: memory the title writes between the present and the next
/// submission is seen by the next frame's look, not this one's (a texture
/// the title fills with the CPU every frame shows a frame later). The
/// second phase runs on a pool of the look's own, so a heap sync on the
/// title's thread meanwhile keeps rayon's.
pub(crate) mod background {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Condvar, Mutex, OnceLock};

    use super::{Staging, Stat, Stream};

    /// Whether the switch is on (read once, said once).
    pub(crate) fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = crate::switch::on("VICTORY_METAL_BG_REFRESH");
            if on {
                tracing::info!(
                    "VICTORY_METAL_BG_REFRESH=1: the viewed textures are looked at from each present on, on a thread of \
                     its own; the next submission takes the uploads (the frame line's \"metal upload split\")"
                );
            }
            on
        })
    }

    enum Look {
        /// None asked for, or the last one taken.
        Idle,
        /// Asked for frame `.0`; the thread has not begun it.
        Asked(u64),
        Running,
        Done(Stream, Vec<Staging>),
    }

    static LOOK: Mutex<Look> = Mutex::new(Look::Idle);
    static CHANGED: Condvar = Condvar::new();
    /// Whether [`LOOK`] is anything but idle: [`take`]'s check without the lock.
    static PENDING: AtomicBool = AtomicBool::new(false);

    /// mac: `VICTORY_METAL_BG_NO_WAIT=1` (off by default, with
    /// `VICTORY_METAL_BG_REFRESH=1`): a submission does not wait for a
    /// background look that is still running when the look holds nothing the
    /// submission must not go before.
    ///
    /// Why: in driving the frame's first submission waits 2 ms a frame on
    /// average for the look (up to 5 ms as a window's mean; run pb_base_1d,
    /// 12 Dec 2026), and the slow frames of a drive begin with it
    /// (tails_p95_1213). The look's second phase, the detiling, is what it
    /// waits for.
    ///
    /// What a submission may go before: uploads of textures that were
    /// uploaded before, whose memory the title has written since. They then
    /// reach the GPU with a later submission of the frame (each takes the
    /// look once it is done) or with the next frame's first: such a texture
    /// shows its new bytes that much later, never anything unwritten.
    ///
    /// What it still waits for, as without the switch:
    /// - a look that goes through a texture never uploaded, or one that
    ///   waits for a finer mip ([`scanned`] says so before any page is
    ///   taken): a submission never goes before those;
    /// - a look that goes through a texture the submission's own later look
    ///   ([`super::refresh_untried`]) is about to upload ([`shares_untried`]):
    ///   two uploads of one texture must reach the GPU in the order their
    ///   pages were taken, and the look's were taken first.
    pub(crate) fn no_wait() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = on() && crate::switch::on("VICTORY_METAL_BG_NO_WAIT");
            if on {
                tracing::info!(
                    "VICTORY_METAL_BG_NO_WAIT=1: a submission leaves a running background look to a later one unless the look \
                     goes through a texture never uploaded, one that waits for a finer mip, or one the submission's own later \
                     look uploads (the frame line's \"metal upload split\" counts them)"
                );
            }
            on
        })
    }

    /// What the running look goes through, told once its walk has ended.
    struct Scanned {
        /// A texture never uploaded, or one that waits for a finer mip.
        must_wait: bool,
        /// Its textures, by address.
        textures: std::collections::HashSet<usize>,
    }

    static SCANNED: Mutex<Option<Scanned>> = Mutex::new(None);

    /// The running look's walk has ended with `todo` to look at.
    pub(super) fn scanned(todo: &[std::sync::Arc<super::MetalTexture>], frame: u64) {
        if !no_wait() {
            return;
        }
        let rewritten = wait_rewritten();
        let must_wait = todo
            .iter()
            .any(|t| {
                !t.tried.load(Ordering::Relaxed)
                    || t.needs_mip_upload.load(Ordering::Acquire)
                    || (rewritten && t.rewritten_often(frame))
            });
        let textures = todo.iter().map(|t| std::sync::Arc::as_ptr(t) as usize).collect();
        *SCANNED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Scanned { must_wait, textures });
        // Under the look's lock, so a submission waiting for the walk is not missed.
        let _state = look();
        CHANGED.notify_all();
    }

    /// mac: `VICTORY_METAL_BG_WAIT_REWRITTEN=1` (off by default, for `VICTORY_METAL_BG_NO_WAIT=1`): a submission
    /// also waits for a look that goes through a texture the title keeps rewriting.
    ///
    /// Why: a video's planes are rewritten for each of its frames, in turns over a few textures. At 60 fps the
    /// first of the two frames that show one went before the upload and the second after it, or the other way round,
    /// so the title's opening went back two frames of the video and forth again in every other frame (424 of the 544
    /// frames with movement, on an M2 Max).
    pub(super) fn wait_rewritten() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| {
            let on = no_wait() && crate::switch::on("VICTORY_METAL_BG_WAIT_REWRITTEN");
            if on {
                tracing::info!("VICTORY_METAL_BG_WAIT_REWRITTEN=1: a submission waits for a look that goes through a texture the title keeps rewriting (a video's)");
            }
            on
        })
    }

    /// What is known of the running look for a submission with the textures
    /// `untried` (by address) of its own later look.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Verdict {
        /// Its walk has not ended: nothing is known yet.
        NotYet,
        /// It goes through a texture never uploaded or waiting for a finer mip.
        First,
        /// It goes through one of `untried`.
        Shared,
        /// The submission may go before it.
        Leave,
    }

    fn verdict(scanned: Option<&Scanned>, untried: &[usize]) -> Verdict {
        match scanned {
            None => Verdict::NotYet,
            Some(s) if s.must_wait => Verdict::First,
            Some(s) if untried.iter().any(|t| s.textures.contains(t)) => Verdict::Shared,
            Some(_) => Verdict::Leave,
        }
    }

    fn verdict_now(untried: &[usize]) -> Verdict {
        verdict(SCANNED.lock().unwrap_or_else(|e| e.into_inner()).as_ref(), untried)
    }

    /// Before a submission's own later look takes the dirty pages of `todo`
    /// ([`super::refresh_untried`]): waits for a look the submission left
    /// running if it goes through one of them, so that the look's pages are
    /// all taken first; the caller then queues the look's uploads before its
    /// own ([`take_done`]).
    pub(super) fn wait_if_shared(todo: &[std::sync::Arc<super::MetalTexture>]) {
        if !no_wait() || !PENDING.load(Ordering::Acquire) || todo.is_empty() {
            return;
        }
        let theirs: Vec<usize> = todo.iter().map(|t| std::sync::Arc::as_ptr(t) as usize).collect();
        let waited = std::time::Instant::now();
        let mut shared = false;
        let mut state = look();
        while matches!(*state, Look::Running) {
            match verdict_now(&theirs) {
                Verdict::Leave => break,
                Verdict::Shared => shared = true,
                Verdict::NotYet | Verdict::First => {}
            }
            state = CHANGED.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        drop(state);
        if shared {
            crate::metal::upload_stats::add(Stat::BgWaitedShared, 1);
            crate::metal::upload_stats::since(Stat::BgWaitNs, waited);
            crate::metal::upload_stats::longest(Stat::WorstBgWaitNs, waited.elapsed().as_nanos() as u64);
        }
    }

    /// What [`take`] found.
    pub(crate) enum Taken {
        /// No look: the caller looks itself.
        None,
        /// The look's uploads.
        Uploads(Stream, Vec<Staging>),
        /// `VICTORY_METAL_BG_NO_WAIT=1`: a look still running that the
        /// submission may go before; a later one takes it.
        Running,
    }

    /// The uploads of a look that is done, without waiting; `None` with none.
    pub(crate) fn take_done() -> Option<(Stream, Vec<Staging>)> {
        if !PENDING.load(Ordering::Acquire) {
            return None;
        }
        let mut state = look();
        match std::mem::replace(&mut *state, Look::Idle) {
            Look::Done(stream, stagings) => {
                PENDING.store(false, Ordering::Release);
                Some((stream, stagings))
            }
            other => {
                *state = other;
                None
            }
        }
    }

    fn look() -> std::sync::MutexGuard<'static, Look> {
        LOOK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The second phase's threads: not rayon's own, which the heap sync on
    /// the title's thread uses meanwhile.
    pub(super) fn pool() -> Option<&'static rayon::ThreadPool> {
        static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
        POOL.get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(4)
                .thread_name(|i| format!("victory metal refresh {i}"))
                .build()
                .ok()
        })
        .as_ref()
    }

    fn run() {
        loop {
            let frame = {
                let mut state = look();
                loop {
                    if let Look::Asked(frame) = *state {
                        // mac (`VICTORY_METAL_BG_NO_WAIT=1`): nothing is known of this look yet.
                        *SCANNED.lock().unwrap_or_else(|e| e.into_inner()) = None;
                        *state = Look::Running;
                        break frame;
                    }
                    state = CHANGED.wait(state).unwrap_or_else(|e| e.into_inner());
                }
            };
            let started = std::time::Instant::now();
            let mut stream = Stream::default();
            let stagings = match pool() {
                Some(pool) => pool.install(|| super::refresh_viewed_as(frame, &mut stream, true)),
                None => super::refresh_viewed_as(frame, &mut stream, true),
            };
            crate::metal::upload_stats::since(Stat::BgNs, started);
            crate::metal::upload_stats::add(Stat::BgLooks, 1);
            *look() = Look::Done(stream, stagings);
            CHANGED.notify_all();
        }
    }

    /// At a present: asks for the look of frame `frame` (the one to come),
    /// unless one is still asked for, running or not yet taken.
    pub(crate) fn start(frame: u64) {
        if !on() {
            return;
        }
        static THREAD: OnceLock<bool> = OnceLock::new();
        let spawned = *THREAD.get_or_init(|| {
            std::thread::Builder::new().name("victory metal refresh".into()).spawn(run).is_ok()
        });
        if !spawned {
            return;
        }
        let mut state = look();
        if matches!(*state, Look::Idle) {
            *state = Look::Asked(frame);
            PENDING.store(true, Ordering::Release);
            CHANGED.notify_all();
        }
    }

    /// Before a submission: the uploads a background look recorded, waiting
    /// for one that is running; `None` with no look (one only asked for is
    /// called off: the caller looks itself).
    ///
    /// mac (`VICTORY_METAL_BG_NO_WAIT=1`, [`no_wait`]): a running look is
    /// waited for only until its walk has ended, and left running
    /// ([`Taken::Running`]) unless it goes through a texture never uploaded
    /// or waiting for a finer mip.
    pub(crate) fn take() -> Taken {
        if !PENDING.load(Ordering::Acquire) {
            return Taken::None;
        }
        let waited = std::time::Instant::now();
        let mut first = false;
        let mut state = look();
        loop {
            match std::mem::replace(&mut *state, Look::Idle) {
                Look::Idle | Look::Asked(_) => {
                    PENDING.store(false, Ordering::Release);
                    return Taken::None;
                }
                Look::Running => {
                    *state = Look::Running;
                    if no_wait() {
                        match verdict_now(&[]) {
                            Verdict::Leave | Verdict::Shared => {
                                drop(state);
                                crate::metal::upload_stats::add(Stat::BgLeft, 1);
                                crate::metal::upload_stats::since(Stat::BgWaitNs, waited);
                                return Taken::Running;
                            }
                            Verdict::First => first = true,
                            Verdict::NotYet => {}
                        }
                    }
                    state = CHANGED.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                Look::Done(stream, stagings) => {
                    PENDING.store(false, Ordering::Release);
                    drop(state);
                    crate::metal::upload_stats::since(Stat::BgWaitNs, waited);
                    crate::metal::upload_stats::longest(Stat::WorstBgWaitNs, waited.elapsed().as_nanos() as u64);
                    if first {
                        crate::metal::upload_stats::add(Stat::BgWaitedFirst, 1);
                    }
                    return Taken::Uploads(stream, stagings);
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::{Scanned, Verdict, verdict};

        #[test]
        fn a_submission_leaves_a_look_only_of_textures_uploaded_before_and_not_its_own() {
            let look = |must_wait: bool| Scanned { must_wait, textures: [0x10usize, 0x20].into_iter().collect() };
            assert_eq!(verdict(None, &[]), Verdict::NotYet);
            assert_eq!(verdict(None, &[0x10]), Verdict::NotYet);
            assert_eq!(verdict(Some(&look(true)), &[]), Verdict::First);
            assert_eq!(verdict(Some(&look(true)), &[0x10]), Verdict::First);
            assert_eq!(verdict(Some(&look(false)), &[0x30, 0x20]), Verdict::Shared);
            assert_eq!(verdict(Some(&look(false)), &[0x30]), Verdict::Leave);
            assert_eq!(verdict(Some(&look(false)), &[]), Verdict::Leave);
        }
    }
}

#[cfg(test)]
static TEST_UPLOADS: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static TEST_DETILE_FAILS: AtomicU64 = AtomicU64::new(0);

/// The Metal pixel format a texture of `desc` is made in: its host format's,
/// with a depth target's typeless family as Metal's depth format.
fn pixel(desc: &ResourceDesc) -> u64 {
    let host = crate::resource::pc_format(desc.format);
    if desc.flags & DEPTH_FLAG != 0 {
        return match host {
            39 | 40 | 41 => mtl::DEPTH32_FLOAT,
            53 | 55 | 56 => mtl::DEPTH16_UNORM,
            19..=22 | 44..=47 => mtl::DEPTH32_FLOAT_STENCIL8,
            f => format::pixel(f),
        };
    }
    format::pixel(host)
}

/// The Metal texture for title texture `resource`, made on first use.
pub(crate) fn texture(resource: This) -> Option<Arc<MetalTexture>> {
    let (memory, desc, key) = keyed(resource)?;
    let _how = super::mip_keep::making(resource);
    texture_of_keyed(memory as usize, &desc, key?)
}

/// mac (`VICTORY_FRAME_SEAM`, log only): the Metal texture title texture
/// `resource` has now, if it has one: none is made, and it is not marked as
/// used or written ([`texture`] does all three).
pub(crate) fn known(resource: This) -> Option<Arc<MetalTexture>> {
    let (memory, desc, key) = crate::resource::texture_memory_keyed(resource)?;
    let class = match pixel(&desc) {
        f if format::compressed(f) => format::view_class(f),
        _ => 0,
    };
    let map = texture_shard(memory as usize).read().unwrap_or_else(|e| e.into_inner());
    map.as_ref()?.get(&(key?, class)).cloned()
}

/// The memory, description and key of title texture `resource`, the key as
/// the resource keeps it (`crate::resource::texture_memory_keyed`); timed
/// every 64th time, as the key's making was, for the heap sync split's line
/// (`super::upload_stats`), which counts the calls that had a texture.
fn keyed(resource: This) -> Option<(*const u8, ResourceDesc, Option<crate::resource::MemoryKey>)> {
    super::upload_stats::timed_memory_key(Option::is_some, || crate::resource::texture_memory_keyed(resource))
}

/// The Metal texture of title texture `resource` read in DXGI format
/// `dxgi`: its own where Metal views it so, else one of its memory in that
/// format (block formats of another class), made on first use.
pub(crate) fn texture_as(resource: This, dxgi: u32) -> Option<Arc<MetalTexture>> {
    let (memory, mut desc, key) = keyed(resource)?;
    let _how = super::mip_keep::making(resource);
    let own = texture_of_keyed(memory as usize, &desc, key?)?;
    let wanted = format::pixel(crate::resource::pc_format(dxgi));
    if dxgi == 0 || wanted == mtl::INVALID || format::view_compatible(own.format, wanted) {
        return Some(own);
    }
    desc.format = dxgi;
    texture_of(memory as usize, &desc)
}

/// mac (`VICTORY_MIRROR_PUT_OFF=1`, `crate::put_off`): what [`texture_as`]
/// gives where it would make nothing: `Some(Some(t))` a texture already
/// made with all it needs, `Some(None)` no texture (`texture_as` gives
/// none), `None` where `texture_as` would make or promote one. Like
/// `texture_as`'s read path, it marks the texture used this frame.
pub(crate) fn texture_made(resource: This, dxgi: u32) -> Option<Option<Arc<MetalTexture>>> {
    let Some((memory, mut desc, key)) = crate::resource::texture_memory_keyed(resource) else { return Some(None) };
    let Some(key) = key else { return Some(None) };
    let Some(own) = made_of_keyed(memory as usize, &desc, key)? else { return Some(None) };
    let wanted = format::pixel(crate::resource::pc_format(dxgi));
    if dxgi == 0 || wanted == mtl::INVALID || format::view_compatible(own.format, wanted) {
        return Some(Some(own));
    }
    desc.format = dxgi;
    made_of(memory as usize, &desc)
}

/// [`texture_of`]'s read path alone: `None` where it would take its write path.
fn made_of(memory: usize, desc: &ResourceDesc) -> Option<Option<Arc<MetalTexture>>> {
    let Some(key) = crate::resource::memory_key(memory as u64, desc) else { return Some(None) };
    made_of_keyed(memory, desc, key)
}

/// [`made_of`] with the memory's key given (`crate::resource::memory_key`
/// of `memory` and `desc`).
fn made_of_keyed(memory: usize, desc: &ResourceDesc, key: crate::resource::MemoryKey) -> Option<Option<Arc<MetalTexture>>> {
    let class = match pixel(desc) {
        f if format::compressed(f) => format::view_class(f),
        _ => 0,
    };
    let key = (key, class);
    let needed = usage_for(desc);
    let map = texture_shard(memory).read().unwrap_or_else(|e| e.into_inner());
    let t = map.as_ref()?.get(&key)?;
    // mac (`VICTORY_METAL_ALIAS_SHARE`): one placed for a placement of the
    // pool the title gave back is not this resource's ([`texture_of`]'s
    // write path takes it out and makes this placement's).
    if t.lacks(needed) != 0 || of_old_pool(t) {
        return None;
    }
    if desc.flags & (RENDER_TARGET | DEPTH_FLAG | UNORDERED) != 0 {
        t.gpu_written.store(true, Ordering::Relaxed);
    }
    let f = crate::frame::current();
    if t.last_used.load(Ordering::Relaxed) != f {
        t.last_used.store(f, Ordering::Relaxed);
    }
    Some(Some(t.clone()))
}

/// mac (`crate::put_off`): whether an unordered view of `t` would promote it
/// ([`note_unordered`]: a lazily made texture not promoted yet).
pub(crate) fn would_promote(t: &MetalTexture) -> bool {
    t.lazy.is_some() && t.promoted().is_none()
}

fn texture_of(memory: usize, desc: &ResourceDesc) -> Option<Arc<MetalTexture>> {
    // mac: timed every 64th time, for the heap sync split's line (`super::upload_stats`).
    let key = super::upload_stats::timed_memory_key(|_| true, || crate::resource::memory_key(memory as u64, desc))?;
    texture_of_keyed(memory, desc, key)
}

/// [`texture_of`] with the memory's key given (`crate::resource::memory_key`
/// of `memory` and `desc`).
fn texture_of_keyed(memory: usize, desc: &ResourceDesc, key: crate::resource::MemoryKey) -> Option<Arc<MetalTexture>> {
    let class = match pixel(desc) {
        f if format::compressed(f) => format::view_class(f),
        _ => 0,
    };
    let key = (key, class);
    let needed = usage_for(desc);
    // What `t` lacks of it: a lazily made texture gets pixel format views
    // only when a view needs them (`MetalTexture::view`).
    let missing = |t: &MetalTexture| t.lacks(needed);
    // The key's memory is `memory`: its map.
    let shard = texture_shard(memory);
    // Read-only fast path: parallel heap-sync threads avoid serializing on TEXTURES.
    {
        let map = shard.read().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = map.as_ref().and_then(|m| m.get(&key))
            && missing(t) == 0
            && !of_old_pool(t)
        {
            if desc.flags & (RENDER_TARGET | DEPTH_FLAG | UNORDERED) != 0 {
                t.gpu_written.store(true, Ordering::Relaxed);
            }
            if desc.flags & UNORDERED != 0 && super::rt_usage::on() {
                super::rt_usage::note_need(t.handle, &t.census, super::rt_usage::Need::AliasedUav);
            }
            let f = crate::frame::current();
            if t.last_used.load(Ordering::Relaxed) != f {
                t.last_used.store(f, Ordering::Relaxed);
            }
            return Some(t.clone());
        }
    }
    let mut map = shard.write().unwrap_or_else(|e| e.into_inner());
    let map = map.get_or_insert_with(TextureMap::default);
    let mut more = 0;
    // mac (`VICTORY_METAL_ALIAS_SHARE`): one placed for a placement of the
    // render targets' pool the title has given back is not this resource's:
    // it leaves the table ([`STALE`] keeps it while something holds it) and
    // one is made below in the heap of the pool as it is now. (Before the
    // promotion below: a stale one promoted would copy texels of the old
    // placement into a texture made outside the pool.)
    if map.get(&key).is_some_and(|t| of_old_pool(t))
        && let Some(old) = map.remove(&key)
    {
        old.left.store(true, Ordering::Release);
        super::poolheap::count(super::poolheap::REPLACED, 1);
        STALE.lock().unwrap_or_else(|e| e.into_inner()).push((old, crate::frame::current()));
    }
    // mac: a lazily made texture a resource needs more of is promoted, its
    // texels kept (it would have had that usage from the start).
    if let Some(t) = map.get(&key).filter(|t| t.lazy.is_some() && missing(t) != 0).cloned() {
        let need = if desc.flags & UNORDERED != 0 { super::rt_usage::Need::AliasedUav } else { super::rt_usage::Need::Remade };
        if super::rt_usage::on() {
            super::rt_usage::note_need(t.handle, &t.census, need);
        }
        promote_in(map, &t, need);
    }
    if let Some(t) = map.get(&key) {
        // Resources at the same memory share its texture, but Metal fixes
        // a texture's usage when it is made: a resource rendering into it
        // or writing it in shaders where an earlier one did not needs one
        // made with that usage too (rendering into one without faulted the
        // GPU). Its contents are the title's to set first, as for any
        // resource placed over others' memory.
        if missing(t) == 0 {
            if desc.flags & (RENDER_TARGET | DEPTH_FLAG | UNORDERED) != 0 {
                t.gpu_written.store(true, Ordering::Relaxed);
            }
            if desc.flags & UNORDERED != 0 && super::rt_usage::on() {
                super::rt_usage::note_need(t.handle, &t.census, super::rt_usage::Need::AliasedUav);
            }
            let f = crate::frame::current();
            if t.last_used.load(Ordering::Relaxed) != f {
                t.last_used.store(f, Ordering::Relaxed);
            }
            return Some(t.clone());
        }
        more = t.usage;
        if super::rt_usage::on() {
            super::rt_usage::note_need(t.handle, &t.census, super::rt_usage::Need::Remade);
        }
    }
    let t = Arc::new(make(memory, desc, more, Some(key))?);
    let inserted_new = map.insert(key, t.clone());
    if inserted_new.is_none() && super::evict_watch::on() {
        let frame = crate::frame::current();
        super::evict_watch::made(key, t.handle, frame, t.watch_info(frame));
    }
    if let Some(old) = inserted_new {
        old.left.store(true, Ordering::Release);
        static LOG_REMAKE: AtomicU64 = AtomicU64::new(0);
        if LOG_REMAKE.fetch_add(1, Ordering::Relaxed) < 5 {
            tracing::warn!(
                memory = format_args!("{memory:#x}"),
                old_format = old.format,
                new_format = t.format,
                w = t.width,
                h = t.height,
                d = t.depth_or_layers,
                old_samples = old.samples,
                new_samples = t.samples,
                old_usage = old.usage,
                new_usage = t.usage,
                flags = desc.flags,
                "metal: texture remade"
            );
        }
        // Heap slots made from it may still name it: kept.
        REMADE.lock().unwrap_or_else(|e| e.into_inner()).push(old);
    } else if !t.target {
        let mut by = BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner());
        by.get_or_insert_with(HashMap::new).entry(memory).or_default().push(key);
    }
    Some(t)
}

/// Textures replaced by one with more usage (heap slots may still name them).
static REMADE: Mutex<Vec<Arc<MetalTexture>>> = Mutex::new(Vec::new());

/// `MTLTextureUsage` for a resource: shader read and pixel-format views,
/// render target for render targets and depth, shader write for unordered
/// access.
fn usage_for(desc: &ResourceDesc) -> u64 {
    let raw = pixel(desc);
    let writable = format::shader_writable(raw) || (raw == mtl::RGB9E5_FLOAT && desc.sample_count.max(1) == 1);
    1 | 0x10
        | if desc.flags & (RENDER_TARGET | DEPTH_FLAG) != 0 { 4 } else { 0 }
        | if desc.flags & UNORDERED != 0 && writable { 2 } else { 0 }
        // mac (`VICTORY_METAL_ATOMIC_LAYERS`, off unless set).
        | super::atomic_layers::usage(raw, desc.flags & UNORDERED != 0, desc.sample_count, || layered(desc))
}

/// Whether a texture of `desc` has more than one slice or level.
fn layered(desc: &ResourceDesc) -> bool {
    desc.depth_or_array_size > 1 || crate::resource::mip_count(desc) > 1
}

/// A texture for `desc` at `memory`, with `more` usage than it needs; made
/// without shader write and pixel format views where it is a candidate of
/// `super::rt_usage` and `VICTORY_METAL_RT_LAZY_USAGE` is on, when its place
/// in `TEXTURES` (`key`) is given.
fn make(memory: usize, desc: &ResourceDesc, more: u64, key: Option<(MemoryKey, u64)>) -> Option<MetalTexture> {
    make_as(memory, desc, more, key, None)
}

/// `VICTORY_MIPS_ON_CARD`: a mip handle's texture (`super::mipcard`), of the
/// levels of `desc` from `first` on. It has no title memory: nothing is
/// tracked, checked or uploaded from memory for it,
/// `VICTORY_METAL_TEX_MIP_DROP` changes none of its levels, and it is in no
/// table; its bytes come by the handles' uploads and card copies alone.
pub(crate) fn for_handle(desc: &ResourceDesc, first: u32) -> Option<MetalTexture> {
    make_as(0, desc, 0, None, Some(first))
}

/// mac (`VICTORY_METAL_ALIAS_SHARE`, `super::poolheap`): what [`make_as`]
/// asks Metal for, for a title texture of `desc` with `more` usage than it
/// needs, before `VICTORY_METAL_RT_LAZY_USAGE` takes any of the usage away:
/// the format the texture is made in, samples, layers, the
/// `MTLTextureType`, whether the GPU writes it, and its `MTLTextureUsage`.
/// What the pool's layout sizes a target by. (The same steps as the head
/// of [`make_as`]: to be kept in step with it.)
pub(super) struct Described {
    pub(super) format: u64,
    pub(super) samples: u32,
    pub(super) layers: u32,
    pub(super) kind: u64,
    pub(super) target: bool,
    pub(super) usage: u64,
}

pub(super) fn described(desc: &ResourceDesc, more: u64) -> Option<Described> {
    let raw_format = pixel(desc);
    if raw_format == mtl::INVALID {
        return None;
    }
    let samples = desc.sample_count.max(1);
    let format = if raw_format == mtl::RGB9E5_FLOAT && samples == 1 { mtl::R32_UINT } else { raw_format };
    let layers = if desc.dimension == TEXTURE_3D { 1 } else { u32::from(desc.depth_or_array_size).max(1) };
    let kind = match desc.dimension {
        TEXTURE_1D if layers > 1 => kind::TWO_ARRAY,
        TEXTURE_1D => kind::TWO,
        TEXTURE_2D if samples > 1 && layers > 1 => kind::TWO_MULTISAMPLE_ARRAY,
        TEXTURE_2D if samples > 1 => kind::TWO_MULTISAMPLE,
        TEXTURE_2D if layers > 1 => kind::TWO_ARRAY,
        TEXTURE_2D => kind::TWO,
        TEXTURE_3D => kind::THREE,
        _ => return None,
    };
    let target = desc.flags & (RENDER_TARGET | DEPTH_FLAG | UNORDERED) != 0 || more & 4 != 0;
    let upfront_write = if samples == 1 && (target || raw_format == mtl::RGB9E5_FLOAT) && format::shader_writable(format) { 2 } else { 0 };
    let mut usage = usage_for(desc) | more | upfront_write;
    if !format::shader_writable(format) {
        usage &= !2;
    }
    let usage = super::atomic_layers::kept(usage, raw_format, format, samples, layered(desc));
    Some(Described { format, samples, layers, kind, target, usage })
}

/// mac (`VICTORY_METAL_ALIAS_SHARE`): whether `t` was placed in the heap of
/// the render targets' pool for a placement of the pool the title has since
/// given back (`super::poolheap::stale`): not to be found for a resource of
/// the pool as it is now.
impl MetalTexture {
    /// mac (`VICTORY_METAL_FENCE_DEPS=check`, log only): whether it is placed
    /// in the heap of the render targets' pool, where another target may
    /// hold the same memory with a Metal texture of its own.
    pub(crate) fn in_pool(&self) -> bool {
        self.pool.is_some()
    }

    /// The room behind it in a heap of its own (`super::atomic_room`), if it has one.
    #[cfg(test)]
    pub(crate) fn room_apart(&self) -> Option<u64> {
        self.apart.as_ref().map(super::atomic_room::Apart::room)
    }

    /// mac (`VICTORY_METAL_R8_ATOMICS`): whether it is the title's R8Uint
    /// texture kept as R32Uint (`super::wide_r8`; none without the switch).
    pub(crate) fn wide_r8(&self) -> bool {
        super::wide_r8::is(self.format, self.console_format)
    }

    /// mac (`VICTORY_METAL_FENCE_DEPS=check`, log only): the title memory
    /// it is laid out in, start and end (to the farthest subresource's
    /// end); none without a layout.
    pub(crate) fn memory_range(&self) -> Option<(usize, usize)> {
        let end = self.spans.iter().map(|&(_, end)| end).max().filter(|&end| end != 0)?;
        (self.memory != 0).then(|| (self.memory, self.memory.saturating_add(end)))
    }
}

fn of_old_pool(t: &MetalTexture) -> bool {
    t.pool.as_ref().is_some_and(|p| super::poolheap::stale(p.1))
}

/// mac (`VICTORY_METAL_ALIAS_SHARE`): textures placed for an earlier
/// placement of the pool, out of [`TEXTURES`] and kept here while a heap
/// slot or anything else still holds them ([`evict_stale_pool`]), each with
/// the frame it left the table in.
static STALE: Mutex<Vec<(Arc<MetalTexture>, u64)>> = Mutex::new(Vec::new());

/// Takes the textures of an earlier placement of the pool out of the table
/// (one asked for again is made at its place in the new layout by
/// [`texture_of`]; one not asked for is of no use to any resource of the
/// pool as it is now, and held the old heap for good: neither [`forget_at`]
/// nor [`evict_unused`] lets a target go), and lets go of those that
/// nothing holds any more: no heap slot names one (`live_slots`), nothing
/// else has it (the list's is its only reference), and it left the table
/// at least as many frames ago as an unused texture is kept
/// (`super::evict_limits`). The same for one of them replaced earlier by a
/// texture with more usage ([`REMADE`]). A heap goes back to the system
/// with the last texture in it. From [`evict_unused`]'s pass; the table is
/// walked for the passes after the pool was reserved again (winmac walks it
/// at every pass; here a texture of an earlier placement enters the table
/// only by a `make` that began before the reservation).
fn evict_stale_pool(frame: u64, min_age: u64) {
    if !super::poolheap::share() {
        return;
    }
    // (placement walked for, passes of it still to walk)
    static WALK: Mutex<(u64, u32)> = Mutex::new((0, 0));
    const PASSES: u32 = 4;
    let walk = {
        let mut w = WALK.lock().unwrap_or_else(|e| e.into_inner());
        let now = super::poolheap::placements();
        if w.0 != now {
            *w = (now, PASSES);
        }
        let walk = w.1 != 0;
        w.1 = w.1.saturating_sub(1);
        walk
    };
    // Shard by shard, with no other lock held: [`STALE`] is taken after.
    let mut newly = Vec::new();
    if walk {
        for shard in &TEXTURES {
            let old: Vec<(MemoryKey, u64)> = {
                let map = shard.read().unwrap_or_else(|e| e.into_inner());
                map.as_ref().map(|m| m.iter().filter(|(_, t)| of_old_pool(t)).map(|(&k, _)| k).collect()).unwrap_or_default()
            };
            if old.is_empty() {
                continue;
            }
            let mut map = shard.write().unwrap_or_else(|e| e.into_inner());
            let Some(m) = map.as_mut() else { continue };
            for k in old {
                if m.get(&k).is_some_and(|t| of_old_pool(t))
                    && let Some(t) = m.remove(&k)
                {
                    t.left.store(true, Ordering::Release);
                    newly.push((t, frame));
                }
            }
        }
    }
    let unasked = newly.len();
    let mut gone: Vec<Arc<MetalTexture>> = {
        let mut stale = STALE.lock().unwrap_or_else(|e| e.into_inner());
        stale.extend(newly);
        let (go, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut *stale).into_iter().partition(|(t, since)| {
            Arc::strong_count(t) == 1 && t.live_slots.load(Ordering::Acquire) == 0 && frame.saturating_sub(*since) >= min_age
        });
        *stale = keep;
        go.into_iter().map(|(t, _)| t).collect()
    };
    if walk || !gone.is_empty() {
        let mut remade = REMADE.lock().unwrap_or_else(|e| e.into_inner());
        let (go, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut *remade)
            .into_iter()
            .partition(|t| of_old_pool(t) && Arc::strong_count(t) == 1 && t.live_slots.load(Ordering::Acquire) == 0);
        *remade = keep;
        gone.extend(go);
    }
    if unasked != 0 || !gone.is_empty() {
        super::poolheap::count(super::poolheap::STALE_GONE, gone.len() as u64);
        tracing::info!(
            unasked,
            gone = gone.len(),
            "metal render targets' pool: textures of a placement the title gave back: taken out of the table unasked, let go (VICTORY_METAL_ALIAS_SHARE)"
        );
    }
    // (Dropped with no lock held: each buries its handles.)
    drop(gone);
}

/// For `super::poolheap`'s line: the targets in the table, those at an
/// address of `ranges`, those placed in the pool's heap, and the textures
/// of an earlier placement still held.
pub(super) fn targets_in(ranges: &[(usize, usize)]) -> (usize, usize, usize, usize) {
    let (mut targets, mut inside, mut placed) = (0, 0, 0);
    for shard in &TEXTURES {
        let map = shard.read().unwrap_or_else(|e| e.into_inner());
        let Some(m) = map.as_ref() else { continue };
        for t in m.values().filter(|t| t.target) {
            targets += 1;
            inside += usize::from(ranges.iter().any(|&(s, e)| s <= t.memory && t.memory < e));
            placed += usize::from(t.pool.is_some());
        }
    }
    (targets, inside, placed, STALE.lock().unwrap_or_else(|e| e.into_inner()).len())
}

/// [`make`]; `card`: a mip handle's texture from that level ([`for_handle`]).
fn make_as(memory: usize, desc: &ResourceDesc, more: u64, key: Option<(MemoryKey, u64)>, card: Option<u32>) -> Option<MetalTexture> {
    let m = super::metal()?;
    let raw_format = pixel(desc);
    if raw_format == mtl::INVALID {
        return None;
    }
    let samples = desc.sample_count.max(1);
    // Apple GPUs do not allow `MTLTextureUsageShaderWrite` on RGB9E5Float,
    // so titles alias RGB9E5 textures as R32_UINT UAVs. Allocate single-sample
    // RGB9E5 textures as R32_UINT upfront so UAVs work without remaking the
    // backing texture; SRVs view them as RGB9E5Float.
    let format = if raw_format == mtl::RGB9E5_FLOAT && samples == 1 { mtl::R32_UINT } else { raw_format };
    let layers = if desc.dimension == TEXTURE_3D { 1 } else { u32::from(desc.depth_or_array_size).max(1) };
    // Apple's Metal Shader Converter lowers DXIL Texture1D / Texture1DArray to
    // texture2d / texture2d_array (matching D3DMetal), and Apple GPUs silently
    // return zeros when reading MTLTextureType1D / 1DArray through a 2D view.
    // Back 1D textures with 2D / 2DArray of height 1 (which also supports mips
    // > 1 and shader writes).
    let kind = match desc.dimension {
        TEXTURE_1D if layers > 1 => kind::TWO_ARRAY,
        TEXTURE_1D => kind::TWO,
        TEXTURE_2D if samples > 1 && layers > 1 => kind::TWO_MULTISAMPLE_ARRAY,
        TEXTURE_2D if samples > 1 => kind::TWO_MULTISAMPLE,
        TEXTURE_2D if layers > 1 => kind::TWO_ARRAY,
        TEXTURE_2D => kind::TWO,
        TEXTURE_3D => kind::THREE,
        _ => return None,
    };
    // Shader read, pixel-format views; render target; shader write.
    // Give single-sample render/UAV/RGB9E5 textures `MTLTextureUsageShaderWrite`
    // upfront so aliased UAVs never force a remake, while leaving depth/stencil
    // and read-only sampled textures without ShaderWrite so Apple Silicon keeps
    // lossless compression (and never requests invalid depth ShaderWrite).
    let target = desc.flags & (RENDER_TARGET | DEPTH_FLAG | UNORDERED) != 0 || more & 4 != 0;
    let upfront_write = if samples == 1
        && (target || raw_format == mtl::RGB9E5_FLOAT)
        && format::shader_writable(format)
    {
        2
    } else {
        0
    };
    let mut usage = usage_for(desc) | more | upfront_write;
    if !format::shader_writable(format) {
        usage &= !2;
    }
    usage = super::atomic_layers::kept(usage, raw_format, format, samples, layered(desc));
    let candidate = super::rt_usage::candidate(desc.flags, samples, raw_format, more);
    // mac (`VICTORY_METAL_RT_LAZY_UNORDERED`): one the title may write from a shader, of a shape it was never seen to.
    let unordered = card.is_none()
        && desc.dimension == TEXTURE_2D
        && usage & super::atomic_layers::ATOMIC == 0
        && super::rt_unordered::wanted(desc.flags, samples, layers, (desc.width as u32, desc.height.max(1), format), more);
    let lazy = key.filter(|_| candidate && lazy_on() || unordered).map(|key| Lazy { key, desc: *desc });
    if lazy.is_some() {
        usage &= !(2 | 0x10);
    }
    let layout =
        if target || card.is_some() { None } else { crate::resource::texture_layout(desc).map(|t| t.planes[0].layout.clone()) };
    let mips = crate::resource::mip_count(desc);
    let depth = if desc.dimension == TEXTURE_3D { u32::from(desc.depth_or_array_size) } else { 1 };
    let slices = if desc.dimension == TEXTURE_3D { 1 } else { layers };
    let spans = layout.as_ref().map(|l| subresource_spans(l, slices, mips)).unwrap_or_default();
    let est_bytes = spans
        .iter()
        .map(|&(_, e)| e as u64)
        .max()
        .unwrap_or_else(|| {
            desc.width
                .saturating_mul(u64::from(desc.height.max(1)))
                .saturating_mul(u64::from(depth))
                .saturating_mul(u64::from(layers))
                .saturating_mul(u64::from(samples))
                .saturating_mul(4)
        })
        .max(4096);
    let drop = match card {
        Some(first) => first.min(mips.saturating_sub(1)),
        None => mip_drop(memory, desc, kind, samples, more, target, mips, format, est_bytes),
    };
    let full_bytes = est_bytes;
    let est_bytes = est_bytes >> (2 * drop);
    let watched = match layout.as_ref() {
        Some(l) if drop > 0 && super::streaming::on(super::streaming::Switch::DetileFast) => {
            watched_span(memory, l.size as usize, &spans, slices, mips.min(l.mips.len() as u32), drop)
        }
        Some(l) => (memory, l.size as usize),
        None => (memory, 0),
    };
    let mut args = TextureArgs {
        kind,
        format,
        width: (desc.width >> drop).max(1),
        height: u64::from(desc.height.max(1) >> drop).max(1),
        // (A volume of a handle's starts at a lower level: as deep as that one.)
        depth: u64::from(if card.is_some() { (depth >> drop).max(1) } else { depth }),
        layers: u64::from(layers),
        levels: u64::from(mips - drop),
        samples: u64::from(samples),
        usage,
        // Private: the GPU's memory only; uploads come by blit.
        storage: 2,
        ..Default::default()
    };
    // mac (`VICTORY_METAL_ALIAS_SHARE`, off unless set): a target of the
    // title's pool of render targets is placed in the pool's heap, over the
    // targets the title has share its pages (`super::poolheap`). Only one
    // that goes into the table (`key`): a texture promoted from another
    // (`promote_in`) takes that one's texels, which a place over it would
    // not keep.
    let placed = if target && drop == 0 && card.is_none() && key.is_some() { super::poolheap::place(memory, &args) } else { None };
    let placed = placed.and_then(|(heap, offset, placement)| match m.placed_texture(heap.handle(), offset, &args) {
        Some((made, size)) => {
            super::ledger::texture_made(made.handle, size);
            Some((made, (heap, placement)))
        }
        None => {
            super::poolheap::refused();
            None
        }
    });
    // mac (`VICTORY_METAL_R8_ATOMICS`, off unless set; `super::wide_r8`): an
    // R8Uint texture programs write is R32Uint, outside the pool only.
    let mut format = format;
    if placed.is_none() && card.is_none() && super::wide_r8::wanted(desc) {
        format = mtl::R32_UINT;
        args.format = format;
    }
    let (made, pool, apart) = match placed {
        Some((made, pool)) => (made, Some(pool), None),
        // mac (`VICTORY_METAL_ATOMIC_ROOM`, off unless set): with room behind it, if it needs any.
        None => match super::atomic_room::texture(m, args) {
            Some((made, apart)) => (made, None, apart),
            // mac (`VICTORY_METAL_ATOMIC_LAYERS`): refused with atomics: without, as before.
            None if usage & super::atomic_layers::ATOMIC != 0 => {
                usage &= !super::atomic_layers::ATOMIC;
                args.usage = usage;
                let (made, apart) = super::atomic_room::texture(m, args)?;
                super::atomic_layers::refused(format, [desc.width as u32, desc.height.max(1), depth.max(layers), mips]);
                (made, None, apart)
            }
            None => return None,
        },
    };
    if desc.flags & UNORDERED != 0 {
        let shape = [desc.width as u32, desc.height.max(1), depth.max(layers), mips];
        super::atomic_layers::made(crate::resource::pc_format(desc.format), desc.dimension == TEXTURE_3D, shape, usage, pool.is_some());
    }
    if super::wide_r8::is(format, desc.format) {
        super::wide_r8::made(desc);
    }
    super::ledger::texture_kind(
        made.handle,
        if card.is_some() {
            super::ledger::TexKind::MipHandle
        } else if target {
            super::ledger::TexKind::Target
        } else {
            super::ledger::TexKind::Title
        },
    );
    if lazy.is_some() && unordered {
        super::rt_unordered::made((desc.width as u32, desc.height.max(1), format));
    } else if lazy.is_some() {
        let width = (desc.width >> drop).max(1) as u32;
        super::rt_usage::note_lazy(super::rt_usage::bytes_of(width, desc.height.max(1), layers, format));
    }
    let census = if candidate && super::rt_usage::on() {
        let width = (desc.width >> drop).max(1) as u32;
        super::rt_usage::note_made(made.handle, width, desc.height.max(1), layers, format);
        super::rt_usage::CANDIDATE
    } else {
        0
    };
    // mac (`VICTORY_METAL_FOLLOW_MIPS=1`): one the title alone writes, whose
    // levels lie at known places in its memory.
    let follow = (super::follow_mips::on() && !target && card.is_none() && usage & 2 == 0 && mips > 1 && !spans.is_empty())
        .then(super::follow_mips::Follow::new);
    Some(MetalTexture {
        handle: made.handle,
        resource_id: made.resource_id,
        format,
        console_format: desc.format,
        kind,
        width: desc.width as u32,
        height: desc.height.max(1),
        depth_or_layers: if desc.dimension == TEXTURE_3D { depth } else { layers },
        mips,
        samples,
        target,
        gpu_written: AtomicBool::new(target),
        usage,
        memory,
        layout,
        spans,
        watched,
        state: Mutex::new(RefreshState::default()),
        tracked: Mutex::new(None),
        tracked_state: AtomicU8::new(0),
        tracked_bit: AtomicU32::new(u32::MAX),
        tried: AtomicBool::new(false),
        min_viewed_mip: AtomicU8::new(u8::MAX),
        needs_mip_upload: AtomicBool::new(false),
        rewrites: AtomicU64::new(0),
        checked: AtomicU64::new(u64::MAX),
        sum: AtomicU64::new(0),
        uploading: AtomicBool::new(false),
        listed: AtomicBool::new(false),
        queued_untried: AtomicBool::new(false),
        live_slots: AtomicUsize::new(0),
        viewed: super::viewed_mips::Viewed::new(),
        follow,
        last_used: AtomicU64::new(crate::frame::current()),
        est_bytes,
        full_bytes,
        views: RwLock::new(HashMap::new()),
        drop,
        twin: OnceLock::new(),
        written: AtomicU64::new(u64::MAX),
        depth_use: AtomicU64::new(0),
        census: AtomicU8::new(census),
        lazy,
        successor: OnceLock::new(),
        left: AtomicBool::new(false),
        card: card.is_some(),
        pool,
        apart,
    })
}

/// How many of the finest mip levels a new texture leaves out: 0 unless
/// `VICTORY_METAL_TEX_MIP_DROP=<n>` is set (or `VICTORY_MIPS_ON_CARD` was asked
/// for and not applied, `crate::mips::left_out`) and the texture is a plain sampled
/// 2D one of at least 1024 texels with at least 4 levels left after the drop.
/// Each level dropped takes 3/4 of its memory. mac
/// (`VICTORY_METAL_TEX_MIP_KEEP_SCREEN=1`, `super::mip_keep`): 0 too for one
/// of a size or a Metal `pixel_format` that is the screen's art rather than the
/// world's, or with its whole chain of `mips` down to 1x1 (rule D), or among
/// the first MiB made while the loading screen shows (rule E); and with the census on, each texture it would cut is counted
/// (`bytes`: with every level).
#[allow(clippy::too_many_arguments)]
fn mip_drop(memory: usize, desc: &ResourceDesc, kind: u64, samples: u32, more: u64, target: bool, mips: u32, pixel_format: u64, bytes: u64) -> u32 {
    use super::mip_keep::{self, Fate};
    let n = crate::mips::left_out();
    #[cfg(test)]
    let n = n.max(TEST_DROP.with(|c| c.get()));
    if n == 0 || target || more != 0 || samples != 1 || !matches!(kind, kind::TWO | kind::TWO_ARRAY) {
        return 0;
    }
    if desc.width.max(u64::from(desc.height)) < 1024 {
        return 0;
    }
    let would = n.min(mips.saturating_sub(4));
    if would == 0 {
        return 0;
    }
    // Rule E counts every texture it would cut made in the loading phase, whatever becomes of it.
    let first = mip_keep::keep_screen() && mip_keep::first(bytes);
    let fate = if KEEP_MIPS.lock().unwrap_or_else(|e| e.into_inner()).contains(&memory) {
        Fate::Copied
    } else if let Some(keep) = mip_keep::keep_screen().then(|| mip_keep::screen_rule(desc.width, desc.height, format::compressed(pixel_format), mips)).flatten() {
        Fate::Kept(keep)
    } else if first {
        Fate::Kept(mip_keep::Keep::First)
    } else {
        Fate::Cut
    };
    let drop = if fate == Fate::Cut { would } else { 0 };
    if mip_keep::census() {
        mip_keep::note(mip_keep::Made {
            memory,
            width: desc.width,
            height: desc.height,
            format: crate::resource::pc_format(desc.format),
            mips,
            drop,
            would,
            bytes,
            fate,
            how: mip_keep::how(),
        });
    }
    drop
}

/// Memory whose texture a GPU copy named a level of that `MIP_DROP` left out
/// (water and other textures the title copies between): made again with
/// every level.
static KEEP_MIPS: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

/// Called when a copy names a level `t` leaves out: `t`'s memory keeps all its
/// levels from now on, and `t` is dropped so the next use makes it whole.
pub(crate) fn keep_all_mips(t: &MetalTexture) {
    let fresh = KEEP_MIPS.lock().unwrap_or_else(|e| e.into_inner()).insert(t.memory);
    if fresh {
        tracing::info!(memory = format_args!("{:#x}", t.memory), width = t.width, height = t.height, drop = t.drop, "metal: texture made again with every mip level (a copy named a left-out level)");
        forget_at(t.memory as u64);
    }
}

/// `t` for a write of ours through shaders (a render target cleared in
/// rectangles, by compute): its promoted texture if it was made without
/// shader write (`VICTORY_METAL_RT_LAZY_USAGE`), else itself.
pub(crate) fn with_shader_write(t: Arc<MetalTexture>) -> Arc<MetalTexture> {
    if t.lazy.is_none() {
        return t;
    }
    if super::rt_usage::on() {
        super::rt_usage::note_need(t.handle, &t.census, super::rt_usage::Need::Uav);
    }
    promote(&t, super::rt_usage::Need::Uav).unwrap_or(t)
}

/// Marks `t` as GPU-written when an unordered-access view is created for
/// it (or it is cleared as one); promotes it if it was made without shader
/// write (its views and handles are the promoted texture's then).
pub(crate) fn note_unordered(t: &MetalTexture) {
    t.gpu_written.store(true, Ordering::Relaxed);
    if super::rt_usage::on() {
        super::rt_usage::note_need(t.handle, &t.census, super::rt_usage::Need::Uav);
    }
    if t.lazy.is_some() {
        promote(t, super::rt_usage::Need::Uav);
    }
}

/// Marks `t` as GPU-written when a render pass targets it.
pub(crate) fn note_target(t: &MetalTexture) {
    t.gpu_written.store(true, Ordering::Relaxed);
}

/// Standard pooled staging chunk size (8 MiB) and maximum chunks retained
/// in the free pool (256 MiB across parallel detile workers). Chunks are
/// suballocated from Metal's shared `buf_heaps` (`make_buffer`), avoiding
/// per-upload `VirtualAlloc` / `newBufferWithBytesNoCopy` / residency-set churn.
const CHUNK_BYTES: usize = 8 << 20;
const MAX_POOLED_CHUNKS: usize = 32;

struct RawChunk {
    at: *mut u8,
    len: usize,
    handle: Handle,
    /// True if `at` came from `VirtualAlloc` (must be freed on drop); false
    /// when backed by `m.make_buffer` (owned by the Metal buffer).
    virtual_alloc: bool,
}

// SAFETY: plain memory of ours and a retained Metal buffer.
unsafe impl Send for RawChunk {}
// SAFETY: as above.
unsafe impl Sync for RawChunk {}

static FREE_CHUNKS: Mutex<Vec<RawChunk>> = Mutex::new(Vec::new());
/// [`stage`]'s chunks: late entries take a few KiB a submission, and an
/// 8 MiB chunk each would empty the pool into new buffers.
const SMALL_CHUNK_BYTES: usize = 64 << 10;
const MAX_POOLED_SMALL: usize = 256;
static FREE_SMALL: Mutex<Vec<RawChunk>> = Mutex::new(Vec::new());

/// The free pool chunks of `len` bytes return to, and its size limit.
fn pool(len: usize) -> Option<(&'static Mutex<Vec<RawChunk>>, usize)> {
    match len {
        CHUNK_BYTES => Some((&FREE_CHUNKS, MAX_POOLED_CHUNKS)),
        SMALL_CHUNK_BYTES => Some((&FREE_SMALL, MAX_POOLED_SMALL)),
        _ => None,
    }
}

struct StagingChunk {
    raw: Option<RawChunk>,
}

impl StagingChunk {
    fn acquire(min_bytes: usize) -> Option<Self> {
        Self::sized(if min_bytes <= CHUNK_BYTES { CHUNK_BYTES } else { min_bytes.next_multiple_of(1 << 16) })
    }

    fn sized(size: usize) -> Option<Self> {
        if let Some((free, _)) = pool(size)
            && let Some(raw) = free.lock().unwrap_or_else(|e| e.into_inner()).pop()
        {
            return Some(Self { raw: Some(raw) });
        }
        let m = super::metal()?;
        if let Some(b) = m.new_buffer_from(size, super::buffer_sources::Source::Staging) {
            return Some(Self {
                raw: Some(RawChunk { at: b.cpu as *mut u8, len: size, handle: b.handle, virtual_alloc: false }),
            });
        }
        // SAFETY: fallback allocation of ours.
        let at = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) }.cast::<u8>();
        if at.is_null() {
            return None;
        }
        let Some(w) = m.wrap(at, size) else {
            // SAFETY: ours, unused.
            unsafe { VirtualFree(at.cast(), 0, MEM_RELEASE) };
            return None;
        };
        Some(Self { raw: Some(RawChunk { at, len: size, handle: w.handle, virtual_alloc: true }) })
    }

    fn raw(&self) -> &RawChunk {
        self.raw.as_ref().expect("live staging chunk")
    }
}

impl Drop for StagingChunk {
    fn drop(&mut self) {
        let Some(raw) = self.raw.take() else { return };
        if let Some((free, max)) = pool(raw.len) {
            let mut pool = free.lock().unwrap_or_else(|e| e.into_inner());
            if pool.len() < max {
                pool.push(raw);
                return;
            }
        }
        if let Some(m) = super::metal() {
            m.release(raw.handle);
        }
        if raw.virtual_alloc {
            // SAFETY: ours, no longer read by the GPU.
            unsafe { VirtualFree(raw.at.cast(), 0, MEM_RELEASE) };
        }
    }
}

#[derive(Default)]
struct StagingBatch {
    done: Vec<StagingChunk>,
    current: Option<(StagingChunk, usize)>,
}

impl StagingBatch {
    fn alloc(&mut self, bytes: usize) -> Option<(Handle, u64, *mut u8, usize)> {
        let aligned = bytes.next_multiple_of(256).max(256);
        let need_new = match &self.current {
            Some((chunk, used)) => used.checked_add(aligned).is_none_or(|end| end > chunk.raw().len),
            None => true,
        };
        if need_new {
            if let Some((old, _)) = self.current.take() {
                self.done.push(old);
            }
            let chunk = StagingChunk::acquire(aligned)?;
            self.current = Some((chunk, 0));
        }
        let (chunk, used) = self.current.as_mut()?;
        let offset = *used;
        *used += aligned;
        let raw = chunk.raw();
        // SAFETY: `offset + bytes <= offset + aligned <= raw.len`.
        let ptr = unsafe { raw.at.add(offset) };
        Some((raw.handle, offset as u64, ptr, offset))
    }

    fn rewind(&mut self, prev_used: usize) {
        if let Some((_, used)) = self.current.as_mut() {
            *used = prev_used;
        }
    }

    fn finish(mut self) -> Option<Staging> {
        if let Some((chunk, used)) = self.current.take() {
            if used > 0 {
                self.done.push(chunk);
            }
        }
        (!self.done.is_empty()).then_some(Staging { _late: None, _chunks: self.done })
    }
}

/// Staging memory of ours holding detiled texels, wrapped for the GPU;
/// returned to the pool (or freed) when dropped, which must come after the
/// GPU copied from it.
pub(crate) struct Staging {
    /// Late entries the GPU writes from it (`crate::descriptor::metal::take_late`).
    /// Before the chunks, so dropped first: until then a late entry's copy in
    /// them may be written again (`crate::descriptor::metal::repoint`).
    _late: Option<crate::descriptor::metal::Published>,
    _chunks: Vec<StagingChunk>,
}

// SAFETY: plain memory of ours and retained Metal buffers.
unsafe impl Send for Staging {}
// SAFETY: as above.
unsafe impl Sync for Staging {}

/// `bytes` of staging memory for the GPU to read from: the buffer (from its
/// start), where the CPU writes it, and what keeps it.
pub(crate) fn stage(bytes: usize) -> Option<(Handle, *mut u8, Staging)> {
    let chunk = StagingChunk::sized(bytes.max(1).next_multiple_of(SMALL_CHUNK_BYTES))?;
    let raw = chunk.raw();
    let (handle, at) = (raw.handle, raw.at);
    Some((handle, at, Staging { _late: None, _chunks: vec![chunk] }))
}

impl Staging {
    /// Keeps `late` until the GPU ran what reads this memory.
    pub(crate) fn keep(&mut self, late: crate::descriptor::metal::Published) {
        self._late = Some(late);
    }
}

/// The threads' [`TILED`] together, for `VICTORY_MEMORY_COUNT`'s line.
static TILED_HELD: Arrays = Arrays::new();

/// (bytes of the threads' [`TILED`], those threads, the longest texture asked for.)
pub(super) fn tiled_memory() -> (usize, usize, usize) {
    TILED_HELD.now()
}

/// This thread's [`TILED`], taken for a texture; [`tiled_back`] gives it back.
fn tiled_taken() -> Vec<u8> {
    TILED.with(|buf| std::mem::take(&mut buf.borrow_mut().array))
}

/// `tiled` is given back; the thread keeps the larger of it and what it has.
fn tiled_back(tiled: Vec<u8>) {
    TILED.with(|buf| {
        let mut slot = buf.borrow_mut();
        if tiled.capacity() > slot.array.capacity() {
            slot.array = tiled;
        }
        slot.count();
    });
}

thread_local! {
    /// Reusable tiled-read scratch buffer to avoid allocating/zeroing per texture.
    static TILED: RefCell<Counted<u8>> = const { RefCell::new(Counted::new(&TILED_HELD)) };
    /// mac (`VICTORY_METAL_DIRECT_READ=1`, from macbox-gdk 60c3ac4): one page,
    /// for a written page's copy through the kernel when it is hashed again,
    /// so that a look that finds nothing changed does not grow [`TILED`] to
    /// its texture's size.
    static PAGE_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// A look's reads of title memory, counted for the frame line's "metal
/// streaming split" when dropped: those made in place
/// (`VICTORY_METAL_DIRECT_READ=1`) and those through the kernel, with their
/// bytes.
#[derive(Default)]
struct Reads {
    direct: (u64, u64),
    kernel: (u64, u64),
}

impl Drop for Reads {
    fn drop(&mut self) {
        use super::streaming::{C, add};
        if self.direct.0 != 0 {
            add(C::DirectReads, self.direct.0);
            add(C::DirectBytes, self.direct.1);
        }
        if self.kernel.0 != 0 {
            add(C::KernelReads, self.kernel.0);
            add(C::KernelBytes, self.kernel.1);
        }
    }
}

/// Whether one of `wraps` (byte runs in order, apart: `crate::metal::memory::
/// wrapped_spans_batch`) holds all of `[lo, hi)`.
fn covered(wraps: &[(usize, usize)], lo: usize, hi: usize) -> bool {
    let k = wraps.partition_point(|&(start, _)| start <= lo);
    lo < hi && k > 0 && hi <= wraps[k - 1].1
}

/// Copies the `len` bytes of title memory at `src` to `dst`.
///
/// mac (`VICTORY_METAL_DIRECT_READ=1`, from macbox-gdk 60c3ac4): `direct`
/// are the wraps over the texture's memory, for a texture inside a
/// direct-mapped Metal physical reservation and a caller inside
/// `crate::watch::with_metal_physical_read`. Bytes one of them holds all of
/// are copied as our own. Everything else (no `direct`, memory outside every
/// wrap, a run that leaves its wrap) is read through the kernel as before
/// (`crate::host::copy_mapped`), which gives zeros for what is not mapped
/// where a read of our own would fault.
fn copy_title_bytes(dst: *mut u8, src: usize, len: usize, direct: Option<&[(usize, usize)]>, reads: &mut Reads) {
    if len == 0 {
        return;
    }
    if direct.is_some_and(|wraps| covered(wraps, src, src + len)) {
        reads.direct = (reads.direct.0 + 1, reads.direct.1 + len as u64);
        // SAFETY: inside a reservation that is committed and readable until it
        // is released, which waits for this read (`with_metal_physical_read`);
        // the caller vouches for `dst`. The title may write the bytes
        // meanwhile, as during a copy through the kernel: the page is then
        // marked written again, and the next look takes it.
        unsafe { std::ptr::copy_nonoverlapping(src as *const u8, dst, len) };
    } else {
        reads.kernel = (reads.kernel.0 + 1, reads.kernel.1 + len as u64);
        crate::host::copy_mapped(dst, src as *const u8, len, false);
    }
}

/// [`page_hash_again`] of the `len` bytes of a page of title memory at `at`
/// (`len` a page at most), for a look with `VICTORY_METAL_DIRECT_READ=1`:
/// hashed where they are if one of `wraps` holds them all (as
/// [`copy_title_bytes`] copies them), else from a copy through the kernel
/// into this thread's page.
fn hash_title_page(at: usize, len: usize, wraps: &[(usize, usize)], previous: u64, fast: bool, hits: &mut u64, reads: &mut Reads) -> u64 {
    if covered(wraps, at, at + len) {
        reads.direct = (reads.direct.0 + 1, reads.direct.1 + len as u64);
        // SAFETY: as in `copy_title_bytes`: readable until the reservation is
        // released, which waits for this. If the title writes the page
        // meanwhile the hash is of bytes in between, and the page is marked
        // written again.
        let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
        return page_hash_again(bytes, previous, fast, hits);
    }
    reads.kernel = (reads.kernel.0 + 1, reads.kernel.1 + len as u64);
    PAGE_SCRATCH.with(|page| {
        let mut page = page.borrow_mut();
        if page.len() < len {
            page.resize(len, 0);
        }
        crate::host::copy_mapped(page.as_mut_ptr(), at as *const u8, len, false);
        page_hash_again(&page[..len], previous, fast, hits)
    })
}

/// Per subresource of `layout` (`mips` per array slice; 3D textures have 1
/// slice), the byte span `[from, to)` in tiled memory rounded out to tile
/// alignment.
fn subresource_spans(layout: &victory_formats::texture::Layout, slices: u32, mips: u32) -> Vec<(usize, usize)> {
    use victory_formats::texture::Dimension;
    let d = &layout.desc;
    let block = layout.alignment.max(256);
    let count = slices.saturating_mul(mips);
    (0..count)
        .map(|i| {
            let (slice, mip) = (i / mips, i % mips);
            let m = layout.mips.get(mip as usize)?;
            let (z0, z1) = if d.dimension == Dimension::Tex3d { (0, m.depth.max(1) - 1) } else { (slice, slice) };
            let first = layout.offset(mip, 0, 0, z0).ok()?;
            let last = layout.offset(mip, m.width.max(1) - 1, m.height.max(1) - 1, z1).ok()? + u64::from(d.element_bytes);
            let (from, to) = (first / block * block, last.div_ceil(block) * block);
            Some((from as usize, (to.min(layout.size)) as usize))
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

/// Fast content hash of a subresource's tiled bytes: `1` if every byte is 0,
/// else `(hash | 2)` (never 0 or 1).
fn hash_bytes(bytes: &[u8]) -> u64 {
    if hash_mix() { hash_bytes_as::<true>(bytes) } else { hash_bytes_as::<false>(bytes) }
}

/// mac: `VICTORY_METAL_HASH_MIX=1` (off by default): [`hash_bytes`] turns the bytes of a lane round after each of its
/// words. Without it a change of a word's highest byte alone (the alpha of every other RGBA8 texel) stays in the lane's
/// highest byte, since a product carries upwards only, and the next such change in the lane can undo it: the highest bit
/// of two words 32 bytes apart always does. The memory then passes for unchanged and the picture stays the old one.
/// Read once: a hash is compared with one made before.
///
/// From Florida v0.10.2 (crates/fds-gpu/src/metal/texture.rs, `hash_bytes`, GPL-3.0-or-later); theirs has eight lanes,
/// ours keeps its four, and the tail's words as well.
#[inline]
fn hash_mix() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_HASH_MIX");
        if on {
            tracing::info!("VICTORY_METAL_HASH_MIX=1: the hashes that tell a texture's changed memory see changes of high bytes alone");
        }
        on
    })
}

/// A lane of [`hash_bytes`] after the word `w`; `MIX`: [`hash_mix`].
#[inline]
fn hash_step<const MIX: bool>(h: u64, w: u64) -> u64 {
    let h = (h ^ w).wrapping_mul(0x0100_0000_01b3);
    if MIX { h.swap_bytes() } else { h }
}

fn hash_bytes_as<const MIX: bool>(bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut h0 = 0xcbf2_9ce4_8422_2325u64;
    let mut h1 = 0xaf63_dc4c_8601_ec8cu64;
    let mut h2 = 0x9e37_79b9_7f4a_7c15u64;
    let mut h3 = 0x517c_c1b7_2722_0a95u64;
    let mut nz = 0u64;
    let mut blocks = bytes.chunks_exact(32);
    for b in &mut blocks {
        let w0 = u64::from_le_bytes(b[0..8].try_into().unwrap());
        let w1 = u64::from_le_bytes(b[8..16].try_into().unwrap());
        let w2 = u64::from_le_bytes(b[16..24].try_into().unwrap());
        let w3 = u64::from_le_bytes(b[24..32].try_into().unwrap());
        nz |= w0 | w1 | w2 | w3;
        h0 = hash_step::<MIX>(h0, w0);
        h1 = hash_step::<MIX>(h1, w1);
        h2 = hash_step::<MIX>(h2, w2);
        h3 = hash_step::<MIX>(h3, w3);
    }
    let mut h = ((h0 ^ h1.rotate_left(17)).wrapping_mul(PRIME) ^ h2.rotate_left(31)).wrapping_mul(PRIME) ^ h3.rotate_left(47);
    let mut tail = blocks.remainder().chunks_exact(8);
    for c in &mut tail {
        let w = u64::from_le_bytes(c.try_into().unwrap());
        nz |= w;
        h = hash_step::<MIX>(h, w);
    }
    for &b in tail.remainder() {
        nz |= u64::from(b);
        h = hash_step::<MIX>(h, u64::from(b));
    }
    if nz == 0 { 1 } else { h | 4 }
}

/// [`hash_bytes`]' four lanes over whole 32-byte blocks.
#[derive(Clone, Copy)]
struct HashLanes<const MIX: bool> {
    h: [u64; 4],
    nz: u64,
}

impl<const MIX: bool> HashLanes<MIX> {
    const PRIME: u64 = 0x0100_0000_01b3;
    const NEW: Self =
        Self { h: [0xcbf2_9ce4_8422_2325, 0xaf63_dc4c_8601_ec8c, 0x9e37_79b9_7f4a_7c15, 0x517c_c1b7_2722_0a95], nz: 0 };

    #[inline]
    fn block(&mut self, w: [u64; 4]) {
        self.nz |= w[0] | w[1] | w[2] | w[3];
        for (h, w) in self.h.iter_mut().zip(w) {
            *h = hash_step::<MIX>(*h, w);
        }
    }

    /// The lanes as one word, before any bytes past the last whole block.
    #[inline]
    fn folded(&self) -> u64 {
        let [h0, h1, h2, h3] = self.h;
        ((h0 ^ h1.rotate_left(17)).wrapping_mul(Self::PRIME) ^ h2.rotate_left(31)).wrapping_mul(Self::PRIME) ^ h3.rotate_left(47)
    }
}

#[inline]
fn hash_words(b: &[u8; 32]) -> [u64; 4] {
    std::array::from_fn(|i| u64::from_le_bytes(b[8 * i..8 * i + 8].try_into().unwrap()))
}

/// mac (from macbox-gdk 960466e; `VICTORY_METAL_HASH_ONE_PASS=1`, off by
/// default, `super::streaming`): [`hash_bytes`] of a subresource's bytes
/// `sub`, and in the same pass over them [`hash_bytes`] of each of `pages`
/// (a page's index and its bytes' range in `sub`; ascending, apart, each
/// range a multiple of 32 bytes from `sub`'s start), added to `out` with the
/// index. The same values as a call per range gives, without reading the
/// subresource twice; ranges that do not fit the blocks are hashed apart.
fn hash_sub_and_pages(sub: &[u8], pages: &[(usize, usize, usize)], out: &mut Vec<(usize, u64)>) -> u64 {
    if hash_mix() { hash_sub_and_pages_as::<true>(sub, pages, out) } else { hash_sub_and_pages_as::<false>(sub, pages, out) }
}

fn hash_sub_and_pages_as<const MIX: bool>(sub: &[u8], pages: &[(usize, usize, usize)], out: &mut Vec<(usize, u64)>) -> u64 {
    let fits = pages.iter().all(|&(_, lo, hi)| lo % 32 == 0 && hi % 32 == 0 && lo <= hi && hi <= sub.len())
        && pages.windows(2).all(|w| w[0].2 <= w[1].1);
    if !fits {
        let whole = hash_bytes_as::<MIX>(sub);
        out.extend(pages.iter().map(|&(index, lo, hi)| (index, if whole == 1 { 1 } else { hash_bytes_as::<MIX>(&sub[lo..hi]) })));
        return whole;
    }
    let mut whole = HashLanes::<MIX>::NEW;
    let mut at = 0;
    for &(index, lo, hi) in pages {
        for b in sub[at..lo].as_chunks::<32>().0 {
            whole.block(hash_words(b));
        }
        let mut page = HashLanes::<MIX>::NEW;
        for b in sub[lo..hi].as_chunks::<32>().0 {
            let w = hash_words(b);
            whole.block(w);
            page.block(w);
        }
        out.push((index, if page.nz == 0 { 1 } else { page.folded() | 4 }));
        at = hi;
    }
    let (blocks, rest) = sub[at..].as_chunks::<32>();
    for b in blocks {
        whole.block(hash_words(b));
    }
    let (mut h, mut nz) = (whole.folded(), whole.nz);
    let (words, bytes) = rest.as_chunks::<8>();
    for &c in words {
        let w = u64::from_le_bytes(c);
        nz |= w;
        h = hash_step::<MIX>(h, w);
    }
    for &b in bytes {
        nz |= u64::from(b);
        h = hash_step::<MIX>(h, u64::from(b));
    }
    if nz == 0 { 1 } else { h | 4 }
}

/// [`hash_bytes`] of a page's bytes looked at again, `previous` its hash at
/// the look before. mac (`fast`: `VICTORY_METAL_DETILE_FAST=1`, from
/// macbox-gdk 5fc4f60): a page that was all zeros is compared with zeros
/// first, and one that still is is not hashed (counted in `hits`). The
/// value is [`hash_bytes`]' either way.
#[inline]
fn page_hash_again(bytes: &[u8], previous: u64, fast: bool, hits: &mut u64) -> u64 {
    static ZERO: [u8; crate::watch::PAGE] = [0; crate::watch::PAGE];
    if fast && previous == 1 && ZERO.get(..bytes.len()) == Some(bytes) {
        *hits += 1;
        return 1;
    }
    hash_bytes(bytes)
}

/// The memory a look asks the write watch about, start and length, for a
/// texture at `memory` of `full_len` bytes that leaves out its `drop` finest
/// levels (`VICTORY_METAL_TEX_MIP_DROP`), with `VICTORY_METAL_DETILE_FAST=1`
/// (from macbox-gdk f69e6ff, `tracked_span`): from the first byte to the last
/// of the levels it has (`drop..mips`, in every slice; `spans` by
/// `slice * mips + mip`). Nothing is uploaded from the levels left out, so
/// their pages are not guarded and the title's writes to them cost no fault
/// and no look. All of the memory with nothing left out, or where the spans
/// do not say.
fn watched_span(memory: usize, full_len: usize, spans: &[(usize, usize)], slices: u32, mips: u32, drop: u32) -> (usize, usize) {
    if full_len == 0 || mips == 0 || slices == 0 {
        return (memory, 0);
    }
    if drop == 0 || spans.is_empty() {
        return (memory, full_len);
    }
    let (mut lo, mut hi) = (usize::MAX, 0usize);
    for sub in 0..slices.saturating_mul(mips) as usize {
        if sub as u32 % mips >= drop
            && let Some(&(a, b)) = spans.get(sub)
            && a < b
        {
            lo = lo.min(a);
            hi = hi.max(b);
        }
    }
    if lo < hi && hi <= full_len { (memory + lo, hi - lo) } else { (memory, full_len) }
}

/// What a texture's second phase weighs when a look's work is shared out
/// among its threads (largest first, each to the thread with the least so
/// far): its texels, or with `by_bytes` (`VICTORY_METAL_DETILE_FAST=1`, from
/// macbox-gdk 68188b2) the bytes it has to read: the pages the title wrote
/// for a texture uploaded before, all of it for a first upload or memory
/// with no write watch. A large texture with one page written weighed as
/// much as one streamed in whole, and the others piled up beside it.
fn detile_weight(dw: &DirtyWork, by_bytes: bool) -> u64 {
    if !by_bytes {
        return u64::from(dw.tex.width.max(1)) * u64::from(dw.tex.height.max(1)) * u64::from(dw.tex.depth_or_layers.max(1));
    }
    if dw.tried && dw.tracked {
        dw.copy.iter().map(|&(a, b)| b.saturating_sub(a) as u64).sum::<u64>().max(4096)
    } else {
        dw.tex.est_bytes.max(4096)
    }
}

fn all_pages_unmapped(unmapped: &BTreeSet<usize>, a0: usize, b0: usize) -> bool {
    if a0 >= b0 {
        return true;
    }
    if unmapped.is_empty() {
        return false;
    }
    let page = crate::watch::PAGE;
    (a0 / page..b0.div_ceil(page)).all(|p| unmapped.contains(&p))
}

fn read_span(dst: &mut [u8], start: usize, a: usize, b: usize, unmapped: &BTreeSet<usize>, direct: Option<&[(usize, usize)]>, reads: &mut Reads) {
    if a >= b {
        return;
    }
    let page = crate::watch::PAGE;
    let (a0, b0) = (start + a, start + b);
    if unmapped.is_empty() || unmapped.range(a0 / page..b0.div_ceil(page)).next().is_none() {
        copy_title_bytes(dst[a..b].as_mut_ptr(), a0, b - a, direct, reads);
        return;
    }
    let mut cursor = a0;
    while cursor < b0 {
        if unmapped.contains(&(cursor / page)) {
            let end = ((cursor / page) + 1).saturating_mul(page).min(b0);
            dst[cursor - start..end - start].fill(0);
            cursor = end;
        } else {
            let mut end = ((cursor / page) + 1).saturating_mul(page).min(b0);
            while end < b0 && !unmapped.contains(&(end / page)) {
                end = ((end / page) + 1).saturating_mul(page).min(b0);
            }
            copy_title_bytes(dst[cursor - start..end - start].as_mut_ptr(), cursor, end - cursor, direct, reads);
            cursor = end;
        }
    }
}

/// A checksum of `len` bytes at `at`: a word every 256 bytes of a kernel
/// copy of them (the title may unmap the memory meanwhile; the copy fails
/// instead of faulting; reading word by word through the kernel cost tens
/// of ms per texture); 1 for memory not all there. Only for memory the
/// write watch does not track.
fn sampled_sum(at: usize, len: usize) -> u64 {
    TILED.with(|buf| {
        let mut buf = buf.borrow_mut();
        TILED_HELD.asked(len);
        if buf.array.len() < len {
            buf.array.resize(len, 0);
            buf.count();
        }
        let slice = &mut buf.array[..len];
        if !crate::host::read_into(at as *const u8, slice) {
            return 1;
        }
        let mut sum = 0x9e37_79b9_7f4a_7c15u64;
        for offset in (0..len.saturating_sub(8)).step_by(256) {
            let word = u64::from_le_bytes(slice[offset..offset + 8].try_into().unwrap());
            sum = (sum ^ word).wrapping_mul(0x100_0000_01b3).rotate_left(5);
        }
        sum | 1
    })
}

/// The arguments of `texture`'s view at `key` (levels and slices as ours).
fn view_args(texture: Handle, key: ViewKey) -> ViewArgs {
    let (format, kind, level, levels, slice, slices, swizzle) = key;
    ViewArgs {
        texture,
        format,
        kind,
        level: u64::from(level),
        levels: u64::from(levels),
        slice: u64::from(slice),
        slices: u64::from(slices),
        swizzle,
        ..Default::default()
    }
}

/// mac (`VICTORY_METAL_RT_LAZY_USAGE`): held for writing while a texture
/// is promoted, for reading by every submission (`super::Metal::submit`),
/// so that a submission either comes before a promotion, or after it with
/// its slots rewritten ([`repoint_promoted`]).
pub(crate) static PROMOTING: RwLock<()> = RwLock::new(());

/// Promotions whose slots are still to be rewritten: the serial of each
/// one's copy and its texture ids, old and new (its own and its views').
static REPOINTS: Mutex<Vec<(u64, Vec<[u64; 2]>)>> = Mutex::new(Vec::new());
static REPOINTS_WAITING: AtomicUsize = AtomicUsize::new(0);

/// Whether promotions wait for their slots to be rewritten.
pub(crate) fn repoints_waiting() -> bool {
    REPOINTS_WAITING.load(Ordering::Acquire) != 0
}

/// Promotes lazily made texture `t` for `need` ([`promote_in`]): its
/// successor, the texture already made for it, or `None` if it cannot be.
fn promote(t: &MetalTexture, need: super::rt_usage::Need) -> Option<Arc<MetalTexture>> {
    if let Some(n) = t.successor.get() {
        return Some(n.clone());
    }
    let lazy = t.lazy.as_ref()?;
    // Its key was made for its memory (`texture_of`): that memory's map.
    let mut guard = texture_shard(t.memory).write().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(TextureMap::default);
    match map.get(&lazy.key).filter(|c| std::ptr::eq(Arc::as_ptr(c), t)).cloned() {
        Some(own) => promote_in(map, &own, need),
        None => t.successor.get().cloned(),
    }
}

/// Promotes lazily made texture `old`, its memory's map of `TEXTURES` (`map`) locked: a
/// texture of its shape with shader write and pixel format views takes its
/// place there, with a view for each of its views; the bridge copies its
/// texels into that one after everything submitted so far and has every
/// stream submitted after it name that one where it names `old` or one of
/// its views (`Metal::promote`). From then on `old`'s views are the new
/// one's, and the next submission first rewrites the heap slots that name
/// `old`'s texture ids ([`repoint_promoted`]). The new texture is made
/// with more usage than it needs, so it is no candidate and is never
/// promoted again. `None` if a texture or view cannot be made or the copy
/// is refused (the caller then makes one as before, without the texels).
fn promote_in(
    map: &mut TextureMap,
    old: &Arc<MetalTexture>,
    need: super::rt_usage::Need,
) -> Option<Arc<MetalTexture>> {
    if let Some(n) = old.successor.get() {
        return Some(n.clone());
    }
    let lazy = old.lazy.as_ref()?;
    let m = super::metal()?;
    let refuse = |why: &str| {
        super::rt_usage::note_refused();
        static SAID: AtomicU64 = AtomicU64::new(0);
        if SAID.fetch_add(1, Ordering::Relaxed) < 5 {
            tracing::warn!(memory = format_args!("{:#x}", old.memory), w = old.width, h = old.height, format = old.format, ?need, why, "metal: a render target made without shader write and pixel format views was not promoted");
        }
        None
    };
    let full = old.usage
        | 0x10
        | if format::shader_writable(old.format) { 2 } else { 0 }
        // mac (`VICTORY_METAL_ATOMIC_LAYERS`): else it would be made again for them, its texels lost.
        | super::atomic_layers::usage(pixel(&lazy.desc), true, lazy.desc.sample_count, || layered(&lazy.desc));
    let Some(new) = make(old.memory, &lazy.desc, full, None) else {
        return refuse("no texture");
    };
    let shape = |t: &MetalTexture| (t.format, t.kind, t.width, t.height, t.depth_or_layers, t.mips, t.samples, t.drop);
    if shape(&new) != shape(old) || new.usage & (2 | 0x10) == 0 {
        return refuse("another shape");
    }
    new.gpu_written.store(old.gpu_written.load(Ordering::Relaxed), Ordering::Relaxed);
    new.written.store(old.written.load(Ordering::Relaxed), Ordering::Relaxed);
    new.min_viewed_mip.store(old.min_viewed_mip.load(Ordering::Relaxed), Ordering::Relaxed);
    let new = Arc::new(new);
    let _promoting = PROMOTING.write().unwrap_or_else(|e| e.into_inner());
    // No view of `old` is made from here on (`MetalTexture::view` checks
    // its successor under this lock).
    let views = old.views.write().unwrap_or_else(|e| e.into_inner());
    let mut handles = vec![[old.handle, new.handle]];
    let mut ids = vec![[old.resource_id, new.resource_id]];
    {
        let mut new_views = new.views.write().unwrap_or_else(|e| e.into_inner());
        for (&key, v) in views.iter() {
            let Some(nv) = m.texture_view(view_args(new.handle, key)) else {
                return refuse("no view");
            };
            handles.push([v.handle, nv.handle]);
            ids.push([v.resource_id, nv.resource_id]);
            new_views.insert(key, nv);
        }
    }
    let serial = match m.promote(old.handle, new.handle, &handles) {
        Ok(serial) => serial,
        Err(e) => return refuse(&e),
    };
    let _ = old.successor.set(new.clone());
    drop(views);
    map.insert(lazy.key, new.clone());
    {
        let mut repoints = REPOINTS.lock().unwrap_or_else(|e| e.into_inner());
        repoints.push((serial, ids));
        REPOINTS_WAITING.store(repoints.len(), Ordering::Release);
    }
    let width = (old.width >> old.drop).max(1);
    let layers = if old.kind == kind::THREE { 1 } else { old.depth_or_layers };
    if lazy.desc.flags & UNORDERED != 0 {
        super::rt_unordered::promoted((old.width, old.height, old.format), need);
    } else {
        super::rt_usage::note_promoted(need, super::rt_usage::bytes_of(width, old.height, layers, old.format));
    }
    static SAID: AtomicU64 = AtomicU64::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < 5 {
        tracing::info!(memory = format_args!("{:#x}", old.memory), w = old.width, h = old.height, format = old.format, views = handles.len() - 1, ?need, serial, "metal: render target promoted to shader write and pixel format views");
    }
    Some(new)
}

/// Before a submission (`super::Metal::submit`): waits until the GPU has
/// copied each promoted texture, then rewrites the heap slots naming its old
/// texture ids. Earlier submissions read those slots until then, so they
/// must be done first; the copy comes after all of them on the one queue.
/// Called with no slot lock held.
pub(crate) fn repoint_promoted(m: &super::Metal) {
    let taken = {
        let mut repoints = REPOINTS.lock().unwrap_or_else(|e| e.into_inner());
        REPOINTS_WAITING.store(0, Ordering::Release);
        std::mem::take(&mut *repoints)
    };
    let Some(serial) = taken.iter().map(|(s, _)| *s).max() else { return };
    let start = std::time::Instant::now();
    if m.wait(serial, std::time::Duration::from_secs(10)) < serial {
        tracing::warn!(serial, "metal: a promoted render target's copy did not finish in 10 s; its slots are rewritten anyway");
    }
    let wait_ns = start.elapsed().as_nanos() as u64;
    let ids: HashMap<u64, u64> = taken.iter().flat_map(|(_, ids)| ids.iter().map(|&[a, b]| (a, b))).collect();
    let slots = crate::descriptor::metal::repoint(&ids);
    super::rt_usage::note_repointed(slots, wait_ns);
}

impl MetalTexture {
    /// What `super::evict_watch` says of it (`frame`: of an eviction).
    fn watch_info(&self, frame: u64) -> super::evict_watch::Info {
        super::evict_watch::Info {
            bytes: self.est_bytes,
            format: self.format,
            width: self.width,
            height: self.height,
            depth_or_layers: self.depth_or_layers,
            mips: self.mips,
            frame,
        }
    }

    /// A view of it in `format` (a Metal pixel format) as `kind`, over
    /// levels `[level, level + levels)` and slices `[slice, slice + slices)`,
    /// with optional channel `swizzle` (0: identity); the texture itself when
    /// that is all of it in its own format with identity swizzle.
    pub(crate) fn view(&self, key: ViewKey) -> Option<Object> {
        let title_key = key;
        // mac: a promoted texture's views are its successor's.
        if let Some(n) = self.successor.get() {
            return n.view(title_key);
        }
        let (format, kind, level, levels, slice, slices, swizzle) = key;
        // mac (`VICTORY_METAL_R8_ATOMICS`): the format its views have.
        let format = if self.wide_r8() { super::wide_r8::view_format(format)? } else { format };
        // Metal stops the process on a view it does not make.
        if !format::view_compatible(self.format, format) {
            return None;
        }
        // mac: a view in another layout of a texture made without pixel
        // format views promotes it first (`VICTORY_METAL_RT_LAZY_USAGE`).
        if self.lazy.is_some() && super::rt_usage::layout_view(self.format, format) {
            if super::rt_usage::on() {
                super::rt_usage::note_need(self.handle, &self.census, super::rt_usage::Need::View);
            }
            return promote(self, super::rt_usage::Need::View).and_then(|n| n.view(title_key));
        }
        let full_slices = if self.kind == kind::THREE { 1 } else { self.depth_or_layers };
        // The title's levels `[level, level + levels)` as ours, never empty.
        let (level, levels) = if self.drop == 0 {
            (level, levels)
        } else {
            let (first, end) = (level.max(self.drop) - self.drop, (level + levels).max(self.drop + 1) - self.drop);
            (first, end - first)
        };
        let key = (format, kind, level, levels, slice, slices, swizzle);
        if format == self.format
            && kind == self.kind
            && level == 0
            && levels == self.mips - self.drop
            && slice == 0
            && slices == full_slices
            && swizzle == 0
        {
            super::streaming::tick(super::streaming::C::ViewWhole);
            return Some(Object { handle: self.handle, resource_id: self.resource_id });
        }
        if let Some(v) = self.views.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
            super::streaming::tick(super::streaming::C::ViewKept);
            return Some(*v);
        }
        let mut views = self.views.write().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = views.get(&key) {
            super::streaming::tick(super::streaming::C::ViewKept);
            return Some(*v);
        }
        // Promoted meanwhile: no view of it is made after its views were
        // copied to its successor's (`promote_in` holds this lock then).
        if let Some(n) = self.successor.get() {
            drop(views);
            return n.view(title_key);
        }
        if super::rt_usage::on() && super::rt_usage::layout_view(self.format, format) {
            super::rt_usage::note_need(self.handle, &self.census, super::rt_usage::Need::View);
        }
        let v = super::metal()?.texture_view(view_args(self.handle, key))?;
        views.insert(key, v);
        super::streaming::tick(super::streaming::C::ViewMade);
        Some(v)
    }

    /// The usage a look-up by a resource that names it does not promote for:
    /// a lazily made texture gets pixel format views when a view needs them
    /// (`MetalTexture::view`), and one whose own resource has unordered access
    /// (`VICTORY_METAL_RT_LAZY_UNORDERED`) shader write when an unordered view
    /// or a write of ours does ([`note_unordered`], [`with_shader_write`]).
    fn may_lack(&self) -> u64 {
        match &self.lazy {
            None => 0,
            Some(lazy) if lazy.desc.flags & UNORDERED != 0 => 0x10 | 2,
            Some(_) => 0x10,
        }
    }

    /// What it lacks of the usage `needed` of a resource at its memory. One
    /// made for an RGB9E5 resource gets no atomics
    /// (`VICTORY_METAL_ATOMIC_LAYERS`) and is not made again for them alone:
    /// that would lose what is in it, at every look.
    fn lacks(&self, needed: u64) -> u64 {
        let lacks = needed & !self.usage & !self.may_lack();
        if lacks == super::atomic_layers::ATOMIC && format::pixel(crate::resource::pc_format(self.console_format)) == mtl::RGB9E5_FLOAT {
            return 0;
        }
        lacks
    }

    /// mac (`VICTORY_METAL_RT_LAZY_UNORDERED`): whether it is one of those the switch makes without shader write, and
    /// still is without.
    pub(crate) fn compressed_unordered(&self) -> bool {
        self.lazy.as_ref().is_some_and(|lazy| lazy.desc.flags & UNORDERED != 0) && self.successor.get().is_none()
    }

    /// mac (`VICTORY_RECORD_PASS`): the view that has this resource id, over
    /// the levels Metal has (none left out counted).
    pub(crate) fn key_of(&self, id: u64) -> Option<ViewKey> {
        if id == self.resource_id {
            let slices = if self.kind == kind::THREE { 1 } else { self.depth_or_layers };
            return Some((self.format, self.kind, 0, self.mips - self.drop, 0, slices, 0));
        }
        self.views.read().unwrap_or_else(|e| e.into_inner()).iter().find(|(_, v)| v.resource_id == id).map(|(k, _)| *k)
    }

    /// Whether [`with_shader_write`] can give a texture shaders write: it is
    /// one, or was made lazily in a format they write.
    pub(crate) fn shader_write_possible(&self) -> bool {
        self.usage & 2 != 0 || (self.lazy.is_some() && format::shader_writable(self.format))
    }

    /// mac (`VICTORY_SLOT_TEXTURES`, `crate::descriptor::metal::textures`):
    /// whether a lookup that gave this texture before ([`texture`],
    /// [`texture_as`]) would give it now: it is where it was in [`TEXTURES`],
    /// was not promoted, and is of the render targets' pool as it is now.
    /// Marks it used this frame first, as the lookup does.
    ///
    /// The lookup marks it under the lock of its map, so one looked up is not
    /// let go for its age. This takes no lock: it marks, then asks whether it
    /// left, and who lets go says that it leaves, then asks for the mark once
    /// more ([`Self::leave`]); in one order for all threads one of the two
    /// sees the other.
    pub(crate) fn still_found(&self) -> bool {
        let f = crate::frame::current();
        if self.last_used.load(Ordering::SeqCst) != f {
            self.last_used.store(f, Ordering::SeqCst);
        }
        !self.left.load(Ordering::SeqCst) && self.successor.get().is_none() && !of_old_pool(self)
    }

    /// Says that it leaves [`TEXTURES`] for its age, under its map's lock;
    /// `false`, and it stays, if it was marked used meanwhile
    /// ([`Self::still_found`]). Whoever asked in between was told no, and
    /// looks it up.
    fn leave(&self, frame: u64, min_age: u64) -> bool {
        self.left.store(true, Ordering::SeqCst);
        let leaves = frame.saturating_sub(self.last_used.load(Ordering::SeqCst)) >= min_age;
        if !leaves {
            self.left.store(false, Ordering::SeqCst);
        }
        leaves
    }

    /// The texture it was promoted to, if it was (`VICTORY_METAL_RT_LAZY_USAGE`).
    pub(crate) fn promoted(&self) -> Option<Arc<MetalTexture>> {
        self.successor.get().cloned()
    }

    /// Lazily creates a compute-writable twin (colour textures for the depth
    /// and optional stencil planes) so compute UAV writes of 16-bit/32-bit
    /// depth and 8-bit stencil can be converted cleanly into this depth texture.
    pub(crate) fn depth_twin(&self) -> Option<&DepthTwin> {
        self.twin
            .get_or_init(|| {
                if self.samples != 1 || !format::has_depth(self.format) || self.kind == kind::THREE {
                    return None;
                }
                let (formats, is_u16): (&[u64], bool) = match self.console_format {
                    53 | 55 => (&[mtl::R16_UINT], true),
                    39..=41 => (&[mtl::R32_UINT], false),
                    118..=120 => (&[mtl::R16_UINT, mtl::R8_UINT], true),
                    19..=22 | 44..=47 => (&[mtl::R32_UINT, mtl::R8_UINT], false),
                    _ if self.format == mtl::DEPTH16_UNORM => (&[mtl::R16_UINT], true),
                    _ if self.format == mtl::DEPTH32_FLOAT => (&[mtl::R32_UINT], false),
                    _ if self.format == mtl::DEPTH32_FLOAT_STENCIL8 => (&[mtl::R32_UINT, mtl::R8_UINT], false),
                    _ => return None,
                };
                let m = super::metal()?;
                let mut planes = Vec::with_capacity(formats.len());
                for &fmt in formats {
                    let args = TextureArgs {
                        kind: self.kind,
                        format: fmt,
                        width: u64::from(self.width),
                        height: u64::from(self.height),
                        depth: 1,
                        layers: u64::from(self.depth_or_layers.max(1)),
                        levels: u64::from(self.mips.max(1)),
                        samples: 1,
                        usage: 1 | 2 | 0x10,
                        storage: 2,
                        ..Default::default()
                    };
                    let (made, apart) = super::atomic_room::plane(m, args)?;
                    super::ledger::texture_kind(made.handle, super::ledger::TexKind::DepthTwin);
                    planes.push(Arc::new(MetalTexture {
                        handle: made.handle,
                        resource_id: made.resource_id,
                        format: fmt,
                        console_format: 0,
                        kind: self.kind,
                        width: self.width,
                        height: self.height,
                        depth_or_layers: self.depth_or_layers,
                        mips: self.mips,
                        samples: 1,
                        target: true,
                        gpu_written: AtomicBool::new(true),
                        usage: 1 | 2 | 0x10,
                        memory: 0,
                        layout: None,
                        spans: Vec::new(),
                        watched: (0, 0),
                        state: Mutex::new(RefreshState::default()),
                        tracked: Mutex::new(None),
                        tracked_state: AtomicU8::new(2),
                        tracked_bit: AtomicU32::new(u32::MAX),
                        tried: AtomicBool::new(true),
                        min_viewed_mip: AtomicU8::new(0),
                        needs_mip_upload: AtomicBool::new(false),
                        rewrites: AtomicU64::new(0),
                        checked: AtomicU64::new(u64::MAX),
                        sum: AtomicU64::new(0),
                        uploading: AtomicBool::new(false),
                        listed: AtomicBool::new(false),
                        queued_untried: AtomicBool::new(false),
                        live_slots: AtomicUsize::new(0),
                        viewed: super::viewed_mips::Viewed::new(),
                        follow: None,
                        last_used: AtomicU64::new(0),
                        est_bytes: 0,
                        full_bytes: 0,
                        views: RwLock::new(HashMap::new()),
                        drop: 0,
                        twin: OnceLock::new(),
                        written: AtomicU64::new(u64::MAX),
                        depth_use: AtomicU64::new(0),
                        census: AtomicU8::new(0),
                        lazy: None,
                        successor: OnceLock::new(),
                        left: AtomicBool::new(false),
                        card: false,
                        pool: None,
                        apart,
                    }));
                }
                tracing::info!(
                    console = self.console_format,
                    format = self.format,
                    w = self.width,
                    h = self.height,
                    layers = self.depth_or_layers,
                    mips = self.mips,
                    is_u16,
                    planes = planes.len(),
                    "metal: created writable depth twin"
                );
                Some(DepthTwin { planes, is_u16, newer: AtomicU8::new(DEPTH) })
            })
            .as_ref()
    }

    pub(crate) fn twin_newer(&self) -> Option<&AtomicU8> {
        self.twin.get().and_then(Option::as_ref).map(|t| &t.newer)
    }

    /// Records compute conversions between this depth/stencil texture and its
    /// writable twin (`to_depth`: twin -> depth/stencil, else depth/stencil -> twin).
    pub(crate) fn record_twin_sync(&self, to_depth: bool, stream: &mut Stream) -> bool {
        let Some(twin) = self.twin.get().and_then(Option::as_ref) else {
            return false;
        };
        let layers = self.depth_or_layers.max(1);
        let mips = self.mips.max(1);
        let depth_mode = match (twin.is_u16, to_depth) {
            (true, true) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 3,
        };
        let twin_fmt = if twin.is_u16 { mtl::R16_UINT } else { mtl::R32_UINT };
        let mut any = false;
        for slice in 0..layers {
            for level in 0..mips {
                let w = (self.width >> level).max(1);
                let h = (self.height >> level).max(1);
                if let (Some(tv), Some(dv)) = (
                    twin.planes[0].view((twin_fmt, kind::TWO, level, 1, slice, 1, 0)),
                    self.view((self.format, kind::TWO, level, 1, slice, 1, 0)),
                ) {
                    let (src, dst) = if to_depth { (tv.handle, dv.handle) } else { (dv.handle, tv.handle) };
                    stream.sync_depth(depth_mode, src, dst, w, h);
                    any = true;
                }
                if let Some(st_plane) = twin.planes.get(1)
                    && format::has_stencil(self.format)
                    && let (Some(tv), Some(sv)) = (
                        st_plane.view((mtl::R8_UINT, kind::TWO, level, 1, slice, 1, 0)),
                        self.view((mtl::X32_STENCIL8, kind::TWO, level, 1, slice, 1, 0)),
                    )
                {
                    let (src, dst) = if to_depth { (tv.handle, sv.handle) } else { (sv.handle, tv.handle) };
                    stream.sync_depth(if to_depth { 4 } else { 5 }, src, dst, w, h);
                    any = true;
                }
            }
        }
        any
    }

    /// Attaches a write-watch tracker for this texture if eligible (`tracked_state == 0`).
    fn ensure_tracked(&self) -> bool {
        match self.tracked_state.load(Ordering::Acquire) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        if self.layout.is_none() {
            self.tracked_state.store(2, Ordering::Release);
            return false;
        }
        // All of its memory, or with `VICTORY_METAL_DETILE_FAST=1` what it uploads from ([`watched_span`]).
        let (start, len) = self.watched;
        let made = crate::watch::track(start, len, true).filter(|t| t.untracked(start, start + len).is_empty());
        let mut g = self.tracked.lock().unwrap_or_else(|e| e.into_inner());
        if self.tracked_state.load(Ordering::Relaxed) != 0 {
            let st = self.tracked_state.load(Ordering::Relaxed);
            drop(g);
            drop(made);
            return st == 1;
        }
        match made {
            Some(t) => {
                self.tracked_bit.store(t.bit().unwrap_or(u32::MAX), Ordering::Relaxed);
                *g = Some(t);
                self.tracked_state.store(1, Ordering::Release);
                true
            }
            None => {
                self.tracked_bit.store(u32::MAX, Ordering::Relaxed);
                self.tracked_state.store(2, Ordering::Release);
                false
            }
        }
    }

    /// Drops this texture's write-watch tracker (called outside `VIEWED` / descriptor locks).
    fn detach_tracked(&self) {
        drop(self.take_tracked());
    }

    /// Takes this texture's write-watch tracker from it, for the caller to
    /// drop ([`MetalTexture::detach_tracked`] at once; [`detach_paced`] in
    /// its turn).
    fn take_tracked(&self) -> Option<crate::watch::Tracked> {
        let mut g = self.tracked.lock().unwrap_or_else(|e| e.into_inner());
        self.tracked_bit.store(u32::MAX, Ordering::Relaxed);
        if self.tracked_state.load(Ordering::Relaxed) == 1 {
            self.tracked_state.store(0, Ordering::Release);
        }
        g.take()
    }

    /// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): whether a level was left out that
    /// would have been uploaded without the switch: behind its memory, or
    /// viewed before and never uploaded. False once the GPU has written the
    /// texture: nothing is uploaded from then on.
    fn levels_behind(&self) -> bool {
        let Some(follow) = &self.follow else { return false };
        if self.gpu_written.load(Ordering::Relaxed) || !self.tried.load(Ordering::Relaxed) {
            return false;
        }
        // (Memory with no write watch keeps no hash by level, and leaves none out.)
        let left_out = follow.left_out();
        let mips = self.mips.min(self.layout.as_ref().map_or(0, |l| l.mips.len() as u32)).max(1);
        let viewed = match self.min_viewed_mip.load(Ordering::Acquire) {
            u8::MAX => 0,
            v if u32::from(v) >= mips => 0,
            v => u32::from(v),
        };
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.hashes.iter().enumerate().any(|(sub, &hash)| {
            let mip = sub as u32 % mips;
            mip >= self.drop && (hash == BEHIND || (left_out && hash == 0 && mip >= viewed))
        })
    }

    /// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): before the GPU writes a part of
    /// the texture (a copy into it), after which nothing is uploaded any more:
    /// the levels left out, with a barrier on each side. Nothing without the
    /// switch or with none left out.
    pub(crate) fn catch_up(&self, frame: u64, stream: &mut Stream) -> Option<Staging> {
        if !self.levels_behind() {
            return None;
        }
        self.needs_mip_upload.store(true, Ordering::Release);
        stream.barrier();
        let staging = self.refresh_now(frame, stream);
        stream.barrier();
        staging
    }

    /// Whether the title's memory is still uploaded into it: no target, and
    /// nothing of the GPU's in it. The depth side of such a depth texture can
    /// have changed without its twin's knowing: uploads tell the twin nothing.
    pub(crate) fn title_fed(&self) -> bool {
        !self.target && !self.gpu_written.load(Ordering::Relaxed)
    }

    /// The GPU wrote the texture (a copy into it): mark it GPU-written so
    /// stale CPU memory is never uploaded over it (matching D3D12's `host_written`).
    pub(crate) fn gpu_wrote(&self) {
        // mac (`VICTORY_METAL_FOLLOW_MIPS=1`, log only): `catch_up` came before.
        if self.levels_behind() {
            super::follow_mips::gpu_written();
        }
        self.written.store(crate::frame::current(), Ordering::Relaxed);
        self.gpu_written.store(true, Ordering::Relaxed);
        self.tried.store(true, Ordering::Relaxed);
    }

    /// Records into `stream` the upload of what the title wrote into the
    /// memory, if it was never uploaded or changed since (looked at once in
    /// frame `frame`); the staging memory to keep until the GPU has run the
    /// stream.
    #[cfg(test)]
    pub(crate) fn refresh(&self, frame: u64, stream: &mut Stream) -> Option<Staging> {
        let (tracked, tried, copy, zero, sum) = self.take_dirty_inner(frame, false)?;
        let mut cmds = Vec::new();
        let mut batch = StagingBatch::default();
        self.detile_dirty_inner(tracked, tried, &copy, &zero, sum, &mut cmds, &mut batch, None);
        for c in cmds {
            stream.upload(c.buf, c.offset, c.row, c.image, c.tex, c.mip, c.slice, c.origin, c.size);
        }
        batch.finish()
    }

    /// Like [`refresh`], without the once-per-frame `checked` short-circuit,
    /// for copy sources (`CopyTextureRegion`) whose memory may have been
    /// written again later in the same frame.
    pub(crate) fn refresh_now(&self, frame: u64, stream: &mut Stream) -> Option<Staging> {
        let finer = match &self.follow {
            // mac (`VICTORY_METAL_FOLLOW_MIPS=1`): every level for this copy
            // (`for_copy` below), and by what the slots show again after it.
            Some(follow) => follow.left_out(),
            None => self.min_viewed_mip.swap(0, Ordering::AcqRel) != 0,
        };
        if finer {
            self.needs_mip_upload.store(true, Ordering::Release);
        }
        let (tracked, tried, copy, zero, sum) = self.take_dirty_inner(frame, true)?;
        let mut cmds = Vec::new();
        let mut batch = StagingBatch::default();
        // (Read through the kernel, with `VICTORY_METAL_DIRECT_READ=1` too: one texture, on a recording thread.)
        super::viewed_mips::for_copy(|| self.detile_dirty_inner(tracked, tried, &copy, &zero, sum, &mut cmds, &mut batch, None));
        for c in cmds {
            stream.upload(c.buf, c.offset, c.row, c.image, c.tex, c.mip, c.slice, c.origin, c.size);
        }
        batch.finish()
    }

    /// mac: whether the title keeps rewriting its memory, as it does a video's planes.
    fn rewritten_often(&self, frame: u64) -> bool {
        self.like_a_video() || often(self.rewrites.load(Ordering::Relaxed), frame)
    }

    /// mac: a large picture of one level and of one or two channels of 8 bits, as a video's planes are.
    fn like_a_video(&self) -> bool {
        // R8_TYPELESS, R8_UNORM, R8G8_TYPELESS, R8G8_UNORM.
        matches!(self.console_format, 48 | 49 | 60 | 61)
            && self.mips == 1
            && self.depth_or_layers <= 1
            && self.width >= 480
            && self.height >= 270
    }

    fn take_dirty(self: &Arc<Self>, frame: u64) -> Option<DirtyWork> {
        let (tracked, tried, copy, zero, sum) = self.take_dirty_inner(frame, false)?;
        Some(DirtyWork { tex: self.clone(), tracked, tried, copy, zero, sum })
    }

    fn take_dirty_inner(&self, frame: u64, force_check: bool) -> Option<(bool, bool, Vec<(usize, usize)>, Vec<(usize, usize)>, u64)> {
        let look = self.look_begin(frame, force_check)?;
        self.take_dirty_looked(&look)
    }

    /// mac (`VICTORY_METAL_LATE_TEXTURES=1`, log only): whether it is one of
    /// those counted: shown by a slot, fed from the title's memory, uploaded
    /// before and with a write watch.
    pub(crate) fn late_counted(&self) -> bool {
        self.live_slots.load(Ordering::Relaxed) > 0
            && !self.gpu_written.load(Ordering::Relaxed)
            && self.tried.load(Ordering::Relaxed)
            && self.tracked_state.load(Ordering::Relaxed) == 1
    }

    /// The same: what it is, and the bytes of memory a look asks about.
    pub(crate) fn late_what(&self) -> (super::late_textures::What, usize) {
        let size = (self.width, self.height, self.depth_or_layers);
        (super::late_textures::What { size, format: self.format }, self.watched.1)
    }

    /// The same: the frame of the last look at it.
    pub(crate) fn look_frame(&self) -> u64 {
        self.checked.load(Ordering::Relaxed)
    }

    /// The start of a look at the texture's memory in frame `frame`: none
    /// for a texture the GPU writes, one looked at in this frame already
    /// (unless `force_check`), or one with nothing to upload. Takes the
    /// frame's look and the wait of a finer mip
    /// ([`MetalTexture::take_dirty_looked`] goes on from it; apart for
    /// [`take_dirty_batch`]).
    fn look_begin(&self, frame: u64, force_check: bool) -> Option<Look> {
        if self.target || self.gpu_written.load(Ordering::Relaxed) {
            return None;
        }
        let prev_frame = self.checked.swap(frame, Ordering::Relaxed);
        if !force_check && prev_frame == frame {
            return None;
        }
        let layout = self.layout.as_ref()?;
        // What the write watch is asked about (the tracker's own memory).
        let (memory, len) = self.watched;
        if len == 0 {
            return None;
        }
        let tried = self.tried.load(Ordering::Relaxed);
        let mip_needed = self.needs_mip_upload.swap(false, Ordering::AcqRel);
        let slices = if layout.desc.dimension == victory_formats::texture::Dimension::Tex3d { 1 } else { self.depth_or_layers };
        let mips = self.mips.min(layout.mips.len() as u32);
        if slices.saturating_mul(mips) == 0 {
            return None;
        }
        Some(Look { memory, len, tried, mip_needed })
    }

    /// The rest of a look begun ([`MetalTexture::look_begin`]): the dirty
    /// pages taken (or the checksum of memory with no write watch) and the
    /// upload claimed.
    fn take_dirty_looked(&self, look: &Look) -> Option<(bool, bool, Vec<(usize, usize)>, Vec<(usize, usize)>, u64)> {
        let Look { memory, len, tried, mip_needed } = *look;
        let is_tracked = self.ensure_tracked();
        let (copy, zero, sum) = if is_tracked {
            let g = self.tracked.lock().unwrap_or_else(|e| e.into_inner());
            let Some(t) = g.as_ref() else { return None };
            if tried && !mip_needed && t.clean() {
                return None;
            }
            let (copy, zero) = t.take_split(memory, memory + len);
            if tried && !mip_needed && copy.is_empty() && zero.is_empty() {
                return None;
            }
            (copy, zero, 0)
        } else {
            // mac: a whole copy of the memory each time (`super::upload_stats`, log only).
            let summing = std::time::Instant::now();
            let sum = sampled_sum(memory, len);
            super::upload_stats::since(Stat::SumNs, summing);
            super::upload_stats::add(Stat::Sums, 1);
            super::upload_stats::add(Stat::SumBytes, len as u64);
            if tried && !mip_needed && self.sum.load(Ordering::Relaxed) == sum {
                return None;
            }
            (Vec::new(), Vec::new(), sum)
        };
        if self.uploading.swap(true, Ordering::Acquire) {
            if mip_needed {
                self.needs_mip_upload.store(true, Ordering::Release);
            }
            if is_tracked {
                let g = self.tracked.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(t) = g.as_ref() {
                    t.retry(&copy);
                    t.retry(&zero);
                }
            }
            return None;
        }
        Some((is_tracked, tried, copy, zero, sum))
    }

    fn detile_dirty(&self, dw: &DirtyWork, cmds: &mut Vec<UploadCmd>, batch: &mut StagingBatch) {
        self.detile_dirty_inner(dw.tracked, dw.tried, &dw.copy, &dw.zero, dw.sum, cmds, batch, None);
    }

    /// mac (`VICTORY_METAL_DIRECT_READ=1`): `direct` for a caller inside
    /// `crate::watch::with_metal_physical_read`: the wraps over the
    /// texture's memory if a reservation holds all of it, none if not
    /// ([`detile_bucket`]). `None` reads everything through the kernel, as
    /// without the switch.
    #[allow(clippy::too_many_arguments)]
    fn detile_dirty_inner(
        &self,
        is_tracked: bool,
        tried: bool,
        copy: &[(usize, usize)],
        zero: &[(usize, usize)],
        sum: u64,
        cmds: &mut Vec<UploadCmd>,
        batch: &mut StagingBatch,
        direct: Option<&[(usize, usize)]>,
    ) {
        let Some(layout) = self.layout.as_ref() else {
            self.uploading.store(false, Ordering::Release);
            return;
        };
        if super::evict_watch::on() {
            super::evict_watch::filling(self.handle);
        }
        // Counted when it goes, at whichever return.
        let mut reads = Reads::default();
        // mac (`VICTORY_METAL_DELIVERY_LOG=1`, log only): timed by step, and all of it.
        use crate::delivery_log::{Step, clock, step};
        let _all = crate::delivery_log::timed_all();
        let (memory, len) = (self.memory, layout.size as usize);
        let slices = if layout.desc.dimension == victory_formats::texture::Dimension::Tex3d { 1 } else { self.depth_or_layers };
        let mips = self.mips.min(layout.mips.len() as u32);
        let sub_count = slices.saturating_mul(mips) as usize;
        // mac (`VICTORY_METAL_DIRTY_WHY=1`, log only): what marked the pages
        // this look took, asked before the state's lock is taken.
        let whys = (crate::dirty_why::on() && is_tracked && tried).then(|| {
            let runs: Vec<(usize, usize)> = copy.iter().chain(zero).copied().collect();
            let g = self.tracked.lock().unwrap_or_else(|e| e.into_inner());
            g.as_ref().map(|t| t.why_taken(&runs)).unwrap_or_default()
        });
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.hashes.len() != sub_count {
            st.hashes.resize(sub_count, 0);
        }
        let span = |sub: usize| self.spans.get(sub).copied().unwrap_or((0, len));
        let page = crate::watch::PAGE;
        let first_page = memory / page;
        let num_pages = (memory + len).div_ceil(page).saturating_sub(first_page);
        if is_tracked && st.page_hashes.len() != num_pages {
            st.page_hashes.resize(num_pages, 0);
        }
        let page_range = |pi: usize| -> (usize, usize) {
            let p = first_page + pi;
            ((p * page).max(memory) - memory, ((p + 1) * page).min(memory + len) - memory)
        };
        let mut tiled_vec = tiled_taken();
        let ensure_tiled = |v: &mut Vec<u8>| {
            TILED_HELD.asked(len);
            if v.len() < len {
                v.resize(len, 0);
            }
        };
        type Band = Option<(std::ops::Range<u32>, std::ops::Range<usize>)>;
        // mac (`VICTORY_METAL_DETILE_FAST=1`, `super::streaming`).
        let fast = super::streaming::on(super::streaming::Switch::DetileFast);
        let mut changed_pages: Vec<(usize, usize, usize, u64)> = Vec::new();
        let mut plan: Vec<(usize, Band)> = Vec::new();
        let mut first_upload_subs: Vec<usize> = Vec::new();
        if is_tracked {
            for &(f, e) in copy {
                for p in f / page..e.div_ceil(page) {
                    st.unmapped.remove(&p);
                }
            }
            for &(f, e) in zero {
                for p in f / page..e.div_ceil(page) {
                    st.unmapped.insert(p);
                }
            }
            if !tried && copy.is_empty() {
                st.hashes.fill(1);
                st.page_hashes.fill(1);
                if let Some(follow) = &self.follow {
                    follow.whole();
                }
                self.tried.store(true, Ordering::Relaxed);
                self.uploading.store(false, Ordering::Release);
                tiled_back(tiled_vec);
                return;
            }
            let min_mip = {
                let v = self.min_viewed_mip.load(Ordering::Acquire);
                if v == u8::MAX || u32::from(v) >= mips { 0 } else { u32::from(v) }
            };
            // mac (`VICTORY_METAL_FOLLOW_MIPS=1`): not from the finest level ever
            // viewed (`viewed_mip`), but from the finest a slot shows now.
            let viewed_mip = min_mip;
            let min_mip = match &self.follow {
                Some(follow) => follow.look(viewed_mip, super::viewed_mips::copying()).min(mips - 1),
                None => viewed_mip,
            };
            super::viewed_mips::brought(&self.viewed, min_mip);
            // mac (`VICTORY_METAL_EMPTY_LEVELS=1|count`): of the levels passed
            // over, those this look begins at or above.
            if !st.emptied.is_empty() {
                let (shown, still): (Vec<usize>, Vec<usize>) =
                    std::mem::take(&mut st.emptied).into_iter().partition(|&sub| sub as u32 % mips >= min_mip);
                st.emptied = still;
                for (a, b) in shown.into_iter().map(span) {
                    if !all_pages_unmapped(&st.unmapped, memory + a, memory + b) {
                        super::empty_levels::viewed(b - a);
                    }
                }
            }
            // On re-uploads, hash each touched 64 KiB page slice belonging to this
            // texture first so false-dirty, shared-page and unchanged re-faults
            // skip detiling and GPU blits altogether.
            let real_changed: Vec<(usize, usize)> = if tried {
                let mut dirty_pis: Vec<usize> = Vec::new();
                for &(f, e) in copy.iter().chain(zero) {
                    let lo = f.max(memory) / page;
                    let hi = e.min(memory + len).div_ceil(page);
                    for p in lo..hi {
                        if p >= first_page && p - first_page < num_pages {
                            dirty_pis.push(p - first_page);
                        }
                    }
                }
                dirty_pis.sort_unstable();
                dirty_pis.dedup();
                if !dirty_pis.is_empty() {
                    if direct.is_none() {
                        ensure_tiled(&mut tiled_vec);
                    }
                    // mac (`VICTORY_METAL_DETILE_FAST=1`): the pages found all zeros as before, without a hash.
                    let mut zero_pages = 0u64;
                    for pi in dirty_pis {
                        let p = first_page + pi;
                        let (off_lo, off_hi) = page_range(pi);
                        if off_lo >= off_hi {
                            continue;
                        }
                        let t = clock();
                        if t.is_some()
                            && let Some(w) = &whys
                        {
                            let why = w.iter().find(|&&(q, _)| q == p).and_then(|&(_, w)| w);
                            crate::delivery_log::page_marked(crate::dirty_why::marked_as(why), off_hi - off_lo);
                        }
                        let read = if st.unmapped.contains(&p) { 0 } else { off_hi - off_lo };
                        let new_hash = if st.unmapped.contains(&p) {
                            1
                        } else if let Some(wraps) = direct {
                            // mac (`VICTORY_METAL_DIRECT_READ=1`): where it is, or from a page's copy.
                            hash_title_page(memory + off_lo, off_hi - off_lo, wraps, st.page_hashes[pi], fast, &mut zero_pages, &mut reads)
                        } else {
                            let tiled = &mut tiled_vec[..len];
                            reads.kernel = (reads.kernel.0 + 1, reads.kernel.1 + (off_hi - off_lo) as u64);
                            crate::host::copy_mapped(
                                tiled[off_lo..off_hi].as_mut_ptr(),
                                (memory + off_lo) as *const u8,
                                off_hi - off_lo,
                                false,
                            );
                            page_hash_again(&tiled[off_lo..off_hi], st.page_hashes[pi], fast, &mut zero_pages)
                        };
                        step(Step::PageHash, t, read);
                        if st.page_hashes[pi] == new_hash {
                            continue;
                        }
                        changed_pages.push((pi, off_lo, off_hi, new_hash));
                    }
                    super::streaming::add(super::streaming::C::ZeroPages, zero_pages);
                }
                let mut merged: Vec<(usize, usize)> = Vec::with_capacity(changed_pages.len());
                for &(_, a, b, _) in &changed_pages {
                    match merged.last_mut() {
                        Some((_, end)) if *end >= a => *end = (*end).max(b),
                        _ => merged.push((a, b)),
                    }
                }
                merged
            } else {
                Vec::new()
            };
            let overlaps = |runs: &[(usize, usize)], a: usize, b: usize| {
                runs.iter().any(|&(f, e)| f < b && a < e)
            };
            // mac (`VICTORY_METAL_DETILE_FAST=1`, from macbox-gdk 5fc4f60): no page's
            // bytes changed since the last look, and every subresource the texture
            // uploads was hashed at an earlier one: the walk below would plan
            // nothing, and is left out. (A subresource of a level left out,
            // `VICTORY_METAL_TEX_MIP_DROP`, is never planned: it does not count.)
            let nothing_to_plan = fast
                && tried
                && changed_pages.is_empty()
                && (0..sub_count).all(|sub| sub as u32 % mips < min_mip.max(self.drop) || !matches!(st.hashes[sub], 0 | BEHIND));
            if nothing_to_plan {
                super::streaming::add(super::streaming::C::CleanLooks, 1);
            }
            if let Some(w) = &whys {
                crate::dirty_why::look(w, memory, memory + len, changed_pages.is_empty());
            }
            let walked = if nothing_to_plan { 0 } else { sub_count };
            for sub in 0..walked {
                let (slice, mip) = (sub as u32 / mips, sub as u32 % mips);
                if mip < min_mip {
                    // mac (`VICTORY_METAL_FOLLOW_MIPS=1`): left out as no slot
                    // shows it, and behind its memory if that changed: finer
                    // than any view too (a copy uploaded it, or its memory
                    // was empty at the first look). Counted only where the
                    // look without the switch would have uploaded it.
                    if self.follow.is_some() && mip >= self.drop {
                        let (a, b) = span(sub);
                        let counted = mip >= viewed_mip;
                        if !tried {
                            if counted {
                                super::follow_mips::left(true, b - a);
                            }
                        } else if overlaps(&real_changed, a, b) {
                            if counted {
                                super::follow_mips::left(false, b - a);
                            }
                            if st.hashes[sub] != 0 {
                                st.hashes[sub] = BEHIND;
                            }
                        }
                    } else if tried && mip >= self.drop && st.hashes[sub] == 1 {
                        // mac (`VICTORY_METAL_EMPTY_LEVELS=1|count`): marked
                        // uploaded by a first look that found nothing mapped,
                        // and filled since.
                        use super::empty_levels::{Mode, mode, passed};
                        let (a, b) = span(sub);
                        if mode() != Mode::Off && overlaps(&real_changed, a, b) {
                            if !st.emptied.contains(&sub) {
                                st.emptied.push(sub);
                                passed(b - a);
                            }
                            if mode() == Mode::On {
                                st.hashes[sub] = 0;
                            }
                        }
                    }
                    continue;
                }
                let (a, b) = span(sub);
                if st.hashes[sub] == BEHIND && tried {
                    // Whole, whatever this look found changed; zeros too: the
                    // texture still holds what was there before.
                    super::follow_mips::brought(b - a);
                    plan.push((sub, None));
                    continue;
                }
                let unmapped_all = all_pages_unmapped(&st.unmapped, memory + a, memory + b);
                if !tried || st.hashes[sub] == 0 {
                    if unmapped_all {
                        st.hashes[sub] = 1;
                        let p0 = (memory + a) / page;
                        let p1 = (memory + b).div_ceil(page);
                        for p in p0..p1 {
                            if p >= first_page && p - first_page < num_pages {
                                let (olo, ohi) = page_range(p - first_page);
                                if olo >= a && ohi <= b {
                                    st.page_hashes[p - first_page] = 1;
                                }
                            }
                        }
                        continue;
                    }
                    first_upload_subs.push(sub);
                    plan.push((sub, None));
                    continue;
                }
                if real_changed.is_empty() || !overlaps(&real_changed, a, b) {
                    continue;
                }
                if st.hashes[sub] == 1 && unmapped_all {
                    continue;
                }
                let depth = layout.subresource_depth(mip);
                let info = &layout.mips[mip as usize];
                if depth == 1
                    && let Some(bands) = layout.touched_row_bands(mip, slice, &real_changed, 16)
                {
                    if bands.is_empty() {
                        continue;
                    }
                    let band_rows_total: usize = bands.iter().map(|(r, _)| r.len()).sum();
                    if band_rows_total < info.height as usize {
                        for (rows, tiled_range) in bands {
                            plan.push((sub, Some((rows, tiled_range))));
                        }
                        continue;
                    }
                }
                plan.push((sub, None));
            }
        } else {
            // (Every level each time, `VICTORY_METAL_FOLLOW_MIPS=1` or not.)
            if let Some(follow) = &self.follow {
                follow.whole();
            }
            // (The memory the sum was taken of.)
            if sum == 1 && !crate::texture::committed(self.watched.0 as *const u8, self.watched.1) {
                self.sum.store(1, Ordering::Relaxed);
                self.tried.store(true, Ordering::Relaxed);
                self.uploading.store(false, Ordering::Release);
                tiled_back(tiled_vec);
                return;
            }
            for sub in 0..sub_count {
                plan.push((sub, None));
            }
        }
        if self.drop > 0 {
            plan.retain(|&(sub, _)| sub as u32 % mips >= self.drop);
            first_upload_subs.retain(|&sub| sub as u32 % mips >= self.drop);
        }
        if plan.is_empty() {
            if is_tracked && tried {
                for &(pi, _, _, h) in &changed_pages {
                    st.page_hashes[pi] = h;
                }
            }
            self.tried.store(true, Ordering::Relaxed);
            self.sum.store(sum, Ordering::Relaxed);
            self.uploading.store(false, Ordering::Release);
            tiled_back(tiled_vec);
            return;
        }
        ensure_tiled(&mut tiled_vec);
        {
            let tiled = &mut tiled_vec[..len];
            // mac (`VICTORY_METAL_UPLOAD_ONCE=1|2`, from WinMac #874): what the
            // compare above knows already.
            let compared = super::upload_once::Compared::of(&changed_pages, direct.is_none(), memory, len, |pi| {
                st.unmapped.contains(&(first_page + pi))
            });
            // Read only the tiled bytes actually needed by the plan.
            let mut read_spans: Vec<(usize, usize)> = Vec::new();
            for &(sub, ref band) in &plan {
                let (a, b) = match band {
                    Some((_, tr)) => (tr.start.min(len), tr.end.min(len)),
                    None => span(sub),
                };
                if a < b && !read_spans.contains(&(a, b)) && !compared.has_read(a, b) {
                    let t = clock();
                    read_span(tiled, memory, a, b, &st.unmapped, direct, &mut reads);
                    step(Step::Copy, t, b - a);
                    read_spans.push((a, b));
                }
            }
            let element = layout.desc.element_bytes;
            let block_h = if format::compressed(self.format) { 4u32 } else { 1u32 };
            let level = |n: u32, mip: u32| (n >> mip).max(1);
            let mut uploaded_any = false;
            let mut failed_subs: Vec<usize> = Vec::new();
            // mac (`VICTORY_METAL_HASH_ONE_PASS=1`): a first upload's page hashes
            // (subresource, page, hash), taken while the subresource is hashed.
            let one_pass = super::streaming::on(super::streaming::Switch::HashOnePass);
            let mut first_page_hashes: Vec<(usize, usize, u64)> = Vec::new();
            let mut sub_pages: Vec<(usize, usize, usize)> = Vec::new();
            let mut sub_hashes: Vec<(usize, u64)> = Vec::new();
            // mac (`VICTORY_METAL_UPLOAD_REPEATS=1`, log only): the first
            // uploads' levels, by mip, and whether each was uploaded before.
            let repeats = is_tracked && super::upload_repeats::on();
            let mut repeats_seen: Vec<(u32, bool)> = Vec::new();
            for (sub, band) in plan {
                let (slice, mip) = (sub as u32 / mips, sub as u32 % mips);
                let info = &layout.mips[mip as usize];
                let row = u64::from(info.width) * u64::from(element);
                let rows_total = u64::from(info.height);
                let depth = layout.subresource_depth(mip);
                let image = row * rows_total;
                let sub_bytes = (image * u64::from(depth)) as usize;
                let mip_w = level(self.width, mip);
                let mip_h = level(self.height, mip);
                if let Some((rows, _)) = band {
                    let y_px = rows.start.saturating_mul(block_h);
                    let h_px = rows.end.saturating_mul(block_h).min(mip_h).saturating_sub(y_px);
                    let band_rows = rows.len();
                    let band_bytes = band_rows * row as usize;
                    if h_px > 0 && band_bytes > 0 {
                        let Some((handle, offset, ptr, saved)) = batch.alloc(band_bytes) else {
                            #[cfg(test)]
                            TEST_DETILE_FAILS.fetch_add(1, Ordering::Relaxed);
                            failed_subs.push(sub);
                            continue;
                        };
                        // SAFETY: `batch.alloc(band_bytes)` returned a unique slice of at least `band_bytes`.
                        let band_lin = unsafe { std::slice::from_raw_parts_mut(ptr, band_bytes) };
                        let t = clock();
                        let res = layout.detile_rows_band(tiled, mip, slice, band_lin, row as usize, rows.clone());
                        step(Step::Detile, t, band_bytes);
                        if let Err(e) = res {
                            batch.rewind(saved);
                            tracing::debug!(?e, mip, slice, "metal: texture rows not detiled");
                            #[cfg(test)]
                            TEST_DETILE_FAILS.fetch_add(1, Ordering::Relaxed);
                            failed_subs.push(sub);
                            continue;
                        }
                        cmds.push(UploadCmd {
                            buf: handle,
                            offset,
                            row,
                            image: band_bytes as u64,
                            tex: self.handle,
                            mip: mip - self.drop,
                            slice,
                            origin: [0, y_px, 0],
                            size: [mip_w, h_px, 1],
                        });
                        let live = self.live_slots.load(Ordering::Relaxed);
                        super::viewed_mips::uploaded(&self.viewed, live, mip, band_bytes as u64, false);
                        // Sentinel 2: uploaded via partial rows, so `st.hashes[sub] == 0`
                        // ("never uploaded") does not re-upload clean subresources, while
                        // a later full-subresource touch still re-uploads rather than hash-skipping.
                        st.hashes[sub] = 2;
                        uploaded_any = true;
                        continue;
                    }
                }
                let (a, b) = span(sub);
                // The subresources uploaded for the first time, ascending as planned.
                let first_sub = is_tracked && first_upload_subs.binary_search(&sub).is_ok();
                if first_sub {
                    super::streaming::add(super::streaming::C::FirstSubs, 1);
                    super::streaming::add(super::streaming::C::FirstBytes, (b - a) as u64);
                }
                let t = clock();
                let hash = if first_sub && one_pass {
                    // Its pages wholly inside it, as the pass after the uploads takes them.
                    sub_pages.clear();
                    sub_hashes.clear();
                    for p in (memory + a) / page..(memory + b).div_ceil(page) {
                        if p >= first_page && p - first_page < num_pages {
                            let pi = p - first_page;
                            let (olo, ohi) = page_range(pi);
                            if olo >= a && ohi <= b {
                                if st.unmapped.contains(&p) {
                                    sub_hashes.push((pi, 1));
                                } else {
                                    sub_pages.push((pi, olo - a, ohi - a));
                                }
                            }
                        }
                    }
                    super::streaming::add(super::streaming::C::PagesOnePass, sub_pages.len() as u64);
                    hash_sub_and_pages(&tiled[a..b], &sub_pages, &mut sub_hashes)
                } else if tried && !first_sub && compared.differs(a, b) {
                    2 // (not known, as after some rows alone)
                } else {
                    hash_bytes(&tiled[a..b])
                };
                step(Step::SubHash, t, b - a);
                if tried && st.hashes[sub] != 2 && st.hashes[sub] == hash {
                    continue;
                }
                if !tried && hash == 1 {
                    // Fresh Metal private textures already contain zeros.
                    st.hashes[sub] = 1;
                    if first_sub && one_pass {
                        for &(pi, h) in &sub_hashes {
                            st.page_hashes[pi] = h;
                        }
                    }
                    continue;
                }
                if first_sub && one_pass {
                    first_page_hashes.extend(sub_hashes.iter().map(|&(pi, h)| (sub, pi, h)));
                }
                let Some((handle, offset, ptr, saved)) = batch.alloc(sub_bytes) else {
                    #[cfg(test)]
                    TEST_DETILE_FAILS.fetch_add(1, Ordering::Relaxed);
                    failed_subs.push(sub);
                    break;
                };
                // SAFETY: `batch.alloc(sub_bytes)` returned a unique slice of at least `sub_bytes`.
                let linear = unsafe { std::slice::from_raw_parts_mut(ptr, sub_bytes) };
                let t = clock();
                let detile_res = if depth == 1 && sub_bytes >= super::upload_once::split_from() && info.height >= 128 && row > 0 {
                    // Split large 2D frames (e.g. 1920x1088 video textures) across rayon workers.
                    // mac (`VICTORY_METAL_DETILE_MACRO=1`): each band begins on a micro tile
                    // (16 rows at most), so that it is detiled block by block (64 KiB blocks
                    // only: smaller ones are walked, and split, as without the switch).
                    let band_rows = if layout.alignment >= victory_formats::texture::MACROTILE_BLOCK_LEAST
                        && super::streaming::on(super::streaming::Switch::DetileMacro)
                    {
                        info.height.div_ceil(4).next_multiple_of(16)
                    } else {
                        (info.height.div_ceil(4) + 1) & !1
                    };
                    let chunk_bytes = band_rows as usize * row as usize;
                    linear
                        .par_chunks_mut(chunk_bytes)
                        .enumerate()
                        .try_for_each(|(bi, dst)| {
                            let r0 = bi as u32 * band_rows;
                            let r1 = (r0 + band_rows).min(info.height);
                            layout.detile_rows_band(tiled, mip, slice, dst, row as usize, r0..r1)
                        })
                } else {
                    layout.detile(tiled, mip, slice, linear, row as usize, image as usize)
                };
                step(Step::Detile, t, sub_bytes);
                if let Err(e) = detile_res {
                    batch.rewind(saved);
                    tracing::debug!(?e, mip, slice, "metal: texture not detiled");
                    #[cfg(test)]
                    TEST_DETILE_FAILS.fetch_add(1, Ordering::Relaxed);
                    failed_subs.push(sub);
                    continue;
                }
                cmds.push(UploadCmd {
                    buf: handle,
                    offset,
                    row,
                    image,
                    tex: self.handle,
                    mip: mip - self.drop,
                    slice,
                    origin: [0; 3],
                    size: [mip_w, mip_h, depth],
                });
                super::viewed_mips::uploaded(&self.viewed, self.live_slots.load(Ordering::Relaxed), mip, sub_bytes as u64, first_sub || !tried);
                st.hashes[sub] = hash;
                uploaded_any = true;
                if repeats && first_sub {
                    let seen = super::upload_repeats::level(self.format, [mip_w, mip_h, depth], hash, self.memory, sub_bytes as u64);
                    repeats_seen.push((mip, seen));
                }
            }
            if repeats {
                super::upload_repeats::texture(&repeats_seen);
            }
            if is_tracked && one_pass {
                // mac: the page hashes taken with their subresources' (above), but
                // for the subresources that were not detiled or staged.
                for (sub, pi, h) in first_page_hashes {
                    if !failed_subs.contains(&sub) {
                        st.page_hashes[pi] = h;
                    }
                }
            } else if is_tracked {
                // Record page hashes for newly uploaded full subresources (only pages
                // wholly contained inside that subresource's span).
                let (mut again, mut again_bytes) = (0u64, 0u64);
                let t = clock();
                for sub in first_upload_subs {
                    if failed_subs.contains(&sub) {
                        continue;
                    }
                    let (a, b) = span(sub);
                    let p0 = (memory + a) / page;
                    let p1 = (memory + b).div_ceil(page);
                    for p in p0..p1 {
                        if p >= first_page && p - first_page < num_pages {
                            let pi = p - first_page;
                            let (olo, ohi) = page_range(pi);
                            if olo >= a && ohi <= b {
                                st.page_hashes[pi] = if st.unmapped.contains(&p) {
                                    1
                                } else {
                                    again += 1;
                                    again_bytes += (ohi - olo) as u64;
                                    hash_bytes(&tiled[olo..ohi])
                                };
                            }
                        }
                    }
                }
                step(Step::SubHash, t, again_bytes as usize);
                super::streaming::add(super::streaming::C::PagesAgain, again);
                super::streaming::add(super::streaming::C::PagesAgainBytes, again_bytes);
            }
            if is_tracked {
                // Commit changed page hashes unless an overlapping subresource failed.
                for &(pi, olo, ohi, h) in &changed_pages {
                    let failed = failed_subs.iter().any(|&sub| {
                        let (a, b) = span(sub);
                        olo < b && a < ohi
                    });
                    st.page_hashes[pi] = if failed { 0 } else { h };
                }
            }
            #[cfg(test)]
            if uploaded_any {
                TEST_UPLOADS.fetch_add(1, Ordering::Relaxed);
            }
            let _ = uploaded_any;
        }
        tiled_back(tiled_vec);
        if !self.tried.swap(true, Ordering::Relaxed) {
            for (count, n) in FIRST_UPLOADS.iter().zip([1, self.est_bytes, self.full_bytes]) {
                count.fetch_add(n, Ordering::Relaxed);
            }
        }
        self.sum.store(sum, Ordering::Relaxed);
        self.uploading.store(false, Ordering::Release);
    }
}

/// First uploads of textures from title memory: how many, their bytes as made
/// and with the levels `VICTORY_METAL_TEX_MIP_DROP` left out.
static FIRST_UPLOADS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// [`FIRST_UPLOADS`] since the last call.
pub(crate) fn take_first_uploads() -> [u64; 3] {
    FIRST_UPLOADS.each_ref().map(|n| n.swap(0, Ordering::Relaxed))
}

/// The textures uploaded from title memory that stand now (no targets; mip
/// handles' are in no table): how many, their bytes as made, and as they
/// would be with every level.
pub(crate) fn from_memory() -> [u64; 3] {
    let mut all = [0; 3];
    for shard in &TEXTURES {
        let map = shard.read().unwrap_or_else(|e| e.into_inner());
        for t in map.iter().flat_map(|m| m.values()).filter(|t| !t.target) {
            for (sum, n) in all.iter_mut().zip([1, t.est_bytes, t.full_bytes]) {
                *sum += n;
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_texture_rewritten_twice_in_a_row_is_one_the_title_keeps_rewriting() {
        let once = super::rewritten_again(0, 100);
        assert!(!super::often(once, 101), "once");
        let twice = super::rewritten_again(once, 104);
        assert!(super::often(twice, 105) && super::often(twice, 104 + super::REWRITE_GAP));
        assert!(!super::often(twice, 105 + super::REWRITE_GAP), "not any more");
        let later = super::rewritten_again(twice, 105 + super::REWRITE_GAP);
        assert!(!super::often(later, 106 + super::REWRITE_GAP), "from the start again");
    }

    /// `VICTORY_MIPS_ON_CARD` asked for and not applied: a large texture made
    /// from then on leaves out two levels or more, whatever
    /// `VICTORY_METAL_TEX_MIP_DROP` says; before, as many as it says. In a
    /// process of its own (the refusal is for the whole process).
    #[cfg(windows)]
    #[test]
    fn a_refused_mip_switch_cuts_the_textures_made_after() {
        const CHILD: &str = "VICTORY_TEST_REFUSED_MIPS";
        let name = "metal::texture::tests::a_refused_mip_switch_cuts_the_textures_made_after";
        if std::env::var_os(CHILD).is_none() {
            for asked in ["0", "1", "2", "3"] {
                let out = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", name, "--nocapture"])
                    .env(CHILD, asked)
                    .env("VICTORY_METAL_TEX_MIP_DROP", asked)
                    .env("VICTORY_METAL_TEX_MIP_KEEP_SCREEN", "0")
                    .output()
                    .expect("this test run again");
                let text = String::from_utf8_lossy(&out.stdout);
                assert!(out.status.success() && text.contains("1 passed"), "asked for {asked}: {text}{}", String::from_utf8_lossy(&out.stderr));
            }
            return;
        }
        let asked: u32 = std::env::var(CHILD).unwrap().parse().unwrap();
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(2048, 2048, 98, 1)).expect("desc");
        desc.mip_levels = 10;
        let cut = || mip_drop(0x7000_0000, &desc, kind::TWO, 1, 0, false, 10, crate::metal::format::mtl::BC7_RGBA_UNORM, 1 << 20);
        assert_eq!(cut(), asked);
        assert_eq!(crate::mips::not_applied(), (asked, asked.max(2)));
        assert_eq!(cut(), asked.max(2));
    }

    /// mac (`VICTORY_METAL_TEX_MIP_KEEP_SCREEN`, `super::mip_keep`): with the
    /// switch, a texture of a screen's size or a plain format keeps every
    /// level and one of the world's is cut as before; without it, all are
    /// cut as before.
    #[test]
    fn the_screen_rule_only_changes_mip_drop_with_its_switch() {
        const BC3_UNORM: u32 = 77;
        let desc = |w: u64, h: u32| {
            let (_, mut d) = crate::resource::texture_memory(crate::resource::test_texture(w, h, BC3_UNORM, 1)).expect("desc");
            d.mip_levels = 11;
            d
        };
        let drop_mips = |w: u64, h: u32, f: u64, keep: bool, mips: u32| {
            TEST_DROP.with(|c| c.set(2));
            super::super::mip_keep::TEST_KEEP.with(|c| c.set(Some(keep)));
            // Rule E off here (its count is the process's): `mip_keep`'s own test.
            super::super::mip_keep::TEST_FIRST_MIB.with(|c| c.set(Some(0)));
            let d = mip_drop(0x7000_0000, &desc(w, h), kind::TWO, 1, 0, false, mips, f, 1 << 20);
            TEST_DROP.with(|c| c.set(0));
            super::super::mip_keep::TEST_KEEP.with(|c| c.set(None));
            super::super::mip_keep::TEST_FIRST_MIB.with(|c| c.set(None));
            d
        };
        let drop = |w: u64, h: u32, f: u64, keep: bool| drop_mips(w, h, f, keep, 11);
        // Without the switch rule E is never asked, at its default 64 MiB
        // too: the loading phase's textures (frame 0 here) are cut as before.
        TEST_DROP.with(|c| c.set(2));
        super::super::mip_keep::TEST_KEEP.with(|c| c.set(Some(false)));
        let before = (0..3).map(|_| mip_drop(0x7000_0000, &desc(1024, 1024), kind::TWO, 1, 0, false, 9, mtl::BC7_RGBA_UNORM, 1 << 20)).collect::<Vec<_>>();
        TEST_DROP.with(|c| c.set(0));
        super::super::mip_keep::TEST_KEEP.with(|c| c.set(None));
        assert_eq!(before, [2, 2, 2], "no switch: the first screen's 1024² with 9 levels cut as before");
        // Rule D: 2048² BC with 12 levels (down to 1x1) is kept whole, with
        // 10 (down to 4x4, as the world's) it is cut; without the switch both are cut.
        assert_eq!(drop_mips(2048, 2048, mtl::BC3_RGBA, true, 12), 0, "a whole chain is kept");
        assert_eq!(drop_mips(2048, 2048, mtl::BC3_RGBA, true, 10), 2, "a chain to 4x4 is cut");
        assert_eq!(drop_mips(2048, 2048, mtl::BC3_RGBA, false, 12), 2, "no switch: cut as before");
        for keep in [false, true] {
            assert_eq!(drop(2048, 2048, mtl::BC3_RGBA, keep), 2, "the world is cut (switch {keep})");
            assert_eq!(drop(2048, 1024, mtl::BC7_RGBA_UNORM, keep), 2, "the world is cut (switch {keep})");
        }
        assert_eq!(drop(1920, 1080, mtl::BC3_RGBA_SRGB, false), 2, "no switch: cut as before");
        assert_eq!(drop(2048, 2048, mtl::RGBA8_UNORM, false), 2, "no switch: cut as before");
        assert_eq!(drop(1920, 1080, mtl::BC3_RGBA_SRGB, true), 0, "a screen's size is kept");
        assert_eq!(drop(2048, 2048, mtl::RGBA8_UNORM, true), 0, "a plain format is kept");
        // Small textures and short chains are left alone either way.
        assert_eq!(drop(512, 512, mtl::RGBA8_UNORM, false), 0);
    }

    #[test]
    fn the_sampled_checksum_sees_a_changed_sample_and_is_never_zero() {
        let mut bytes = vec![0u8; 8192];
        let a = sampled_sum(bytes.as_ptr() as usize, bytes.len());
        bytes[256] = 1;
        let b = sampled_sum(bytes.as_ptr() as usize, bytes.len());
        assert_ne!(a, b);
        assert_ne!(a, 0);
        assert_ne!(b, 0);
    }

    /// mac (`VICTORY_METAL_DETILE_FAST=1`, from macbox-gdk f69e6ff): the
    /// memory watched is from the first to the last byte of the levels a
    /// texture has, in every slice, and all of it where nothing is left out
    /// or the spans do not say.
    #[test]
    fn the_watched_span_is_the_levels_a_texture_has_in_every_slice() {
        let base = 0x1000_0000usize;
        let kib = |n: usize| n << 10;
        // One slice, four levels: 1 MiB, 256 KiB, 64 KiB, 64 KiB.
        let one = [(0, kib(1024)), (kib(1024), kib(1280)), (kib(1280), kib(1344)), (kib(1344), kib(1408))];
        let full = kib(1408);
        assert_eq!(watched_span(base, full, &one, 1, 4, 0), (base, full), "nothing left out");
        assert_eq!(watched_span(base, full, &one, 1, 4, 1), (base + kib(1024), kib(384)));
        assert_eq!(watched_span(base, full, &one, 1, 4, 2), (base + kib(1280), kib(128)));
        // Two slices, three levels each, slice after slice: from the first slice's level 1 to the
        // end of the second slice (its level 0 lies between).
        let two = [(0, kib(512)), (kib(512), kib(640)), (kib(640), kib(704)), (kib(704), kib(1216)), (kib(1216), kib(1344)), (kib(1344), kib(1408))];
        assert_eq!(watched_span(base, full, &two, 2, 3, 1), (base + kib(512), kib(896)));
        // No spans, a span past the memory, no level left: all of it; no memory: none.
        assert_eq!(watched_span(base, full, &[], 1, 4, 1), (base, full));
        assert_eq!(watched_span(base, kib(1344), &one, 1, 4, 1), (base, kib(1344)));
        assert_eq!(watched_span(base, full, &one, 1, 4, 4), (base, full));
        assert_eq!(watched_span(base, 0, &one, 1, 4, 1), (base, 0));
    }

    /// mac (`VICTORY_METAL_DETILE_FAST=1`, from macbox-gdk 5fc4f60): a page
    /// looked at again has [`hash_bytes`]' value whether it is compared with
    /// zeros first or not, and only a page that was and is all zeros is
    /// counted as not hashed.
    #[test]
    fn a_page_looked_at_again_has_the_hash_of_its_bytes_with_and_without_the_compare() {
        let page = crate::watch::PAGE;
        for n in (0..=96).chain([4095, 4096, 4097, page - 1, page, page + 1]) {
            let mut data = vec![0u8; n];
            let mut hits = 0;
            assert_eq!(page_hash_again(&data, 1, true, &mut hits), hash_bytes(&data));
            assert_eq!(hits, u64::from(n <= page), "{n} bytes of zeros that were zeros");
            assert_eq!(page_hash_again(&data, 1, false, &mut hits), 1);
            assert_eq!(page_hash_again(&data, 0x1234, true, &mut hits), 1, "zeros that were not");
            assert_eq!(hits, u64::from(n <= page), "counted without the switch, or for a page that was not zeros");
            for i in [0, n / 2, n.saturating_sub(1)] {
                if i < n {
                    data[i] = 128;
                    let expected = hash_bytes(&data);
                    assert_ne!(expected, 1);
                    assert_eq!(page_hash_again(&data, 1, true, &mut hits), expected, "{n} bytes, byte {i} written");
                    assert_eq!(page_hash_again(&data, expected, true, &mut hits), expected);
                    data[i] = 0;
                }
            }
            assert_eq!(hits, u64::from(n <= page));
        }
    }

    /// mac (`VICTORY_METAL_HASH_ONE_PASS=1`, from macbox-gdk 960466e): one
    /// pass gives a subresource's hash and its pages' as a call each gives
    /// them: pages of data and of zeros, a start and an end that are no
    /// pages, a tail that is no block, nothing but zeros, and ranges that do
    /// not fit the blocks.
    #[test]
    fn one_pass_hashes_a_subresource_and_its_pages_as_a_call_each_does() {
        let page = crate::watch::PAGE;
        let noise = |i: usize| ((i.wrapping_mul(2_654_435_761) >> 11) ^ i) as u8 | 1;
        for (head, pages, tail) in [(64, 3, 77), (0, 2, 0), (32, 1, 8), (256, 4, 31), (0, 0, 500), (96, 0, 0)] {
            let mut sub: Vec<u8> = (0..head + pages * page + tail).map(noise).collect();
            // Its second page all zeros.
            if pages >= 2 {
                sub[head + page..head + 2 * page].fill(0);
            }
            let ranges: Vec<(usize, usize, usize)> = (0..pages).map(|k| (10 + k, head + k * page, head + (k + 1) * page)).collect();
            let mut out = vec![(99, 7)];
            assert_eq!(hash_sub_and_pages(&sub, &ranges, &mut out), hash_bytes(&sub), "{head}+{pages} pages+{tail}");
            let apart: Vec<(usize, u64)> =
                std::iter::once((99, 7)).chain(ranges.iter().map(|&(index, lo, hi)| (index, hash_bytes(&sub[lo..hi])))).collect();
            assert_eq!(out, apart, "{head}+{pages} pages+{tail}: added to what was there");
            if pages >= 2 {
                assert_eq!(out[2], (11, 1), "a page of zeros");
            }
            // Every other page only: what lies between is hashed with the rest.
            let some: Vec<(usize, usize, usize)> = ranges.iter().copied().step_by(2).collect();
            let mut out = Vec::new();
            assert_eq!(hash_sub_and_pages(&sub, &some, &mut out), hash_bytes(&sub));
            assert!(out.iter().zip(&some).all(|(&(i, h), &(index, lo, hi))| i == index && h == hash_bytes(&sub[lo..hi])));
        }
        let zeros = vec![0u8; 2 * page + 128];
        let mut out = Vec::new();
        assert_eq!(hash_sub_and_pages(&zeros, &[(0, 64, 64 + page)], &mut out), 1);
        assert_eq!(out, [(0, 1)]);
        // Ranges that are no whole blocks from the start, or out of order: hashed apart.
        let sub: Vec<u8> = (0..3 * page).map(noise).collect();
        for ranges in [vec![(0, 13, 13 + page)], vec![(1, page, 2 * page), (0, 0, page)], vec![(0, 0, page), (1, page - 32, 2 * page)]] {
            let mut out = Vec::new();
            assert_eq!(hash_sub_and_pages(&sub, &ranges, &mut out), hash_bytes(&sub));
            let apart: Vec<(usize, u64)> = ranges.iter().map(|&(index, lo, hi)| (index, hash_bytes(&sub[lo..hi]))).collect();
            assert_eq!(out, apart);
        }
    }

    /// `VICTORY_METAL_HASH_MIX=1`: a page whose high bytes alone changed has another hash; without the switch some of those
    /// changes pass for none, which is what the switch is for. Either way zeros are 1 and one pass gives the same values.
    #[test]
    fn changes_of_high_bytes_alone_are_told_with_the_mix_and_missed_without() {
        let page = crate::watch::PAGE;
        let mut noise = 0x1234_5678_9abc_def1u64;
        let mut next = || {
            noise = noise.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            noise >> 32
        };
        let base: Vec<u8> = (0..page).map(|_| next() as u8).collect();
        let was = (hash_bytes_as::<false>(&base), hash_bytes_as::<true>(&base));
        // The highest bit of two words that follow each other in a lane: never told without the mix.
        for lane in 0..4 {
            for block in [0, 7, page / 32 - 2] {
                let mut changed = base.clone();
                (0..2).for_each(|k| changed[(block + k) * 32 + lane * 8 + 7] ^= 0x80);
                assert_eq!(hash_bytes_as::<false>(&changed), was.0, "lane {lane}, block {block}: told without the mix");
                assert_ne!(hash_bytes_as::<true>(&changed), was.1, "lane {lane}, block {block}: missed with the mix");
            }
        }
        // The alpha of the odd RGBA8 texels of one lane, from what it was to opaque or clear, in a few blocks.
        let mut missed = (0, 0);
        for _ in 0..3000 {
            let (mut changed, lane) = (base[..4096].to_vec(), next() as usize % 4);
            for _ in 0..2 + next() % 6 {
                changed[next() as usize % 128 * 32 + lane * 8 + 7] = if next() & 1 == 0 { 0 } else { 255 };
            }
            if changed[..] != base[..4096] {
                missed.0 += u32::from(hash_bytes_as::<false>(&changed) == hash_bytes_as::<false>(&base[..4096]));
                missed.1 += u32::from(hash_bytes_as::<true>(&changed) == hash_bytes_as::<true>(&base[..4096]));
            }
        }
        println!("of 3000 changes of high bytes: {} missed without the mix, {} with it", missed.0, missed.1);
        assert!(missed.0 > 0 && missed.1 == 0, "{missed:?}");
        // One byte anywhere, in the blocks and in the tail behind them.
        let short = &base[..137];
        for at in 0..short.len() {
            let mut changed = short.to_vec();
            changed[at] ^= 0x80;
            assert_ne!(hash_bytes_as::<true>(&changed), hash_bytes_as::<true>(short), "byte {at}");
        }
        // Zeros, and one pass over a subresource and its pages.
        assert_eq!(hash_bytes_as::<true>(&base[..0]), 1);
        assert_eq!(hash_bytes_as::<true>(&vec![0; page + 13]), 1);
        let sub: Vec<u8> = [&base[..96], &base, &vec![0; page], &base[..45]].concat();
        let mut out = Vec::new();
        assert_eq!(hash_sub_and_pages_as::<true>(&sub, &[(3, 96, 96 + page), (4, 96 + page, 96 + 2 * page)], &mut out), hash_bytes_as::<true>(&sub));
        assert_eq!(out, [(3, was.1), (4, 1)]);
    }

    /// `VICTORY_SLOT_TEXTURES`: a texture leaves for its age or is found by who kept it, never both, whichever is first.
    #[test]
    fn a_texture_found_is_not_let_go_meanwhile() {
        const AGE: u64 = 30;
        let t = bare_texture();
        // (In frame 0 a texture last used in frame 0 is not marked by the asking.)
        crate::frame::one_begun();
        // (Other tests may move the frame on: the texture's age is reckoned from one far ahead of all of them.)
        let old = || t.last_used.store(0, Ordering::SeqCst);
        let ahead = crate::frame::current() + 1000;
        old();
        assert!(t.leave(ahead, AGE) && !t.still_found());
        t.left.store(false, Ordering::SeqCst);
        t.last_used.store(ahead - AGE + 1, Ordering::SeqCst);
        assert!(!t.leave(ahead, AGE), "used {} frames ago", AGE - 1);
        assert!(t.still_found(), "it stayed, and is found");

        let gate = std::sync::Barrier::new(2);
        let (mut left, mut found) = (0, 0);
        std::thread::scope(|s| {
            let finder = s.spawn(|| {
                (0..20_000)
                    .map(|_| {
                        gate.wait();
                        let found = t.still_found();
                        gate.wait();
                        found
                    })
                    .collect::<Vec<_>>()
            });
            let leaves: Vec<bool> = (0..20_000)
                .map(|_| {
                    t.left.store(false, Ordering::SeqCst);
                    old();
                    gate.wait();
                    // Last used in frame 0 it is old enough, in any later one it is not, wherever other tests' frames are.
                    let leaves = t.leave(ahead, ahead);
                    gate.wait();
                    leaves
                })
                .collect();
            for (k, (leaves, is_found)) in leaves.into_iter().zip(finder.join().expect("the finder")).enumerate() {
                assert!(!(leaves && is_found), "round {k}: found and let go");
                left += u32::from(leaves);
                found += u32::from(is_found);
            }
        });
        println!("{left} times let go, {found} times found, of 20000");
    }

    /// A texture of the tests' own, with no Metal object behind it.
    fn bare_texture() -> Arc<MetalTexture> {
        Arc::new(MetalTexture {
            handle: 0,
            resource_id: 0,
            format: mtl::R32_UINT,
            console_format: 0,
            kind: kind::TWO,
            width: 4,
            height: 4,
            depth_or_layers: 1,
            mips: 1,
            samples: 1,
            target: false,
            gpu_written: AtomicBool::new(false),
            usage: 1,
            memory: 0x1234_0000,
            layout: None,
            spans: Vec::new(),
            watched: (0x1234_0000, 0),
            state: Mutex::new(RefreshState::default()),
            checked: AtomicU64::new(u64::MAX),
            sum: AtomicU64::new(0),
            uploading: AtomicBool::new(false),
            listed: AtomicBool::new(false),
            queued_untried: AtomicBool::new(false),
            live_slots: AtomicUsize::new(0),
            viewed: crate::metal::viewed_mips::Viewed::new(),
            follow: None,
            last_used: AtomicU64::new(0),
            est_bytes: 0,
            full_bytes: 0,
            tracked: Mutex::new(None),
            tracked_state: AtomicU8::new(2),
            tracked_bit: AtomicU32::new(u32::MAX),
            tried: AtomicBool::new(false),
            min_viewed_mip: AtomicU8::new(u8::MAX),
            needs_mip_upload: AtomicBool::new(false),
            rewrites: AtomicU64::new(0),
            views: RwLock::new(HashMap::new()),
            drop: 0,
            twin: OnceLock::new(),
            written: AtomicU64::new(u64::MAX),
            depth_use: AtomicU64::new(0),
            census: AtomicU8::new(0),
            lazy: None,
            successor: OnceLock::new(),
            left: AtomicBool::new(false),
            card: false,
            pool: None,
            apart: None,
        })
    }

    /// The same at `memory`; `target`: one the GPU writes ([`dead_targets`]).
    pub(super) fn bare_target(memory: usize, target: bool) -> Arc<MetalTexture> {
        let mut t = bare_texture();
        let bare = Arc::get_mut(&mut t).expect("held once");
        (bare.memory, bare.target) = (memory, target);
        t
    }

    /// mac (`VICTORY_METAL_UPLOAD_QUEUE=1`, from macbox-gdk 960466e): a texture
    /// its slots ask a first upload for is queued once until the queue is
    /// taken, and one viewed for the first time waits for the next look
    /// instead of taking the viewed list's lock.
    #[test]
    fn with_the_upload_queue_a_texture_is_queued_once_and_listed_at_the_look() {
        use crate::metal::streaming::{Switch, test_set};
        let _on = test_set(Switch::UploadQueue, true);
        let t = bare_texture();
        let of_mine = |list: &[Arc<MetalTexture>]| list.iter().filter(|x| Arc::ptr_eq(x, &t)).count();
        add_slot(&t);
        add_slot(&t);
        add_slot(&t);
        assert_eq!(t.live_slots.load(Ordering::Relaxed), 3);
        assert!(t.queued_untried.load(Ordering::Acquire) && t.listed.load(Ordering::Acquire));
        // Tests beside this one may take the queue: never more than one of it there.
        assert!(of_mine(&UNTRIED.lock().unwrap_or_else(|e| e.into_inner())) <= 1, "queued once for three slots");
        assert_eq!(of_mine(&NEW_VIEWED.lock().unwrap_or_else(|e| e.into_inner())), 1, "to be listed once");
        let entries_of_mine = |list: &[ViewedEntry]| list.iter().filter(|e| Arc::ptr_eq(&e.tex, &t)).count();
        assert_eq!(entries_of_mine(&VIEWED.read().unwrap_or_else(|e| e.into_inner())), 0, "not listed at the slot");
        // The queue is taken: the next slot queues it again.
        UNTRIED.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| !Arc::ptr_eq(x, &t));
        unqueued(std::slice::from_ref(&t));
        assert!(!t.queued_untried.load(Ordering::Acquire));
        add_slot(&t);
        assert!(t.queued_untried.load(Ordering::Acquire));
        assert_eq!(of_mine(&NEW_VIEWED.lock().unwrap_or_else(|e| e.into_inner())), 1, "listed already: not again");
        // The look lists it (into a list of the test's own).
        let mut viewed = Vec::new();
        list_new_viewed(&mut viewed);
        assert_eq!(entries_of_mine(&viewed), 1);
        assert_eq!(of_mine(&NEW_VIEWED.lock().unwrap_or_else(|e| e.into_inner())), 0);
        UNTRIED.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| !Arc::ptr_eq(x, &t));
    }

    /// mac (`VICTORY_METAL_TAKE_DIRTY_BATCH=1`, from macbox-gdk 25076a8,
    /// 60c3ac4): the textures of a look taken together give the work each
    /// gives taken on its own, look after look: the first look, nothing while
    /// nothing is written, the title's writes (into textures that share a
    /// 64 KiB page with others, and into memory with no write watch), a
    /// texture whose upload still runs (not taken, its pages put back), a
    /// tracker another thread holds (taken after the batch), and every
    /// texture one by one where another switch decides per take.
    #[test]
    fn dirty_pages_taken_together_are_what_each_texture_takes_on_its_own() {
        let name = "dirty_pages_taken_together_are_what_each_texture_takes_on_its_own";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        use crate::metal::streaming::{C, counted};
        const N: usize = 6;
        const RGBA8_UNORM: u32 = 28;
        let (_, desc) = crate::resource::texture_memory(crate::resource::test_texture(64, 64, RGBA8_UNORM, 1)).expect("desc");
        let size = crate::resource::texture_layout(&desc).expect("layout").planes[0].layout.size as usize;
        // A texture every 16 KiB at least: textures of 16 KiB share a 64 KiB page in fours.
        let step = size.next_multiple_of(0x4000);
        let page = crate::watch::PAGE;
        // The group's pool (write-watched, as the title's), its memory with no write watch, and its
        // textures: `N` in the pool, one more in the other memory.
        type Group = (usize, usize, Vec<Arc<MetalTexture>>);
        let group = || -> Group {
            let pool = crate::watch::tests::pool((N * step).div_ceil(page));
            let plain_len = size.next_multiple_of(page);
            // SAFETY: a fresh allocation of ours.
            let plain = unsafe { VirtualAlloc(std::ptr::null(), plain_len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
            assert_ne!(plain, 0);
            for (at, len) in [(pool, N * step), (plain, size)] {
                // SAFETY: inside the allocations above, which nothing guards yet.
                let bytes = unsafe { std::slice::from_raw_parts_mut(at as *mut u8, len) };
                for (i, b) in bytes.iter_mut().enumerate() {
                    *b = ((i.wrapping_mul(37) ^ (i >> 5)) | 1) as u8;
                }
            }
            let mut textures: Vec<Arc<MetalTexture>> =
                (0..N).map(|i| Arc::new(make(pool + i * step, &desc, 0, None).expect("a texture in the pool"))).collect();
            textures.push(Arc::new(make(plain, &desc, 0, None).expect("a texture of other memory")));
            (pool, plain, textures)
        };
        // A look's work: which texture, tracked, tried, the runs to copy and of zeros from the
        // start of the texture's allocation, the checksum.
        type Taken = (usize, bool, bool, Vec<(usize, usize)>, Vec<(usize, usize)>, u64);
        let described = |work: &[DirtyWork], g: &Group| -> Vec<Taken> {
            work.iter()
                .map(|dw| {
                    let which = g.2.iter().position(|t| Arc::ptr_eq(t, &dw.tex)).expect("one of the group's textures");
                    let base = if which == N { g.1 } else { g.0 };
                    let from_base = |runs: &[(usize, usize)]| runs.iter().map(|&(a, b)| (a - base, b - base)).collect::<Vec<_>>();
                    (which, dw.tracked, dw.tried, from_base(&dw.copy), from_base(&dw.zero), dw.sum)
                })
                .collect()
        };
        let alone = |g: &Group, frame: u64| -> Vec<DirtyWork> { g.2.iter().filter_map(|t| t.take_dirty(frame)).collect() };
        let together = |g: &Group, frame: u64| -> Vec<DirtyWork> {
            let todo: Vec<&Arc<MetalTexture>> = g.2.iter().collect();
            take_dirty_batch(frame, &todo)
        };
        // The uploads made (not submitted): each texture is tried, and may be taken again.
        let finish = |work: Vec<DirtyWork>| {
            let mut cmds = Vec::new();
            let mut batch = StagingBatch::default();
            for dw in &work {
                dw.tex.detile_dirty(dw, &mut cmds, &mut batch);
            }
            drop(batch.finish());
        };
        let write = |g: &Group, which: usize, at: usize, value: u8| {
            let base = if which == N { g.1 } else { g.0 + which * step };
            // SAFETY: inside the texture's memory; a guarded page faults, and the handler opens it.
            unsafe { ((base + at) as *mut u8).write_volatile(value) };
        };
        let (a, b) = (group(), group());
        // Both ways, and the same work asked of both.
        let both = |frame: u64, what: &str| -> Vec<Taken> {
            let (wa, wb) = (alone(&a, frame), together(&b, frame));
            let (da, db) = (described(&wa, &a), described(&wb, &b));
            assert_eq!(db, da, "{what}: together, and one by one");
            finish(wa);
            finish(wb);
            da
        };

        let before = (counted(C::TakeBatched), counted(C::TakeBatches), counted(C::TakeAloneUntracked));
        let first = both(1, "the first look");
        assert_eq!(first.len(), N + 1, "every texture has its first upload");
        assert!(first[..N].iter().all(|w| w.1 && !w.2 && !w.3.is_empty()), "the pool's textures are tracked: {first:?}");
        assert!(!first[N].1 && first[N].5 != 0, "the other memory has no write watch: its checksum");
        assert!(counted(C::TakeBatched) >= before.0 + N as u64 && counted(C::TakeBatches) > before.1, "taken together");
        assert!(counted(C::TakeAloneUntracked) > before.2, "the untracked one by itself");

        assert!(both(2, "nothing written").is_empty(), "nothing changed");

        for g in [&a, &b] {
            write(g, 1, 8, 0x5a);
            write(g, 4, 100, 0x5b);
            write(g, N, 256, 0x5c);
        }
        let written = both(3, "the title wrote");
        for which in [1, 4, N] {
            assert!(written.iter().any(|w| w.0 == which && w.2), "texture {which} is taken again: {written:?}");
        }

        // An upload of texture 2 still runs: it is not taken, and its pages are put back.
        for g in [&a, &b] {
            g.2[2].uploading.store(true, Ordering::Release);
            write(g, 2, 16, 0x5d);
        }
        let running = both(4, "an upload still runs");
        assert!(running.iter().all(|w| w.0 != 2), "taken while its upload runs: {running:?}");
        for g in [&a, &b] {
            g.2[2].uploading.store(false, Ordering::Release);
        }
        let put_back = both(5, "the pages put back");
        assert!(put_back.iter().any(|w| w.0 == 2 && !w.3.is_empty()), "its pages were not put back: {put_back:?}");

        // Another thread holds texture 3's tracker while the batch is made: taken after it.
        let busy = counted(C::TakeAloneBusy);
        for g in [&a, &b] {
            write(g, 3, 32, 0x5e);
        }
        let wa = alone(&a, 6);
        let wb = std::thread::scope(|s| {
            let (locked, is_locked) = std::sync::mpsc::channel();
            let held = &b.2[3];
            s.spawn(move || {
                let _tracker = held.tracked.lock().unwrap_or_else(|e| e.into_inner());
                let _ = locked.send(());
                std::thread::sleep(std::time::Duration::from_millis(300));
            });
            is_locked.recv().expect("the other thread holds the tracker");
            together(&b, 6)
        });
        let (da, db) = (described(&wa, &a), described(&wb, &b));
        assert_eq!(db, da, "a tracker another thread held");
        assert!(da.iter().any(|w| w.0 == 3), "texture 3 is taken: {da:?}");
        assert!(counted(C::TakeAloneBusy) > busy, "not counted as taken after the batch");
        finish(wa);
        finish(wb);

        // `VICTORY_NMT_PAGES` decides per take: every texture is taken one by one.
        let by_switch = counted(C::TakeAloneSwitch);
        for g in [&a, &b] {
            write(g, 0, 64, 0x5f);
        }
        crate::nmt_pages::tests::set(Some("views"));
        let wa = alone(&a, 7);
        let wb = together(&b, 7);
        crate::nmt_pages::tests::set(None);
        let (da, db) = (described(&wa, &a), described(&wb, &b));
        assert_eq!(db, da, "another switch decides per take");
        assert!(da.iter().any(|w| w.0 == 0), "texture 0 is taken: {da:?}");
        assert!(counted(C::TakeAloneSwitch) > by_switch + N as u64, "every texture of the look, one by one");
        finish(wa);
        finish(wb);

        // A look of one texture has nothing to take together.
        let one = counted(C::TakeAloneOne);
        assert!(take_dirty_batch(8, &[&b.2[0]]).is_empty(), "nothing written since");
        assert!(counted(C::TakeAloneOne) > one);

        for (pool, plain, textures) in [a, b] {
            drop(textures);
            crate::watch::tests::free(pool);
            // SAFETY: ours, no longer used.
            unsafe { VirtualFree(plain as *mut _, 0, MEM_RELEASE) };
        }
    }

    /// mac (`VICTORY_METAL_DETILE_FAST=1`, from macbox-gdk 68188b2): a look's
    /// work is weighed by the bytes to read (the pages written of a texture
    /// uploaded before, all of a first upload or of memory with no write
    /// watch), and by the texels without the switch.
    #[test]
    fn a_looks_work_is_weighed_by_the_bytes_to_read_with_detile_fast() {
        let tex = bare_texture();
        let work = |tracked: bool, tried: bool, copy: Vec<(usize, usize)>| DirtyWork { tex: tex.clone(), tracked, tried, copy, zero: Vec::new(), sum: 0 };
        let page = crate::watch::PAGE;
        let again = work(true, true, vec![(0, page), (3 * page, 5 * page)]);
        assert_eq!(detile_weight(&again, false), 16, "4x4 texels");
        assert_eq!(detile_weight(&again, true), 3 * page as u64, "the pages written");
        assert_eq!(detile_weight(&work(true, true, Vec::new()), true), 4096, "never nothing");
        // A first upload and memory with no write watch: the texture's bytes (none known here).
        assert_eq!(detile_weight(&work(true, false, vec![(0, page)]), true), tex.est_bytes.max(4096));
        assert_eq!(detile_weight(&work(false, true, vec![(0, page)]), true), tex.est_bytes.max(4096));
    }

    /// mac (`VICTORY_METAL_SWEEP_SPREAD=1`): [`SWEEP`] parts, from any one
    /// on, look through every map once; without parts all of them at once.
    #[test]
    fn a_spread_look_goes_through_every_map_once_a_round() {
        assert!(sweep_maps(None).eq(0..TEXTURE_SHARDS));
        for start in [0, 7, SWEEP - 1] {
            let mut seen = vec![0; TEXTURE_SHARDS];
            (start..start + SWEEP).flat_map(|n| sweep_maps(Some(n % SWEEP))).for_each(|i| seen[i] += 1);
            assert!(seen.iter().all(|&n| n == 1), "{seen:?}");
        }
        // (No part has more than one map over its share.)
        let most = (0..SWEEP).map(|p| sweep_maps(Some(p)).count()).max();
        assert_eq!(most, Some(TEXTURE_SHARDS.div_ceil(SWEEP as usize)));
        // The parts come in turn.
        let first = next_sweep_part();
        assert!((1..2 * SWEEP).all(|n| next_sweep_part() == (first + n) % SWEEP));
    }

    /// mac (`VICTORY_METAL_LET_GO_SPREAD=1`): in portions the same textures go
    /// as all at once, the longest unused first and down to the same mark; one
    /// used since the decision stays, and one forgotten since counts as gone.
    #[test]
    fn a_letting_go_in_portions_lets_go_of_what_one_at_once_does() {
        let (_, desc) = crate::resource::texture_memory(crate::resource::test_texture(4, 4, 28, 0)).expect("desc");
        const FRAME: u64 = 1000;
        let limits = super::super::evict_limits::Limits { unused_high: 0, unused_low: 2, total_high: 100, min_age: 30 };
        // Six textures of a byte in six maps, the first unused the longest (nothing reads their memory).
        let six = |base: usize| -> Vec<Cold> {
            (0..6)
                .map(|i| {
                    let memory = base + (i << 16);
                    let key = (crate::resource::memory_key(memory as u64, &desc).expect("a key"), 0);
                    let t = bare_texture();
                    t.last_used.store(i as u64 + 1, Ordering::Relaxed);
                    texture_shard(memory).write().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(key, t);
                    BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(memory).or_default().push(key);
                    (i as u64 + 1, key, memory, 1)
                })
                .collect()
        };
        let find = |c: &Cold| texture_shard(c.2).read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|m| m.get(&c.1).cloned());
        let left = |cold: &[Cold]| -> Vec<usize> {
            let by = BY_MEMORY.lock().unwrap_or_else(|e| e.into_inner());
            let known = |c: &Cold| by.as_ref().is_some_and(|b| b.contains_key(&c.2));
            assert!(cold.iter().all(|c| known(c) == find(c).is_some()), "the index and the maps differ");
            (0..cold.len()).filter(|&i| find(&cold[i]).is_some()).collect()
        };
        let used = |c: &Cold| find(c).expect("there").live_slots.store(1, Ordering::Release);

        let cold = six(0x7e_0000_0000);
        used(&cold[1]);
        let mut at_once = LettingGo::new(cold.clone(), 6, 0, false);
        assert!(at_once.portion(FRAME, usize::MAX, limits));
        assert_eq!((left(&cold), at_once.gone, at_once.frames), (vec![1, 5], (4, 4), 1));
        cold.iter().for_each(|c| forget_at(c.2 as u64));

        // mac (`VICTORY_METAL_GOVERNOR=1`): under the marks what is asked for goes and no more; over them the greater of the two.
        let cold = six(0x7e_2000_0000);
        let mut asked = LettingGo::new(cold.clone(), 6, 0, false).and_for_target(false, 2);
        assert!(asked.portion(FRAME, usize::MAX, limits));
        assert_eq!((left(&cold), asked.gone), (vec![2, 3, 4, 5], (2, 2)));
        let mut marks = LettingGo::new(cold[2..].to_vec(), 4, 0, false).and_for_target(true, 1);
        assert!(marks.portion(FRAME, usize::MAX, limits));
        assert_eq!((left(&cold), marks.gone), (vec![4, 5], (2, 2)));
        let mut all = LettingGo::new(cold[4..].to_vec(), 2, 0, false).and_for_target(true, 100);
        assert!(all.portion(FRAME, usize::MAX, limits));
        assert_eq!((left(&cold), all.gone), (vec![], (2, 2)));

        let cold = six(0x7e_1000_0000);
        let mut going = LettingGo::new(cold.clone(), 6, 0, true);
        used(&cold[1]);
        assert!(!going.portion(FRAME, 2, limits));
        assert_eq!(left(&cold), [1, 2, 3, 4, 5]);
        forget_at(cold[2].2 as u64);
        assert!(!going.portion(FRAME + 1, 2, limits));
        assert_eq!(left(&cold), [1, 4, 5]);
        // (Down to the mark in the middle of a portion.)
        assert!(going.portion(FRAME + 2, 2, limits));
        assert_eq!((left(&cold), going.gone, going.frames), (vec![1, 5], (3, 3), 3));
        // One used less than `min_age` frames ago stays; the end of the list is an end too.
        let mut young = LettingGo::new(vec![cold[5]], 6, 0, true);
        assert!(young.portion(6 + 29, 2, limits));
        assert_eq!((left(&cold), young.gone), (vec![1, 5], (0, 0)));
        cold.iter().for_each(|c| forget_at(c.2 as u64));
    }

    /// mac (from macbox-gdk 68188b2): a texture is in the map of its memory's
    /// 64 KiB page and no other, is found there again, and is forgotten there
    /// with the textures of other memory left.
    #[test]
    fn a_texture_is_kept_in_the_map_of_its_memory_alone() {
        let name = "a_texture_is_kept_in_the_map_of_its_memory_alone";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        let (_, desc) = crate::resource::texture_memory(crate::resource::test_texture(64, 64, 28, 0)).expect("desc");
        // SAFETY: a fresh allocation of ours (64 KiB pages next to each other).
        let at = unsafe { VirtualAlloc(std::ptr::null(), 2 << 16, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(at, 0);
        let (a, b) = (at, at + (1 << 16));
        assert!(!std::ptr::eq(texture_shard(a), texture_shard(b)), "pages next to each other share a map");
        assert!(std::ptr::eq(texture_shard(a), texture_shard(a + 0xfff0)), "one page, two maps");
        assert!(std::ptr::eq(texture_shard(a), texture_shard(a + (TEXTURE_SHARDS << 16))));
        let (ta, tb) = (texture_of(a, &desc).expect("a texture"), texture_of(b, &desc).expect("a texture"));
        assert!(!Arc::ptr_eq(&ta, &tb));
        assert!(Arc::ptr_eq(&texture_of(a, &desc).expect("a texture"), &ta), "made again");
        // The maps that hold `t`.
        let held = |t: &Arc<MetalTexture>| -> Vec<usize> {
            (0..TEXTURE_SHARDS)
                .filter(|&i| {
                    let map = TEXTURES[i].read().unwrap_or_else(|e| e.into_inner());
                    map.as_ref().is_some_and(|m| m.values().any(|x| Arc::ptr_eq(x, t)))
                })
                .collect()
        };
        let index = |memory: usize| (memory >> 16) & (TEXTURE_SHARDS - 1);
        assert_eq!(held(&ta), [index(a)]);
        assert_eq!(held(&tb), [index(b)]);
        forget_at(a as u64);
        assert!(held(&ta).is_empty(), "not forgotten");
        assert_eq!(held(&tb), [index(b)], "the other memory's texture went with it");
        let again = texture_of(a, &desc).expect("a texture");
        assert!(!Arc::ptr_eq(&again, &ta), "the forgotten texture was found");
        assert_eq!(held(&again), [index(a)]);
        // The look for cold textures goes through every map (nothing is cold or over the marks here).
        evict_unused(crate::frame::current(), None);
        assert_eq!((held(&again), held(&tb)), (vec![index(a)], vec![index(b)]));
        // Nor does it let them go by parts.
        for part in 0..SWEEP {
            evict_unused(crate::frame::current(), Some(part));
        }
        assert_eq!((held(&again), held(&tb)), (vec![index(a)], vec![index(b)]));
        forget_at(a as u64);
        forget_at(b as u64);
        assert!(held(&again).is_empty() && held(&tb).is_empty());
        drop((ta, tb, again));
        // SAFETY: ours, no longer used.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// mac (`VICTORY_METAL_DETILE_FAST=1`, from macbox-gdk f69e6ff, 5fc4f60):
    /// a texture that leaves out its finest level is write-watched over the
    /// levels it has: the title's write to the level left out is no look,
    /// where without the switch it is one that uploads nothing. A written
    /// page whose bytes did not change plans nothing, a page of zeros among
    /// them found so without a hash, and a changed page is uploaded as
    /// without the switch.
    #[test]
    fn with_detile_fast_only_the_levels_a_texture_has_are_watched_and_a_clean_look_plans_nothing() {
        let name = "with_detile_fast_only_the_levels_a_texture_has_are_watched_and_a_clean_look_plans_nothing";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        use crate::metal::streaming::{C, Switch, counted_here as counted, test_set};
        const RGBA8_UNORM: u32 = 28;
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(1024, 1024, RGBA8_UNORM, 1)).expect("desc");
        desc.mip_levels = 6;
        let size = crate::resource::texture_layout(&desc).expect("layout").planes[0].layout.size as usize;
        let page = crate::watch::PAGE;
        // A texture in a pool of its own (write-watched, as the title's), one level left out.
        let made = |fast: bool| -> (usize, Arc<MetalTexture>) {
            let pool = crate::watch::tests::pool(size.div_ceil(page));
            // SAFETY: the pool, which nothing guards yet.
            let bytes = unsafe { std::slice::from_raw_parts_mut(pool as *mut u8, size) };
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = ((i.wrapping_mul(37) ^ (i >> 5)) | 1) as u8;
            }
            let _switch = test_set(Switch::DetileFast, fast);
            TEST_DROP.with(|c| c.set(1));
            let t = make(pool, &desc, 0, None).expect("a texture in the pool");
            TEST_DROP.with(|c| c.set(0));
            assert_eq!(t.drop, 1, "no level left out");
            (pool, Arc::new(t))
        };
        // The uploads recorded for `work` (not submitted).
        let detiled = |work: DirtyWork| -> usize {
            let mut cmds = Vec::new();
            let mut batch = StagingBatch::default();
            work.tex.detile_dirty(&work, &mut cmds, &mut batch);
            drop(batch.finish());
            cmds.len()
        };
        let write = |at: usize, value: u8| {
            // SAFETY: inside a pool; a guarded page faults, and the handler opens it.
            unsafe { (at as *mut u8).write_volatile(value) }
        };

        let on = test_set(Switch::DetileFast, true);
        let (pool, t) = made(true);
        let (start, len) = t.watched;
        let levels: Vec<(usize, usize)> = (1..t.mips as usize).map(|mip| t.spans[mip]).collect();
        let (lo, hi) = (levels.iter().map(|s| s.0).min().expect("levels"), levels.iter().map(|s| s.1).max().expect("levels"));
        assert_eq!((start, len), (pool + lo, hi - lo), "watched: the levels it has");
        assert!(len < size, "all of it is watched");
        // A page of level 0 that holds nothing of the levels it has, and a page wholly in level 1.
        let (zero_lo, zero_hi) = t.spans[0];
        let left_out = (pool + zero_lo).div_ceil(page) * page;
        assert!(left_out + page <= pool + zero_hi && (left_out + page <= start || left_out >= start + len), "no such page");
        let (one_lo, one_hi) = t.spans[1];
        let kept = (pool + one_lo).div_ceil(page) * page;
        assert!(kept + 2 * page <= pool + one_hi, "level 1 holds no two whole pages");
        // The second of them all zeros from the start.
        // SAFETY: inside the pool, which nothing guards yet.
        unsafe { std::slice::from_raw_parts_mut((kept + page) as *mut u8, page) }.fill(0);

        let first = t.take_dirty(1).expect("the first look");
        assert!(first.tracked && !first.tried);
        assert!(first.copy.iter().all(|&(a, b)| a >= start && b <= start + len), "pages that are not watched were taken: {:?}", first.copy);
        assert!(detiled(first) > 0, "nothing uploaded at the first look");
        assert!(t.take_dirty(2).is_none(), "nothing was written");
        // The title writes the level left out: not seen.
        write(left_out + 8, 0x5a);
        assert!(t.take_dirty(3).is_none(), "a write to the level left out was taken");
        // It writes what is there already, into a page of data and into the page of zeros.
        // SAFETY: inside the pool.
        let there = unsafe { ((kept + 16) as *const u8).read_volatile() };
        write(kept + 16, there);
        write(kept + page + 16, 0);
        let (zeros, clean) = (counted(C::ZeroPages), counted(C::CleanLooks));
        let same = t.take_dirty(4).expect("the pages written are taken");
        assert!(same.tried && !same.copy.is_empty());
        assert_eq!(detiled(same), 0, "the same bytes were uploaded again");
        assert!(counted(C::CleanLooks) > clean, "the look planned its uploads");
        assert!(counted(C::ZeroPages) > zeros, "the page of zeros was hashed");
        // It writes other bytes into both: uploaded.
        write(kept + 16, there ^ 0x80);
        write(kept + page + 16, 0x5b);
        let clean = counted(C::CleanLooks);
        let changed = t.take_dirty(5).expect("the pages written are taken");
        assert!(detiled(changed) > 0, "changed pages were not uploaded");
        assert_eq!(counted(C::CleanLooks), clean, "a look with changed pages counted as clean");
        assert!(t.take_dirty(6).is_none(), "nothing was written since");
        drop(on);

        // Without the switch: all of the memory is watched, and the write to the level left
        // out is a look, which uploads nothing; the same bytes written again upload nothing,
        // and nothing is counted.
        let _off = test_set(Switch::DetileFast, false);
        let (pool_off, u) = made(false);
        assert_eq!(u.watched, (pool_off, size));
        let first = u.take_dirty(1).expect("the first look");
        assert!(detiled(first) > 0);
        write(pool_off + (left_out - pool) + 8, 0x5a);
        let seen = u.take_dirty(2).expect("without the switch a write to the level left out is taken");
        let (zeros, clean) = (counted(C::ZeroPages), counted(C::CleanLooks));
        assert_eq!(detiled(seen), 0, "a level left out was uploaded");
        let kept_off = pool_off + (kept - pool);
        // SAFETY: inside the pool.
        let there = unsafe { ((kept_off + 16) as *const u8).read_volatile() };
        write(kept_off + 16, there);
        let same = u.take_dirty(3).expect("the page written is taken");
        assert_eq!(detiled(same), 0, "the same bytes were uploaded again");
        assert_eq!((counted(C::ZeroPages), counted(C::CleanLooks)), (zeros, clean), "counted without the switch");

        drop((t, u));
        crate::watch::tests::free(pool);
        crate::watch::tests::free(pool_off);
    }

    #[test]
    fn bc_compressed_textures_detile_and_upload_all_mips_including_sub_block_tails() {
        let name = "bc_compressed_textures_detile_and_upload_all_mips_including_sub_block_tails";
        let Some(m) = super::super::metal() else {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        };
        // BC7_UNORM (98), BC1_UNORM (71), BC3_UNORM (77) including non-power-of-two and 1x1/2x2 mips.
        for &(dxgi, width, height, mips) in &[(98u32, 32u64, 32u32, 6u16), (71, 20, 12, 5), (77, 16, 16, 5)] {
            let res = crate::resource::test_texture(width, height, dxgi, 0);
            let (_, mut desc) = crate::resource::texture_memory(res).expect("test texture desc");
            desc.mip_levels = mips;
            let layout = crate::resource::texture_layout(&desc).expect("BC layout").planes[0].layout.clone();
            let len = (layout.size as usize).next_multiple_of(1 << 16);
            // SAFETY: a fresh allocation of ours.
            let mem = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) }.cast::<u8>();
            assert!(!mem.is_null());
            // Fill with non-zero pattern so every mip uploads.
            // SAFETY: inside `mem`.
            unsafe {
                let s = std::slice::from_raw_parts_mut(mem, layout.size as usize);
                for (i, b) in s.iter_mut().enumerate() {
                    *b = ((i.wrapping_mul(37) ^ (i >> 5)) | 1) as u8;
                }
            }
            let tex = make(mem as usize, &desc, 0, None).expect("Metal BC texture");
            let mut stream = Stream::default();
            let before_fail = TEST_DETILE_FAILS.load(Ordering::Relaxed);
            let before_ok = TEST_UPLOADS.load(Ordering::Relaxed);
            let staging = tex.refresh(1, &mut stream);
            assert!(staging.is_some(), "dxgi={dxgi} {width}x{height} mips={mips} should produce staging");
            assert_eq!(TEST_DETILE_FAILS.load(Ordering::Relaxed), before_fail, "dxgi={dxgi} had detile failures");
            assert!(TEST_UPLOADS.load(Ordering::Relaxed) > before_ok, "dxgi={dxgi} should record upload");
            let errors_before = m.errors();
            let serial = m.submit(&mut stream).expect("submit BC upload");
            assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial, "BC upload timed out");
            assert_eq!(m.errors(), errors_before, "Metal rejected BC upload for dxgi={dxgi}");
            drop(staging);
            drop(tex);
            // SAFETY: ours, no longer used.
            unsafe { VirtualFree(mem.cast(), 0, MEM_RELEASE) };
        }
    }

    /// `VICTORY_METAL_RT_LAZY_USAGE`: a colour render target is made without
    /// shader write and pixel format views; a view in its own format does
    /// not promote it, an unordered use does, once, keeping its texels and
    /// handing its views and its place in `TEXTURES` to the promoted
    /// texture; a view in another layout promotes another; the next
    /// submission rewrites the slots first.
    #[test]
    fn a_lazy_render_target_is_promoted_once_with_its_texels_and_views() {
        let name = "a_lazy_render_target_is_promoted_once_with_its_texels_and_views";
        let Some(m) = super::super::metal() else {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        };
        let alloc = || {
            // SAFETY: a fresh allocation of ours (left to the process: the textures keep its address).
            let at = unsafe { VirtualAlloc(std::ptr::null(), 1 << 16, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            assert!(!at.is_null());
            at as usize
        };
        // R8G8B8A8_UNORM, 64x64, a render target.
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(64, 64, 28, 0)).expect("desc");
        desc.flags = RENDER_TARGET;
        let (mem, mem2) = (alloc(), alloc());
        TEST_LAZY.with(|c| c.set(true));
        let t = texture_of(mem, &desc).expect("target");
        let t2 = texture_of(mem2, &desc).expect("target");
        TEST_LAZY.with(|c| c.set(false));
        assert!(t.lazy.is_some(), "not made lazily");
        assert_eq!(t.usage & (2 | 0x10), 0, "made with shader write or pixel format views");
        let same: ViewKey = (t.format, kind::TWO_ARRAY, 0, 1, 0, 1, 0);
        let old_view = t.view(same).expect("a view in its own format");
        assert!(t.promoted().is_none(), "a view in its own format promoted it");
        let mut s = Stream::default();
        let clear = super::super::stream::Attachment { texture: t.handle, load: 1, ..Default::default() };
        s.pass(&[(clear, [0.25, 0.5, 0.75, 1.0])], None, None, (64, 64), 1, 1);
        s.end_pass();
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial, "the clear timed out");
        note_unordered(&t);
        let n = t.promoted().expect("an unordered use did not promote it");
        assert_eq!(n.usage & (2 | 0x10), 2 | 0x10, "promoted without both flags");
        assert!(n.lazy.is_none());
        assert!(Arc::ptr_eq(&texture_of(mem, &desc).expect("target"), &n), "TEXTURES still has the old texture");
        note_unordered(&n);
        assert!(n.promoted().is_none(), "promoted twice");
        let new_view = t.view(same).expect("view");
        assert_ne!(new_view.handle, old_view.handle, "the old texture's view");
        assert_eq!(new_view.handle, n.view(same).expect("view").handle, "not the promoted texture's view");
        // (The slots to rewrite are the process's, and any submission rewrites
        // them: another test's, come between the promotion and this look, had
        // this read false in one run of five of the tests under "metal::",
        // 14 Dec 2026. So it must hold only when no submission but this
        // test's own came between its two.)
        let waiting = repoints_waiting();
        let cleared = serial;
        let out = alloc();
        let w = m.wrap(out as *const u8, 1 << 16).expect("wrap");
        let mut s = Stream::default();
        s.download(n.handle, 0, 0, [0; 3], [64, 64, 1], w.handle, 0, 256, 256 * 64);
        let serial = m.submit(&mut s).expect("submit");
        assert!(waiting || serial > cleared + 1, "the promotion left no slots to rewrite");
        assert!(!repoints_waiting(), "the submission did not rewrite the slots first");
        assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial, "the download timed out");
        // SAFETY: the GPU is done with it.
        let texels = unsafe { std::slice::from_raw_parts(out as *const u8, 64 * 64 * 4) };
        for px in texels.chunks(4) {
            assert!(px[0].abs_diff(64) <= 1 && px[1].abs_diff(128) <= 1 && px[2].abs_diff(191) <= 1 && px[3] == 255, "texels lost: {px:?}");
        }
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        // A view in another layout promotes the other one.
        assert!(t2.view((mtl::R32_UINT, kind::TWO, 0, 1, 0, 1, 0)).is_some());
        assert!(t2.promoted().is_some(), "a view in another layout did not promote it");
        m.release(w.handle);
    }

    /// mac (`VICTORY_METAL_RT_LAZY_UNORDERED`): a target whose resource has unordered access is made without shader
    /// write, stays so for each look-up by that resource and each view in its own format, and is promoted, its texels
    /// kept, by an unordered use; the next of its shape is made as without the switch.
    #[test]
    fn a_target_with_unordered_access_is_promoted_by_a_write_and_not_by_a_look_up() {
        let name = "a_target_with_unordered_access_is_promoted_by_a_write_and_not_by_a_look_up";
        let Some(m) = super::super::metal() else {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        };
        let alloc = || {
            // SAFETY: a fresh allocation of ours (left to the process: the textures keep its address).
            let at = unsafe { VirtualAlloc(std::ptr::null(), 1 << 17, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
            assert!(!at.is_null());
            at as usize
        };
        // R8G8B8A8_UNORM, 72x64 (a shape of this test's own), a render target with unordered access.
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(72, 64, 28, 0)).expect("desc");
        desc.flags = RENDER_TARGET | UNORDERED;
        let format = pixel(&desc);
        let usual = texture_of(alloc(), &desc).expect("target");
        assert!(usual.lazy.is_none() && usual.usage & 2 != 0, "without the switch it has shader write");
        super::super::rt_unordered::ASKED.with(|a| a.set(Some((72, 64, format))));
        let mem = alloc();
        let t = texture_of(mem, &desc).expect("target");
        assert_eq!(t.usage & (2 | 0x10), 0, "made with shader write or pixel format views");
        assert!(t.compressed_unordered() && would_promote(&t));
        for _ in 0..2 {
            assert!(Arc::ptr_eq(&texture_of(mem, &desc).expect("target"), &t), "a look-up made another");
        }
        assert!(t.view((t.format, kind::TWO, 0, 1, 0, 1, 0)).is_some() && t.promoted().is_none(), "promoted by a view in its own format");
        let mut s = Stream::default();
        let clear = super::super::stream::Attachment { texture: t.handle, load: 1, ..Default::default() };
        s.pass(&[(clear, [0.25, 0.5, 0.75, 1.0])], None, None, (72, 64), 1, 1);
        s.end_pass();
        m.submit(&mut s).expect("submit");
        note_unordered(&t);
        let n = t.promoted().expect("an unordered use did not promote it");
        assert_eq!(n.usage & (2 | 0x10), 2 | 0x10, "promoted without both flags");
        assert!(!t.compressed_unordered() && !n.compressed_unordered());
        assert!(Arc::ptr_eq(&texture_of(mem, &desc).expect("target"), &n), "TEXTURES still has the old texture");
        let out = alloc();
        let w = m.wrap(out as *const u8, 1 << 16).expect("wrap");
        let mut s = Stream::default();
        s.download(n.handle, 0, 0, [0; 3], [72, 64, 1], w.handle, 0, 512, 512 * 64);
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial, "the download timed out");
        // SAFETY: the GPU is done with it.
        let texels = unsafe { std::slice::from_raw_parts(out as *const u8, 512 * 64) };
        for px in texels.chunks(512).flat_map(|row| row[..72 * 4].chunks(4)) {
            assert!(px[0].abs_diff(64) <= 1 && px[1].abs_diff(128) <= 1 && px[2].abs_diff(191) <= 1 && px[3] == 255, "texels lost: {px:?}");
        }
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let next = texture_of(alloc(), &desc).expect("target");
        super::super::rt_unordered::ASKED.with(|a| a.set(None));
        assert!(next.lazy.is_none() && next.usage & 2 != 0, "one of a shape that was written is made without shader write again");
        m.release(w.handle);
    }

    /// mac (`VICTORY_METAL_ALIAS_SHARE=1` in the shell's environment: the
    /// switch is read once; skipped without it; the review of c83590db,
    /// Z1, Z2 and Z6). The title gives its pool of render targets back and
    /// reserves it again: a texture placed for the placement before is found
    /// by neither path, one asked for again is made in the new layout, one
    /// never asked for again leaves the table all the same, and the heap of
    /// the placement before (the new layout did not fit in it) goes back to
    /// the system with the last texture in it.
    #[test]
    fn a_pool_reserved_again_leaves_no_texture_of_the_placement_before() {
        use super::super::poolheap;
        let name = "a_pool_reserved_again_leaves_no_texture_of_the_placement_before";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        if !poolheap::share() {
            println!("SKIPPED {name}: VICTORY_METAL_ALIAS_SHARE=1 is not set");
            return;
        }
        let _turn = poolheap::test_turn();
        const PAGE: usize = 1 << 16;
        const LEN: usize = 64 * PAGE;
        // SAFETY: a fresh allocation of ours (left to the process: the textures keep its address).
        let base = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        let (first, second) = (base, base + PAGE);
        // R8G8B8A8_UNORM render targets: 64x64, and one too large for the first placement's heap.
        let target = |w: u64, h: u32| {
            let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(w, h, 28, 0)).expect("desc");
            desc.flags = RENDER_TARGET;
            desc
        };
        let (small, large) = (target(64, 64), target(4096, 4096));
        let (heaps_before, _) = poolheap::test_heaps();

        // The first placement: two targets on a page each.
        poolheap::test_pages(vec![(first, [1, 0]), (second, [2, 0])]);
        poolheap::test_reservation(base, LEN);
        poolheap::member(1, first, first + PAGE, small);
        poolheap::member(2, second, second + PAGE, small);
        let (a, b) = (texture_of(first, &small).expect("a target"), texture_of(second, &small).expect("a target"));
        assert!(a.pool.is_some() && b.pool.is_some(), "placed in the pool's heap");
        assert!(!of_old_pool(&a) && !of_old_pool(&b));
        assert!(made_of(second, &small).flatten().is_some_and(|t| Arc::ptr_eq(&t, &b)), "the read path finds this placement's");
        let (heaps, old_bytes) = poolheap::test_heaps();
        assert_eq!(heaps, heaps_before + 1, "one heap for the layout");

        // The pool given back and reserved again at the same addresses, other pages under them: the second
        // target is made again, the first's address has another resource now.
        poolheap::test_pages(vec![(first, [7, 0]), (second, [8, 0])]);
        poolheap::test_reservation(base, LEN);
        poolheap::member(3, first, first + PAGE, large);
        poolheap::member(4, second, second + PAGE, small);
        assert!(of_old_pool(&a) && of_old_pool(&b), "of the placement before");
        assert!(made_of(second, &small).is_none(), "the read path found a texture of the placement before (Z1)");
        let again = texture_of(second, &small).expect("a target");
        assert!(!Arc::ptr_eq(&again, &b) && again.pool.is_some() && !of_old_pool(&again), "made again in the new layout");
        assert!(made_of(second, &small).flatten().is_some_and(|t| Arc::ptr_eq(&t, &again)));
        let (heaps, bytes) = poolheap::test_heaps();
        assert_eq!(heaps, heaps_before + 2, "the new layout did not fit the heap there was: one beside it");
        assert!(bytes > old_bytes);

        // Nothing asks for the first target again. While this test holds them, both stay; let go, the pass takes
        // the unasked one out of the table too (Z2), and the heap of the placement before goes with the last.
        let frame = crate::frame::current();
        evict_stale_pool(frame, 0);
        assert_eq!(poolheap::test_heaps().0, heaps_before + 2, "held: not let go");
        drop((a, b));
        evict_stale_pool(frame, 0);
        let in_table = |memory: usize| {
            let map = texture_shard(memory).read().unwrap_or_else(|e| e.into_inner());
            map.as_ref().map_or(0, |m| m.values().filter(|t| t.memory == memory).count())
        };
        assert_eq!((in_table(first), in_table(second)), (0, 1), "the unasked one left the table; the one made again is there");
        let (heaps, now_bytes) = poolheap::test_heaps();
        assert_eq!(heaps, heaps_before + 1, "the heap of the placement before went with its last texture");
        assert_eq!(now_bytes, bytes - old_bytes);
        assert_eq!(super::super::metal().expect("the bridge").errors(), 0);
    }

    /// mac (`VICTORY_METAL_ATOMIC_ROOM=1`; `VICTORY_METAL_ALIAS_SHARE=1` in the
    /// shell's environment, skipped without it): in the title's pool nothing
    /// that shares no memory with an 8-bit target programs write lies in the
    /// three times its size behind it, where the next one does without the
    /// switch; the next pool's layout is as before again.
    #[test]
    fn a_small_target_programs_write_has_room_behind_it_in_the_pool() {
        use super::super::{atomic_room, poolheap};
        let name = "a_small_target_programs_write_has_room_behind_it_in_the_pool";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        if !poolheap::share() {
            println!("SKIPPED {name}: VICTORY_METAL_ALIAS_SHARE=1 is not set");
            return;
        }
        let _turn = poolheap::test_turn();
        const PAGE: usize = 1 << 16;
        const LEN: usize = 64 * PAGE;
        // SAFETY: a fresh allocation of ours (left to the process: the textures keep its address).
        let base = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        let target = |w: u64, h: u32, format: u32, flags: u32| {
            let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(w, h, format, 0)).expect("desc");
            desc.flags = flags;
            desc
        };
        // R8_UINT, written by programs, and RGBA8_UNORM: a page each, none in common.
        let (small, other) = (target(320, 180, 62, RENDER_TARGET | UNORDERED), target(64, 64, 28, RENDER_TARGET));
        let (first, second) = (base, base + PAGE);
        for (round, room) in [0, 1, 0].into_iter().enumerate() {
            atomic_room::FORCED.set(Some(room));
            poolheap::test_pages(vec![(first, [2 * round + 1, 0]), (second, [2 * round + 2, 0])]);
            poolheap::test_reservation(base, LEN);
            poolheap::member(2 * round + 1, first, first + PAGE, small);
            poolheap::member(2 * round + 2, second, second + PAGE, other);
            let [a, b] = [(first, &small), (second, &other)].map(|(at, desc)| texture_of(at, desc).expect("a target"));
            assert!(a.in_pool() && b.in_pool() && a.room_apart().is_none(), "{name}: round {round}");
            let behind = poolheap::behind(first).expect("laid out");
            assert_eq!(behind.is_empty(), room == 1, "{name}: round {round}: {behind:?}");
            drop((a, b));
        }
        atomic_room::FORCED.set(None);
        assert_eq!(super::super::metal().expect("the bridge").errors(), 0);
    }

    /// mac (`VICTORY_METAL_ALIAS_SHARE=1` and `VICTORY_METAL_RT_LAZY_USAGE=1`,
    /// by which the pool is laid out, in the shell's environment; skipped
    /// without them): a target
    /// that shares memory with another in the title's pool gets shader write in
    /// memory of its own, with its texels, and keeps them when the other is
    /// written, whatever `VICTORY_METAL_SMALL_PASSES` is.
    /// Both without room behind a small texture that shaders write and with it
    /// (`super::atomic_room`): then the new one lies in a heap of its own.
    #[test]
    fn a_target_that_shares_memory_gets_shader_write_in_memory_of_its_own() {
        use super::super::poolheap;
        let name = "a_target_that_shares_memory_gets_shader_write_in_memory_of_its_own";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        if !poolheap::share() || !super::super::rt_usage::lazy() {
            println!("SKIPPED {name}: VICTORY_METAL_ALIAS_SHARE=1 and VICTORY_METAL_RT_LAZY_USAGE=1 are not set");
            return;
        }
        for (round, room) in [0, 1].into_iter().enumerate() {
            small_target_gets_shader_write(name, room, Some(round));
        }
    }

    /// mac (`VICTORY_METAL_ATOMIC_ROOM=1`): a small target outside the title's
    /// pool, made without shader write, gets it with its texels, and room
    /// behind it, in a heap of its own.
    #[test]
    fn a_small_target_gets_shader_write_with_its_texels_and_room_behind_it() {
        let name = "a_small_target_gets_shader_write_with_its_texels_and_room_behind_it";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        small_target_gets_shader_write(name, 1, None);
    }

    /// An R16_FLOAT target made without shader write and cleared to a half is
    /// made one with it, `VICTORY_METAL_ATOMIC_ROOM` being `room`: in the
    /// title's pool over another one (`shared`: which such call this is), or
    /// outside it.
    fn small_target_gets_shader_write(name: &str, room: u8, shared: Option<usize>) {
        use super::super::{atomic_room, poolheap};
        let m = super::super::metal().expect("the bridge");
        let _turn = poolheap::test_turn();
        const PAGE: usize = 1 << 16;
        // SAFETY: a fresh allocation of ours (left to the process: the textures keep its address).
        let base = unsafe { VirtualAlloc(std::ptr::null(), 4 * PAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        atomic_room::FORCED.set(Some(room));
        // R16_FLOAT, 240x135; in the pool two of them on one physical page.
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(240, 135, 54, 0)).expect("desc");
        desc.flags = RENDER_TARGET;
        let (first, second) = (base, base + PAGE);
        if let Some(round) = shared {
            poolheap::test_pages(vec![(first, [round + 1, 0]), (second, [round + 1, 0])]);
            poolheap::test_reservation(base, 4 * PAGE);
            poolheap::member(2 * round + 1, first, first + PAGE, desc);
            poolheap::member(2 * round + 2, second, second + PAGE, desc);
        }
        let target = |at: usize| lazily(|| texture_of(at, &desc)).expect("a target");
        let (t, other) = (target(first), shared.map(|_| target(second)));
        assert!(t.lazy.is_some() && t.shader_write_possible() && t.usage & 2 == 0 && t.room_apart().is_none());
        assert_eq!((t.in_pool(), other.as_ref().is_some_and(|o| o.in_pool())), (shared.is_some(), shared.is_some()));
        let out = m.new_buffer(1 << 17).expect("readback");
        let run = |s: &mut Stream| {
            let serial = m.submit(s).expect("submit");
            assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial, "the GPU did not finish");
        };
        let clear = |t: &MetalTexture, red: f32| {
            let mut s = Stream::default();
            let a = super::super::stream::Attachment { texture: t.handle, load: 1, ..Default::default() };
            s.pass(&[(a, [red, 0.0, 0.0, 1.0])], None, None, (240, 135), 1, 1);
            s.end_pass();
            run(&mut s);
        };
        let reads = |t: &MetalTexture, half: u16| {
            let mut s = Stream::default();
            s.download(t.handle, 0, 0, [0; 3], [240, 135, 1], out.handle, 0, 512, 512 * 135);
            run(&mut s);
            // SAFETY: the GPU is done with it; 135 rows of 512 bytes.
            let rows = unsafe { std::slice::from_raw_parts(out.cpu as *const u16, 256 * 135) };
            rows.chunks(256).all(|row| row[..240].iter().all(|&v| v == half))
        };
        const HALF: u16 = 0x3800;
        const ONE: u16 = 0x3c00;
        clear(&t, 0.5);
        assert!(reads(&t, HALF));
        let own = with_shader_write(t.clone());
        assert!(own.usage & 2 != 0 && !own.in_pool(), "{name}: room {room}: not made again with shader write");
        assert!(Arc::ptr_eq(&texture_of(first, &desc).expect("target"), &own), "the table still has the old one");
        assert_eq!(own.room_apart().is_some_and(|bytes| bytes > 0), room != 0, "{name}: room {room}: {:?} behind it", own.room_apart());
        if let Some(other) = &other {
            clear(other, 1.0);
            assert!(reads(other, ONE), "{name}: room {room}: the other one is not written");
        }
        assert!(reads(&own, HALF), "{name}: room {room}: its texels are not its own");
        assert_eq!(m.errors(), 0);
        m.release(out.handle);
        atomic_room::FORCED.set(None);
        // The pool given back: nothing of this one is left for the next test's count of heaps.
        drop((t, other, own));
        if shared.is_some() {
            poolheap::test_reservation(base, 4 * PAGE);
            evict_stale_pool(crate::frame::current(), 0);
        }
    }

    /// mac (`VICTORY_METAL_DIRECT_READ=1`, from macbox-gdk 60c3ac4): title
    /// memory is read in place only where one wrap holds all of the bytes
    /// asked for. A run that leaves its wrap, memory no wrap holds, and a
    /// look with no wraps go through the kernel, which gives zeros for memory
    /// that is not there, where a read of our own would fault.
    #[test]
    fn title_memory_is_read_in_place_only_where_a_wrap_holds_all_of_it() {
        let wraps = [(0x1_0000, 0x3_0000), (0x5_0000, 0x6_0000)];
        for (lo, hi) in [(0x1_0000, 0x3_0000), (0x1_fff0, 0x2_0010), (0x5_0000, 0x5_0001), (0x5_ffff, 0x6_0000)] {
            assert!(covered(&wraps, lo, hi), "{lo:#x}..{hi:#x} lies in a wrap");
        }
        // Begins before a wrap, runs past one, lies in the gap, crosses the gap, lies after the
        // last and before the first, and nothing at all.
        for (lo, hi) in [(0xffff, 0x1_0010), (0x2_fff0, 0x3_0001), (0x3_0000, 0x4_0000), (0x2_ffff, 0x5_0001), (0x6_0000, 0x6_0001), (0, 1), (0x2_0000, 0x2_0000)] {
            assert!(!covered(&wraps, lo, hi), "{lo:#x}..{hi:#x} is not in one wrap");
        }
        assert!(!covered(&[], 0, 1));

        let page = crate::watch::PAGE;
        // Two pages reserved, the first there (and held by a wrap); the second is not.
        // SAFETY: a fresh reservation of ours, and its first page committed.
        let at = unsafe {
            let at = VirtualAlloc(std::ptr::null(), 2 * page, MEM_RESERVE, PAGE_READWRITE);
            assert!(!at.is_null() && !VirtualAlloc(at, page, MEM_COMMIT, PAGE_READWRITE).is_null());
            at as usize
        };
        let noise = |i: usize| ((i.wrapping_mul(37) ^ (i >> 5)) | 1) as u8;
        // SAFETY: the committed page.
        let first = unsafe { std::slice::from_raw_parts_mut(at as *mut u8, page) };
        for (i, b) in first.iter_mut().enumerate() {
            *b = noise(i);
        }
        let wraps = [(at, at + page)];
        let mut reads = Reads::default();
        let mut dst = vec![0xeeu8; 2 * page];
        // Inside the wrap: in place.
        copy_title_bytes(dst.as_mut_ptr(), at + 16, 4096, Some(&wraps), &mut reads);
        assert_eq!((reads.direct, reads.kernel), ((1, 4096), (0, 0)));
        assert!(dst[..4096].iter().enumerate().all(|(i, &b)| b == noise(i + 16)));
        // Past the wrap's end: through the kernel, which copies what is there and gives zeros
        // for the rest.
        dst.fill(0xee);
        copy_title_bytes(dst.as_mut_ptr(), at + page - 32, 64, Some(&wraps), &mut reads);
        assert_eq!((reads.direct.0, reads.kernel), (1, (1, 64)), "read in place past its wrap's end");
        assert!(dst[..32].iter().enumerate().all(|(i, &b)| b == noise(page - 32 + i)), "what is there");
        assert!(dst[32..64].iter().all(|&b| b == 0), "zeros for what is not");
        // No wrap over it (a texture outside every reservation), and a look with no wraps.
        copy_title_bytes(dst.as_mut_ptr(), at, 256, Some(&[]), &mut reads);
        copy_title_bytes(dst.as_mut_ptr(), at, 256, None, &mut reads);
        assert_eq!((reads.direct.0, reads.kernel.0), (1, 3));
        assert!(dst[..256].iter().enumerate().all(|(i, &b)| b == noise(i)));

        // A page hashed where it is and from its copy: the same hash; a page that is not
        // there hashes as zeros.
        let own = hash_bytes(first);
        let mut hits = 0;
        assert_eq!(hash_title_page(at, page, &wraps, 0, false, &mut hits, &mut reads), own);
        assert_eq!((reads.direct.0, reads.kernel.0), (2, 3), "not hashed in place");
        assert_eq!(hash_title_page(at, page, &[], 0, false, &mut hits, &mut reads), own);
        assert_eq!(hash_title_page(at + page, page, &wraps, 0, false, &mut hits, &mut reads), 1, "a page that is not there");
        assert_eq!((reads.direct.0, reads.kernel.0), (2, 5), "a page outside the wrap hashed in place");

        // A span's read: inside the wrap in place; across its end through the kernel.
        let mut tiled = vec![0xeeu8; 2 * page];
        read_span(&mut tiled, at, 256, 512, &BTreeSet::new(), Some(&wraps), &mut reads);
        assert_eq!((reads.direct.0, reads.kernel.0), (3, 5));
        assert!(tiled[256..512].iter().enumerate().all(|(i, &b)| b == noise(256 + i)));
        read_span(&mut tiled, at, 0, 2 * page, &BTreeSet::new(), Some(&wraps), &mut reads);
        assert_eq!((reads.direct.0, reads.kernel.0), (3, 6), "a span past its wrap's end read in place");
        assert!(tiled[..page].iter().enumerate().all(|(i, &b)| b == noise(i)) && tiled[page..].iter().all(|&b| b == 0));

        // Counted for the frame's line when the look's reads go.
        use crate::metal::streaming::{C, counted};
        let before = (counted(C::DirectReads), counted(C::KernelReads));
        drop(reads);
        assert!(counted(C::DirectReads) >= before.0 + 3 && counted(C::KernelReads) >= before.1 + 6);
        // SAFETY: ours, no longer used.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }

    /// mac (`VICTORY_METAL_DIRECT_READ=1`, from macbox-gdk 60c3ac4, 68188b2,
    /// 9344fd0, 960466e): a texture inside a direct-mapped reservation whose
    /// memory a wrap holds is read in place by the second phase, first upload
    /// and written page alike, and its uploads and hashes are those of the
    /// same texture read through the kernel. Once the wrap is gone (the view
    /// unmapped) it is read through the kernel again, the switch still on.
    #[test]
    fn with_direct_read_a_wrapped_texture_in_a_reservation_uploads_what_the_kernels_copy_uploads() {
        let name = "with_direct_read_a_wrapped_texture_in_a_reservation_uploads_what_the_kernels_copy_uploads";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        use crate::metal::streaming::{C, Switch, counted, test_set};
        const RGBA8_UNORM: u32 = 28;
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(256, 256, RGBA8_UNORM, 1)).expect("desc");
        desc.mip_levels = 3;
        let size = crate::resource::texture_layout(&desc).expect("layout").planes[0].layout.size as usize;
        let page = crate::watch::PAGE;
        let pool_len = size.next_multiple_of(page);
        // The same bytes in two pools (write-watched, as the title's), a texture in each.
        let made = || -> (usize, Arc<MetalTexture>) {
            let pool = crate::watch::tests::pool(pool_len / page);
            // SAFETY: the pool, which nothing guards yet.
            let bytes = unsafe { std::slice::from_raw_parts_mut(pool as *mut u8, size) };
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = ((i.wrapping_mul(37) ^ (i >> 5)) | 1) as u8;
            }
            (pool, Arc::new(make(pool, &desc, 0, None).expect("a texture in the pool")))
        };
        let (pool_a, a) = made();
        let (pool_b, b) = made();
        // The first pool is a reservation, and one wrap holds it (a mapped view's).
        crate::watch::metal_physical_reserved(pool_a, pool_len);
        super::super::memory::wrap(pool_a, pool_len);
        // (Said with what the lookup gave and what is wrapped a megabyte to either side: it failed once in
        // seven runs of the suite, 21 December, with nothing wrapped there, and tests that run beside this one
        // are given addresses let go a moment before.)
        let got = super::super::memory::wrapped_spans_batch(&[(pool_a, pool_a + size)]);
        assert_eq!(
            got,
            [vec![(pool_a, pool_a + size)]],
            "not wrapped: wrapped_spans_batch gave {got:x?} for {pool_a:#x}..{:#x}; around it {:x?}",
            pool_a + size,
            super::super::memory::wrapped_spans_batch(&[(pool_a.saturating_sub(1 << 20), pool_a + size + (1 << 20))])
        );
        // A look at both in frame `frame`: the first through `detile_bucket` with the switch
        // on, the second with it off; their uploads (level, slice, origin, size, row, bytes).
        type Uploads = Vec<(u32, u32, [u32; 3], [u32; 3], u64, u64)>;
        let look = |frame: u64| -> Option<(Uploads, Uploads)> {
            let (wa, wb) = (a.take_dirty(frame), b.take_dirty(frame));
            assert_eq!(wa.is_some(), wb.is_some(), "one of the two has nothing to look at");
            let (wa, wb) = (wa?, wb?);
            let uploads = |work: &DirtyWork, direct: bool| -> Uploads {
                let _switch = test_set(Switch::DirectRead, direct);
                let mut cmds = Vec::new();
                let mut batch = StagingBatch::default();
                detile_bucket(&[work], &mut cmds, &mut batch);
                drop(batch.finish());
                cmds.iter().map(|c| (c.mip, c.slice, c.origin, c.size, c.row, c.image)).collect()
            };
            Some((uploads(&wa, true), uploads(&wb, false)))
        };
        let hashes = |t: &MetalTexture| {
            let st = t.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.hashes.clone(), st.page_hashes.clone())
        };
        let write = |offset: usize, value: u8| {
            for pool in [pool_a, pool_b] {
                // SAFETY: inside a pool; a guarded page faults, and the handler opens it.
                unsafe { ((pool + offset) as *mut u8).write_volatile(value) };
            }
        };
        let counts = || (counted(C::DirectReads), counted(C::KernelReads));

        let before = counts();
        let (ua, ub) = look(1).expect("the first look");
        assert!(!ua.is_empty(), "nothing uploaded at the first look");
        assert_eq!(ua, ub, "the first upload read in place, and through the kernel");
        assert_eq!(hashes(&a), hashes(&b));
        let first = counts();
        assert!(first.0 > before.0, "nothing was read in place");
        assert!(first.1 > before.1, "the other texture is read through the kernel");
        assert!(look(2).is_none(), "nothing was written");

        // The title writes a page of each: hashed in place, and uploaded the same.
        write(4 * 64 + 5, 0x5a);
        let (ua, ub) = look(3).expect("the written page is taken");
        assert!(!ua.is_empty(), "the written page was not uploaded");
        assert_eq!(ua, ub, "a written page read in place, and through the kernel");
        assert_eq!(hashes(&a), hashes(&b));
        let second = counts();
        assert!(second.0 > first.0, "the written page was not read in place");

        // The wrap goes: through the kernel, with the switch on still.
        super::super::memory::unwrap(pool_a, pool_len);
        write(4 * 64 + 6, 0x5b);
        let (ua, ub) = look(4).expect("the written page is taken");
        assert_eq!(ua, ub, "read through the kernel both ways");
        assert_eq!(hashes(&a), hashes(&b));
        let third = counts();
        assert_eq!(third.0, second.0, "memory no wrap holds was read in place");
        assert!(third.1 > second.1);

        crate::watch::metal_physical_released(pool_a);
        drop((a, b));
        crate::watch::tests::free(pool_a);
        crate::watch::tests::free(pool_b);
    }

    /// A title texture of DXGI format `format`, 40 x 23, as D3D12 describes it.
    fn of_shape(dimension: u32, format: u32, depth_or_layers: u16, levels: u16, samples: u32, flags: u32) -> ResourceDesc {
        // SAFETY: numbers only.
        let mut d: ResourceDesc = unsafe { std::mem::zeroed() };
        (d.dimension, d.format, d.width, d.height) = (dimension, format, 40, if dimension == TEXTURE_1D { 1 } else { 23 });
        (d.depth_or_array_size, d.mip_levels, d.sample_count, d.flags) = (depth_or_layers, levels, samples, flags);
        d
    }

    /// `VICTORY_METAL_ATOMIC_LAYERS` on (or off) for this thread's textures while it lives.
    struct AtomicLayers;
    impl AtomicLayers {
        fn set(on: bool) -> Self {
            super::super::atomic_layers::FORCED.set(Some(on));
            Self
        }
    }
    impl Drop for AtomicLayers {
        fn drop(&mut self) {
            super::super::atomic_layers::FORCED.set(None);
        }
    }

    /// mac (`VICTORY_METAL_ATOMIC_LAYERS=1`, from HybridMac e6d74b9, as the
    /// two tests after it): Metal ends the process where a texture asks for
    /// atomics it cannot have: whatever the title makes, and whatever usage
    /// the texture before it at its memory had, only the formats that take
    /// them come out with them; and none does without the switch.
    #[test]
    fn atomics_are_asked_for_with_no_format_that_has_none() {
        use crate::metal::atomic_layers::ATOMIC;
        for on in [false, true] {
            let _switch = AtomicLayers::set(on);
            let mut with = 0;
            for (dimension, samples) in [(TEXTURE_1D, 1), (TEXTURE_2D, 1), (TEXTURE_2D, 0), (TEXTURE_2D, 4), (TEXTURE_3D, 1)] {
                for (dxgi, slices, levels) in (1..=191).flat_map(|f| [(f, 1, 1), (f, 6, 1), (f, 1, 3), (f, 4, 2)]) {
                    for (flags, more) in (0..8).flat_map(|f| [(f, 0), (f, if on { ATOMIC } else { 0 }), (f, if on { 0x17 | ATOMIC } else { 0x17 })]) {
                        let d = of_shape(dimension, dxgi, slices, levels, samples, flags);
                        let Some(made) = described(&d, more) else { continue };
                        let layered = slices > 1 || levels > 1;
                        let what = format!("dxgi {dxgi} as {} of kind {}, {slices} slices, {levels} levels, flags {flags}, {more:#x}", made.format, made.kind);
                        if made.usage & ATOMIC != 0 {
                            with += 1;
                            assert!(made.samples == 1 && layered && matches!(made.format, mtl::R32_UINT | mtl::R32_SINT), "{what}");
                            assert_eq!(format::pixel(crate::resource::pc_format(dxgi)), made.format, "{what}");
                        }
                        if more == 0 && layered && samples <= 1 && flags & UNORDERED != 0 && matches!(dxgi, 42 | 43) {
                            // `usage_for` asks and `described` keeps, else it would be made again at every look.
                            assert_eq!(made.usage & ATOMIC, usage_for(&d) & ATOMIC, "{what}");
                        }
                    }
                }
            }
            assert_eq!(with > 0, on, "{with} textures with atomics");
        }
    }

    /// The textures `VICTORY_METAL_ATOMIC_LAYERS` asks atomics for are made by
    /// both ways a title texture is, alone and at a place in a heap, and viewed
    /// in the formats the title views such memory in.
    #[test]
    fn textures_with_atomics_are_made_alone_and_in_a_heap() {
        let name = "textures_with_atomics_are_made_alone_and_in_a_heap";
        let Some(m) = super::super::metal() else {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        };
        let _switch = AtomicLayers::set(true);
        let kinds = [(TEXTURE_3D, 192, 1), (TEXTURE_3D, 8, 3), (TEXTURE_2D, 6, 1), (TEXTURE_2D, 1, 4), (TEXTURE_2D, 1, 1)];
        for ((dimension, slices, levels), dxgi, flags) in kinds.into_iter().flat_map(|k| [(k, 42, 4), (k, 42, 5), (k, 43, 4)]) {
            let d = of_shape(dimension, dxgi, slices, levels, 1, flags);
            let made = described(&d, 0).expect("a Metal format");
            let alone = for_handle(&d, 0).expect("a texture of its own memory");
            assert_eq!(alone.usage, made.usage);
            let args = TextureArgs {
                kind: made.kind,
                format: made.format,
                width: d.width,
                height: u64::from(d.height),
                depth: if dimension == TEXTURE_3D { u64::from(slices) } else { 1 },
                layers: u64::from(made.layers),
                levels: u64::from(levels),
                samples: 1,
                usage: made.usage,
                storage: 2,
                ..Default::default()
            };
            let (size, _) = m.heap_texture_size(&args).expect("a size in a heap");
            let (plain, _) = m.heap_texture_size(&TextureArgs { usage: args.usage & !0x20, ..args }).expect("a size in a heap");
            let (heap, _) = m.placement_heap(size).expect("a heap");
            let (placed, _) = m.placed_texture(heap, 0, &args).expect("a texture in the heap");
            let views = if dimension == TEXTURE_3D { 1 } else { u32::from(slices) };
            for (format, level) in [(mtl::R32_FLOAT, 0), (mtl::R32_SINT, 0), (mtl::RGB9E5_FLOAT, 0), (mtl::R32_UINT, u32::from(levels) - 1)] {
                assert!(alone.view((format, made.kind, level, 1, 0, views, 0)).is_some(), "a view in format {format}");
            }
            println!("{name}: dxgi {dxgi} kind {} x{slices} levels {levels}: usage {:#x}, {size} bytes ({plain} without atomics)", made.kind, made.usage);
            crate::metal::memory::bury(placed.handle);
            crate::metal::memory::bury(heap);
        }
    }

    /// With `VICTORY_METAL_ATOMIC_LAYERS` a volume of whole numbers at another
    /// title texture's memory has it made again for atomics, once, and both use
    /// that one. One made for RGB9E5 stays as it is, and so does every flat one.
    #[test]
    fn a_texture_is_made_again_for_atomics_only_where_they_need_it() {
        let name = "a_texture_is_made_again_for_atomics_only_where_they_need_it";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        // Made-up addresses: the GPU alone writes such textures, nothing is read at them.
        let at = |n: usize| 0x7100_0000_0000 + n * (16 << 20);
        for on in [false, true] {
            let _switch = AtomicLayers::set(on);
            let mut keys = Vec::new();
            let mut get = |memory: usize, d: &ResourceDesc| {
                keys.push((memory, (crate::resource::memory_key(memory as u64, d).expect("a texture's key"), 0)));
                texture_of(memory, d).expect("a texture")
            };
            let [colors, marks, light] = [28, 42, 67].map(|dxgi| of_shape(TEXTURE_3D, dxgi, 16, 1, 1, 4));
            let atomics = |t: &MetalTexture| t.usage & crate::metal::atomic_layers::ATOMIC != 0;

            let first = get(at(0), &colors);
            let both = get(at(0), &marks);
            assert_eq!((atomics(&first), atomics(&both), Arc::ptr_eq(&first, &both)), (false, on, !on));
            assert_eq!(both.usage & first.usage, first.usage, "what the first could do, the second can");
            assert!(Arc::ptr_eq(&both, &get(at(0), &colors)) && Arc::ptr_eq(&both, &get(at(0), &marks)));

            let first = get(at(1), &light);
            assert!(!atomics(&first) && Arc::ptr_eq(&first, &get(at(1), &marks)), "RGB9E5 is made again");
            // The other way round it is viewed as RGB9E5 all the same.
            let first = get(at(2), &marks);
            assert!(atomics(&first) == on && Arc::ptr_eq(&first, &get(at(2), &light)));
            assert!(first.view((mtl::RGB9E5_FLOAT, kind::THREE, 0, 1, 0, 1, 0)).is_some());

            let flat = |dxgi| of_shape(TEXTURE_2D, dxgi, 1, 1, 1, 4);
            let first = get(at(3), &flat(28));
            assert!(!atomics(&first) && Arc::ptr_eq(&first, &get(at(3), &flat(42))), "a flat one is made again");
            for (memory, key) in keys {
                let mut map = texture_shard(memory).write().unwrap_or_else(|e| e.into_inner());
                drop(map.as_mut().and_then(|m| m.remove(&key)));
            }
        }
    }

    /// mac (`VICTORY_METAL_UPLOAD_ONCE=1|2`, from WinMac #874): a texture
    /// written again uploads the same bytes as without the switch, read
    /// through the kernel and in place, whole and by rows, also where the
    /// title let a page or a level go meanwhile (which nothing puts into the
    /// look's buffer: the bytes of the look before lie there). In the title's
    /// 64 KiB blocks a level has its pages to itself and is not hashed; in a
    /// linear texture levels share pages and every one still is.
    #[test]
    fn with_upload_once_a_texture_written_again_uploads_the_same_bytes() {
        let name = "with_upload_once_a_texture_written_again_uploads_the_same_bytes";
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        // (SW_64KB_S: four levels in blocks of their own, four in the tail's one.)
        written_again_uploads_the_same(0x100 | 9, 8, true);
        written_again_uploads_the_same(1, 5, false);
    }

    /// The test above for a texture of 1024x1024 in layout `layout`; `apart`: its levels share no page.
    fn written_again_uploads_the_same(layout: u32, mips: u16, apart: bool) {
        use crate::metal::upload_once::with_level;
        const RGBA8_UNORM: u32 = 28;
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(1024, 1024, RGBA8_UNORM, 1)).expect("desc");
        desc.layout = layout;
        desc.mip_levels = mips;
        let size = crate::resource::texture_layout(&desc).expect("layout").planes[0].layout.size as usize;
        let page = crate::watch::PAGE;
        let pool = crate::watch::tests::pool(size.div_ceil(page));
        let fill = |from: usize, to: usize, seed: usize| {
            // SAFETY: inside the pool, which nothing guards (the looks below are given their pages).
            let bytes = unsafe { std::slice::from_raw_parts_mut((pool + from) as *mut u8, to - from) };
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = (((i + from).wrapping_mul(37) ^ (i >> 5)).wrapping_add(seed * 91) | 1) as u8;
            }
        };
        // What a look hands to the GPU: level, slice, origin, size, and the bytes.
        type Uploads = Vec<(u32, u32, [u32; 3], [u32; 3], Vec<u8>)>;
        let wraps = [(pool, pool + size)];
        let look = |t: &MetalTexture, level: u8, tried: bool, copy: &[(usize, usize)], zero: &[(usize, usize)], in_place: bool| -> Uploads {
            let (mut cmds, mut batch) = (Vec::new(), StagingBatch::default());
            with_level(level, || {
                t.detile_dirty_inner(true, tried, copy, zero, 0, &mut cmds, &mut batch, in_place.then_some(&wraps[..]));
            });
            let chunks: Vec<(Handle, *mut u8)> =
                batch.done.iter().chain(batch.current.as_ref().map(|c| &c.0)).map(|c| (c.raw().handle, c.raw().at)).collect();
            let uploads = cmds
                .iter()
                .map(|c| {
                    let at = chunks.iter().find(|(handle, _)| *handle == c.buf).expect("its chunk").1;
                    // SAFETY: the look wrote these bytes of the chunk, which `batch` still holds.
                    let bytes = unsafe { std::slice::from_raw_parts(at.add(c.offset as usize), (c.image * u64::from(c.size[2])) as usize) };
                    (c.mip, c.slice, c.origin, c.size, bytes.to_vec())
                })
                .collect();
            drop(batch.finish());
            uploads
        };
        let not_known = |t: &MetalTexture| t.state.lock().unwrap_or_else(|e| e.into_inner()).hashes.iter().filter(|&&h| h == 2).count();
        let pages_of = |t: &MetalTexture| t.state.lock().unwrap_or_else(|e| e.into_inner()).page_hashes.clone();
        let all = [(pool, pool + size)];
        for level in [1, 2] {
            for in_place in [false, true] {
                let what = format!("layout {layout:#x}, level {level}, {}", if in_place { "in place" } else { "through the kernel" });
                let [plain, once] = [0, 1].map(|_| make(pool, &desc, 0, None).expect("a texture in the pool"));
                let same = |tried: bool, copy: &[(usize, usize)], zero: &[(usize, usize)], step: &str| -> Uploads {
                    let a = look(&plain, 0, tried, copy, zero, in_place);
                    let b = look(&once, level, tried, copy, zero, in_place);
                    assert!(!a.is_empty(), "{what}, {step}: nothing uploaded");
                    assert!(a == b, "{what}, {step}: not the uploads made without the switch");
                    assert_eq!(pages_of(&plain), pages_of(&once), "{what}, {step}");
                    a
                };
                fill(0, size, 1);
                same(false, &all, &[], "the first upload");
                // All of it written again: levels with pages of their own are not hashed.
                fill(0, size, 2);
                same(true, &all, &[], "written whole");
                assert_eq!(not_known(&plain), 0, "{what}: hashed without the switch");
                assert_eq!(not_known(&once), if apart { usize::from(mips) } else { 0 }, "{what}: levels not hashed a second time");
                // And again, but the title let its third page go.
                fill(0, size, 3);
                let gone = (pool + 2 * page, pool + 3 * page);
                let uploads = same(true, &[(pool, gone.0), (gone.1, pool + size)], &[gone], "a page let go");
                assert!(uploads.iter().any(|u| u.4.contains(&0)), "{what}: the page let go is not zeros (every other byte is not)");
                // One page of it, there again: some rows.
                fill(2 * page, 3 * page, 4);
                same(true, &[gone], &[], "one page");
                // The levels at the end, of which some share a page.
                let last = (pool + (size - 1) / page * page, pool + size);
                fill(last.0 - pool, size, 5);
                same(true, &[last], &[], "the last page");
                // A whole level let go (in blocks, level 3 is the second page): zeros, once.
                let level_gone = (pool + page, pool + 2 * page);
                same(true, &[], &[level_gone], "a level let go");
                for (t, level) in [(&plain, 0), (&once, level)] {
                    assert!(look(t, level, true, &[], &[level_gone], in_place).is_empty(), "{what}: zeros uploaded twice");
                }
            }
        }
        crate::watch::tests::free(pool);
    }

    /// mac (`VICTORY_METAL_VIEWED_FAST=1`, from macbox-gdk 9344fd0): an
    /// entry's kept bit is asked alone, and is forgotten when its texture is
    /// found no longer passable: never uploaded or waiting for a finer mip,
    /// with a tracker that has no bit, or with another tracker.
    #[test]
    fn a_viewed_entrys_kept_bit_is_asked_alone_and_forgotten_when_its_texture_is_not_passable() {
        let e = ViewedEntry::new(bare_texture());
        assert_eq!(e.kept_clean(|_| true), None, "a bit kept from the start");
        e.keep(true, 7);
        let asked = std::cell::Cell::new(u32::MAX);
        assert_eq!(e.kept_clean(|bit| { asked.set(bit); true }), Some(true));
        assert_eq!(asked.get(), 7, "another bit asked");
        assert_eq!(e.kept_clean(|_| false), Some(false), "written: not passed over");
        assert_eq!(e.kept_clean(|_| true), Some(true), "kept until its texture is read");
        // Its texture read and found waiting for a finer mip (or never uploaded): forgotten.
        e.keep(false, 7);
        assert_eq!(e.kept_clean(|_| true), None, "the kept bit of a texture that is not passable");
        // A tracker with no bit (memory it tracks in part): none kept.
        e.keep(true, 7);
        e.keep(true, u32::MAX);
        assert_eq!(e.kept_clean(|_| true), None);
        // Another tracker's bit takes the kept one's place.
        e.keep(true, 7);
        e.keep(true, 9);
        assert_eq!(e.kept_clean(|bit| bit == 9), Some(true));
    }

    /// Held by the two tests of the trackers waiting to be dropped
    /// (`PENDING_DETACH`, the process's): one counts those it left waiting,
    /// the other drops all that wait before its pool goes, and the count was
    /// 0 for 8 when they ran together (one run of five of the tests under
    /// "metal::", 14 Dec 2026).
    static PENDING_DETACH_TESTS: Mutex<()> = Mutex::new(());

    /// mac (`VICTORY_METAL_VIEWED_FAST=1`, from macbox-gdk 9344fd0, c6b97b8):
    /// between two walks that take entries out, the entries with a clean kept
    /// bit are passed over, a write to a texture's memory brings it back, and
    /// a texture waiting for a finer mip loses its kept bit at the next walk
    /// that reads it. A texture no slot views keeps its place and its tracker
    /// for `DETACH_AGE` frames (taken out at once without the switch, and
    /// when only the list still holds it), and the trackers of those taken
    /// out are dropped `DETACHES_A_FRAME` a frame.
    #[test]
    fn with_viewed_fast_clean_entries_are_passed_over_and_detaches_are_paced() {
        use crate::metal::streaming::{C, counted};
        let _alone = PENDING_DETACH_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let page = crate::watch::PAGE;
        let pool = crate::watch::tests::pool(3);
        // A texture (no Metal object behind it) with a tracker of `[at, at + page)`, its pages
        // taken, uploaded before, a slot viewing it.
        let tracked = |at: usize| -> Arc<MetalTexture> {
            let t = bare_texture();
            let tracker = crate::watch::track(at, page, true).expect("pool memory is tracked");
            assert!(!tracker.take(at, at + page).is_empty() && tracker.clean());
            t.tracked_bit.store(tracker.bit().expect("a tracker of whole pages has a bit"), Ordering::Relaxed);
            *t.tracked.lock().unwrap_or_else(|e| e.into_inner()) = Some(tracker);
            t.tracked_state.store(1, Ordering::Release);
            t.tried.store(true, Ordering::Relaxed);
            t.live_slots.store(1, Ordering::Relaxed);
            t
        };
        let take = |t: &MetalTexture, at: usize| {
            let g = t.tracked.lock().unwrap_or_else(|e| e.into_inner());
            assert!(!g.as_ref().expect("a tracker").take(at, at + page).is_empty(), "nothing was written");
        };
        // SAFETY: inside the pool; a guarded page faults, and the handler opens it.
        let write = |at: usize| unsafe { (at as *mut u8).write_volatile(0x5a) };
        let textures = [tracked(pool), tracked(pool + page), tracked(pool + 2 * page)];
        let mut viewed: Vec<ViewedEntry> = textures.iter().cloned().map(ViewedEntry::new).collect();
        let (mut out, mut detach) = (Vec::new(), Vec::new());
        let frame = 1000;

        // The walk that takes entries out reads every texture, and keeps the bits.
        scan_all(&mut viewed, frame, true, &mut out, &mut detach);
        assert!(out.is_empty() && detach.is_empty() && viewed.len() == 3, "clean textures looked at or taken out");
        assert!(viewed.iter().all(|e| e.kept_clean(|_| true) == Some(true)), "bits not kept");
        // Between two of them every entry is passed over.
        let passed = counted(C::ViewedPassed);
        scan_kept(&viewed, &mut out);
        assert!(out.is_empty());
        assert!(counted(C::ViewedPassed) >= passed + 3, "not counted as passed over");
        // The title writes the second texture's memory: looked at, until its pages are taken.
        write(pool + page + 8);
        scan_kept(&viewed, &mut out);
        assert!(out.len() == 1 && Arc::ptr_eq(&out[0], &textures[1]), "the written texture is not the one looked at");
        // (`VICTORY_METAL_LATE_TEXTURES`: it is the one behind its memory, until then.)
        let mut late = Vec::new();
        written_since(&viewed, &mut late);
        assert!(late.len() == 1 && Arc::ptr_eq(&late[0], &textures[1]), "the written texture is not the late one");
        take(&textures[1], pool + page);
        late.clear();
        written_since(&viewed, &mut late);
        assert!(late.is_empty(), "late with its pages taken");
        out.clear();
        scan_kept(&viewed, &mut out);
        assert!(out.is_empty(), "looked at again with its pages taken");

        // A finer mip waits for the first texture: its kept bit still passes it over (the
        // look takes it from the queue of first uploads instead), and the walk that reads
        // every texture looks at it and forgets the bit.
        textures[0].needs_mip_upload.store(true, Ordering::Release);
        scan_kept(&viewed, &mut out);
        assert!(out.is_empty());
        scan_all(&mut viewed, frame + 1, true, &mut out, &mut detach);
        assert!(out.len() == 1 && Arc::ptr_eq(&out[0], &textures[0]));
        let entry = |t: &Arc<MetalTexture>, viewed: &[ViewedEntry]| viewed.iter().position(|e| Arc::ptr_eq(&e.tex, t)).expect("listed");
        assert_eq!(viewed[entry(&textures[0], &viewed)].kept_clean(|_| true), None, "the kept bit of a texture waiting for a mip");
        out.clear();
        scan_kept(&viewed, &mut out);
        assert!(out.len() == 1 && Arc::ptr_eq(&out[0], &textures[0]), "passed over while a finer mip waits");
        // The mip uploaded: read once more, its bit kept again, then passed over.
        textures[0].needs_mip_upload.store(false, Ordering::Release);
        out.clear();
        scan_kept(&viewed, &mut out);
        scan_kept(&viewed, &mut out);
        assert!(out.is_empty());
        assert_eq!(viewed[entry(&textures[0], &viewed)].kept_clean(|_| true), Some(true));

        // No slot views the third texture: it keeps its place and its tracker, and is not
        // looked at though the title writes it.
        textures[2].live_slots.store(0, Ordering::Relaxed);
        textures[2].last_used.store(frame, Ordering::Relaxed);
        write(pool + 2 * page + 8);
        scan_kept(&viewed, &mut out);
        scan_all(&mut viewed, frame + DETACH_AGE - 1, true, &mut out, &mut detach);
        assert!(out.is_empty() && detach.is_empty() && viewed.len() == 3, "taken out or looked at within its hold");
        // A slot views it again within the hold: what the title wrote meanwhile is seen.
        textures[2].live_slots.store(1, Ordering::Relaxed);
        scan_kept(&viewed, &mut out);
        assert!(out.len() == 1 && Arc::ptr_eq(&out[0], &textures[2]), "a write while no slot viewed it was lost");
        take(&textures[2], pool + 2 * page);
        out.clear();
        // No slot again, and the hold passes: taken out, its tracker to be dropped.
        textures[2].live_slots.store(0, Ordering::Relaxed);
        textures[2].last_used.store(frame, Ordering::Relaxed);
        scan_all(&mut viewed, frame + DETACH_AGE, true, &mut out, &mut detach);
        assert!(viewed.len() == 2 && detach.len() == 1 && Arc::ptr_eq(&detach[0], &textures[2]));
        assert_eq!(detach_paced(std::mem::take(&mut detach)), (1, 1));
        assert_eq!(textures[2].tracked_state.load(Ordering::Relaxed), 0, "still tracked");
        assert!(textures[2].tracked.lock().unwrap_or_else(|e| e.into_inner()).is_none());

        // A texture only the list still holds goes at the next such walk, though it was
        // used a moment ago.
        let lone = bare_texture();
        lone.last_used.store(frame + DETACH_AGE, Ordering::Relaxed);
        viewed.push(ViewedEntry::new(lone));
        scan_all(&mut viewed, frame + DETACH_AGE + 1, true, &mut out, &mut detach);
        assert!(viewed.len() == 2 && detach.is_empty(), "kept with nothing else holding it");
        // Without the switch a texture no slot views goes at once.
        textures[1].live_slots.store(0, Ordering::Relaxed);
        textures[1].last_used.store(frame + DETACH_AGE + 2, Ordering::Relaxed);
        scan_all(&mut viewed, frame + DETACH_AGE + 2, false, &mut out, &mut detach);
        assert!(viewed.len() == 1 && detach.len() == 1 && Arc::ptr_eq(&detach[0], &textures[1]) && out.is_empty());
        detach.pop().expect("one").detach_tracked();

        // Forty trackers to drop: the frame's share now, the rest at the next look.
        let many: Vec<Arc<MetalTexture>> = (0..DETACHES_A_FRAME + 8).map(|_| tracked(pool + page)).collect();
        assert_eq!(detach_paced(many), (DETACHES_A_FRAME + 8, DETACHES_A_FRAME));
        assert_eq!(PENDING_DETACH.lock().unwrap_or_else(|e| e.into_inner()).len(), 8);
        assert_eq!(detach_paced(Vec::new()), (0, 8));
        assert!(PENDING_DETACH.lock().unwrap_or_else(|e| e.into_inner()).is_empty());

        drop(viewed);
        textures[0].detach_tracked();
        drop(textures);
        crate::watch::tests::free(pool);
    }

    /// mac (`VICTORY_METAL_VIEWED_FAST=1`): a texture uploaded before whose
    /// entry keeps a clean bit, and for which a finer mip then waits, is
    /// looked at by the frame's look all the same: taken from the queue of
    /// first uploads, which the look gives up otherwise.
    #[test]
    fn with_viewed_fast_a_finer_mip_is_uploaded_though_the_kept_bit_is_clean() {
        let name = "with_viewed_fast_a_finer_mip_is_uploaded_though_the_kept_bit_is_clean";
        let _alone = PENDING_DETACH_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        if super::super::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        use crate::metal::streaming::{Switch, test_set};
        let _on = test_set(Switch::ViewedFast, true);
        let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(64, 64, 28, 1)).expect("desc");
        desc.mip_levels = 3;
        let size = crate::resource::texture_layout(&desc).expect("layout").planes[0].layout.size as usize;
        let page = crate::watch::PAGE;
        let pool = crate::watch::tests::pool(size.div_ceil(page));
        // SAFETY: the pool, which nothing guards yet.
        let bytes = unsafe { std::slice::from_raw_parts_mut(pool as *mut u8, size) };
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = ((i.wrapping_mul(37) ^ (i >> 5)) | 1) as u8;
        }
        let t = Arc::new(make(pool, &desc, 0, None).expect("a texture in the pool"));
        let kept = || {
            let viewed = VIEWED.read().unwrap_or_else(|e| e.into_inner());
            viewed.iter().find(|e| Arc::ptr_eq(&e.tex, &t)).map(|e| e.kept_clean(|_| true))
        };
        let hash_of = |sub: usize| t.state.lock().unwrap_or_else(|e| e.into_inner()).hashes.get(sub).copied().unwrap_or(0);
        // Frames far past the last walk that took entries out, whichever test made it.
        let frame = VIEWED_SWEPT.load(Ordering::Relaxed) + 1000;
        let mut stream = Stream::default();
        // A view of level 1 and coarser, a slot: uploaded at the frame's look without level 0.
        note_viewed_mip(&t, 1);
        add_slot(&t);
        let first = refresh_viewed_as(frame, &mut stream, false);
        assert!(t.tried.load(Ordering::Relaxed) && hash_of(1) != 0 && hash_of(0) == 0, "levels 1 and 2 alone uploaded");
        // The next look reads it once more and keeps its bit.
        let second = refresh_viewed_as(frame + 1, &mut stream, false);
        assert_eq!(kept(), Some(Some(true)), "no clean bit kept");
        // A view of level 0: the bit is clean still, and the look uploads the level.
        note_viewed_mip(&t, 0);
        assert!(t.needs_mip_upload.load(Ordering::Acquire) && has_untried());
        let third = refresh_viewed_as(frame + 2, &mut stream, false);
        assert!(!third.is_empty() && hash_of(0) != 0, "the finer mip was passed over with its kept bit");
        assert!(!t.needs_mip_upload.load(Ordering::Acquire));

        // No slot views it: taken out at the next walk that takes entries out, its tracker
        // dropped in its turn.
        remove_slot(&t);
        t.last_used.store(0, Ordering::Relaxed);
        drop(refresh_viewed_as(frame + 2 + SWEEP_FRAMES, &mut stream, false));
        assert_eq!(kept(), None, "still listed");
        assert_eq!(t.tracked_state.load(Ordering::Relaxed), 0, "its tracker was not taken from it");
        assert!(t.tracked.lock().unwrap_or_else(|e| e.into_inner()).is_none());
        // (Other tests' textures may wait too: all dropped before the pool goes.)
        while !PENDING_DETACH.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            detach_paced(Vec::new());
        }
        drop((first, second, third));
        drop(t);
        crate::watch::tests::free(pool);
    }

    /// The tests of levels left out: a texture of three levels in a pool of
    /// its own, whose first two share no page.
    struct Leveled {
        t: Arc<MetalTexture>,
        pool: usize,
        fine: (usize, usize),
        coarse: (usize, usize),
    }

    impl Leveled {
        /// None, said, with no Metal bridge.
        fn new(name: &str, follows: bool) -> Option<Self> {
            if super::super::metal().is_none() {
                println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
                return None;
            }
            let (_, mut desc) = crate::resource::texture_memory(crate::resource::test_texture(512, 512, 28, 1)).expect("desc");
            desc.mip_levels = 3;
            let size = crate::resource::texture_layout(&desc).expect("layout").planes[0].layout.size as usize;
            let page = crate::watch::PAGE;
            let pool = crate::watch::tests::pool(size.div_ceil(page));
            // SAFETY: the pool, which nothing guards yet.
            let bytes = unsafe { std::slice::from_raw_parts_mut(pool as *mut u8, size) };
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = ((i.wrapping_mul(37) ^ (i >> 5)) | 1) as u8;
            }
            let make = || Arc::new(make(pool, &desc, 0, None).expect("a texture in the pool"));
            let t = if follows { crate::metal::follow_mips::following(make) } else { make() };
            assert_eq!(t.follow.is_some(), follows || crate::metal::follow_mips::on(), "which textures follow their slots");
            let (fine, coarse) = (t.spans[0], t.spans[1]);
            assert!(fine.1 / page <= coarse.0 / page || coarse.1 / page <= fine.0 / page, "levels 0 and 1 share a page: {fine:?}, {coarse:?}");
            Some(Self { t, pool, fine, coarse })
        }

        fn hash_of(&self, sub: usize) -> u64 {
            self.t.state.lock().unwrap_or_else(|e| e.into_inner()).hashes[sub]
        }

        fn write(&self, at: usize, v: u8) {
            // SAFETY: inside the pool; a guarded page faults, and the handler opens it.
            unsafe { ((self.pool + at) as *mut u8).write_volatile(v) }
        }

        /// What a level's hash is once it is uploaded whole.
        fn now(&self, (a, b): (usize, usize)) -> u64 {
            // SAFETY: inside the pool.
            hash_bytes(unsafe { std::slice::from_raw_parts((self.pool + a) as *const u8, b - a) })
        }

        /// A slot of the test's own shows `level`: the texture is in no list
        /// that another test's look goes through.
        fn show(&self, level: u8) {
            if self.t.follow.as_ref().expect("follows its slots").enter(level) {
                self.t.needs_mip_upload.store(true, Ordering::Release);
            }
        }

        /// A first look that finds nothing mapped, as before the title
        /// commits the memory. What the pool holds is new to the next look.
        fn empty_first_look(&self) {
            assert!(!self.t.tried.load(Ordering::Relaxed) && !self.t.uploading.swap(true, Ordering::Acquire));
            let (mut cmds, mut batch) = (Vec::new(), StagingBatch::default());
            let all = [(self.pool, self.pool + self.t.watched.1)];
            self.t.detile_dirty_inner(true, false, &[], &all, 0, &mut cmds, &mut batch, None);
            assert!(cmds.is_empty() && self.t.tried.load(Ordering::Relaxed));
            assert_eq!([self.hash_of(0), self.hash_of(1), self.hash_of(2)], [1; 3]);
        }

        fn done(self, kept: Vec<Staging>) {
            drop(kept);
            drop(self.t);
            crate::watch::tests::free(self.pool);
        }
    }

    /// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): a level finer than any view of
    /// the texture is uploaded for a copy all the same; what is written to it
    /// later is uploaded for the next copy (it stayed as the first copy read
    /// it: the look between them took the change and left no mark).
    #[test]
    fn a_level_only_copies_read_is_brought_up_to_date_for_each() {
        let Some(l) = Leveled::new("a_level_only_copies_read_is_brought_up_to_date_for_each", true) else { return };
        let mut stream = Stream::default();
        let mut kept = Vec::new();
        note_viewed_mip(&l.t, 1);
        l.show(1);
        kept.push(l.t.refresh(1, &mut stream).expect("a first upload"));
        assert_eq!(l.hash_of(0), 0, "level 0 was never viewed");
        kept.push(l.t.refresh_now(1, &mut stream).expect("a copy reads every level"));
        assert_eq!(l.hash_of(0), l.now(l.fine));
        l.write(l.fine.0 + 100, 0xa4);
        assert!(l.t.refresh(2, &mut stream).is_none(), "uploaded a level no slot shows");
        assert_eq!(l.hash_of(0), BEHIND);
        kept.push(l.t.refresh_now(2, &mut stream).expect("the second copy reads what was written"));
        assert_eq!(l.hash_of(0), l.now(l.fine));
        l.done(kept);
    }

    /// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): the first look found the memory
    /// empty; level 0, written while only level 1 was shown, is uploaded when
    /// a slot shows it.
    #[test]
    fn a_level_filled_after_an_empty_first_look_is_uploaded_when_shown() {
        let Some(l) = Leveled::new("a_level_filled_after_an_empty_first_look_is_uploaded_when_shown", true) else { return };
        let mut stream = Stream::default();
        let mut kept = Vec::new();
        note_viewed_mip(&l.t, 1);
        l.show(1);
        l.empty_first_look();
        kept.push(l.t.refresh(2, &mut stream).expect("level 1 is shown and was written"));
        assert_eq!(l.hash_of(0), BEHIND);
        l.show(0);
        l.t.min_viewed_mip.store(0, Ordering::Release);
        l.t.needs_mip_upload.store(true, Ordering::Release);
        kept.push(l.t.refresh(3, &mut stream).expect("level 0 is shown"));
        assert_eq!(l.hash_of(0), l.now(l.fine));
        l.done(kept);
    }

    /// mac (`VICTORY_METAL_EMPTY_LEVELS=1|count`): the same order without
    /// `VICTORY_METAL_FOLLOW_MIPS`: level 0 is uploaded when it is viewed
    /// with `1`, and noted alone with `count`, which leaves it as it was.
    #[test]
    fn a_level_filled_after_an_empty_first_look_is_counted_or_uploaded() {
        use crate::metal::empty_levels::{FORCED, Mode};
        let name = "a_level_filled_after_an_empty_first_look_is_counted_or_uploaded";
        if crate::metal::follow_mips::on() {
            println!("SKIPPED {name}: VICTORY_METAL_FOLLOW_MIPS=1 marks such levels itself");
            return;
        }
        for mode in [Mode::Off, Mode::Count, Mode::On] {
            let Some(l) = Leveled::new(name, false) else { return };
            FORCED.set(Some(mode));
            let noted = || l.t.state.lock().unwrap_or_else(|e| e.into_inner()).emptied.clone();
            let mut stream = Stream::default();
            let mut kept = Vec::new();
            l.t.min_viewed_mip.store(1, Ordering::Release);
            l.empty_first_look();
            kept.push(l.t.refresh(2, &mut stream).expect("level 1 is viewed and was written"));
            assert_eq!(noted(), if mode == Mode::Off { vec![] } else { vec![0] }, "{mode:?}");
            assert_eq!(l.hash_of(0), u64::from(mode != Mode::On), "{mode:?}");
            // A view of level 0, as `note_viewed_mip` says it, but in no queue of the process's.
            l.t.min_viewed_mip.store(0, Ordering::Release);
            l.t.needs_mip_upload.store(true, Ordering::Release);
            let staging = l.t.refresh(3, &mut stream);
            assert_eq!(staging.is_some(), mode == Mode::On, "{mode:?}");
            kept.extend(staging);
            assert_eq!(l.hash_of(0), if mode == Mode::On { l.now(l.fine) } else { 1 }, "{mode:?}");
            assert!(noted().is_empty(), "{mode:?}");
            FORCED.set(None);
            l.done(kept);
        }
    }

    /// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): a copy into the texture, after
    /// which nothing is uploaded, has the levels left out uploaded first:
    /// those whose memory changed and those never uploaded.
    #[test]
    fn levels_left_out_are_uploaded_before_a_copy_into_the_texture() {
        let name = "levels_left_out_are_uploaded_before_a_copy_into_the_texture";
        for changed in [false, true] {
            let Some(l) = Leveled::new(name, true) else { return };
            let mut stream = Stream::default();
            let mut kept = Vec::new();
            note_viewed_mip(&l.t, 0);
            l.show(if changed { 0 } else { 1 });
            kept.push(l.t.refresh(1, &mut stream).expect("a first upload"));
            if changed {
                assert!(!l.t.levels_behind() && l.t.catch_up(1, &mut stream).is_none(), "nothing was left out");
                l.show(1);
                l.t.follow.as_ref().expect("follows").leave(0);
                l.write(l.fine.0 + 100, 0xa4);
                assert!(l.t.refresh(2, &mut stream).is_none());
            }
            assert_eq!(l.hash_of(0), if changed { BEHIND } else { 0 });
            assert!(l.t.levels_behind());
            kept.push(l.t.catch_up(2, &mut stream).expect("level 0 was left out"));
            assert_eq!(l.hash_of(0), l.now(l.fine));
            assert!(!l.t.levels_behind());
            l.t.gpu_wrote();
            assert!(l.t.catch_up(3, &mut stream).is_none(), "the texture is the GPU's");
            l.done(kept);
        }
    }

    /// mac (`VICTORY_METAL_FOLLOW_MIPS=1`): what is written to a level no slot
    /// shows any more is not uploaded, and is once a slot shows it again or a
    /// copy reads it, though nothing was written meanwhile.
    #[test]
    fn a_level_no_slot_shows_is_left_behind_until_one_does() {
        // (`enter_level` puts the texture in the queue the other test's look takes from.)
        let _alone = PENDING_DETACH_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let Some(l) = Leveled::new("a_level_no_slot_shows_is_left_behind_until_one_does", true) else { return };
        let (t, fine, coarse) = (l.t.clone(), l.fine, l.coarse);
        let follow = t.follow.as_ref().expect("a texture of three levels follows its slots");
        let hash_of = |sub: usize| l.hash_of(sub);
        let write = |at: usize, v: u8| l.write(at, v);
        let now = |span: (usize, usize)| l.now(span);
        let show = |level: u8| l.show(level);
        let mut stream = Stream::default();
        let mut kept = Vec::new();

        // Level 0 is shown: all three uploaded.
        note_viewed_mip(&t, 0);
        show(0);
        kept.push(t.refresh(1, &mut stream).expect("a first upload"));
        assert_eq!(hash_of(0), now(fine));

        // Its slot shows level 1 now. A write to level 0 is seen and left; one to level 1 is uploaded.
        show(1);
        follow.leave(0);
        write(fine.0 + 100, 0xa4);
        assert!(t.refresh(2, &mut stream).is_none(), "uploaded a level no slot shows");
        assert_eq!(hash_of(0), BEHIND);
        write(coarse.0 + 100, 0xa4);
        kept.push(t.refresh(3, &mut stream).expect("level 1 is shown"));
        assert_eq!(hash_of(0), BEHIND);
        assert!(t.refresh(4, &mut stream).is_none(), "nothing was written");

        // Level 0 is shown again: uploaded, though nothing was written since the last look.
        show(0);
        assert!(t.needs_mip_upload.load(Ordering::Acquire), "level 0 shown while behind asks for a look");
        kept.push(t.refresh(5, &mut stream).expect("level 0 was behind"));
        assert_eq!(hash_of(0), now(fine));
        // Shown no more and not written: nothing to bring when it is shown the next time.
        follow.leave(0);
        write(coarse.0 + 100, 0xa6);
        kept.push(t.refresh(6, &mut stream).expect("level 1 is shown"));
        assert_eq!(hash_of(0), now(fine));
        show(0);
        assert!(t.refresh(7, &mut stream).is_none(), "level 0 is as its memory");

        // Behind once more, all zeros this time, and a copy reads it.
        follow.leave(0);
        write(coarse.0 + 100, 0xa8);
        kept.push(t.refresh(8, &mut stream).expect("level 1 is shown"));
        for at in fine.0..fine.1 {
            write(at, 0);
        }
        assert!(t.refresh(9, &mut stream).is_none());
        assert_eq!(hash_of(0), BEHIND);
        kept.push(t.refresh_now(9, &mut stream).expect("a copy reads every level"));
        assert_eq!(hash_of(0), 1, "zeros are uploaded over what the texture held");
        // And after the copy the slots' levels count again.
        write(fine.0 + 100, 0xa4);
        assert!(t.refresh(10, &mut stream).is_none());
        assert_eq!(hash_of(0), BEHIND);

        // The way the heaps take: a slot that shows it asks for the look itself.
        enter_level(&t, 0);
        assert!(t.needs_mip_upload.load(Ordering::Acquire));
        UNTRIED.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| !Arc::ptr_eq(x, &t));
        drop(t);
        l.done(kept);
    }
}
