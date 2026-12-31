//! mac (`VICTORY_METAL_PASS_USE=1`, log only, off by default): what of a
//! render pass's targets is loaded and stored for nothing.
//!
//! Every pass loads and stores all its targets (`crate::list::metal`: only a
//! clear of the title's changes that), and the title, whose console does not
//! pay for it, never says which it could do without. Two cases show in what is
//! recorded, and are counted here:
//!
//! - depth: no draw of the pass tests or writes depth or stencil. The target
//!   need not be there: neither its load nor its store. (Of one that is cleared
//!   there the store is needed; counted apart.) Beside it those whose draws
//!   test alone: their store changes nothing.
//! - colour: the first draw is one rectangle or triangle that writes every
//!   channel of the target, blends nothing, leaves out no pixel, with the
//!   viewport and the scissor over all of it. Then nothing loaded is left to
//!   see, if its corners are at the target's or past them. That is known where
//!   they are clip space in the title's vertex buffer (and the vertex program
//!   hands them on, which is taken for granted: the line names the programs);
//!   of others the line says the programs, to be read apart.
//!
//! Every 5 s two lines. Bytes are counted as the bridge's "pass attachments"
//! are, but by the passes as they are recorded: the bridge joins some, so its
//! sums are the smaller ones and these the most there is to win. Not looked at:
//! whether the draw is culled, and a program that leaves an output out on some
//! way through (the title's `DB_SHADER_CONTROL` says kills, depth and coverage).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::format;
use crate::pipeline::metal::MetalPipeline;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_METAL_PASS_USE").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("VICTORY_METAL_PASS_USE=1: what of the passes' targets is loaded and stored for nothing (two lines every 5 s)");
        }
        on
    })
}

/// What draws do with the depth target, the most of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DepthUse {
    #[default]
    Unused,
    Tested,
    Written,
}

impl DepthUse {
    /// Of a pipeline's state (`used`: it has a test of either at all).
    fn of(used: bool, a: &super::DepthArgs) -> DepthUse {
        const ALWAYS: u64 = 7;
        // (Stencil fail, depth fail, pass: 0 keeps.)
        let stencil = a.stencil != 0;
        let keeps = |f: &[u64; 4]| f[..3] == [0; 3];
        if !used {
            DepthUse::Unused
        } else if a.write != 0 || stencil && a.write_mask != 0 && !(keeps(&a.front) && keeps(&a.back)) {
            DepthUse::Written
        } else if a.compare != ALWAYS || stencil && (a.front[3] != ALWAYS || a.back[3] != ALWAYS) {
            DepthUse::Tested
        } else {
            DepthUse::Unused
        }
    }
}

/// What a pipeline does with its targets; all zero without the switch.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Uses {
    depth: DepthUse,
    /// Every pixel passes its depth and stencil tests.
    passes: bool,
    /// Whether its pixel program leaves pixels out or gives a depth or a coverage; `None`: its header is not to be had.
    kills: Option<bool>,
    /// The channels it overwrites in each target, as `MTLColorWriteMask`; 0 of one it blends.
    writes: [u64; 8],
    vertex: u64,
    pixel: u64,
}

/// The channels the pixel program `dxil` gives each target, as
/// `MTLColorWriteMask` (red 8 to alpha 1), by its `OSG1`.
fn outputs(dxil: &[u8]) -> Option<[u64; 8]> {
    let c = victory_shader::Container::parse(dxil).ok()?;
    outputs_of(c.part(victory_shader::FourCC::OSG1)?.data)
}

fn outputs_of(part: &[u8]) -> Option<[u64; 8]> {
    let word = |at: usize| Some(u32::from_le_bytes(part.get(at..at + 4)?.try_into().ok()?));
    let mut out = [0; 8];
    for i in 0..word(0)?.min(64) as usize {
        // Stream, name, index, system value, type, register, then the mask and what of it is never written.
        let at = 8 + 32 * i;
        let name = part.get(word(at + 4)? as usize..)?;
        let index = word(at + 8)? as usize;
        let (mask, never) = (*part.get(at + 24)?, *part.get(at + 25)?);
        if name.get(..10).is_some_and(|n| n.eq_ignore_ascii_case(b"SV_Target\0")) && index < 8 {
            let written = u64::from(mask & !never);
            out[index] |= (0..4).filter(|c| written >> c & 1 != 0).map(|c| 8u64 >> c).sum::<u64>();
        }
    }
    Some(out)
}

