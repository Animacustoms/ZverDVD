//! Textures shaders write that the title's own code then reads on the CPU
//! (`VICTORY_TEXTURE_BACK`, off by default). The idea and its form are
//! Geckomacabre's (hyphennn 895c0b8f, pull request #999, merge f5c03f3b),
//! with the check of 04df4350 that a landing's memory is still the
//! texture's; the hooks are this line's own.
//!
//! On the console the CPU and the GPU share memory, so what a compute pass
//! stores into a texture is in title memory for the CPU to read. Here it
//! stays in the texture's host copy. The title's water is such a case
//! (fxceless#863, found with `VICTORY_READ_WATCH=1`): its simulation writes
//! a 256x256 height map (R32_FLOAT, `f41`) and displacement map
//! (R32G32_FLOAT, `f16`), its min/max passes a 64x64 R32G32_FLOAT and a
//! 128x128 R16G16_UINT (`f36`) texture, and its CPU code samples all four.
//! Without them, in the mission after the boat cutscene the boat sinks into
//! a pit in the water and the mission fails.
//!
//! mac: a second case, found by bgrishin for WinMac (pull request #533): the
//! phone's camera. The title draws the photo into a 960x536 R8G8B8A8_UNORM
//! texture (`f28`) of a linear layout and encodes the gallery's JPEG from
//! that memory on the CPU; without it every photo is saved black. It is a
//! render target, and those are noted on the Metal path alone
//! (`crate::list::metal`, where a pass opens).
//!
//! mac: a third case, `VICTORY_WATER_RIVERS=1` (off by default; from WinMac 512e1402, its #353, by 5ame-24, and
//! 684a6f8a, GPL-3.0-or-later): rivers and pools. The title's code also reads the 256x256 R8_UNORM map of the water
//! around the player (`f61`; 128 is calm) and the river tables, 64x64 R8G8_UINT (`f50`), 2048x128 and 4096x64 R8_UINT
//! (`f62`) and 4096x64 R16_UINT (`f57`). Without them it reads zeros, a strong constant current: what floats in a pool
//! is dragged one way. And one of its 256x256 R32_FLOAT height maps is a render target whose layout (`SW_64KB_R_X`)
//! was refused here: at a river where the title takes the height from it a player is thrown out of the water (WinMac's
//! #468). With the switch these five kinds are added to the list's, that layout is tiled as the console `crate::console`
//! names does, and a target only cleared is copied too. Ours: the two R8_UINT tables are kept as R32Uint here
//! (`VICTORY_METAL_R8_ATOMICS`), so the low 8 bits of each texel land ([`narrowed`]); and a line with the frame line says
//! of each water kind how many landed and what was in them ([`rivers_line`]).
//!
//! For textures of the kinds the switch names:
//!
//! 1. a draw or dispatch that binds one for unordered access through a
//!    table, a root view or a placed view (`crate::draw::readable`) notes
//!    it on its host list, with a [`Ticket`] for the title memory it lies
//!    in ([`Target`]);
//! 2. when the list closes, each one noted is moved to the copy-source
//!    state and copied, subresource by subresource, into a read-back buffer
//!    ([`record`]);
//! 3. once the list has run (`Host::finish`: after the copy-back of
//!    buffers, before the lists' work for after and their bottom-of-pipe
//!    writes, so before any fence of the title's moves past it), the texels
//!    are tiled into the console's layout (`victory_formats`
//!    `Layout::tile`, the inverse of the detile `crate::texture` uploads
//!    with) and written into the texture's title memory as the layer writes
//!    its other results there (`crate::list::read_back`,
//!    `crate::shadow::Shadow::copy_back`): `crate::watch::writing` around a
//!    kernel copy (`crate::host::write_mapped`), so nothing faults on a
//!    guarded page, an unmapped page is left alone, and every copy holding
//!    the memory takes it again ([`land_all`]). Of a texture several lists
//!    of one submission wrote, the last list's copy alone lands.
//!
//! Only textures whose host texture the GPU writes are taken: such a host
//! texture is never brought up to date from title memory
//! (`crate::texture::title_written`), so our write there is not taken for
//! the title's and uploads nothing.
//!
//! `VICTORY_TEXTURE_BACK=256x256f41,256x256f16,64x64f16,128x128f36`: the
//! water's four kinds, as `<width>x<height>f<DXGI format>` separated by
//! commas. `1` (or `on`) stands for the same four: the forks differ on it
//! (hyphennn and avatarmanz take it as these, DexNom as none). Unset,
//! empty, `0` or `off`: nothing is copied back, and nothing here runs but
//! one check of a stored value per texture bound for unordered access. A
//! value with an entry not of that form turns it off, with a warning.
//!
//! A landing is skipped, and counted, when since the dispatch the title
//! released the texture, made another texture at its address, or mapped or
//! unmapped pages under it ([`Ticket`]: looked at, and the release held off,
//! while the write is made); when a page of its memory is not committed
//! (the read of the bytes the texels do not cover fails); and when its
//! layout cannot be tiled (XOR modes: refused when noted, logged once per
//! kind). The bytes written are the texture's console layout, which lies
//! inside the memory the texture was given when the title made it
//! committed or placed (`crate::resource::title_texture`).
//!
//! shortcut: by kind, not by texture: every texture of those kinds that
//! shaders write is copied back, whether the title reads it or not (about
//! a megabyte per list for the water's). Writes through views shaders take
//! from the heap themselves (`crate::bindless`) are not seen, as in every
//! fork: the first-sight lines say which kinds were seen.
//!
//! mac: `VICTORY_TEXTURE_BACK_ONCE=1` (off by default): the water's maps come back every frame, and many are what they were
//! ([`Once`]). A Metal copy whose texels are those that landed there last, where the title's memory still holds, byte for
//! byte, what that landing left, is not tiled and written again: it would write what is there. The memory is read and
//! compared each time, so whoever wrote to it since (the title, a copy, a new mapping), the maps land again; and what
//! changes lands, so water that goes leaves its zeros once. After [`Once::MOST`] left out in a row one lands all the same.
//! A proposal of Margaret's, 30 December 2026.
//!
//! With the frame line ([`log`]): textures landed per frame, their
//! megabytes and milliseconds (part of the frame line's "copying back"
//! time), the copies recorded and the landings skipped.

// The host side is Windows-only; the rules are plain std, so that their
// tests run everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[cfg(windows)]
use windows::Win32::Graphics::Direct3D12::*;

#[cfg(windows)]
use crate::object::This;

/// A title texture's width, height and DXGI format number.
pub(crate) type Kind = (u64, u32, u32);

/// The water's four kinds (fxceless#863), and what `1` stands for.
const WATER: &str = "256x256f41,256x256f16,64x64f16,128x128f36";

/// Those rivers and pools need (`VICTORY_WATER_RIVERS`).
const RIVERS: [Kind; 5] = [(256, 256, 61), (64, 64, 50), (2048, 128, 62), (4096, 64, 62), (4096, 64, 57)];

/// mac: whether `VICTORY_WATER_RIVERS=1` is set.
pub(crate) fn rivers() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_WATER_RIVERS"))
}

/// The kinds copied back for a list of `kinds`: with `rivers` [`RIVERS`] too, unless the list is empty (off).
fn with_rivers(mut kinds: Vec<Kind>, rivers: bool) -> Vec<Kind> {
    if rivers && !kinds.is_empty() {
        for k in RIVERS {
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        }
    }
    kinds
}

/// The kinds value `value` of `VICTORY_TEXTURE_BACK` names (none: off), or
/// the first entry not understood.
fn parse(value: Option<&str>) -> Result<Vec<Kind>, String> {
    let value = value.map(str::trim).unwrap_or_default();
    if value.is_empty() || value == "0" || value.eq_ignore_ascii_case("off") {
        return Ok(Vec::new());
    }
    let value = if value == "1" || value.eq_ignore_ascii_case("on") { WATER } else { value };
    let mut kinds = Vec::new();
    for entry in value.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let kind: Option<Kind> = entry.to_ascii_lowercase().split_once('f').and_then(|(size, format)| {
            let (w, h) = size.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?, format.parse().ok()?))
        });
        match kind {
            Some(k @ (w, h, _)) if w > 0 && h > 0 => {
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            _ => return Err(entry.to_owned()),
        }
    }
    Ok(kinds)
}

/// A kind in a few words.
fn describe(&(w, h, f): &Kind) -> String {
    let name = match f {
        16 => " (R32G32_FLOAT)",
        28 => " (R8G8B8A8_UNORM)",
        36 => " (R16G16_UINT)",
        41 => " (R32_FLOAT)",
        50 => " (R8G8_UINT)",
        57 => " (R16_UINT)",
        61 => " (R8_UNORM)",
        62 => " (R8_UINT)",
        _ => "",
    };
    format!("{w}x{h} f{f}{name}")
}

