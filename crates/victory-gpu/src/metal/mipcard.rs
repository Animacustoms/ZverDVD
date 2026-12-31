//! mac: the card side of the mip handles (`crate::mips`,
//! `VICTORY_MIPS_ON_CARD`), written for Metal. The
//! order it keeps is `crate::mips`'s ("Order").
//!
//! **A change's texture** ([`Hosted`]): a Metal texture of the levels from
//! the change's first on (`crate::metal::texture::for_handle`), with no title
//! memory behind it: no write-watch tracker, no checksum, never refreshed,
//! never resized, not in the table by memory. Made by the first that needs
//! it (the detiling of a read on a storage worker, or the drain).
//!
//! **The registry** by handle: the texture shown, and the heap slots made at
//! the handle. A handle shows nothing until the drain that records its
//! first exchange; a slot made before that is null and is written at that
//! drain. A slot made between a later completion and its drain gets the
//! texture shown before.
//!
//! **The drain** ([`drain`], on the submit thread, ahead of the frame's
//! lists and ahead of `crate::descriptor::metal::take_late` in the same
//! stream): the uploads and card copies in the order queued, and at each
//! exchange the slots showing the handle are given their new entries late,
//! written by the GPU after those copies. Work the GPU already has reads
//! the old entry and the old texture, which each slot held until now and
//! the late entry holds until the GPU has run it; lists submitted after
//! read the new one, filled ahead of them. This is what an earlier attempt
//! of our own lacked.

#[cfg_attr(not(windows), allow(dead_code))]
mod runs;
#[cfg(windows)]
mod sweep;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use victory_formats::texture::{Dimension, Layout};

#[cfg(windows)]
use super::Stream;
#[cfg(windows)]
use super::texture::{MetalTexture, Staging};
#[cfg(windows)]
use crate::mips::Op;
use crate::resource::ResourceDesc;

/// A placed resource description as it is compared: words 1 and 13 are
/// struct padding where the title leaves stack values.
pub(crate) fn desc_key(desc: &[u32; 14]) -> [u32; 14] {
    let mut key = *desc;
    key[1] = 0;
    key[13] = 0;
    key
}

/// The first level a placed texture's view shows:
/// every view kind with levels has it in the same word, and the title's
/// rewrite after a mip swap writes it into each.
pub(crate) fn first_mip(view: &[u32]) -> u32 {
    match *view {
        [_, 4 | 5 | 8 | 9 | 10, _, _, first, ..] => first.min(15),
        _ => 0,
    }
}

fn resource_desc(key: &[u32; 14]) -> ResourceDesc {
    // SAFETY: 56 bytes in the description's layout.
    unsafe { key.as_ptr().cast::<ResourceDesc>().read_unaligned() }
}

/// The console layout of plane 0 of a texture of description `desc`
/// (words); none for a buffer or a description the layout library does not
/// know.
pub(crate) fn placed_layout(desc: &[u32; 14]) -> Option<Layout> {
    let d = resource_desc(desc);
    if d.dimension == 1 {
        return None;
    }
    Some(crate::resource::texture_layout(&d)?.planes.first()?.layout.clone())
}

/// A handle's texture of one description from one first level: the full
/// description's console layout, which says where a read's levels lie.
pub(crate) struct Shape {
    layout: Layout,
    key: [u32; 14],
    first: u32,
}

impl Shape {
    pub(crate) fn layout(&self) -> &Layout {
        &self.layout
    }
}

type Shapes = HashMap<([u32; 14], u32), Option<Arc<Shape>>>;
static SHAPES: Mutex<Option<Shapes>> = Mutex::new(None);

/// The shape of a mip handle's texture of description `key` that holds the
/// levels from `first` on; none where the layout library does not know the
/// description, or it has no such level. One per description and level for
/// the run (the title has a few hundred classes).
pub(crate) fn handle_shape(key: &[u32; 14], first: u32) -> Option<Arc<Shape>> {
    let mut shapes = SHAPES.lock().unwrap_or_else(|e| e.into_inner());
    shapes
        .get_or_insert_with(HashMap::new)
        .entry((*key, first))
        .or_insert_with(|| {
            let layout = placed_layout(key)?;
            (first < layout.desc.mips).then(|| Arc::new(Shape { layout, key: *key, first }))
        })
        .clone()
}

/// A change's texture: the levels from `first` on of the description `key`.
pub(crate) struct Hosted {
    key: [u32; 14],
    first: u32,
    mips: u32,
    /// Array slices (1 for a volume, whose depth is `depth`).
    slices: u32,
    width: u32,
    height: u32,
    depth: u32,
    /// The bytes of its levels as they are uploaded.
    bytes: u64,
    #[cfg(windows)]
    texture: OnceLock<Option<Arc<MetalTexture>>>,
    /// mac: a thread has begun to make it ([`Self::texture`]): one that
    /// comes meanwhile waits for that thread, and its wait is counted.
    #[cfg(windows)]
    making: std::sync::atomic::AtomicBool,
}

/// mac: asks for a handle's texture that found another thread making it,
/// the time they waited for it (ns) and the longest such wait, since the
/// line (`crate::mips::line`). With `VICTORY_MIPS_TEXTURE_EARLY=1` the
/// maker may be a storage worker and the one that waits the drain on the
/// submitting thread, which is on the frame's path (the review of 18
/// December): this is where it shows.
static MET_MAKING: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

/// [`MET_MAKING`] since the last call: asks, ns waited, the longest wait.
pub(crate) fn take_met_making() -> [u64; 3] {
    [0, 1, 2].map(|i| MET_MAKING[i].swap(0, Relaxed))
}