/// Whether the title's pixel program `container` has a say in which pixels are there.
fn kills(container: &[u8]) -> Option<bool> {
    use victory_shader::{Container, FourCC, HwStage, native::StageIo};
    // Depth export, the two stencil exports, kill, coverage by alpha, mask export.
    const SAYS: u32 = 0b111 | 1 << 6 | 1 << 7 | 1 << 8;
    let c = Container::parse(container).ok()?;
    let part = c.part(FourCC::DXIL).or(c.part(FourCC::ACCC))?;
    let programs = victory_shader::native_programs(part.data).ok()?;
    match programs.into_iter().find(|p| p.stage == HwStage::Ps)?.io {
        StageIo::Ps { db_shader_control, .. } => Some(db_shader_control & SAYS != 0),
        _ => None,
    }
}

/// Of a pipeline being made (nothing without the switch).
pub(crate) fn uses(
    (vertex, pixel): (Option<&crate::pipeline::Shader>, Option<&crate::pipeline::Shader>),
    blend: &[u64; 8],
    coverage: bool,
    (depth_used, depth): (bool, &super::DepthArgs),
) -> Uses {
    if !on() {
        return Uses::default();
    }
    let hash = |s: Option<&crate::pipeline::Shader>| s.and_then(|s| u64::from_str_radix(&s.hash, 16).ok()).unwrap_or(0);
    let given = pixel.and_then(|ps| outputs(&ps.translated()?.host.dxil)).unwrap_or_default();
    let of = DepthUse::of(depth_used, depth);
    let stencil_always = depth.stencil == 0 || depth.front[3] == 7 && depth.back[3] == 7;
    Uses {
        depth: of,
        passes: of == DepthUse::Unused || depth.compare == 7 && stencil_always,
        kills: pixel.and_then(|ps| kills(&ps.console_container())).map(|kills| kills || coverage),
        writes: std::array::from_fn(|i| if blend[i] & 1 != 0 { 0 } else { given[i] & blend[i] >> 27 & 15 }),
        vertex: hash(vertex),
        pixel: hash(pixel),
    }
}

/// A direct draw of the title's: the topology it set, vertices or indices,
/// instances, the first vertex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Direct {
    pub(crate) topology: u32,
    pub(crate) vertices: u32,
    pub(crate) instances: u32,
    pub(crate) first: u32,
    pub(crate) indexed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Shape {
    Rectangle,
    Triangle,
    Quad,
}

impl Direct {
    fn shape(&self) -> Option<Shape> {
        // (`D3D_PRIMITIVE_TOPOLOGY`: triangle list 4, strip 5; the console's rectangles 17, quads 19.)
        match (self.topology, self.vertices) {
            _ if self.instances != 1 => None,
            (17, 3) => Some(Shape::Rectangle),
            (4 | 5, 3) => Some(Shape::Triangle),
            (5, 4) | (4, 6) | (19, 4) => Some(Shape::Quad),
            _ => None,
        }
    }
}

type Corners = [[f32; 2]; 3];

/// Whether the shape with these corners in clip space covers the whole target.
fn covers(shape: Shape, v: &Corners) -> bool {
    match shape {
        Shape::Rectangle => (0..2).all(|k| {
            let of = v.map(|p| p[k]);
            let (low, high) = (of[0].min(of[1]).min(of[2]), of[0].max(of[1]).max(of[2]));
            low <= -1.0 && high >= 1.0 && of.iter().all(|x| *x == low || *x == high)
        }),
        Shape::Triangle => {
            let side = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
            let turn = side(v[0], v[1], v[2]);
            turn != 0.0
                && [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]]
                    .iter()
                    .all(|&p| (0..3).all(|i| side(v[i], v[(i + 1) % 3], p) * turn.signum() >= 0.0))
        }
        Shape::Quad => false,
    }
}