/// The line said at start when the switch is on.
fn start_line(kinds: &[Kind]) -> String {
    let kinds: Vec<String> = kinds.iter().map(describe).collect();
    format!(
        "VICTORY_TEXTURE_BACK: textures of these kinds that shaders write are copied back into \
         title memory once their list has run: {}",
        kinds.join(", ")
    )
}

/// The phone camera's photo, which the profile's list names beside them.
#[cfg(test)]
const PHOTO: &str = "960x536f28";
#[cfg(any(windows, test))]
const PHOTO_KIND: Kind = (960, 536, 28);

/// Tests: the water's kinds and the photo's, whatever the environment, while any test that
/// asked for them runs (two did at once, and the one done first turned them
/// off under the other).
#[cfg(test)]
static FORCED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Turns those kinds on for a test until what this gives is dropped.
#[cfg(test)]
pub(crate) fn force() -> Forced {
    FORCED.fetch_add(1, Ordering::Relaxed);
    Forced
}

/// [`force`].
#[cfg(test)]
pub(crate) struct Forced;

#[cfg(test)]
impl Drop for Forced {
    fn drop(&mut self) {
        FORCED.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The kinds copied back, read once.
fn kinds() -> &'static [Kind] {
    #[cfg(test)]
    if FORCED.load(Ordering::Relaxed) != 0 {
        static TESTED: OnceLock<Vec<Kind>> = OnceLock::new();
        return TESTED.get_or_init(|| parse(Some(&format!("{WATER},{PHOTO}"))).unwrap_or_default());
    }
    static KINDS: OnceLock<Vec<Kind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        let value = std::env::var("VICTORY_TEXTURE_BACK").ok();
        let kinds = parse(value.as_deref()).unwrap_or_else(|entry| {
            tracing::warn!(
                value = value.as_deref().unwrap_or_default(),
                entry,
                "VICTORY_TEXTURE_BACK takes kinds as <width>x<height>f<format> separated by commas \
                 (the water's: {WATER}), or 1 for those: nothing is copied back"
            );
            Vec::new()
        });
        with_rivers(kinds, rivers())
    })
}

/// Whether some kind is copied back.
pub(crate) fn on() -> bool {
    !kinds().is_empty()
}

/// Says what is copied back, once, when the host device is ready.
pub(crate) fn announce() {
    if on() {
        tracing::info!("{}", start_line(kinds()));
    }
}

/// Whether textures of `kind` are copied back.
fn copied_back(kind: Kind) -> bool {
    kinds().contains(&kind)
}

/// A pending landing's claim on title memory: whose texture it is (the
/// title resource object's address), the bytes it lands in, and whether
/// they are still that texture's.
pub(crate) struct Ticket {
    owner: usize,
    at: usize,
    end: usize,
    valid: AtomicBool,
}

impl Ticket {
    fn valid(&self) -> bool {
        self.valid.load(Ordering::Acquire)
    }
}

/// The tickets alive. Their lock is held while a landing writes
/// ([`Tickets::while_valid`]): the title's release of the texture (whose
/// memory goes with it), a texture made at its address and a mapping
/// changed under it wait for the write to end.
struct Tickets {
    held: Mutex<Vec<Weak<Ticket>>>,
    /// A ticket was made once: until then nothing is looked at.
    any: AtomicBool,
}

impl Tickets {
    const fn new() -> Self {
        Tickets { held: Mutex::new(Vec::new()), any: AtomicBool::new(false) }
    }

    fn track(&self, owner: usize, at: usize, end: usize) -> Arc<Ticket> {
        let ticket = Arc::new(Ticket { owner, at, end, valid: AtomicBool::new(true) });
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        held.retain(|t| t.strong_count() > 0);
        held.push(Arc::downgrade(&ticket));
        self.any.store(true, Ordering::Release);
        ticket
    }

    /// The tickets `hit` picks no longer hold.
    fn invalidate(&self, hit: impl Fn(&Ticket) -> bool) {
        if !self.any.load(Ordering::Acquire) {
            return;
        }
        self.held.lock().unwrap_or_else(|e| e.into_inner()).retain(|weak| {
            let Some(ticket) = weak.upgrade() else {
                return false;
            };
            if hit(&ticket) {
                ticket.valid.store(false, Ordering::Release);
            }
            true
        });
    }

    /// Runs `write` if `ticket` holds, and nothing invalidates a ticket
    /// meanwhile: whether it ran.
    fn while_valid(&self, ticket: &Ticket, write: impl FnOnce()) -> bool {
        let _held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if !ticket.valid() {
            return false;
        }
        write();
        true
    }

    fn released(&self, owner: usize) {
        self.invalidate(|t| t.owner == owner);
    }

    fn replaced(&self, at: usize) {
        self.invalidate(|t| t.at == at);
    }

    fn remapped(&self, at: usize, len: usize) {
        let end = at.saturating_add(len);
        self.invalidate(|t| at < t.end && t.at < end);
    }
}

static TICKETS: Tickets = Tickets::new();

/// The title released the texture whose object is at `owner`: its pending
/// landings are off (its memory may go with it).
pub(crate) fn released(owner: usize) {
    TICKETS.released(owner);
}

/// A texture was made at title address `at`: pending landings of others
/// there are off.
pub(crate) fn replaced(at: usize) {
    TICKETS.replaced(at);
}

/// Pages of `[at, at + len)` are mapped or unmapped: pending landings into
/// them are off.
pub(crate) fn remapped(at: usize, len: usize) {
    TICKETS.remapped(at, len);
}

/// Since the last frame line: copies recorded; textures landed, their
/// bytes and the microseconds landing took; landings left to a later copy
/// of the same texture in the submission; skipped as the memory changed
/// hands, as it was not all committed, as it could not be tiled.
static COUNTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
const RECORDED: usize = 0;
const LANDED: usize = 1;
const BYTES: usize = 2;
const MICROS: usize = 3;
const LATER: usize = 4;
const STALE: usize = 5;
const UNCOMMITTED: usize = 6;
const UNTILED: usize = 7;

fn count(what: usize, n: u64) {
    COUNTS[what].fetch_add(n, Ordering::Relaxed);
}

/// Landings left out as they would have changed nothing (`VICTORY_TEXTURE_BACK_ONCE=1`), and their bytes.
static SAME: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The line logged with the frame line, `n` the counts over `frames`
/// frames.
fn frame_line(n: [u64; 8], frames: f64) -> String {
    let per = |i: usize| n[i] as f64 / frames.max(1.0);
    format!(
        "texture copy-back (VICTORY_TEXTURE_BACK): {:.1} textures/frame landed in title memory, \
         {:.2} MB/frame in {:.1} ms/frame (part of the copying back, by the clock and not time on a core); {:.1}/frame copied on the GPU; \
         per frame {:.1} left to a later copy in the same submission, {:.1} skipped as the title \
         freed, replaced or remapped the memory, {:.1} as it was not all committed, {:.1} not tiled",
        per(LANDED),
        per(BYTES) / 1e6,
        per(MICROS) / 1e3,
        per(RECORDED),
        per(LATER),
        per(STALE),
        per(UNCOMMITTED),
        per(UNTILED),
    )
}

/// With the frame line, over `frames` frames. Nothing while the switch is
/// off.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let n = COUNTS.each_ref().map(|c| c.swap(0, Ordering::Relaxed));
    let same = SAME.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames.max(1.0));
    let same = if once() { format!("; {:.1}/frame ({:.2} MB) not written again, as nothing had changed", same[0], same[1] / 1e6) } else { String::new() };
    tracing::info!("{}{same}", frame_line(n, frames));
    if rivers() {
        let seen = SEEN.lock().unwrap_or_else(|e| e.into_inner()).clone();
        tracing::info!("{}", rivers_line(&seen));
    }
}

/// What landed of a water kind since the start (`VICTORY_WATER_RIVERS=1`, log only).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    kind: Kind,
    landed: u64,
    /// Of those looked into (the first and every 16th): how many, and how many had a byte that is not 0.
    looked: u64,
    filled: u64,
    /// In the last one looked into: bytes, of them not 0, the least and the greatest byte.
    last: [usize; 2],
    range: [u8; 2],
}

static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());