static MADE: AtomicU64 = AtomicU64::new(0);
static MADE_BYTES: AtomicU64 = AtomicU64::new(0);
/// Bytes of the levels uploaded into them: what the reads brought, without
/// the levels copied on the card.
static UPLOADED: AtomicU64 = AtomicU64::new(0);
static GONE: AtomicU64 = AtomicU64::new(0);
static GONE_BYTES: AtomicU64 = AtomicU64::new(0);
static NOT_MADE: AtomicU64 = AtomicU64::new(0);

impl Hosted {
    /// A texture of `shape`, not made yet.
    pub(crate) fn for_handle(shape: &Shape) -> Option<Arc<Hosted>> {
        let l = &shape.layout;
        let three_d = l.desc.dimension == Dimension::Tex3d;
        let slices = if three_d { 1 } else { l.slices };
        let bytes: u64 = (shape.first..l.desc.mips)
            .map(|level| {
                let m = &l.mips[level as usize];
                u64::from(m.width)
                    * u64::from(l.desc.element_bytes)
                    * u64::from(m.height)
                    * u64::from(l.subresource_depth(level))
                    * u64::from(slices)
            })
            .sum();
        Some(Arc::new(Hosted {
            key: shape.key,
            first: shape.first,
            mips: l.desc.mips,
            slices,
            width: l.desc.width,
            height: l.desc.height,
            depth: if three_d { l.desc.depth.max(1) } else { 1 },
            bytes,
            #[cfg(windows)]
            texture: OnceLock::new(),
            #[cfg(windows)]
            making: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// Whether it holds title level `level` of slice `slice`.
    pub(crate) fn holds(&self, level: u32, slice: u32) -> bool {
        level >= self.first && level < self.mips && slice < self.slices
    }

    /// The texels of title level `level`, `depth` slices deep.
    pub(crate) fn texels(&self, level: u32, depth: u32) -> [u32; 3] {
        [(self.width >> level).max(1), (self.height >> level).max(1), depth.max(1)]
    }

    /// The Metal texture, made here if it is not yet; none: Metal made none.
    #[cfg(windows)]
    pub(crate) fn texture(&self) -> Option<&Arc<MetalTexture>> {
        // Made already: the usual case, one load.
        if let Some(made) = self.texture.get() {
            return made.as_ref();
        }
        // mac: another thread has begun to make it: this one waits for it
        // below, and the wait is counted (log only).
        let waiting = self.making.swap(true, Relaxed).then(std::time::Instant::now);
        let made = self.texture_made();
        if let Some(waiting) = waiting {
            let ns = waiting.elapsed().as_nanos() as u64;
            MET_MAKING[0].fetch_add(1, Relaxed);
            MET_MAKING[1].fetch_add(ns, Relaxed);
            MET_MAKING[2].fetch_max(ns, Relaxed);
        }
        made
    }

    /// [`Self::texture`]: made here unless it is made, or being made (then
    /// this waits for it).
    #[cfg(windows)]
    fn texture_made(&self) -> Option<&Arc<MetalTexture>> {
        self.texture
            .get_or_init(|| {
                let made = super::texture::for_handle(&resource_desc(&self.key), self.first).map(Arc::new);
                match &made {
                    Some(_) => {
                        MADE.fetch_add(1, Relaxed);
                        MADE_BYTES.fetch_add(self.bytes, Relaxed);
                    }
                    None => {
                        NOT_MADE.fetch_add(1, Relaxed);
                    }
                }
                made
            })
            .as_ref()
    }

    /// mac (`VICTORY_MEMORY_LEDGER`): its Metal texture's handle, if made.
    pub(crate) fn handle(&self) -> Option<u64> {
        #[cfg(windows)]
        {
            self.texture.get().and_then(Option::as_ref).map(|t| t.handle)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// Whether Metal was asked for it yet (it made one or none).
    #[cfg(windows)]
    pub(crate) fn asked(&self) -> bool {
        self.texture.get().is_some()
    }

    /// Whether Metal was asked for it and made none.
    pub(crate) fn unmade(&self) -> bool {
        #[cfg(windows)]
        { matches!(self.texture.get(), Some(None)) }
        #[cfg(not(windows))]
        { false }
    }

    /// Metal was asked for it and made none.
    #[cfg(all(test, windows))]
    pub(crate) fn refuse_for_test(&self) {
        assert!(self.texture.set(None).is_ok(), "it was asked for already");
    }

    /// Its bytes on the card; none for one Metal did not make.
    pub(crate) fn bytes(&self) -> Option<u64> {
        (!self.unmade()).then_some(self.bytes)
    }
}

#[cfg(windows)]
impl Drop for Hosted {
    fn drop(&mut self) {
        if matches!(self.texture.get(), Some(Some(_))) {
            GONE.fetch_add(1, Relaxed);
            GONE_BYTES.fetch_add(self.bytes, Relaxed);
        }
    }
}

/// A heap slot made at a handle: the record key it was made from and its
/// view (resource description, view description with the handle).
type Slot = (u64, [u32; 14], [u32; 16]);

#[derive(Default)]
struct Entry {
    shown: Option<Arc<Hosted>>,
    /// mac: the frame (plus one) a slot was first made null at this handle while it showed nothing; 0: none.
    first_null: u64,
    /// mac: which texture of the title's the handle's levels are (its mip file's path hash and texinfo index), 0
    /// when it has no name: two handles with the same are two level sets of one texture.
    ident: u64,
    /// By heap (its address) and index. A slot written with something else since stays until the handle's texture
    /// changes, or the sweep finds it (`VICTORY_MIP_SLOTS_SWEEP`, [`sweep`]).
    slots: runs::List,
    /// mac (`VICTORY_MIP_SLOTS_SWEEP`): how many slots ask for the next sweep.
    #[cfg(windows)]
    sweep_at: usize,
}

static REGISTRY: Mutex<Option<HashMap<u64, Entry>>> = Mutex::new(None);

/// mac: by [`Entry::ident`], the handle that last began showing a texture of it. Taken under the registry's lock
/// or alone, never the other way round.
static BY_IDENT: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);

fn with_by_ident<R>(f: impl FnOnce(&mut HashMap<u64, u64>) -> R) -> R {
    f(BY_IDENT.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new))
}

fn with_registry<R>(f: impl FnOnce(&mut HashMap<u64, Entry>) -> R) -> R {
    // mac: counted with `VICTORY_METAL_DELIVERY_LOG=1` (`crate::lock_count`).
    f(crate::lock_count::lock(crate::lock_count::Lock::Registry, &REGISTRY).get_or_insert_with(HashMap::new))
}

/// `handle` is handed out: known from here on, showing nothing, so that a
/// slot made at it before its first exchange is noted and written then.
pub(crate) fn handle_made(handle: u64, ident: u64) {
    with_registry(|r| {
        r.entry(handle).or_default().ident = ident;
    });
}

/// `hosted` will be `handle`'s texture at the drain that takes its exchange
/// (`crate::mips`, `exchange`, under the queue's lock, with the exchange's
/// op queued behind it): nothing changes here, the drain does it
/// ([`drain`]), so that no slot is made at a texture whose copies are not
/// recorded yet.
pub(crate) fn handle_shows(handle: u64, _key: [u32; 14], _first: u32, _shape: Arc<Shape>, _hosted: Arc<Hosted>) {
    let _ = handle;
}

/// `handle` is released: it shows nothing, and its slots are forgotten
/// (each keeps the texture it shows until the title writes it again).
pub(crate) fn handle_released(handle: u64) {
    let gone = with_registry(|r| {
        let gone = r.remove(&handle);
        if let Some(e) = &gone
            && e.ident != 0
        {
            with_by_ident(|b| {
                if b.get(&e.ident) == Some(&handle) {
                    b.remove(&e.ident);
                }
            });
        }
        gone
    });
    drop(gone);
}

/// mac: a slot was made null at `handle` because it shows nothing yet (black until its first exchange).
pub(crate) fn note_null(handle: u64) {
    with_registry(|r| {
        if let Some(e) = r.get_mut(&handle)
            && e.first_null == 0
        {
            e.first_null = crate::frame::current() + 1;
        }
    });
}

/// mac: handles that first showed a texture after slots were made null at them, by the frames from the first
/// such slot to the exchange: 0, 1, 2-3, 4-15, 16 and more.
static NULL_WAITS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

fn note_null_wait(frames: u64) {
    let bucket = match frames {
        0 => 0,
        1 => 1,
        2..=3 => 2,
        4..=15 => 3,
        _ => 4,
    };
    NULL_WAITS[bucket].fetch_add(1, Relaxed);
}

/// mac: [`NULL_WAITS`] since the last call.
pub(crate) fn take_null_waits() -> [u64; 5] {
    std::array::from_fn(|i| NULL_WAITS[i].swap(0, Relaxed))
}

/// mac: the texture `handle` shows now (none before its first exchange) and its [`Entry::ident`]. With `stand_in`,
/// a handle that shows none yet gets the texture another handle of the same texture of the title's shows (another
/// level set of it), and says so (the third value).
#[cfg(windows)]
pub(crate) fn shown_and_ident(handle: u64, stand_in: bool) -> (Option<Arc<MetalTexture>>, u64, bool) {
    let visible = |e: &Entry| Some(e.shown.as_ref()?.texture()?.clone());
    with_registry(|r| {
        let Some(e) = r.get(&handle) else { return (None, 0, false) };
        let ident = e.ident;
        if let Some(t) = visible(e) {
            return (Some(t), ident, false);
        }
        if !stand_in || ident == 0 {
            return (None, ident, false);
        }
        let other = with_by_ident(|b| b.get(&ident).copied());
        let t = other.filter(|&o| o != handle).and_then(|o| visible(r.get(&o)?));
        let stood = t.is_some();
        (t, ident, stood)
    })
}

/// Slot `index` of the heap at `heap` was made from record `key` as the view
/// `(resource, desc)` of `handle`: written again when the handle's texture
/// changes.
pub(crate) fn slot_made(handle: u64, heap: usize, index: u32, key: u64, resource: &[u32; 14], desc: &[u32; 16]) {
    with_registry(|r| {
        if let Some(e) = r.get_mut(&handle) {
            e.slots.insert((heap, index), (key, *resource, *desc));
            // mac (`VICTORY_MIP_SLOTS_SWEEP`; one comparison for a list that is not long).
            #[cfg(windows)]
            sweep::noted(handle, e.slots.len(), &mut e.sweep_at);
        }
    });
}

/// The slots of `stale`, each as it was when noted from that record, were
/// found made from another: they show `handle` no longer and are forgotten,
/// but for one noted again since from another record, and one the title has
/// written the same record back to since (its key is the same, and the slot
/// shows the handle). That is seen under the lock of the slot's stripe, which
/// its writer holds from noting it here until its heap says its record. The
/// slots of a run lie together in `stale`.
#[cfg(windows)]
fn forget_slots(handle: u64, stale: &[((usize, u32), u64)]) {
    for of_run in stale.chunk_by(|a, b| runs::run_of(a.0) == runs::run_of(b.0)) {
        let (heap, run) = runs::run_of(of_run[0].0);
        // (The stripe's lock, then the registry's, as the slot's writer.)
        let forget = |records: &[AtomicU64]| {
            with_registry(|r| {
                let Some(e) = r.get_mut(&handle) else { return };
                for &(at, key) in of_run {
                    let now = records.get(at.1 as usize % runs::RUN);
                    if now.is_none_or(|now| now.load(std::sync::atomic::Ordering::Acquire) != key) {
                        e.slots.remove(at, key);
                    }
                }
            });
        };
        if !crate::descriptor::metal::run_records(heap, run << 8, forget) {
            // The heap is gone, and its slots with it.
            forget(&[]);
        }
    }
}

/// The slots noted at `handle` when its texture changed, `taken` of its list then, are made again by `remake`; says how
/// many were. One it says is made from another record by now is forgotten. Called outside the registry's lock: a making
/// takes its heap's stripe lock, then the registry's ([`shown_and_ident`], [`slot_made`]).
///
/// Those of a long list are taken a few hundred at a time, and the registry's lock is let go between: the threads that
/// write slots wait for it. None is missed for that: a slot is noted before the texture its entry gets is looked up, both
/// under that lock, so one that is noted too late to be found here gets the new texture by itself. One noted again
/// meanwhile may be made twice, which changes nothing.
#[cfg(windows)]
fn remake_slots(handle: u64, taken: runs::Taken, mut remake: impl FnMut(usize, u32, u64, &[u32; 14], &[u32; 16]) -> bool) -> u64 {
    let (mut remade, mut stale) = (0, Vec::new());
    let mut make = |slots: &mut Vec<(runs::At, Slot)>| {
        for ((heap, index), (key, resource, desc)) in slots.drain(..) {
            if remake(heap, index, key, &resource, &desc) {
                remade += 1;
            } else {
                stale.push(((heap, index), key));
            }
        }
        // (By run: a table gives them in no order.)
        stale.sort_unstable();
        forget_slots(handle, &stale);
        stale.clear();
    };
    match taken {
        runs::Taken::All(mut slots) => make(&mut slots),
        runs::Taken::Runs(runs) => {
            let (mut rest, mut some) = (&runs[..], Vec::new());
            while !rest.is_empty() {
                // (Released since: the rest keep what they show, as with a release after this.)
                let Some(done) = with_registry(|r| Some(r.get(&handle)?.slots.copy(rest, &mut some))) else { break };
                rest = &rest[done..];
                make(&mut some);
            }
        }
    }
    remade
}

/// Frames between two lines.
const LINE_FRAMES: u64 = 600;
static LINE_AT: AtomicU64 = AtomicU64::new(0);

/// Records what waits for the handles (`crate::mips::take`) into `stream`,
/// in order: uploads, card copies, and at each exchange the late entries of
/// the slots showing the handle (queued for `take_late`, which the caller
/// runs on the same stream after this). The staging memory to keep until
/// the GPU ran the stream, and how many ops it holds, for [`drained`]. One at
/// a time from here until then (`crate::metal::queue::hold_late`): two
/// streams keep the ops' order.
#[cfg(windows)]
pub(crate) fn drain(stream: &mut Stream) -> (Vec<Staging>, u64) {
    if !crate::mips::pending() {
        return (Vec::new(), 0);
    }
    crate::mips::submission();
    let ops = crate::mips::take();
    let n = ops.len() as u64;
    let staging = record(stream, ops);
    // mac (`VICTORY_MIPS_BURST_AHEAD=1`).
    super::mip_ahead::drained();
    (staging, n)
}

/// Once a submission with the switch on: the lines, every so many frames.
#[cfg(windows)]
pub(crate) fn tick() {
    sweep::tick();
    let frame = crate::frame::current();
    let last = LINE_AT.load(Relaxed);
    if frame >= last + LINE_FRAMES && LINE_AT.compare_exchange(last, frame, Relaxed, Relaxed).is_ok() {
        crate::mips::line(frame - last);
    }
}

/// The stream [`drain`] recorded `n` ops into is queued.
#[cfg(windows)]
pub(crate) fn drained(n: u64) {
    crate::mips::queued(n);
}

/// Whether a submission must [`drain`] or wait for another's
/// (`crate::mips::pending`).
#[cfg(windows)]
pub(crate) fn pending() -> bool {
    crate::mips::pending()
}

#[cfg(windows)]
fn record(stream: &mut Stream, ops: impl IntoIterator<Item = Op>) -> Vec<Staging> {
    let mut staging = Vec::new();
    let mut remade = 0u64;
    // mac: for the slow frame's line (`crate::slow_frame`, log only): the
    // operations, the bytes uploaded, the textures Metal was asked for here.
    let (mut count, mut uploaded, mut made) = (0u64, 0u64, 0u64);
    let asks = |hosted: &Hosted| u64::from(!hosted.asked());
    for op in ops {
        count += 1;
        match op {
            Op::Upload { into, buffer, staging: memory, pieces } => {
                made += asks(&into);
                if let Some(t) = into.texture() {
                    let bytes = |p: &crate::mips::Piece| p.image * u64::from(p.size[2]);
                    let sum: u64 = pieces.iter().map(bytes).sum();
                    uploaded += sum;
                    UPLOADED.fetch_add(sum, Relaxed);
                    for p in &pieces {
                        stream.upload(buffer, p.offset, p.row, p.image, t.handle, p.level - into.first, p.slice, [0; 3], p.size);
                    }
                }
                staging.push(memory);
            }
            Op::Copy { from, into, pieces } => {
                made += asks(&from) + asks(&into);
                if let (Some(a), Some(b)) = (from.texture(), into.texture()) {
                    for (level, slice) in pieces {
                        let size = into.texels(level, into.depth >> level);
                        stream.copy_texture((a.handle, level - from.first, slice), [0; 3], size, (b.handle, level - into.first, slice), [0; 3]);
                    }
                }
            }
            Op::Shows { handle, hosted, asked } => {
                if let Some(asked) = asked {
                    note_delivery(asked.elapsed());
                }
                // Made here if no read needed it (a change of kept levels
                // alone), so that the slots find it.
                made += asks(&hosted);
                let _ = hosted.texture();
                let slots = with_registry(|r| match r.get_mut(&handle) {
                    // Released since: nothing shows it.
                    None => runs::Taken::All(Vec::new()),
                    Some(e) => {
                        if e.shown.is_none() && e.first_null != 0 {
                            note_null_wait(crate::frame::current().saturating_sub(e.first_null - 1));
                        }
                        if e.ident != 0 {
                            with_by_ident(|b| b.insert(e.ident, handle));
                        }
                        e.shown = Some(hosted);
                        e.slots.taken()
                    }
                });
                remade += remake_slots(handle, slots, crate::descriptor::metal::remake_mip);
            }
        }
    }
    if remade > 0 {
        crate::mips::remade(remade);
    }
    crate::slow_frame::drained(count, uploaded, made);
    staging
}

/// How long changes that read took, from the title's asking for the levels
/// to the submission that shows them (ms), since the last line; at most
/// [`DELIVERIES`] of them.
static DELIVERED: Mutex<Vec<u32>> = Mutex::new(Vec::new());
const DELIVERIES: usize = 1 << 16;

fn note_delivery(took: std::time::Duration) {
    let mut all = DELIVERED.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() < DELIVERIES {
        all.push(took.as_millis().min(u128::from(u32::MAX)) as u32);
    }
}

/// Median, 95th percentile and most of `all`, and how many; sorts it.
fn spread(all: &mut [u32]) -> [u32; 4] {
    all.sort_unstable();
    let at = |q: usize| all.get((all.len() * q / 100).min(all.len().saturating_sub(1))).copied().unwrap_or(0);
    [at(50), at(95), all.last().copied().unwrap_or(0), all.len() as u32]
}

/// With the frame summary, with the switch on or `VICTORY_METAL_DELIVERY_LOG=1`:
/// how much of the textures' new bytes went by handles and how much from
/// title memory, there as uploaded and as it would be without
/// `VICTORY_METAL_TEX_MIP_DROP` (the share is of that); what the latter hold
/// now, both ways; and how long the handles' changes took.
pub(crate) fn cover_log() {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| crate::mips::on() || crate::switch::on("VICTORY_METAL_DELIVERY_LOG")) {
        return;
    }
    static SEEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let since = |k: usize, now: u64| now - SEEN[k].swap(now, Relaxed);
    let (handles, bytes) = (since(0, MADE.load(Relaxed)), since(1, UPLOADED.load(Relaxed)));
    let [old, old_bytes, old_full] = super::texture::take_first_uploads();
    let [held, held_bytes, held_full] = super::texture::from_memory();
    let mib = |n: u64| n as f64 / (1 << 20) as f64;
    let share = 100.0 * bytes as f64 / ((bytes + old_full) as f64).max(1.0);
    let [half, p95, most, n] = spread(&mut std::mem::take(&mut *DELIVERED.lock().unwrap_or_else(|e| e.into_inner())));
    tracing::info!(
        "mips cover: handles {:.1} MiB uploaded, {handles} textures made, old path {:.1} MiB/{old} uploaded, {:.1} MiB with every level; handles' share {share:.0} %; \
         old path holds {held} textures, {:.0} MiB, {:.0} MiB with every level; handles hold {:.0} MiB; delivery of {n} changes \
         (asked for to shown) median {half} ms, p95 {p95} ms, most {most} ms",
        mib(bytes),
        mib(old_bytes),
        mib(old_full),
        mib(held_bytes),
        mib(held_full),
        mib(MADE_BYTES.load(Relaxed).saturating_sub(GONE_BYTES.load(Relaxed))),
    );
}

/// The bytes uploaded into the handles' textures since the start.
#[cfg(test)]
pub(crate) fn uploaded() -> u64 {
    UPLOADED.load(Relaxed)
}

/// The handles' textures that stand now.
#[cfg(test)]
pub(crate) fn standing() -> u64 {
    MADE.load(Relaxed) - GONE.load(Relaxed)
}

/// For the line: the handles' textures made and gone since the start.
pub(crate) fn figures() -> String {
    let (made, gone) = (MADE.load(Relaxed), GONE.load(Relaxed));
    let (made_bytes, gone_bytes) = (MADE_BYTES.load(Relaxed), GONE_BYTES.load(Relaxed));
    format!(
        "the handles' textures since the start: {made} made, {gone} gone, {} standing with {:.1} MiB; Metal made none for {}",
        made.saturating_sub(gone),
        made_bytes.saturating_sub(gone_bytes) as f64 / (1 << 20) as f64,
        NOT_MADE.load(Relaxed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// mac: the handle a texture's ident names is forgotten with it, and only by it.
    #[test]
    fn a_released_handle_leaves_the_ident_map_only_for_itself() {
        let (a, b, ident) = (0x7_1000_0001_u64, 0x7_1000_0002_u64, 0x8000_00ab_0000_0003_u64);
        handle_made(a, ident);
        handle_made(b, ident);
        with_by_ident(|m| m.insert(ident, b));
        handle_released(a);
        assert_eq!(with_by_ident(|m| m.get(&ident).copied()), Some(b), "another handle's release leaves it");
        handle_released(b);
        assert_eq!(with_by_ident(|m| m.get(&ident).copied()), None, "its own release forgets it");
        assert!(with_registry(|r| !r.contains_key(&b)));
        #[cfg(windows)]
        {
            let (shown, id, stood) = shown_and_ident(b, true);
            assert!(shown.is_none() && id == 0 && !stood, "a released handle shows nothing");
        }
    }

    /// A slot the title wrote again while an exchange found its old record
    /// gone is still the handle's; one not written again is forgotten.
    #[cfg(windows)]
    #[test]
    fn a_slot_noted_again_meanwhile_is_not_forgotten() {
        let handle = 0x7_1000_0003_u64;
        handle_made(handle, 0);
        let (resource, desc) = ([0u32; 14], [0u32; 16]);
        slot_made(handle, 1, 5, 11, &resource, &desc);
        slot_made(handle, 1, 6, 12, &resource, &desc);
        let collected = [((1usize, 5u32), 11u64), ((1, 6), 12)];
        slot_made(handle, 1, 5, 13, &resource, &desc);
        forget_slots(handle, &collected);
        let left = with_registry(|r| r[&handle].slots.all().iter().map(|(at, slot)| (*at, slot.0)).collect::<Vec<_>>());
        assert_eq!(left, [((1, 5), 13)]);
        handle_released(handle);
    }

    /// The title writes something else over a slot of the handle's, an exchange finds that and takes the slot for one that
    /// shows the handle no longer, and before it is forgotten the title writes the first record back: the slot shows the
    /// handle, so the next exchange has to find it. One that was not written back is forgotten, and so is one of a heap
    /// that is gone.
    #[cfg(windows)]
    #[test]
    fn a_slot_written_back_during_an_exchange_stays_noted() {
        use crate::descriptor::metal::MetalHeap;
        let Some(heap) = MetalHeap::new(false, 600) else {
            println!("SKIPPED a_slot_written_back_during_an_exchange_stays_noted: no Metal bridge");
            return;
        };
        let at = Arc::as_ptr(&heap) as usize;
        for long in [false, true] {
            let handle = 0x7_1000_0006_u64;
            handle_made(handle, 0);
            if long {
                with_registry(|r| r.get_mut(&handle).unwrap().slots.go_over());
            }
            let note = |heap: usize, index: u32, key: u64| slot_made(handle, heap, index, key, &[0; 14], &[0; 16]);
            // (Its slot, the record it was noted from, and the one it is made from now.)
            for (index, key, now) in [(5, 11, 91), (6, 12, 92), (7, 13, 13), (300, 14, 94), (301, 15, 0)] {
                heap.make_for_test(index, |set| {
                    note(at, index, key);
                    set(now);
                });
            }
            note(1, 9, 16);
            let runs = with_registry(|r| r[&handle].slots.taken());
            let remade = remake_slots(handle, runs, |in_heap, index, key, _, _| {
                if in_heap == at && [5, 300].contains(&index) {
                    // Refused by the record it had, and written back at once, as the title's thread does.
                    heap.make_for_test(index, |set| {
                        note(at, index, key);
                        set(key);
                    });
                }
                index == 7
            });
            assert_eq!(remade, 1);
            let left = with_registry(|r| r[&handle].slots.all().iter().map(|(at, slot)| (*at, slot.0)).collect::<Vec<_>>());
            assert_eq!(left, [((at, 5), 11), ((at, 7), 13), ((at, 300), 14)]);
            handle_released(handle);
        }
    }

    /// Four threads note and forget slots that lie in the same runs, while the main one takes them as an exchange does
    /// and refuses some, which are forgotten: at the end the handle has what a plain table of each thread has, but for
    /// those.
    #[cfg(windows)]
    #[test]
    fn threads_note_and_forget_in_the_same_runs() {
        for long in [false, true] {
            let handle = 0x7_1000_0004_u64;
            handle_made(handle, 0);
            if long {
                with_registry(|r| r.get_mut(&handle).unwrap().slots.go_over());
            }
            let (resource, desc) = ([0u32; 14], [0u32; 16]);
            // (By slot and key: a thread gives each of its slots a key once, so a refused one never comes back.)
            let mut refused = std::collections::HashSet::new();
            let mut wanted: Vec<((usize, u32), u64)> = std::thread::scope(|s| {
                let threads: Vec<_> = (0..4u32)
                    .map(|t| {
                        s.spawn(move || {
                            let mut plain = HashMap::<(usize, u32), u64>::new();
                            let mut dice = 0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(u64::from(t + 1));
                            for step in 1..=40_000u64 {
                                dice ^= dice << 13;
                                dice ^= dice >> 7;
                                dice ^= dice << 17;
                                let at = (1usize, (dice >> 20) as u32 % 300 * 4 + t);
                                // (Mostly notes and mostly removals by turns, so that runs fill and go.)
                                let notes = if step / 5_000 % 2 == 0 { 3 } else { 1 };
                                if (dice >> 50) % 4 < notes {
                                    slot_made(handle, at.0, at.1, step, &resource, &desc);
                                    plain.insert(at, step);
                                } else if let Some(&key) = plain.get(&at) {
                                    let other = (dice >> 60) % 4 == 0;
                                    forget_slots(handle, &[(at, key + u64::from(other))]);
                                    if !other {
                                        plain.remove(&at);
                                    }
                                }
                            }
                            plain
                        })
                    })
                    .collect();
                while threads.iter().any(|t| !t.is_finished()) {
                    let slots = with_registry(|r| {
                        r[&handle].slots.check();
                        r[&handle].slots.taken()
                    });
                    remake_slots(handle, slots, |heap, index, key, _, _| {
                        assert!(heap == 1 && index < 1200 && key != 0);
                        if key % 7 == 0 {
                            refused.insert(((heap, index), key));
                        }
                        key % 7 != 0
                    });
                }
                threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
            });
            wanted.retain(|noted| !refused.contains(noted));
            wanted.sort_unstable();
            let left = with_registry(|r| {
                r[&handle].slots.check();
                r[&handle].slots.all().iter().map(|(at, slot)| (*at, slot.0)).collect::<Vec<_>>()
            });
            assert!(left == wanted, "{} slots noted, {} wanted, or not the same", left.len(), wanted.len());
            handle_released(handle);
        }
    }

    /// Slots are made at a handle while its texture changes, and the registry's lock is let go between the runs: after
    /// each change every slot shows the new texture, by its own making or by the exchange's, and none is forgotten. In
    /// each exchange one slot is the first of its run. (The exchange itself is this test's: [`drain`]'s own lines around
    /// [`remake_slots`] are not run here.)
    #[cfg(windows)]
    #[test]
    fn a_slot_made_during_an_exchange_shows_the_new_texture() {
        const SLOTS: u32 = 4096;
        const CHANGES: u32 = 200;
        // (Four to a run, and after them one for each change, each in a run of its own.)
        const APART: u32 = 64;
        let first_of_run = |change: u32| SLOTS + (change - 1) * 4;
        const ALL: u32 = SLOTS + CHANGES * 4;
        let handle = 0x7_1000_0005_u64;
        handle_made(handle, 0);
        // What the handle shows, read and changed under the registry's lock like `Entry::shown`; and of each slot its
        // record (0: never made) and what it shows, under a lock that stands for its stripe's.
        let shown = AtomicU64::new(0);
        let slots: Vec<Mutex<(u64, u64)>> = (0..ALL).map(|_| Mutex::new((0, 0))).collect();
        let keys = AtomicU64::new(1);
        let make = |index: u32| {
            let mut slot = slots[index as usize].lock().unwrap();
            let key = keys.fetch_add(1, Relaxed);
            slot_made(handle, 1, index * APART, key, &[0; 14], &[0; 16]);
            *slot = (key, with_registry(|_| shown.load(Relaxed)));
        };
        make(0);
        let stop = std::sync::atomic::AtomicBool::new(false);
        let (mut wrong, mut all_born) = (None, true);
        std::thread::scope(|s| {
            for t in 1..=3u64 {
                let (make, stop) = (&make, &stop);
                s.spawn(move || {
                    let mut dice = 0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(t);
                    while !stop.load(Relaxed) {
                        dice ^= dice << 13;
                        dice ^= dice >> 7;
                        dice ^= dice << 17;
                        make((dice >> 20) as u32 % SLOTS);
                    }
                });
            }
            for change in 1..=u64::from(CHANGES) {
                let runs = with_registry(|r| {
                    shown.store(change, Relaxed);
                    r[&handle].slots.taken()
                });
                let mut born = false;
                remake_slots(handle, runs, |_, index, key, _, _| {
                    if !std::mem::replace(&mut born, true) {
                        make(first_of_run(change as u32));
                    }
                    let mut slot = slots[(index / APART) as usize].lock().unwrap();
                    if slot.0 != key {
                        return false;
                    }
                    slot.1 = change;
                    true
                });
                all_born &= born;
                wrong = wrong.or(slots.iter().map(|s| *s.lock().unwrap()).enumerate().find(|(_, s)| s.0 != 0 && s.1 != change).map(|s| (change, s)));
            }
            // (Told of after the threads have ended: they would run on.)
            stop.store(true, Relaxed);
        });
        assert!(all_born, "slot 0 is noted all the time, and an exchange found no slot");
        assert_eq!(wrong, None, "after this change a slot showed an older texture");
        let left = with_registry(|r| r[&handle].slots.all().iter().map(|(at, slot)| (at.1 / APART, slot.0)).collect::<Vec<_>>());
        let made: Vec<(u32, u64)> = (0..ALL).map(|i| (i, slots[i as usize].lock().unwrap().0)).filter(|s| s.1 != 0).collect();
        assert!(left == made, "{} slots noted, {} made, or not from the same records", left.len(), made.len());
        handle_released(handle);
    }

    /// Printed, not judged: an exchange's walk over the slots of its handle (each one's making left out), in the runs and
    /// in one table of all slots, copied whole under the registry's lock, as until 29 December 2026; and for the longest
    /// list how long that lock is held at once. Then one of slots that are all refused, each in a run of its own, the
    /// dearest there is: a refused one is looked at again under its stripe's lock ([`forget_slots`]).
    #[cfg(windows)]
    #[test]
    #[ignore = "a measurement: by name, alone, in a release build"]
    fn what_an_exchange_costs_in_runs_and_in_one_table() {
        use std::hint::black_box;
        use std::time::Instant;
        const HEAP: u64 = 1_245_184;
        fn middle(mut all: Vec<f64>) -> f64 {
            all.sort_by(f64::total_cmp);
            all[all.len() / 2]
        }
        fn held(f: impl FnOnce()) -> f64 {
            let began = Instant::now();
            f();
            began.elapsed().as_secs_f64() * 1e6
        }
        for (handles, each) in [(4096usize, 1u64), (4096, 8), (1024, 60), (64, runs::FEW as u64), (16, 2000), (1, 229_377)] {
            let handle = |h: usize| 0x7_2000_0000_u64 + h as u64;
            let mut plain: Vec<HashMap<(usize, u32), Slot>> = vec![HashMap::new(); handles];
            for h in 0..handles {
                handle_made(handle(h), 0);
                for i in 0..each {
                    let index = ((h as u64 * each + i) * 1_000_003 % HEAP) as u32;
                    slot_made(handle(h), 1, index, i + 1, &[0; 14], &[0; 16]);
                    plain[h].insert((1, index), (i + 1, [0; 14], [0; 16]));
                }
            }
            let mut took: [Vec<f64>; 2] = Default::default();
            for turn in 0..9 {
                for side in [turn % 2, 1 - turn % 2] {
                    let began = Instant::now();
                    for h in 0..handles {
                        if side == 0 {
                            let runs = with_registry(|r| r[&handle(h)].slots.taken());
                            black_box(remake_slots(handle(h), runs, |heap, index, key, a, b| black_box((heap, index, key, a, b)).2 != 0));
                        } else {
                            // (The handle is looked up, as it was in the game.)
                            let slots: Vec<((usize, u32), Slot)> = with_registry(|r| {
                                black_box(r.get(&handle(h)));
                                plain[h].iter().map(|(&at, &slot)| (at, slot)).collect()
                            });
                            for ((heap, index), (key, a, b)) in slots {
                                black_box((heap, index, key, &a, &b));
                            }
                        }
                    }
                    took[side].push(began.elapsed().as_secs_f64() * 1e6 / handles as f64);
                }
            }
            let [new, old] = took.map(middle);
            println!("an exchange of a handle of {each} slots ({handles} handles): runs {new:.3} us | one table {old:.3} us");
            if handles == 1 {
                let (mut runs, mut some) = (Vec::new(), Vec::new());
                let names = with_registry(|r| {
                    held(|| {
                        if let runs::Taken::Runs(of) = r[&handle(0)].slots.taken() {
                            runs = of;
                        }
                    })
                });
                assert!(!runs.is_empty(), "not a long list");
                let (mut rest, mut longest) = (&runs[..], 0f64);
                while !rest.is_empty() {
                    some.clear();
                    let mut taken = 0;
                    longest = longest.max(with_registry(|r| held(|| taken = r[&handle(0)].slots.copy(rest, &mut some))));
                    rest = &rest[taken..];
                }
                let whole = with_registry(|_| held(|| _ = black_box(plain[0].iter().map(|(&at, &slot)| (at, slot)).collect::<Vec<_>>())));
                println!("the lock at once: {names:.0} us for the runs' numbers, {longest:.0} us at most for a copy | one table {whole:.0} us");
            }
            (0..handles).for_each(|h| handle_released(handle(h)));
        }
        const REFUSED: u32 = 60;
        let Some(heap) = crate::descriptor::metal::MetalHeap::new(false, REFUSED * runs::RUN as u32) else {
            println!("SKIPPED the slots refused: no Metal bridge");
            return;
        };
        let (at, handle) = (Arc::as_ptr(&heap) as usize, |h: u64| 0x7_2000_0000_u64 + h);
        (0..1024).for_each(|h| handle_made(handle(h), 0));
        let mut took: [Vec<f64>; 2] = Default::default();
        for turn in 0..18 {
            for h in 0..1024 {
                (0..REFUSED).for_each(|i| slot_made(handle(h), at, i * runs::RUN as u32, 1, &[0; 14], &[0; 16]));
            }
            let began = Instant::now();
            for h in 0..1024 {
                let taken = with_registry(|r| r[&handle(h)].slots.taken());
                if turn % 2 == 0 {
                    remake_slots(handle(h), taken, |heap, _, _, _, _| black_box(heap) == 0);
                } else if let runs::Taken::All(slots) = taken {
                    // (As it was: by the key alone, all under one hold.)
                    let stale: Vec<_> = slots.iter().filter(|s| black_box(s.0.0) != 0).map(|s| (s.0, s.1.0)).collect();
                    with_registry(|r| {
                        let slots = &mut r.get_mut(&handle(h)).unwrap().slots;
                        stale.iter().for_each(|&(at, key)| slots.remove(at, key));
                    });
                }
            }
            took[turn % 2].push(began.elapsed().as_secs_f64() * 1e6 / 1024.0);
            assert!(with_registry(|r| (0..1024).all(|h| r[&handle(h)].slots.len() == 0)), "a slot was not forgotten");
        }
        let [new, old] = took.map(middle);
        println!("an exchange of a handle of {REFUSED} slots, all refused, each in a run of its own: {new:.3} us | by the key alone {old:.3} us");
        (0..1024).for_each(|h| handle_released(handle(h)));
    }

    #[test]
    fn the_spread_is_of_what_there_is() {
        assert_eq!(spread(&mut []), [0; 4]);
        assert_eq!(spread(&mut [7]), [7, 7, 7, 1]);
        let mut all: Vec<u32> = (1..=100).rev().collect();
        assert_eq!(spread(&mut all), [51, 96, 100, 100]);
    }

    /// mac: how long handles stayed null, by bucket.
    #[test]
    fn null_waits_are_bucketed_by_frames() {
        let _ = take_null_waits();
        for frames in [0, 1, 2, 3, 4, 15, 16, 900] {
            note_null_wait(frames);
        }
        let w = take_null_waits();
        // Other tests may add to the counts meanwhile: at least these.
        assert!(w[0] >= 1 && w[1] >= 1 && w[2] >= 2 && w[3] >= 2 && w[4] >= 2, "{w:?}");
    }
}