/// The first two components of the element taken as the position (the first
/// of two or more 32-bit floats, as `crate::primitive` takes it) of the draw's
/// three vertices; `at`: a slot's address and stride.
fn corners(p: &MetalPipeline, d: &Direct, at: impl Fn(u32) -> Option<(u64, u32)>) -> Option<Corners> {
    if d.indexed || d.vertices != 3 {
        return None;
    }
    let &(slot, offset, _) = p.rect_inputs.iter().find(|&&(_, _, f)| crate::primitive::rect_element_spec(f).is_some_and(|(n, kind)| n >= 2 && kind == 0))?;
    let (address, stride) = at(slot)?;
    let mut out = Corners::default();
    for (i, v) in out.iter_mut().enumerate() {
        let from = address + (u64::from(d.first) + i as u64) * u64::from(stride) + u64::from(offset);
        let mut bytes = [0u8; 8];
        if !crate::host::read_into(from as usize as *const u8, &mut bytes) {
            return None;
        }
        *v = [0, 4].map(|k| f32::from_le_bytes([bytes[k], bytes[k + 1], bytes[k + 2], bytes[k + 3]]));
    }
    Some(out)
}

/// What a colour target's load is for, by the pass's first draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Verdict {
    /// Overwritten whole.
    Covered,
    /// The same, if its corners are where they should be.
    CornersNotKnown,
    /// The same, if its program leaves out no pixel: its header is not to be had.
    KillsNotKnown,
    /// Needed, by the first reason that holds.
    NotOneShape,
    Part,
    LeavesPixels,
    MixesOrPart,
}
const VERDICTS: usize = 7;
const SAYS: [&str; VERDICTS] = [
    "overwritten whole by the first draw",
    "the same if its corners reach (not known)",
    "the same if its program leaves no pixel out (not known)",
    "needed: the first draw is not one rectangle or triangle",
    "needed: over a part",
    "needed: pixels left out",
    "needed: blended, or some channels alone",
];

/// The first draw of a pass.
#[derive(Clone, Copy, Debug)]
struct First {
    uses: Uses,
    shape: Option<Shape>,
    /// The viewport and the scissor are over the whole target, of one layer.
    whole: bool,
    /// The pipeline's form for a fade, which discards.
    fades: bool,
    corners: Option<Corners>,
}

impl First {
    fn verdict(&self, target: usize, format: u64) -> Verdict {
        let kept = format::channels(format);
        let Some(shape) = self.shape else { return Verdict::NotOneShape };
        if !self.whole {
            Verdict::Part
        } else if self.fades || !self.uses.passes || self.uses.kills == Some(true) {
            Verdict::LeavesPixels
        } else if self.uses.writes[target] & kept != kept {
            Verdict::MixesOrPart
        } else if self.uses.kills.is_none() {
            Verdict::KillsNotKnown
        } else if self.corners.is_some_and(|v| covers(shape, &v)) {
            Verdict::Covered
        } else {
            Verdict::CornersNotKnown
        }
    }
}

/// A target of the open pass: format and bytes of the area drawn, whether it is loaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) format: u64,
    pub(crate) samples: u32,
    pub(crate) loads: bool,
}

/// Bytes a texel, as the bridge counts them (`pa_texel`).
fn texel(f: u64) -> u64 {
    match f {
        250 => 2,
        251..270 => 4,
        0..20 => 1,
        20..50 => 2,
        50..100 => 4,
        100..120 => 8,
        120..130 => 16,
        _ => 4,
    }
}

struct Pass {
    size: (u32, u32),
    layers: u32,
    colours: [Option<Target>; 8],
    depth: Option<Target>,
    /// Its stencil: whether it is loaded.
    stencil: Option<bool>,
    first: Option<First>,
    depth_use: DepthUse,
}

/// Of a list: the pass that is open, and the direct draw being recorded.
#[derive(Default)]
pub(crate) struct Open {
    pass: Option<Box<Pass>>,
    direct: Option<Direct>,
}

impl Open {
    /// A pass begins.
    pub(crate) fn begin(&mut self, size: (u32, u32), layers: u32, colours: [Option<Target>; 8], depth: Option<Target>, stencil: Option<bool>) {
        self.pass = Some(Box::new(Pass { size, layers, colours, depth, stencil, first: None, depth_use: DepthUse::Unused }));
    }

    /// The title's direct draw about to be recorded; `None` behind it.
    pub(crate) fn direct(&mut self, draw: Option<Direct>) {
        self.direct = draw;
    }