/// Notes in `seen` that a texture of `kind` landed whose first level is `s` of `texels`, `row` bytes of each row its own:
/// what lies between the rows is whatever the pooled buffer held before, and is not looked at.
fn saw(seen: &mut Vec<Seen>, kind: Kind, texels: &[u8], sub: Sub, row: usize) {
    let at = seen.iter().position(|s| s.kind == kind).unwrap_or_else(|| {
        seen.push(Seen { kind, landed: 0, looked: 0, filled: 0, last: [0; 2], range: [0; 2] });
        seen.len() - 1
    });
    let s = &mut seen[at];
    s.landed += 1;
    if s.landed % 16 == 1 {
        let from = usize::try_from(sub.offset).unwrap_or(usize::MAX).min(texels.len());
        let rows = texels[from..].chunks(sub.pitch.max(1) as usize).take(sub.rows as usize);
        let (mut bytes, mut filled, mut least, mut greatest) = (0, 0, u8::MAX, 0);
        for &b in rows.flat_map(|r| &r[..row.min(r.len())]) {
            bytes += 1;
            filled += usize::from(b != 0);
            (least, greatest) = (least.min(b), greatest.max(b));
        }
        s.looked += 1;
        s.filled += u64::from(filled != 0);
        s.last = [bytes, filled];
        s.range = [least.min(greatest), greatest];
    }
}

/// The line of the water's kinds.
fn rivers_line(seen: &[Seen]) -> String {
    let one = |s: &Seen| {
        format!(
            "{}: {} landed, {} of {} looked into not all zeros, the last {} of {} bytes not 0, bytes from {} to {}",
            describe(&s.kind), s.landed, s.filled, s.looked, s.last[1], s.last[0], s.range[0], s.range[1]
        )
    };
    let seen: Vec<String> = seen.iter().map(one).collect();
    let seen = if seen.is_empty() { "none has landed yet".to_owned() } else { seen.join("; ") };
    format!("water maps for the title's code (VICTORY_WATER_RIVERS=1), since the start: {seen}")
}

/// Rows of `width` texels of 32 bits (`s` in `mapped`) as rows of their low 8 bits, one behind another, and where these lie:
/// an R8_UINT texture of the title's that is kept as R32Uint. Rows `mapped` does not hold are 0.
fn narrowed(mapped: &[u8], s: Sub, width: u32) -> (Vec<u8>, Sub) {
    let width = width as usize;
    let mut out = vec![0u8; width * s.rows as usize];
    let from = usize::try_from(s.offset).unwrap_or(usize::MAX).min(mapped.len());
    for (row, to) in mapped[from..].chunks(s.pitch.max(1) as usize).zip(out.chunks_mut(width.max(1))) {
        for (texel, to) in row.chunks_exact(4).zip(to) {
            *to = texel[0];
        }
    }
    (out, Sub { offset: 0, pitch: width as u32, rows: s.rows, depth: 1 })
}

/// Where a subresource lies in a read-back buffer, as the host's copyable
/// footprints say: offset, row pitch, rows, depth slices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sub {
    offset: u64,
    pitch: u32,
    rows: u32,
    depth: u32,
}

/// Tiles the subresources `subs` (in subresource order, `mips` per array
/// slice) of read-back buffer `mapped` into `tiled`, the texture's title
/// memory as it was read, as `layout` lays them out: what no subresource
/// covers keeps its bytes. On an error, the subresource (mip, slice) and
/// why; nothing of it or of those after it is tiled.
fn tile_all(
    layout: &victory_formats::texture::Layout,
    mips: u32,
    subs: &[Sub],
    mapped: &[u8],
    tiled: &mut [u8],
) -> Result<(), (victory_formats::texture::Error, u32, u32)> {
    let mips = mips.max(1);
    for (i, s) in subs.iter().enumerate() {
        let (mip, slice) = (i as u32 % mips, i as u32 / mips);
        let pitch = s.pitch as usize;
        let from = usize::try_from(s.offset).unwrap_or(usize::MAX).min(mapped.len());
        // The host's footprints leave the last row's padding out of the
        // buffer (as `crate::texture::subresource_len` clamps it).
        let len = pitch
            .saturating_mul(s.rows as usize)
            .saturating_mul(s.depth as usize)
            .min(mapped.len() - from);
        let linear = &mapped[from..from + len];
        layout
            .tile(tiled, mip, slice, linear, pitch, pitch * s.rows as usize)
            .map_err(|e| (e, mip, slice))?;
    }
    Ok(())
}

/// mac: whether `VICTORY_TEXTURE_BACK_ONCE=1` is set.
fn once() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_TEXTURE_BACK_ONCE"))
}

/// mac (`VICTORY_TEXTURE_BACK_ONCE=1`): the last landing at an address.
struct Once {
    at: usize,
    layout: victory_formats::texture::Layout,
    /// The texels' rows, without what lies between them in the read-back buffer.
    texels: Vec<u8>,
    /// What the title's memory held after it, all of the texture's.
    tiled: Vec<u8>,
    /// Room for what it holds before the next one: `tiled` and this change places at each landing.
    spare: Vec<u8>,
    /// Landings left out since.
    left_out: u32,
}

/// The last landings, the latest at the end.
static LANDINGS: Mutex<Vec<Once>> = Mutex::new(Vec::new());

/// The rows of the texels of `subs` in `mapped`, as [`tile_all`] takes them.
fn texel_rows<'a>(layout: &'a victory_formats::texture::Layout, mips: u32, subs: &'a [Sub], mapped: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    subs.iter().enumerate().flat_map(move |(i, s)| {
        let row = layout.mips.get(i % mips.max(1) as usize).map_or(0, |m| m.width as usize) * layout.desc.element_bytes as usize;
        let from = usize::try_from(s.offset).unwrap_or(usize::MAX).min(mapped.len());
        mapped[from..].chunks(s.pitch.max(1) as usize).take(s.rows as usize * s.depth as usize).map(move |r| &r[..row.min(r.len())])
    })
}

impl Once {
    /// In a row that may be left out.
    const MOST: u32 = 63;
    /// Addresses remembered: the water has some 25.
    const KEPT: usize = 48;

    /// The last landing at `at`, taken out of the list: a second thread that lands there finds none, and writes.
    fn take(at: usize) -> Option<Once> {
        let mut all = LANDINGS.lock().unwrap_or_else(|e| e.into_inner());
        let i = all.iter().position(|o| o.at == at)?;
        Some(all.remove(i))
    }

    fn put(self) {
        let mut all = LANDINGS.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|o| o.at != self.at);
        if all.len() == Once::KEPT {
            all.remove(0);
        }
        all.push(self);
    }

    /// Keeps `rows` in place of the last ones, in their room, a row at a time. (Byte by byte it took 2.4 ms a megabyte, three
    /// times the whole landing: 30 December 2026, water maps at 14 ms a frame in place of 4.)
    fn keep<'a>(&mut self, rows: impl Iterator<Item = &'a [u8]>) {
        self.texels.clear();
        for row in rows {
            self.texels.extend_from_slice(row);
        }
    }

    /// Whether landing the same `rows` by the same `layout` in memory that holds `title` would change nothing: `title` is
    /// then what tiling them into it gives.
    fn same<'a>(&self, layout: &victory_formats::texture::Layout, rows: impl Iterator<Item = &'a [u8]>, title: &[u8]) -> bool {
        let mut left = &self.texels[..];
        for row in rows {
            let Some((kept, rest)) = left.split_at_checked(row.len()) else { return false };
            if kept != row {
                return false;
            }
            left = rest;
        }
        left.is_empty() && self.tiled == title && self.layout == *layout
    }
}

/// Whether this is the first time `kind` is told about as `what` (0: seen,
/// 1: refused).
#[cfg(windows)]
fn first_time(kind: Kind, what: u8) -> bool {
    static TOLD: Mutex<Vec<(Kind, u8)>> = Mutex::new(Vec::new());
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    let first = !told.contains(&(kind, what));
    if first {
        told.push((kind, what));
    }
    first
}

/// Whether title texture `resource` is of a kind copied back (while the
/// switch is off: one stored value looked at).
#[cfg(windows)]
pub(crate) fn wanted(resource: This) -> bool {
    on() && crate::resource::texture_kind(resource).is_some_and(copied_back)
}

/// A texture a list's shaders write, noted when the draw or dispatch is
/// prepared: its host texture (held, whatever the title releases), its
/// console layout and its ticket.
#[cfg(windows)]
pub(crate) struct Target {
    pub(crate) copy: Arc<crate::resource::HostTexture>,
    layout: victory_formats::texture::Layout,
    ticket: Arc<Ticket>,
}

#[cfg(windows)]
impl Target {
    /// For title texture `resource` of a kind copied back; `None` (logged
    /// once per kind) for one that cannot land.
    pub(crate) fn new(resource: This) -> Option<Target> {
        let kind = crate::resource::texture_kind(resource)?;
        let copy = crate::resource::host_copy(resource)?;
        let refused = |why: std::fmt::Arguments| {
            if first_time(kind, 1) {
                tracing::warn!(kind = describe(&kind), ?resource, "a texture of a kind copied back is not: {why}");
            }
        };
        if crate::texture::title_written(&copy.texture) {
            refused(format_args!("its host texture is brought up to date from title memory"));
            return None;
        }
        if copy.twin.get().is_some_and(Option::is_some) {
            refused(format_args!("a depth texture, written through its twin"));
            return None;
        }
        let Some((layout, at, size)) = crate::resource::title_texture(resource) else {
            refused(format_args!("no console layout of one plane inside its memory"));
            return None;
        };
        if !layout.addressable() {
            refused(format_args!("its layout ({:?}) cannot be tiled", layout.desc.swizzle));
            return None;
        }
        let end = at.checked_add(size).filter(|_| at != 0 && size != 0)?;
        if first_time(kind, 0) {
            tracing::info!(
                kind = describe(&kind),
                ?resource,
                at = format_args!("{at:#x}"),
                size,
                swizzle = ?layout.desc.swizzle,
                mips = layout.desc.mips,
                "the first texture of a kind copied back written through a bound view"
            );
        }
        Some(Target { copy, layout, ticket: TICKETS.track(resource as usize, at, end) })
    }

    /// The title texture it is of (its object's address).
    pub(crate) fn owner(&self) -> usize {
        self.ticket.owner
    }

    /// Whether its memory is still the texture's.
    pub(crate) fn valid(&self) -> bool {
        self.ticket.valid()
    }
}

/// What a list copies of a [`Target`] when it closes: the read-back buffer
/// and its mapping, where each subresource lies in it, and where its texels
/// go.
#[cfg(windows)]
pub(crate) struct Back {
    /// Given back to [`FREE`] when it goes.
    buffer: Option<ID3D12Resource>,
    data: usize,
    bytes: u64,
    subs: Vec<Sub>,
    mips: u32,
    layout: victory_formats::texture::Layout,
    ticket: Arc<Ticket>,
}

/// Read-back buffers of copies that are done with, for the next copy of the
/// same bytes (lists copy the same textures every frame, and a buffer is a
/// committed resource of its own): bytes, buffer, mapping.
#[cfg(windows)]
struct Free(Vec<(u64, ID3D12Resource, usize)>);

// SAFETY: D3D12 resources are free-threaded; the mappings are persistent
// mappings of the buffers.
#[cfg(windows)]
unsafe impl Send for Free {}

#[cfg(windows)]
static FREE: Mutex<Free> = Mutex::new(Free(Vec::new()));

/// Buffers kept free at most (a few per kind).
#[cfg(windows)]
const KEPT: usize = 32;

/// A read-back buffer of `bytes` and its mapping: a free one, or new.
#[cfg(windows)]
fn read_back_buffer(host: &crate::host::Host, bytes: u64) -> Option<(ID3D12Resource, usize)> {
    {
        let mut free = FREE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = free.0.iter().position(|f| f.0 == bytes) {
            let (_, buffer, data) = free.0.swap_remove(i);
            return Some((buffer, data));
        }
    }
    let (buffer, data) = host.readback_buffer(bytes)?;
    crate::host::name(&buffer, || format!("texture copy-back {bytes:#x}"));
    Some((buffer, data as usize))
}

#[cfg(windows)]
impl Drop for Back {
    /// Its list was reset or let go, so the GPU is done with the buffer
    /// (it ran the list, or never will).
    fn drop(&mut self) {
        if let Some(buffer) = self.buffer.take() {
            let mut free = FREE.lock().unwrap_or_else(|e| e.into_inner());
            if free.0.len() < KEPT {
                free.0.push((self.bytes, buffer, self.data));
            }
        }
    }
}

/// Records into open list `list` the copy of `target`'s host texture (in
/// the copy-source state) into a read-back buffer: what lands once the
/// list has run ([`land_all`]).
#[cfg(windows)]
pub(crate) fn record(list: &crate::host::HostList, target: Target) -> Option<Back> {
    if !target.valid() {
        count(STALE, 1);
        return None;
    }
    let host = crate::host::host()?;
    let texture = &target.copy.texture;
    // SAFETY: a live texture, held by the target.
    let desc = unsafe { texture.GetDesc() };
    let (mips, slices) = (u32::from(desc.MipLevels.max(1)), u32::from(desc.DepthOrArraySize.max(1)));
    if (mips, slices) != (target.layout.desc.mips, target.layout.slices) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(?desc, layout = ?target.layout.desc, "a texture copied back has other mips or slices on the host: not copied");
        });
        return None;
    }
    let n = (mips * slices) as usize;
    let mut footprints = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); n];
    let mut rows = vec![0u32; n];
    let mut total = 0u64;
    // SAFETY: outputs for `n` subresources.
    unsafe {
        host.device.GetCopyableFootprints(
            &desc,
            0,
            n as u32,
            0,
            Some(footprints.as_mut_ptr()),
            Some(rows.as_mut_ptr()),
            None,
            Some(&mut total),
        );
    }
    if total == 0 || total == u64::MAX {
        return None;
    }
    let (buffer, data) = read_back_buffer(host, total)?;
    #[cfg(feature = "diagnostics")]
    list.note_op(|| {
        format!(
            "texture copy-back of {:#x} ({}x{} f{}, {n} subresources) into a read-back buffer of {total} bytes",
            target.ticket.owner, desc.Width, desc.Height, desc.Format.0
        )
    });
    for (i, footprint) in footprints.iter().enumerate() {
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(&buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i as u32 },
        };
        // SAFETY: an open list; the texture is in the copy-source state and
        // the buffer, a read-back one, in the copy destination state.
        unsafe { list.list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
    }
    count(RECORDED, 1);
    let subs = footprints
        .iter()
        .zip(&rows)
        .map(|(f, &rows)| Sub { offset: f.Offset, pitch: f.Footprint.RowPitch, rows, depth: f.Footprint.Depth })
        .collect();
    Some(Back { buffer: Some(buffer), data, bytes: total, subs, mips, layout: target.layout, ticket: target.ticket })
}

/// Which of copies `keys` (texture, title address; in the order their lists
/// ran) land: the last of each texture's. The lists have all run, so the
/// last one holds what they left, and landing the others first would only
/// be written over.
fn last_of_each(keys: &[(usize, usize)]) -> Vec<bool> {
    let mut lands = vec![false; keys.len()];
    let mut seen = Vec::new();
    for (i, key) in keys.iter().enumerate().rev() {
        if !seen.contains(key) {
            seen.push(*key);
            lands[i] = true;
        }
    }
    lands
}

/// Once a submission's lists have run (`Host::finish`): the copies `backs`
/// of their textures (in list order) land in title memory, of a texture
/// several lists wrote the last list's alone.
/// mac: the title memory a copy lands in once its list has run (`[at,
/// end)`), for a submission prepared while that list still runs
/// (`crate::host::unwaited::flights`).
#[cfg(windows)]
impl Back {
    pub(crate) fn lands(&self) -> (usize, usize) {
        (self.ticket.at, self.ticket.end)
    }
}

#[cfg(windows)]
pub(crate) fn land_all(backs: &[Arc<Back>]) {
    if backs.is_empty() {
        return;
    }
    let started = std::time::Instant::now();
    let keys: Vec<(usize, usize)> = backs.iter().map(|b| (b.ticket.owner, b.ticket.at)).collect();
    for (back, lands) in backs.iter().zip(last_of_each(&keys)) {
        if lands {
            land(back);
        } else {
            count(LATER, 1);
        }
    }
    count(MICROS, started.elapsed().as_micros() as u64);
}

/// Lands one copy, unless its memory changed hands, is not all committed,
/// or its texels cannot be tiled ([`land_raw`]: whether it did).
#[cfg(windows)]
fn land(back: &Back) {
    land_raw(&back.ticket, &back.layout, back.mips, &back.subs, back.data, back.bytes as usize, false);
}