    /// A draw of pipeline `p` is recorded into the open pass.
    pub(crate) fn drawn(&mut self, p: &MetalPipeline, fades: bool, viewports: &[[f32; 6]], scissors: &[[u32; 4]], at: impl Fn(u32) -> Option<(u64, u32)>) {
        let direct = self.direct;
        let Some(pass) = &mut self.pass else { return };
        let uses = p.raster.uses;
        pass.depth_use = pass.depth_use.max(uses.depth);
        if pass.first.is_some() {
            return;
        }
        let whole = pass.layers == 1 && p.raster.fill == 0 && whole(pass.size, viewports, scissors);
        let shape = direct.and_then(|d| d.shape());
        let corners = direct.filter(|_| whole && shape.is_some()).and_then(|d| corners(p, &d, at));
        pass.first = Some(First { uses, shape, whole, fades, corners });
    }

    /// The open pass ends.
    pub(crate) fn end(&mut self) {
        if let Some(pass) = self.pass.take() {
            TOTALS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Totals::default).add(&pass);
        }
    }
}

/// Whether the first viewport and the first scissor are over a whole target of `size`.
fn whole((w, h): (u32, u32), viewports: &[[f32; 6]], scissors: &[[u32; 4]]) -> bool {
    viewports.first().is_some_and(|v| v[0] <= 0.0 && v[1] <= 0.0 && v[0] + v[2] >= w as f32 && v[1] + v[3] >= h as f32)
        // (x, y, width, height)
        && scissors.first().is_some_and(|s| s[0] == 0 && s[1] == 0 && s[2] >= w && s[3] >= h)
}

/// Bytes and how many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sum(u64, u64);

impl Sum {
    fn add(&mut self, bytes: u64) {
        self.0 += bytes;
        self.1 += 1;
    }
}

/// Of depth targets of one format and size.
#[derive(Clone, Copy, Debug, Default)]
struct Depth {
    loaded: Sum,
    stored: Sum,
    /// Not used by any draw: loaded ones' load, their store, and the store of those cleared there.
    unused: Sum,
    unused_stored: Sum,
    unused_cleared: Sum,
    /// Tested alone: the store.
    tested: Sum,
}

/// The first draws whose corners are not known: vertex and pixel program, shape, the corners as they were read.
type Asked = (u64, u64, Shape, Option<[[u32; 2]; 3]>);
/// So many different ones are told apart in 5 s.
const MOST: usize = 256;

#[derive(Default)]
struct Totals {
    depth: HashMap<(u64, u32, u32), Depth>,
    colour: HashMap<(u64, u32, u32), [Sum; VERDICTS]>,
    asked: HashMap<Asked, Sum>,
}

static TOTALS: Mutex<Option<Totals>> = Mutex::new(None);

impl Totals {
    fn add(&mut self, pass: &Pass) {
        // (A pass whose draws were all left out says nothing of its use.)
        let Some(first) = &pass.first else { return };
        let (w, h) = pass.size;
        let texels = u64::from(w) * u64::from(h) * u64::from(pass.layers.max(1));
        if let Some(d) = pass.depth {
            let texels = texels * u64::from(d.samples.max(1));
            let planes = [(texel(d.format), d.loads), (1, pass.stencil == Some(true))];
            let loaded: u64 = planes.iter().filter(|p| p.1).map(|p| p.0 * texels).sum();
            let stored = (planes[0].0 + u64::from(pass.stencil.is_some())) * texels;
            // (One plane cleared there: the store is needed.)
            let cleared = !d.loads || pass.stencil == Some(false);
            let of = self.depth.entry((d.format, w, h)).or_default();
            if loaded != 0 {
                of.loaded.add(loaded);
            }
            of.stored.add(stored);
            match pass.depth_use {
                DepthUse::Unused if cleared => of.unused_cleared.add(stored),
                DepthUse::Unused => {
                    of.unused.add(loaded);
                    of.unused_stored.add(stored);
                }
                DepthUse::Tested if !cleared => of.tested.add(stored),
                _ => {}
            }
        }
        for (i, t) in pass.colours.iter().enumerate() {
            let Some(t) = t.filter(|t| t.loads) else { continue };
            let bytes = texels * u64::from(t.samples.max(1)) * texel(t.format);
            let verdict = first.verdict(i, t.format);
            self.colour.entry((t.format, w, h)).or_default()[verdict as usize].add(bytes);
            if let (Verdict::CornersNotKnown | Verdict::KillsNotKnown, Some(shape)) = (verdict, first.shape) {
                let asked = (first.uses.vertex, first.uses.pixel, shape, first.corners.map(|v| v.map(|p| p.map(f32::to_bits))));
                if self.asked.len() < MOST || self.asked.contains_key(&asked) {
                    self.asked.entry(asked).or_default().add(bytes);
                }
            }
        }
    }