#[cfg(windows)]
fn land_raw(
    ticket: &Ticket,
    layout: &victory_formats::texture::Layout,
    mips: u32,
    subs: &[Sub],
    data: usize,
    bytes: usize,
    // mac (`VICTORY_TEXTURE_BACK_ONCE`): what would change nothing is left out.
    once: bool,
) -> bool {
    if !ticket.valid() {
        count(STALE, 1);
        return false;
    }
    let mut last = if once { Once::take(ticket.at) } else { None };
    // (All of it is read over, or nothing lands.)
    let mut tiled = last.as_mut().map(|last| std::mem::take(&mut last.spare)).unwrap_or_default();
    tiled.resize(ticket.end - ticket.at, 0);
    // The bytes no subresource covers keep the title's; a page not
    // committed fails the read, and nothing lands.
    if !crate::host::read_into(ticket.at as *const u8, &mut tiled) {
        count(UNCOMMITTED, 1);
        return false;
    }
    // SAFETY: the read-back buffer's persistent mapping, `bytes` long,
    // which the list that has run copied into; the buffer lives with its owner.
    let mapped = unsafe { std::slice::from_raw_parts(data as *const u8, bytes) };
    let rows = || texel_rows(layout, mips, subs, mapped);
    if let Some(mut last) = last.take_if(|last| last.left_out < Once::MOST && last.same(layout, rows(), &tiled)) {
        SAME[0].fetch_add(1, Ordering::Relaxed);
        SAME[1].fetch_add(tiled.len() as u64, Ordering::Relaxed);
        last.left_out += 1;
        last.spare = tiled;
        last.put();
        return true;
    }
    if let Err((e, mip, slice)) = tile_all(layout, mips, subs, mapped, &mut tiled) {
        count(UNTILED, 1);
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!(?e, mip, slice, desc = ?layout.desc, "a texture copied back could not be tiled (logged once)"));
        return false;
    }
    let landed = TICKETS.while_valid(ticket, || write_title(ticket.at, &tiled));
    if landed {
        count(LANDED, 1);
        count(BYTES, tiled.len() as u64);
        if once {
            let (texels, spare) = last.map(|last| (last.texels, last.tiled)).unwrap_or_default();
            let mut now = Once { at: ticket.at, layout: layout.clone(), texels, tiled, spare, left_out: 0 };
            now.keep(rows());
            now.put();
        }
    } else {
        count(STALE, 1);
    }
    landed
}

/// A Metal texture written by shaders/passes that will be copied back into
/// tiled title memory when its command-list segment closes.
#[cfg(windows)]
pub(crate) struct MetalTarget {
    kind: Kind,
    texture: Arc<crate::metal::texture::MetalTexture>,
    layout: victory_formats::texture::Layout,
    ticket: Arc<Ticket>,
}

#[cfg(windows)]
impl MetalTarget {
    pub(crate) fn new(resource: This) -> Option<MetalTarget> {
        let kind = crate::resource::texture_kind(resource)?;
        let texture = crate::metal::texture::texture(resource)?;
        let refused = |why: std::fmt::Arguments| {
            if first_time(kind, 1) {
                tracing::warn!(kind = describe(&kind), ?resource, "a texture of a kind copied back is not: {why}");
            }
        };
        if crate::metal::format::has_depth(texture.format) || crate::metal::format::has_stencil(texture.format) {
            refused(format_args!("a depth/stencil texture"));
            return None;
        }
        // mac (`VICTORY_METAL_R8_ATOMICS`): its texels are of 32 bits, the title's of 8.
        if texture.wide_r8() && !rivers() {
            crate::metal::wide_r8::note(crate::metal::wide_r8::Left::Back, u64::from(texture.width), u64::from(texture.height));
            refused(format_args!("kept as R32Uint (VICTORY_METAL_R8_ATOMICS)"));
            return None;
        }
        let Some((layout, at, size)) = crate::resource::title_texture(resource) else {
            refused(format_args!("no console layout of one plane inside its memory"));
            return None;
        };
        if !layout.addressable() {
            refused(format_args!("its layout ({:?}) cannot be tiled", layout.desc.swizzle));
            return None;
        }
        let end = at.checked_add(size).filter(|_| at != 0 && size != 0)?;
        // Mark GPU-written so our tiled write-back to title memory is never
        // mistaken for a title CPU write and re-uploaded to Metal.
        texture.gpu_wrote();
        if first_time(kind, 0) {
            tracing::info!(
                kind = describe(&kind),
                ?resource,
                at = format_args!("{at:#x}"),
                size,
                swizzle = ?layout.desc.swizzle,
                mips = layout.desc.mips,
                "the first texture of a kind copied back written through a bound view (Metal)"
            );
        }
        Some(MetalTarget { kind, texture, layout, ticket: TICKETS.track(resource as usize, at, end) })
    }

    pub(crate) fn owner(&self) -> usize {
        self.ticket.owner
    }

    pub(crate) fn valid(&self) -> bool {
        self.ticket.valid()
    }
}

/// Pooled Metal read-back buffers (64 KiB-aligned so they suballocate from
/// `buf_heaps` without dirtying `MTLResidencySet`): `(alloc_bytes, handle, cpu)`.
#[cfg(windows)]
static METAL_FREE: Mutex<Vec<(usize, crate::metal::Handle, usize)>> = Mutex::new(Vec::new());

/// Recorded Metal GPU->CPU texture copy-back awaiting GPU completion.
#[cfg(windows)]
pub(crate) struct MetalBack {
    kind: Kind,
    /// Its texels came as 32 bits each and the title's have 8 ([`narrowed`]).
    wide: bool,
    buffer: crate::metal::Handle,
    data: usize,
    bytes: usize,
    alloc_bytes: usize,
    subs: Vec<Sub>,
    mips: u32,
    layout: victory_formats::texture::Layout,
    ticket: Arc<Ticket>,
}

// SAFETY: `data` points into Metal shared buffer `buffer`, kept alive until Drop.
#[cfg(windows)]
unsafe impl Send for MetalBack {}
#[cfg(windows)]
unsafe impl Sync for MetalBack {}

#[cfg(windows)]
impl Drop for MetalBack {
    fn drop(&mut self) {
        if self.buffer != 0 {
            let mut free = METAL_FREE.lock().unwrap_or_else(|e| e.into_inner());
            if free.len() < 32 {
                free.push((self.alloc_bytes, self.buffer, self.data));
            } else {
                drop(free);
                crate::metal::memory::bury(self.buffer);
            }
        }
    }
}

/// Records Metal blit downloads for every subresource of `target` into a shared
/// read-back buffer; lands into tiled title memory once the GPU finishes.
#[cfg(windows)]
pub(crate) fn record_metal(
    stream: &mut crate::metal::Stream,
    target: MetalTarget,
) -> Option<(Arc<MetalBack>, Arc<crate::metal::texture::MetalTexture>)> {
    if !target.valid() {
        count(STALE, 1);
        return None;
    }
    let m = crate::metal::metal()?;
    let t = target.texture;
    let mips = t.mips.max(1);
    let slices = if t.kind == crate::metal::texture::kind::THREE { 1 } else { t.depth_or_layers.max(1) };
    if (mips, slices) != (target.layout.desc.mips, target.layout.slices) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(
                mips,
                slices,
                layout = ?target.layout.desc,
                "a Metal texture copied back has other mips or slices: not copied"
            );
        });
        return None;
    }
    let wide = t.wide_r8();
    let element = if wide { 4 } else { u64::from(target.layout.desc.element_bytes) };
    if element == 0 {
        return None;
    }
    let mut subs = Vec::with_capacity((mips * slices) as usize);
    let mut total = 0u64;
    for _slice in 0..slices {
        for mip in 0..mips {
            let info = target.layout.mips.get(mip as usize)?;
            let pitch = (u64::from(info.width) * element).next_multiple_of(256);
            let rows = info.height;
            let image = pitch.checked_mul(u64::from(rows))?;
            let offset = total.next_multiple_of(256);
            total = offset.checked_add(image)?;
            subs.push(Sub { offset, pitch: u32::try_from(pitch).ok()?, rows, depth: 1 });
        }
    }
    let bytes = usize::try_from(total).ok().filter(|&b| b > 0)?;
    // 64 KiB multiple so `make_buffer` suballocates from `buf_heaps` with zero residency churn.
    let alloc_bytes = bytes.next_multiple_of(65536);
    let (buf_handle, buf_cpu) = {
        let mut free = METAL_FREE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = free.iter().position(|&(cap, _, _)| cap == alloc_bytes) {
            let (_, h, c) = free.swap_remove(i);
            (h, c)
        } else {
            drop(free);
            let b = m.new_buffer_from(alloc_bytes, crate::metal::buffer_sources::Source::Readback)?;
            (b.handle, b.cpu)
        }
    };
    for slice in 0..slices {
        for mip in 0..mips {
            let s = subs[(slice * mips + mip) as usize];
            let mip_w = (t.width >> mip).max(1);
            let mip_h = (t.height >> mip).max(1);
            let image = u64::from(s.pitch) * u64::from(s.rows);
            stream.download(t.handle, mip, slice, [0, 0, 0], [mip_w, mip_h, 1], buf_handle, s.offset, u64::from(s.pitch), image);
        }
    }
    count(RECORDED, 1);
    Some((
        Arc::new(MetalBack {
            kind: target.kind,
            wide,
            buffer: buf_handle,
            data: buf_cpu,
            bytes,
            alloc_bytes,
            subs,
            mips,
            layout: target.layout,
            ticket: target.ticket,
        }),
        t,
    ))
}

/// Lands completed Metal texture copy-backs in submission order (deduplicating
/// multiple writes to the same texture within one completed batch).
#[cfg(windows)]
pub(crate) fn land_all_metal(backs: &[Arc<MetalBack>]) {
    if backs.is_empty() {
        return;
    }
    let started = std::time::Instant::now();
    let keys: Vec<(usize, usize)> = backs.iter().map(|b| (b.ticket.owner, b.ticket.at)).collect();
    for (back, lands) in backs.iter().zip(last_of_each(&keys)) {
        if lands {
            land_metal(back);
        } else {
            count(LATER, 1);
        }
    }
    count(MICROS, started.elapsed().as_micros() as u64);
}

/// [`land_raw`] of a Metal copy, whose texels are made the title's 8 bits first where they came as 32.
#[cfg(windows)]
fn land_metal(back: &MetalBack) {
    // SAFETY: the read-back buffer's mapping, `bytes` long, which the list that has run copied into; `back` keeps it.
    let mapped = unsafe { std::slice::from_raw_parts(back.data as *const u8, back.bytes) };
    // (Kept as 32 bits is only a texture of one level and one layer: `crate::metal::wide_r8`.)
    let narrow = back.wide.then(|| narrowed(mapped, back.subs[0], back.layout.desc.width));
    let (texels, subs) = match &narrow {
        Some((bytes, sub)) => (&bytes[..], std::slice::from_ref(sub)),
        None => (mapped, &back.subs[..]),
    };
    let landed = land_raw(&back.ticket, &back.layout, back.mips, subs, texels.as_ptr() as usize, texels.len(), once());
    if landed && rivers() && back.kind != PHOTO_KIND {
        let desc = &back.layout.desc;
        let row = desc.width as usize * desc.element_bytes as usize;
        saw(&mut SEEN.lock().unwrap_or_else(|e| e.into_inner()), back.kind, texels, subs[0], row);
    }
}