    /// The two lines, over `frames` frames.
    fn text(&self, frames: u64) -> [String; 2] {
        let a_frame = 1.0 / frames.max(1) as f64;
        let mib = |s: Sum| format!("{:.1} ({:.1})", s.0 as f64 * a_frame / 1048576.0, s.1 as f64 * a_frame);
        let all = |of: &dyn Fn(&Depth) -> Sum| self.depth.values().map(of).fold(Sum::default(), |a, b| Sum(a.0 + b.0, a.1 + b.1));
        let mut depths: Vec<_> = self.depth.iter().filter(|(_, d)| d.unused.1 != 0).collect();
        depths.sort_by(|a, b| b.1.unused.0.cmp(&a.1.unused.0).then(a.0.cmp(b.0)));
        let each: Vec<String> = depths.iter().take(4).map(|((f, w, h), d)| format!("format {f} {w}x{h} {}", mib(d.unused))).collect();
        let depth = format!(
            "pass use, depth (5 s, {frames} frames; MiB (passes) a frame, passes as recorded): loaded {}, stored {}; no draw uses it: load {} and store {} \
             for nothing, {} cleared there and stored; tested alone, the store {}; not used, the most: {}",
            mib(all(&|d| d.loaded)),
            mib(all(&|d| d.stored)),
            mib(all(&|d| d.unused)),
            mib(all(&|d| d.unused_stored)),
            mib(all(&|d| d.unused_cleared)),
            mib(all(&|d| d.tested)),
            none_or(each, ", "),
        );
        let mut sums = [Sum::default(); VERDICTS];
        for of in self.colour.values() {
            for (sum, one) in sums.iter_mut().zip(of) {
                *sum = Sum(sum.0 + one.0, sum.1 + one.1);
            }
        }
        let loaded = sums.iter().fold(Sum::default(), |a, b| Sum(a.0 + b.0, a.1 + b.1));
        let verdicts: Vec<String> = SAYS.iter().zip(sums).map(|(says, sum)| format!("{says} {}", mib(sum))).collect();
        // (By format: those overwritten or perhaps so.)
        let may = |of: &[Sum; VERDICTS]| of[0].0 + of[1].0 + of[2].0;
        let mut colours: Vec<_> = self.colour.iter().filter(|(_, of)| may(of) != 0).collect();
        colours.sort_by(|a, b| may(b.1).cmp(&may(a.1)).then(a.0.cmp(b.0)));
        let each: Vec<String> =
            colours.iter().take(6).map(|((f, w, h), of)| format!("format {f} {w}x{h} {} + {} + {}", mib(of[0]), mib(of[1]), mib(of[2]))).collect();
        let mut asked: Vec<_> = self.asked.iter().collect();
        asked.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(b.0)));
        let asked: Vec<String> = asked
            .iter()
            .take(8)
            .map(|((vertex, pixel, shape, corners), sum)| {
                let at = corners.map_or("corners not read".to_owned(), |v| format!("corners {:?}", v.map(|p| p.map(f32::from_bits))));
                format!("{vertex:016x} {pixel:016x} {shape:?} {at} {}", mib(**sum))
            })
            .collect();
        let colour = format!(
            "pass use, colour (5 s, {frames} frames; MiB (targets) a frame, passes as recorded): loaded {}: {}; the first three by format: {}; not known, the \
             most (vertex and pixel program): {}",
            mib(loaded),
            verdicts.join(", "),
            none_or(each, ", "),
            none_or(asked, "; "),
        );
        [depth, colour]
    }
}

fn none_or(list: Vec<String>, by: &str) -> String {
    if list.is_empty() { "none".to_owned() } else { list.join(by) }
}