/// Writes `bytes` into title memory at `at` as the layer writes its other
/// results there: its pages open (no fault on a guarded one) and marked
/// changed in every copy holding them while a kernel copy writes them,
/// which leaves a page that is not mapped alone.
#[cfg(windows)]
fn write_title(at: usize, bytes: &[u8]) {
    let _writing = crate::watch::writing(at, bytes.len());
    crate::host::write_mapped(at as *mut u8, bytes.as_ptr(), bytes.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use victory_formats::texture::{Dimension, Error, Swizzle, Texture, TextureDesc};

    #[test]
    fn the_switch_names_its_kinds() {
        let water = vec![(256, 256, 41), (256, 256, 16), (64, 64, 16), (128, 128, 36)];
        for off in [None, Some(""), Some(" 0 "), Some("OFF")] {
            assert_eq!(parse(off), Ok(Vec::new()), "{off:?}");
        }
        assert_eq!(parse(Some(WATER)), Ok(water.clone()));
        // `1` is the same four, not none (as in DexNom's form).
        assert_eq!(parse(Some("1")), Ok(water.clone()));
        assert_eq!(parse(Some("on")), Ok(water));
        assert_eq!(parse(Some(" 64x64F16 , 128X128f36,64x64f16, ")), Ok(vec![(64, 64, 16), (128, 128, 36)]));
        // Anything else turns it off, naming the entry.
        assert_eq!(parse(Some("yes")), Err("yes".into()));
        assert_eq!(parse(Some("256x256f41,256x256")), Err("256x256".into()));
        assert_eq!(parse(Some("0x256f41")), Err("0x256f41".into()));
        assert_eq!(parse(Some("256x256f")), Err("256x256f".into()));
    }

    /// The profile's list, the one every mode plays with: the water's kinds
    /// and the phone camera's photo, and nothing else.
    #[test]
    fn the_profile_names_the_water_and_the_photo() {
        let profile = include_str!("../../../tools/macos/profile-zverdvd.txt");
        let eco = include_str!("../../../tools/macos/profile-zverdvd_eco.txt");
        let values = |list: &str| list.lines().filter_map(|l| l.strip_prefix("VICTORY_TEXTURE_BACK=")).map(str::to_owned).collect::<Vec<_>>();
        let named = values(profile);
        assert_eq!(named.len(), 1);
        assert_eq!(parse(Some(&named[0])), parse(Some(&format!("{WATER},{PHOTO}"))));
        assert_eq!(values(eco), Vec::<String>::new(), "eco takes the profile's");
        assert_eq!(parse(Some(PHOTO)), Ok(vec![PHOTO_KIND]));
        // Rivers and pools with it, by a switch of their own.
        assert_eq!(profile.lines().filter(|l| *l == "VICTORY_WATER_RIVERS=1").count(), 1);
        assert!(!eco.contains("VICTORY_WATER_RIVERS"), "eco takes the profile's");
        assert!(start_line(&parse(Some(PHOTO)).unwrap()).ends_with("960x536 f28 (R8G8B8A8_UNORM)"));
    }

    #[test]
    fn rivers_and_pools_add_their_five_kinds() {
        let water = parse(Some(WATER)).unwrap();
        assert_eq!(with_rivers(water.clone(), false), water);
        assert_eq!(with_rivers(Vec::new(), true), Vec::new(), "off stays off");
        let all = with_rivers(water.clone(), true);
        assert_eq!((&all[..4], &all[4..]), (&water[..], &RIVERS[..]));
        assert_eq!(with_rivers(all.clone(), true), all, "each once");
        assert!(start_line(&all).ends_with(
            "256x256 f61 (R8_UNORM), 64x64 f50 (R8G8_UINT), 2048x128 f62 (R8_UINT), 4096x64 f62 (R8_UINT), 4096x64 f57 (R16_UINT)"
        ));
    }

    /// Texels kept as 32 bits land as the title's 8: the low ones, row by row, whatever lies between the rows.
    #[test]
    fn texels_of_32_bits_are_narrowed_to_the_titles_8() {
        let (width, rows, pitch) = (3u32, 2u32, 256u32);
        let mut mapped = vec![0xeeu8; 512 + 256 + 12];
        for (y, x) in [(0usize, 0usize), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)] {
            let at = 512 + y * 256 + x * 4;
            mapped[at..at + 4].copy_from_slice(&(0x0100 + (y * 10 + x + 1) as u32).to_le_bytes());
        }
        let (texels, sub) = narrowed(&mapped, Sub { offset: 512, pitch, rows, depth: 1 }, width);
        assert_eq!(texels, [1, 2, 3, 11, 12, 13]);
        assert_eq!(sub, Sub { offset: 0, pitch: 3, rows: 2, depth: 1 });
        // As a river table lies in the title's memory.
        let (width, rows) = (4096u32, 64u32);
        let mapped: Vec<u8> = (0..width * rows).flat_map(|i| (i % 251).to_le_bytes()).collect();
        let (texels, sub) = narrowed(&mapped, Sub { offset: 0, pitch: 4 * width, rows, depth: 1 }, width);
        let desc = TextureDesc { width, height: rows, mips: 1, format: 62, dimension: Dimension::Tex2d, depth_or_array: 1, samples: 1, swizzle: Swizzle::SW_4KB_S };
        let layout = Texture::new(&desc).unwrap().planes[0].layout.clone();
        let mut tiled = vec![0u8; layout.size as usize];
        tile_all(&layout, 1, &[sub], &texels, &mut tiled).unwrap();
        for (x, y) in [(0, 0), (4095, 0), (17, 33), (4095, 63)] {
            assert_eq!(u32::from(tiled[layout.offset(0, x, y, 0).unwrap() as usize]), (y * width + x) % 251, "({x}, {y})");
        }
    }

    #[test]
    fn the_rivers_line_says_what_was_in_the_maps() {
        assert!(rivers_line(&[]).ends_with("since the start: none has landed yet"));
        let mut seen = Vec::new();
        // (Two rows of four bytes, eight apart: what lies between them is an older copy's.)
        let two = Sub { offset: 0, pitch: 8, rows: 2, depth: 1 };
        saw(&mut seen, (64, 64, 50), &[0, 0, 0, 0, 9, 9, 9, 9, 0, 0, 0, 0], two, 4);
        for k in 0..17 {
            let one = Sub { offset: 0, pitch: 4, rows: 1, depth: 1 };
            saw(&mut seen, (256, 256, 61), &[128, 128, if k == 16 { 90 } else { 128 }, 0], one, 4);
        }
        let line = rivers_line(&seen);
        assert!(line.contains("64x64 f50 (R8G8_UINT): 1 landed, 0 of 1 looked into not all zeros, the last 0 of 8 bytes not 0, bytes from 0 to 0; "), "{line}");
        assert!(line.ends_with("256x256 f61 (R8_UNORM): 17 landed, 2 of 2 looked into not all zeros, the last 3 of 4 bytes not 0, bytes from 0 to 128"), "{line}");
    }

    #[test]
    fn the_start_line_names_the_kinds() {
        let line = start_line(&parse(Some("1")).unwrap());
        assert!(line.contains("copied back"), "{line}");
        assert!(line.ends_with(
            "256x256 f41 (R32_FLOAT), 256x256 f16 (R32G32_FLOAT), 64x64 f16 (R32G32_FLOAT), 128x128 f36 (R16G16_UINT)"
        ));
    }

    /// Each kind of change invalidates only the landings it touches, and a
    /// ticket made afterwards holds.
    #[test]
    fn only_landings_whose_memory_changed_hands_are_off() {
        let tickets = Tickets::new();
        let first = tickets.track(91, 0x1000, 0x2000);
        let next = tickets.track(92, 0x2000, 0x3000);
        let far = tickets.track(93, 0x4000, 0x5000);
        tickets.remapped(0x0f00, 0x200);
        assert!(!first.valid() && next.valid() && far.valid(), "a mapping over the first");
        tickets.remapped(0x3000, 0x1000);
        assert!(next.valid() && far.valid(), "a mapping between the two");
        tickets.replaced(0x2000);
        assert!(!next.valid() && far.valid(), "a texture made where the next lies");
        tickets.released(93);
        assert!(!far.valid(), "the far one's texture released");
        assert!(tickets.track(94, 0x2000, 0x3000).valid());
        assert!(!tickets.while_valid(&far, || panic!("a landing whose memory changed hands")));
        let mut wrote = false;
        assert!(tickets.while_valid(&tickets.track(95, 0x6000, 0x7000), || wrote = true));
        assert!(wrote);
    }

    /// A release while a landing writes waits until the write is done:
    /// the memory cannot go from under it.
    #[test]
    fn a_release_waits_for_the_landing_under_way() {
        use std::time::{Duration, Instant};
        let tickets = Arc::new(Tickets::new());
        let ticket = tickets.track(7, 0x1000, 0x2000);
        let (started, ended) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let writer = {
            let (tickets, ticket, started, ended) = (tickets.clone(), ticket.clone(), started.clone(), ended.clone());
            std::thread::spawn(move || {
                tickets.while_valid(&ticket, || {
                    started.store(true, Ordering::Release);
                    std::thread::sleep(Duration::from_millis(50));
                    *ended.lock().unwrap() = Some(Instant::now());
                })
            })
        };
        while !started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        tickets.released(7);
        let released = Instant::now();
        assert!(writer.join().unwrap(), "the write began while the ticket held");
        let ended = ended.lock().unwrap().expect("the write ended");
        assert!(ended <= released, "the release went on before the write ended");
        assert!(!ticket.valid());
    }

    /// The host's copyable footprints of a 2D texture of `element` bytes per
    /// texel: offsets aligned to 512, row pitches to 256.
    fn footprints(width: u32, height: u32, element: u32, mips: u32) -> (Vec<Sub>, usize) {
        let (mut subs, mut at) = (Vec::new(), 0u64);
        let mut end = 0;
        for mip in 0..mips {
            let (w, h) = ((width >> mip).max(1), (height >> mip).max(1));
            let pitch = (w * element).next_multiple_of(256);
            at = at.next_multiple_of(512);
            subs.push(Sub { offset: at, pitch, rows: h, depth: 1 });
            // The last row without its padding, as the host counts it.
            end = at as usize + (h as usize - 1) * pitch as usize + (w * element) as usize;
            at += u64::from(pitch) * u64::from(h);
        }
        (subs, end)
    }

    fn layout(swizzle: Swizzle) -> victory_formats::texture::Layout {
        let t = Texture::new(&TextureDesc {
            dimension: Dimension::Tex2d,
            width: 64,
            height: 64,
            depth_or_array: 1,
            mips: 3,
            format: 16,
            samples: 1,
            swizzle,
        })
        .unwrap();
        t.planes[0].layout.clone()
    }

    /// A 64x64 R32G32_FLOAT texture of three mips (one of the water's
    /// kinds), in the read-back buffer as the host lays it out, tiled into
    /// title memory: each texel where the console's layout puts it, the
    /// bytes no texel covers as the title had them.
    #[test]
    fn every_mip_is_tiled_where_the_console_reads_it() {
        let layout = layout(Swizzle::SW_4KB_S);
        let (subs, total) = footprints(64, 64, 8, 3);
        let texel = |mip: u32, x: u32, y: u32| ((u64::from(mip) + 1) << 48 | u64::from(y) << 16 | u64::from(x)).to_le_bytes();
        let mut mapped = vec![0xeeu8; total];
        for (mip, s) in subs.iter().enumerate() {
            for y in 0..s.rows {
                for x in 0..(64 >> mip) {
                    let at = s.offset as usize + (y * s.pitch + x * 8) as usize;
                    mapped[at..at + 8].copy_from_slice(&texel(mip as u32, x, y));
                }
            }
        }
        let mut tiled = vec![0xcdu8; layout.size as usize];
        tile_all(&layout, 3, &subs, &mapped, &mut tiled).unwrap();
        let mut covered = vec![false; tiled.len()];
        for mip in 0..3 {
            for y in 0..64 >> mip {
                for x in 0..64 >> mip {
                    let at = layout.offset(mip, x, y, 0).unwrap() as usize;
                    assert_eq!(tiled[at..at + 8], texel(mip, x, y), "mip {mip} ({x}, {y})");
                    covered[at..at + 8].fill(true);
                }
            }
        }
        let kept = tiled.iter().zip(&covered).filter(|&(_, &c)| !c).all(|(&b, _)| b == 0xcd);
        assert!(kept, "the bytes between and after the mips are the title's");
        // A buffer that ends short is refused before anything of the
        // subresource is written.
        let mut again = vec![0xcdu8; layout.size as usize];
        let short = &mapped[..subs[2].offset as usize + 100];
        assert!(matches!(tile_all(&layout, 3, &subs, short, &mut again), Err((Error::TooSmall, 2, 0))));
    }

    /// The phone camera's photo: a linear layout, whose rows of 3,840 bytes
    /// lie one after another, is filled whole, each texel where the title's
    /// encoder reads it.
    #[test]
    fn the_photos_linear_rows_are_filled_whole() {
        let t = Texture::new(&TextureDesc {
            dimension: Dimension::Tex2d,
            width: 960,
            height: 536,
            depth_or_array: 1,
            mips: 1,
            format: 28,
            samples: 1,
            swizzle: Swizzle::LINEAR,
        })
        .unwrap();
        let layout = &t.planes[0].layout;
        assert!(layout.addressable());
        assert_eq!(layout.size, 960 * 536 * 4);
        let (subs, total) = footprints(960, 536, 4, 1);
        let mapped: Vec<u8> = (0..total as u32 / 4).flat_map(|i| (i.wrapping_mul(0x9e37_79b1) | 1).to_le_bytes()).collect();
        let mut tiled = vec![0u8; layout.size as usize];
        tile_all(layout, 1, &subs, &mapped, &mut tiled).unwrap();
        for (x, y) in [(0, 0), (959, 0), (0, 1), (480, 267), (959, 535)] {
            assert_eq!(layout.offset(0, x, y, 0).unwrap(), u64::from(y * 3840 + x * 4), "({x}, {y})");
        }
        assert!(tiled == mapped, "the rows are not the picture's");
    }

    /// A pipe and bank XOR mode is not tiled (these are refused when
    /// noted, before any copy is made).
    #[test]
    fn xor_modes_are_not_tiled() {
        let layout = layout(Swizzle::SW_64KB_R_X);
        assert!(!layout.addressable());
        let (subs, total) = footprints(64, 64, 8, 3);
        let mut tiled = vec![0xcdu8; layout.size as usize];
        assert!(matches!(tile_all(&layout, 3, &subs, &vec![0; total], &mut tiled), Err((Error::Unsupported, 0, 0))));
        assert!(tiled.iter().all(|&b| b == 0xcd));
    }

    /// Of a texture copied by several lists of a submission, the last
    /// list's copy lands (a list named twice too); others land in order.
    #[test]
    fn the_last_copy_of_each_texture_lands() {
        let (a, b, c) = ((1, 0x1000), (2, 0x2000), (3, 0x1000));
        assert_eq!(last_of_each(&[]), Vec::<bool>::new());
        assert_eq!(last_of_each(&[a, b, a, c, b]), [false, false, true, true, true]);
        assert_eq!(last_of_each(&[a, a]), [false, true]);
    }

    #[test]
    fn the_frame_line_counts_per_frame() {
        let line = frame_line([8, 4, 2_000_000, 30_000, 2, 1, 0, 0], 2.0);
        assert!(line.contains("2.0 textures/frame landed"), "{line}");
        assert!(line.contains("1.00 MB/frame in 15.0 ms/frame (part of the copying back, by the clock and not time on a core);"), "{line}");
        assert!(line.contains("4.0/frame copied on the GPU"), "{line}");
        assert!(line.contains("1.0 left to a later copy"), "{line}");
        assert!(line.contains("0.5 skipped as the title"), "{line}");
    }

    /// `VICTORY_TEXTURE_BACK_ONCE=1`: a map lands the first time, zeros too; the same map is left out while the memory holds
    /// what it left, whoever wrote there lets it land again, and water that goes leaves its zeros once.
    #[cfg(windows)]
    #[test]
    fn a_map_that_changes_nothing_is_not_written_again() {
        use crate::watch::tests::{free, pool};
        let layout = layout(Swizzle::LINEAR);
        let (subs, bytes) = footprints(64, 64, 8, 3);
        let size = layout.size as usize;
        let p = pool(size.div_ceil(crate::watch::PAGE));
        // SAFETY: the pool's committed pages, which this test alone uses.
        let memory = || unsafe { std::slice::from_raw_parts(p as *const u8, size) }.to_vec();
        // SAFETY: as above.
        let fill = |from: usize, n: usize, byte: u8| unsafe { std::ptr::write_bytes((p + from) as *mut u8, byte, n) };
        fill(0, size, 0xEE);
        let ticket = TICKETS.track(p + 1, p, p + size);
        // Of `n` landings of `map`, which were written, by what the list keeps of it.
        let land = |map: &[u8], n: u32| -> Vec<bool> {
            let land = |_| {
                assert!(land_raw(&ticket, &layout, 3, &subs, map.as_ptr() as usize, map.len(), true));
                LANDINGS.lock().unwrap().iter().find(|o| o.at == p).unwrap().left_out == 0
            };
            (0..n).map(land).collect()
        };
        let (calm, mut wave) = (vec![0u8; bytes], vec![0u8; bytes]);
        wave[subs[1].offset as usize + 5] = 9;
        assert_eq!(land(&calm, 3), [true, false, false], "the first zeros land, the same again do not");
        // (0xEE stays where no texel is.)
        let calm_memory = memory();
        let texel = calm_memory.iter().position(|&b| b == 0).expect("texels landed");
        let texels = (64 * 64 + 32 * 32 + 16 * 16) * 8;
        assert_eq!(calm_memory.iter().filter(|&&b| b == 0).count(), texels);
        assert_eq!(land(&wave, 2), [true, false]);
        assert_eq!(memory().iter().filter(|&&b| b == 9).count(), 1);
        assert_eq!(land(&calm, 2), [true, false], "the water that went leaves its zeros once");
        assert_eq!(memory(), calm_memory);
        // What lies between the rows of the read-back buffer is nobody's (of the third level, 128 bytes of 256).
        let mut between = calm.clone();
        between[subs[2].offset as usize + 200] = 1;
        assert_eq!(land(&between, 1), [false]);
        // The title writes a texel; then all of the memory.
        fill(texel + 3, 1, 7);
        assert_eq!(land(&calm, 2), [true, false]);
        assert_eq!(memory(), calm_memory);
        fill(0, size, 0x55);
        assert_eq!(land(&calm, 2), [true, false]);
        assert_eq!(memory().iter().filter(|&&b| b == 0).count(), texels);
        // Never left out for ever.
        assert_eq!(land(&calm, 70).iter().filter(|&&written| written).count(), 1);
        // Memory that changed hands: nothing is written, and nothing said to have landed.
        let before = memory();
        TICKETS.released(p + 1);
        assert!(!land_raw(&ticket, &layout, 3, &subs, wave.as_ptr() as usize, bytes, true));
        assert_eq!(memory(), before);
        drop(Once::take(p));
        free(p);
    }

    /// `VICTORY_TEXTURE_BACK_ONCE`: ms a megabyte of the title's memory of a landing without the switch, with it where all
    /// changed and where nothing did, and of the first form's copy byte by byte alone, for the sizes the title has. To run alone:
    /// `cargo test --release -- --ignored --nocapture --test-threads=1 what_a_water_map_costs`.
    #[cfg(windows)]
    #[test]
    #[ignore = "a measurement: run alone, built for release"]
    fn what_a_water_map_costs() {
        use crate::watch::tests::{free, pool};
        const EACH: usize = 40;
        println!("{:<30} {:>5} {:>8} {:>9} {:>9} {:>9}", "ms/MB, the best of 7", "KB", "without", "changed", "the same", "by bytes");
        let mut sums = [0.0f64; 4];
        for (width, height, format) in parse(Some(WATER)).unwrap().into_iter().chain(RIVERS) {
            let (width, desc) = (width as u32, |swizzle| TextureDesc { dimension: Dimension::Tex2d, width: width as u32, height, depth_or_array: 1, mips: 1, format, samples: 1, swizzle });
            let layout = Texture::new(&desc(Swizzle::SW_4KB_S)).unwrap().planes[0].layout.clone();
            let (subs, bytes) = footprints(width, height, layout.desc.element_bytes as u32, 1);
            let size = layout.size as usize;
            let maps = [1u32, 3].map(|k| (0..bytes as u32).map(|i| (i.wrapping_mul(0x9e37_79b1u32.wrapping_mul(k)) >> 24) as u8).collect::<Vec<u8>>());
            let p = pool(size.div_ceil(crate::watch::PAGE));
            let ticket = TICKETS.track(p + 1, p, p + size);
            let land = |n: usize, once: bool| assert!(land_raw(&ticket, &layout, 1, &subs, maps[n].as_ptr() as usize, bytes, once));
            let best = |one: &mut dyn FnMut(usize)| {
                let round = |_| {
                    let from = std::time::Instant::now();
                    (0..EACH).for_each(&mut *one);
                    from.elapsed().as_secs_f64() * 1e3 / EACH as f64 / (size as f64 / 1e6)
                };
                (0..7).map(round).fold(f64::MAX, f64::min)
            };
            let cost = [
                best(&mut |i| land(i % 2, false)),
                best(&mut |i| land(i % 2, true)),
                best(&mut |_| land(0, true)),
                best(&mut |i| drop(std::hint::black_box(texel_rows(&layout, 1, &subs, &maps[i % 2]).flatten().copied().collect::<Vec<u8>>()))),
            ];
            println!("{:<30} {:>5} {:>8.3} {:>9.3} {:>9.3} {:>9.3}", describe(&(u64::from(width), height, format)), size >> 10, cost[0], cost[1], cost[2], cost[3]);
            sums.iter_mut().zip(cost).for_each(|(sum, c)| *sum += c * size as f64 / 1e6);
            drop(Once::take(p));
            TICKETS.released(p + 1);
            free(p);
        }
        println!("one of each: without {:.3} ms, changed {:.3}, the same {:.3}; by bytes, the copy alone, {:.3}", sums[0], sums[1], sums[2], sums[3]);
    }

    /// A landing writes through pages a copy of the memory guards (the
    /// kernel copy alone leaves them unwritten), and that copy takes the
    /// pages again.
    #[cfg(windows)]
    #[test]
    fn a_landing_writes_through_guarded_pages_and_tells_the_copies_there() {
        use crate::watch::PAGE;
        use crate::watch::tests::{free, pool};
        if !crate::watch::fault_tracking() {
            return; // tracking turned off for this run
        }
        let p = pool(2);
        let copy = crate::watch::track(p, 2 * PAGE, true).expect("a pool is tracked");
        assert_eq!(copy.take(p, p + 2 * PAGE), [(p, p + 2 * PAGE)], "guarded now");
        let bytes: Vec<u8> = (0..PAGE + 100).map(|i| (i % 251) as u8 + 1).collect();
        // SAFETY: the pool's committed pages.
        let memory = |at: usize, n: usize| unsafe { std::slice::from_raw_parts(at as *const u8, n) }.to_vec();
        crate::host::write_mapped((p + 50) as *mut u8, bytes.as_ptr(), bytes.len());
        assert!(memory(p, 2 * PAGE).iter().all(|&b| b == 0), "a guarded page refuses the kernel's copy");
        assert!(!copy.changed(p / PAGE) && !copy.changed(p / PAGE + 1));
        write_title(p + 50, &bytes);
        assert_eq!(memory(p + 50, bytes.len()), bytes);
        assert!(memory(p, 50).iter().all(|&b| b == 0), "nothing before it");
        assert!(copy.changed(p / PAGE) && copy.changed(p / PAGE + 1), "the copy takes both pages again");
        drop(copy);
        free(p);
    }
}