/// A frame was presented: the lines, every 5 s.
pub(crate) fn presented() {
    if !on() {
        return;
    }
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let frames = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let (since, frames) = last.get_or_insert((now, 0));
        *frames += 1;
        if now.duration_since(*since) < Duration::from_secs(5) {
            return;
        }
        let frames = *frames;
        *last = Some((now, 0));
        frames
    };
    let totals = TOTALS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    for line in totals.text(frames) {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(compare: u64, write: u64) -> super::super::DepthArgs {
        super::super::DepthArgs { compare, write, ..Default::default() }
    }

    #[test]
    fn depth_is_used_by_a_test_or_a_write() {
        assert_eq!(DepthUse::of(false, &state(1, 1)), DepthUse::Unused);
        assert_eq!(DepthUse::of(true, &state(7, 0)), DepthUse::Unused);
        assert_eq!(DepthUse::of(true, &state(3, 0)), DepthUse::Tested);
        assert_eq!(DepthUse::of(true, &state(7, 1)), DepthUse::Written);
        let stencil = |front: [u64; 4], write_mask| super::super::DepthArgs { stencil: 1, front, back: [0, 0, 0, 7], write_mask, ..state(7, 0) };
        assert_eq!(DepthUse::of(true, &stencil([0, 0, 0, 7], 255)), DepthUse::Unused);
        assert_eq!(DepthUse::of(true, &stencil([0, 0, 0, 3], 255)), DepthUse::Tested);
        assert_eq!(DepthUse::of(true, &stencil([0, 0, 2, 7], 255)), DepthUse::Written);
        // (Replaces under a mask of nothing.)
        assert_eq!(DepthUse::of(true, &stencil([0, 0, 2, 7], 0)), DepthUse::Unused);
    }

    /// Two targets, the second's green never written, and a depth.
    #[test]
    fn the_channels_a_program_gives_are_in_its_signature() {
        let mut part = Vec::new();
        for v in [3u32, 8] {
            part.extend(v.to_le_bytes());
        }
        let names = 8 + 3 * 32;
        for (name, index, mask, never) in [(names, 0u32, 0xfu8, 0u8), (names, 1, 0x3, 0x2), (names + 10, 0, 1, 0)] {
            for v in [0, name, index, 0, 3, index] {
                part.extend(v.to_le_bytes());
            }
            part.extend([mask, never, 0, 0]);
            part.extend(0u32.to_le_bytes());
        }
        part.extend(b"SV_Target\0SV_Depth\0");
        assert_eq!(outputs_of(&part), Some([15, 8, 0, 0, 0, 0, 0, 0]));
        assert_eq!(outputs_of(&part[..40]), None);
    }

    #[test]
    fn a_shape_covers_the_target_with_its_corners() {
        use Shape::*;
        assert!(covers(Rectangle, &[[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0]]));
        assert!(!covers(Rectangle, &[[-1.0, 1.0], [0.5, 1.0], [-1.0, -1.0]]));
        // (Turned by an eighth: its box covers, it does not.)
        assert!(!covers(Rectangle, &[[-1.0, 0.0], [0.0, 1.0], [1.0, -1.0]]));
        assert!(covers(Triangle, &[[-1.0, -1.0], [3.0, -1.0], [-1.0, 3.0]]));
        assert!(covers(Triangle, &[[-1.0, 3.0], [3.0, -1.0], [-1.0, -1.0]]));
        assert!(!covers(Triangle, &[[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0]]));
        assert!(!covers(Triangle, &[[0.0; 2]; 3]));
        // In pixels, not in clip space: not known here.
        assert!(!covers(Rectangle, &[[0.0, 0.0], [1280.0, 0.0], [0.0, 720.0]]));
    }

    #[test]
    fn a_draw_of_one_shape() {
        let d = |topology, vertices, instances| Direct { topology, vertices, instances, first: 0, indexed: false }.shape();
        assert_eq!([d(17, 3, 1), d(4, 3, 1), d(5, 4, 1), d(4, 6, 1)], [Some(Shape::Rectangle), Some(Shape::Triangle), Some(Shape::Quad), Some(Shape::Quad)]);
        assert_eq!([d(17, 6, 1), d(4, 3, 2), d(1, 3, 1), d(4, 0, 1)], [None; 4]);
    }

    #[test]
    fn a_view_of_the_whole_target() {
        let view = [[0.0, 0.0, 64.0, 32.0, 0.0, 1.0]];
        assert!(whole((64, 32), &view, &[[0, 0, 64, 32]]));
        assert!(whole((64, 32), &view, &[[0, 0, 9999, 9999]]));
        assert!(!whole((64, 32), &view, &[[0, 1, 64, 32]]));
        assert!(!whole((64, 33), &view, &[[0, 0, 64, 64]]));
        assert!(!whole((64, 32), &view, &[]) && !whole((64, 32), &[], &[[0, 0, 64, 32]]));
    }

    fn first(kills: Option<bool>, corners: Option<Corners>) -> First {
        let uses = Uses { depth: DepthUse::Unused, passes: true, kills, writes: [15, 8, 0, 0, 0, 0, 0, 0], vertex: 0x11, pixel: 0x22 };
        First { uses, shape: Some(Shape::Rectangle), whole: true, fades: false, corners }
    }

    const FULL: Corners = [[-1.0, 1.0], [1.0, 1.0], [-1.0, -1.0]];

    #[test]
    fn a_load_is_for_nothing_only_behind_a_draw_that_leaves_nothing() {
        // RGBA8Unorm, R16Float.
        let (rgba, red) = (70, format::mtl::R16_FLOAT);
        let f = first(Some(false), Some(FULL));
        assert_eq!(f.verdict(0, rgba), Verdict::Covered);
        assert_eq!(f.verdict(1, rgba), Verdict::MixesOrPart);
        assert_eq!(f.verdict(1, red), Verdict::Covered);
        assert_eq!(f.verdict(2, red), Verdict::MixesOrPart);
        assert_eq!(first(Some(false), None).verdict(0, rgba), Verdict::CornersNotKnown);
        assert_eq!(first(None, Some(FULL)).verdict(0, rgba), Verdict::KillsNotKnown);
        assert_eq!(first(Some(true), Some(FULL)).verdict(0, rgba), Verdict::LeavesPixels);
        assert_eq!(First { fades: true, ..f }.verdict(0, rgba), Verdict::LeavesPixels);
        assert_eq!(First { uses: Uses { passes: false, ..f.uses }, ..f }.verdict(0, rgba), Verdict::LeavesPixels);
        assert_eq!(First { whole: false, ..f }.verdict(0, rgba), Verdict::Part);
        assert_eq!(First { shape: None, ..f }.verdict(0, rgba), Verdict::NotOneShape);
    }

    #[test]
    fn what_is_loaded_for_nothing_is_summed() {
        let target = |format, loads| Some(Target { format, samples: 1, loads });
        let pass = |depth: Option<Target>, stencil, depth_use, first| Pass {
            size: (1024, 1024),
            layers: 1,
            colours: [target(70, true), target(70, false), None, None, None, None, None, None],
            depth,
            stencil,
            first,
            depth_use,
        };
        let covered = Some(first(Some(false), Some(FULL)));
        let mut t = Totals::default();
        // Depth not used, with its stencil: 4 + 1 MiB; one cleared there; one tested alone; one that draws nothing.
        t.add(&pass(target(260, true), Some(true), DepthUse::Unused, covered));
        t.add(&pass(target(252, false), None, DepthUse::Unused, covered));
        t.add(&pass(target(252, true), None, DepthUse::Tested, Some(first(Some(false), None))));
        t.add(&pass(target(252, true), None, DepthUse::Unused, None));
        let [depth, colour] = t.text(1);
        assert_eq!(
            depth,
            "pass use, depth (5 s, 1 frames; MiB (passes) a frame, passes as recorded): loaded 9.0 (2.0), stored 13.0 (3.0); no draw uses it: \
             load 5.0 (1.0) and store 5.0 (1.0) for nothing, 4.0 (1.0) cleared there and stored; tested alone, the store 4.0 (1.0); \
             not used, the most: format 260 1024x1024 5.0 (1.0)"
        );
        assert!(colour.contains("loaded 12.0 (3.0): overwritten whole by the first draw 8.0 (2.0), the same if its corners reach (not known) 4.0 (1.0),"), "{colour}");
        assert!(colour.contains("by format: format 70 1024x1024 8.0 (2.0) + 4.0 (1.0) + 0.0 (0.0);"), "{colour}");
        assert!(colour.ends_with("0000000000000011 0000000000000022 Rectangle corners not read 4.0 (1.0)"), "{colour}");
        assert!(Totals::default().text(0)[0].ends_with("the most: none"));
    }
}
