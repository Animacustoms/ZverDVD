//! mac (`VICTORY_RAIN_LAYER=1`, off by default): falling rain goes over the finished picture, not through the upscaler.
//! From WinMac f59aed94 (by 2vv22mchg6-star, GPL-3.0-or-later), fitted to this bridge.
//!
//! The title draws a raindrop or a splash in three steps into the scene at render size: its depth, then its refraction
//! (a shifted copy of what is behind it), then its own colour. A drop is somewhere else in every frame and has no motion
//! of its own, so MetalFX's temporal upscaler takes it for noise and averages it away.
//!
//! With this switch the title's draws of the refraction and the colour are not recorded into the scene. They are kept
//! until their render pass ends and drawn there, with the title's two programs and all their arguments, into a layer of
//! the pass's size ([`FORMAT`]) that starts clear: colour 0, alpha 1. Both programs give a colour to add and, for the
//! blending, how much of what is behind they let through. So with `one, source 1 colour` for the colour and `zero,
//! source 1 alpha` for the alpha the layer ends as what all drops of a pixel add and what they let through (the
//! programs are changed to have it in the alpha: `crate::rain_drops`). The drops' depth is drawn into the scene's as
//! before, and the layer is drawn with it and the same test.
//!
//! Behind each upscale stands a command (`K_RAIN_RESOLVE`, tools/macos/metal-bridge.sh) that puts the layer over the
//! output: `output * alpha + colour`, read between the layer's pixels and with the upscaler's jitter taken out. The title
//! makes splashes only in a rectangle before the camera, whose far side is a straight line across the road; once rain is
//! seen, so is that line, so splashes grow faint toward it (`VICTORY_RAIN_LAYER_EDGE`).
//!
//! WinMac decides while recording whether a frame's drops are the layer's first (it is cleared then) and whether there
//! are any to put over the picture. Here the bridge does, as it encodes, in the order the GPU runs the commands: lists
//! may be recorded side by side. A frame without drops has neither the pass nor the kernel.
//!
//! The scene must be upscaled at the size the drops are drawn at: where the last frames had no such upscale (a menu,
//! another view, an output the bridge's kernel cannot write) the title's draws stay as they are. So they do while either
//! of the two programs has no pipeline into the layer, and where the layer or the bridge's kernels cannot be made: a draw
//! leaves the scene only when all that shows it otherwise is there.
//!
//! - `VICTORY_RAIN_LAYER_EDGE=<metres>`: how far from the camera the title makes splashes (20); 0: they do not grow faint.
//! - `VICTORY_RAIN_LAYER_LOOK="<shine> <dark>"`: how much of what drops make brighter, and of what they make darker,
//!   counts (0 to 1 each; `1 1`).
//! - `VICTORY_RAIN_SPREAD=2|3|4`: a drop is drawn so often, at parts of a pixel (1).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::format::mtl;
use super::stream::{Attachment, RainResolve, Stream};
use super::{Handle, Object, RenderTargets, TextureArgs, blend_word};
use crate::pipeline::metal::Raster;

/// The pixel program that writes the drops' depth, before the refraction and the colour are drawn where the depth is equal.
const DEPTH_FIRST: &str = "64974027a11daa59";

/// The layer's format: the light the drops add is the scene's, before any tone mapping.
const FORMAT: u64 = mtl::RGBA16_FLOAT;

pub(crate) fn on() -> bool {
    crate::rain_drops::on()
}

/// The targets of a drops' pipeline into the layer, from the title's; `None` when it does not blend as said above.
pub(crate) fn targets(titles: &RenderTargets) -> Option<RenderTargets> {
    // The colour's half of the blend word and that it is on: one, MTLBlendFactorSource1Color, add.
    const COLOUR: u64 = (1 << 14) - 1;
    if titles.colors[1..].iter().any(|&c| c != 0) || (titles.blend[0] ^ blend_word(true, [1, 15, 0], [0, 0, 0], 0)) & COLOUR != 0 {
        return None;
    }
    let mut t = RenderTargets { colors: [0; 8], blend: [0; 8], ..*titles };
    t.colors[0] = FORMAT;
    t.blend[0] = blend_word(true, [1, 15, 0], [0, 17, 0], 15); // the alpha: zero, MTLBlendFactorSource1Alpha, add
    Some(t)
}

/// A draw of drops kept until its render pass ends.
pub(crate) struct Drops {
    /// The pipeline into the layer, and its depth-stencil state.
    pub(crate) pipeline: Handle,
    pub(crate) depth: Handle,
    pub(crate) raster: Raster,
    pub(crate) viewports: Vec<[f32; 6]>,
    pub(crate) stencil: u32,
    /// All the title's arguments and the draw.
    pub(crate) stream: Stream,
}

/// A render pass of the title's: its size, and its depth and stencil as they stand after it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Shape {
    pub(crate) size: [u32; 2],
    pub(crate) layers: u32,
    pub(crate) depth: Option<Attachment>,
    pub(crate) stencil: Option<Attachment>,
}

/// Where the title's draw of the drops is repeated, in render pixels from its place (without the draw itself): a streak
/// thinner than a pixel hits no pixel centre in places and breaks into dashes, the more the smaller the render size.
pub(crate) fn repeats() -> &'static [[f32; 2]] {
    static V: OnceLock<&'static [[f32; 2]]> = OnceLock::new();
    V.get_or_init(|| parts(std::env::var("VICTORY_RAIN_SPREAD").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1)))
}

fn parts(times: u32) -> &'static [[f32; 2]] {
    match times {
        2 => &[[0.5, 0.0]],
        3 => &[[0.33, 0.0], [0.67, 0.0]],
        4 => &[[0.5, 0.0], [0.0, 0.5], [0.5, 0.5]],
        _ => &[],
    }
}

/// Whether draws of these programs are repeated at [`repeats`] in the scene: the drops' depth. Their refraction and
/// colour, repeated alike in the layer, pass where the depth is equal, so a pixel gets them from the one draw that put its
/// depth there.
pub(crate) fn repeated<'a>(mut hashes: impl Iterator<Item = &'a str>) -> bool {
    on() && !repeats().is_empty() && hashes.any(|h| h == DEPTH_FIRST)
}

/// These viewports, moved.
pub(crate) fn moved(v: &[[f32; 6]], [x, y]: [f32; 2]) -> Vec<[f32; 6]> {
    v.iter().map(|v| [v[0] + x, v[1] + y, v[2], v[3], v[4], v[5]]).collect()
}

/// The size the last upscale took in, `width | height << 32` (0: none the layer can follow), and the presents since.
static INPUT: AtomicU64 = AtomicU64::new(0);
static AGE: AtomicU32 = AtomicU32::new(u32::MAX);

/// At a present.
pub(crate) fn presented() {
    AGE.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |a| Some(a.saturating_add(1))).ok();
}

/// Whether drops drawn at `viewports` in a render pass of `shape` go into the layer: both programs are drawn there, an
/// upscale of that view will put it over the picture, and it is made.
pub(crate) fn takes(viewports: &[[f32; 6]], shape: &Shape) -> bool {
    let input = INPUT.load(Ordering::Relaxed);
    input != 0
        && AGE.load(Ordering::Relaxed) <= 3
        && shape.layers == 1
        && of_the_view(viewports, shape.size, [input as u32, (input >> 32) as u32])
        && crate::rain_drops::both_drawn()
        && layer(shape.size).is_some()
}

/// Whether the viewport is the upscale's whole input, at the corner of targets at least that large.
fn of_the_view(viewports: &[[f32; 6]], size: [u32; 2], input: [u32; 2]) -> bool {
    size[0] >= input[0]
        && size[1] >= input[1]
        && viewports.first().is_some_and(|v| v[0].abs() < 0.01 && v[1].abs() < 0.01 && (v[2] - input[0] as f32).abs() < 0.5 && (v[3] - input[1] as f32).abs() < 0.5)
}

static LAYER: Mutex<Option<([u32; 2], Object)>> = Mutex::new(None);

/// The layer of a pass's size, made when first asked for ([`takes`]: before a draw leaves the scene).
fn layer(size: [u32; 2]) -> Option<Object> {
    let mut t = LAYER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((s, o)) = *t
        && s == size
    {
        return Some(o);
    }
    let made = super::metal()?.texture(TextureArgs {
        kind: 2, // MTLTextureType2D
        format: FORMAT,
        width: u64::from(size[0]),
        height: u64::from(size[1]),
        depth: 1,
        layers: 1,
        levels: 1,
        samples: 1,
        usage: 1 | 4, // shader read, render target
        storage: 2,   // private
        ..Default::default()
    });
    let Some(o) = made else {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::warn!(?size, "VICTORY_RAIN_LAYER: no texture for the layer: rain stays in the scene");
        }
        return None;
    };
    // An older one may still be in use by a command buffer in flight: it stays (sizes rarely change).
    *t = Some((size, o));
    Some(o)
}

/// Draws the drops of the render pass `of` that just ended into the layer, on the same stream.
pub(crate) fn draw(s: &mut Stream, drops: &[Drops], of: &Shape) {
    if drops.is_empty() {
        return;
    }
    let Some(layer) = layer(of.size) else { return };
    record(s, layer.handle, drops, of);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        tracing::info!(size = ?of.size, "VICTORY_RAIN_LAYER: the first drops are in the layer");
    }
}

/// [`draw`] into the texture `layer`.
pub(crate) fn record(s: &mut Stream, layer: Handle, drops: &[Drops], of: &Shape) {
    let [w, h] = of.size;
    // (Cleared where they are the layer's first since it was last put over a picture: the bridge knows, `pass_of_rain`.)
    let on = Attachment { texture: layer, load: 1, ..Default::default() };
    s.barrier();
    s.pass(&[(on, [0.0, 0.0, 0.0, 1.0])], of.depth.map(|d| (d, 0.0)), of.stencil.map(|d| (d, 0)), (w, h), 1, 1);
    s.pass_of_rain();
    for d in drops {
        s.render_pipeline(d.pipeline, d.depth);
        s.scissors(&[[0, 0, w, h]]);
        let r = d.raster;
        s.raster(r.cull, r.winding, r.fill, r.bias, r.clip);
        s.stencil_ref(d.stencil, d.stencil);
        s.viewports(&d.viewports);
        s.append(&d.stream);
        for &at in repeats() {
            s.viewports(&moved(&d.viewports, at));
            s.append(&d.stream);
        }
    }
    s.end_pass();
}

/// `VICTORY_RAIN_LAYER_EDGE`.
fn edge() -> f32 {
    static V: OnceLock<f32> = OnceLock::new();
    *V.get_or_init(|| std::env::var("VICTORY_RAIN_LAYER_EDGE").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(20.0))
}

/// `VICTORY_RAIN_LAYER_LOOK`. The title lights drops with the probes a few metres before the camera; a camera high in the
/// air has none there, and the splashes turn black.
fn look() -> [f32; 2] {
    static V: OnceLock<[f32; 2]> = OnceLock::new();
    *V.get_or_init(|| look_of(&std::env::var("VICTORY_RAIN_LAYER_LOOK").unwrap_or_default()))
}

fn look_of(text: &str) -> [f32; 2] {
    let mut w = text.split_whitespace().map(|v| v.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0)));
    [1.0; 2].map(|all| w.next().flatten().unwrap_or(all))
}

/// What an upscale made its output from: the sizes, its jitter (input pixels), and the scene depth as its resource id and
/// near plane (id 0: none a program can read, or not reversed).
#[derive(Clone, Copy)]
pub(crate) struct Upscale {
    pub(crate) input: [u32; 2],
    pub(crate) output: [u32; 2],
    pub(crate) jitter: [f32; 2],
    pub(crate) depth_resource_id: u64,
    pub(crate) near: f32,
}

/// Behind an upscale just recorded on `s` into `dst` of `format` (`readable`: a program may read and write it): this
/// frame's drops over it, if there are any when it is encoded.
pub(crate) fn over(s: &mut Stream, dst: Handle, format: u64, readable: bool, u: &Upscale) {
    if !on() {
        return;
    }
    // (The formats `rain_resolve` in the bridge writes; with another one, or without its kernels, the drops must stay in
    // the scene. The kernels are made at the first upscale, not at the first rain.)
    static KERNELS: OnceLock<bool> = OnceLock::new();
    let fits = readable
        && matches!(format, mtl::RGBA16_FLOAT | mtl::RGBA32_FLOAT | mtl::R32_UINT)
        && *KERNELS.get_or_init(|| super::metal().is_some_and(|m| m.rain_ready()));
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        if fits {
            tracing::info!(input = ?u.input, output = ?u.output, "VICTORY_RAIN_LAYER: the first upscale the layer can follow");
        } else {
            tracing::warn!(format, readable, kernels = ?KERNELS.get(), "VICTORY_RAIN_LAYER: the upscale's output cannot take the layer: rain stays in the scene");
        }
    }
    INPUT.store(if fits { u64::from(u.input[0]) | u64::from(u.input[1]) << 32 } else { 0 }, Ordering::Relaxed);
    AGE.store(0, Ordering::Relaxed);
    if !fits {
        return;
    }
    // (None before the first rain: nothing to put over the output.)
    let layer = LAYER.lock().unwrap_or_else(|e| e.into_inner()).map(|(_, o)| o.handle);
    if let Some(layer) = layer {
        resolve(s, layer, dst, u, edge(), look());
    }
}

/// The layer over `dst`.
pub(crate) fn resolve(s: &mut Stream, layer: Handle, dst: Handle, u: &Upscale, edge: f32, look: [f32; 2]) {
    let scale: [f32; 2] = std::array::from_fn(|k| u.input[k] as f32 / u.output[k].max(1) as f32);
    let edge = if u.depth_resource_id != 0 && u.near > 0.0 { edge } else { 0.0 };
    s.rain_resolve(&RainResolve { layer, dst, size: u.output, jitter: u.jitter, scale, near: u.near, edge, depth_resource_id: u.depth_resource_id, look });
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn only_the_upscaled_view_goes_into_the_layer() {
        let at = |x: f32, w: f32, h: f32| [[x, 0.0, w, h, 0.0, 1.0]];
        let input = [1120, 630];
        assert!(of_the_view(&at(0.0, 1120.0, 630.0), [1120, 630], input));
        assert!(of_the_view(&at(0.0, 1120.0, 630.0), [1280, 720], input), "in larger targets");
        assert!(!of_the_view(&at(0.0, 512.0, 512.0), [512, 512], input), "a mirror");
        assert!(!of_the_view(&at(40.0, 1120.0, 630.0), [1280, 720], input), "not at the corner");
        assert!(!of_the_view(&[], [1120, 630], input));
    }

    #[test]
    fn the_layers_blending_follows_the_titles() {
        let mut t = RenderTargets { depth: 7, topology: 3, ..Default::default() };
        t.colors[0] = mtl::RGBA32_FLOAT;
        t.blend[0] = blend_word(true, [1, 15, 0], [0, 1, 0], 7);
        let made = targets(&t).expect("the drops' blending");
        assert_eq!((made.colors[0], made.depth, made.topology), (FORMAT, 7, 3));
        assert_eq!(made.blend[0], blend_word(true, [1, 15, 0], [0, 17, 0], 15));
        t.blend[0] = blend_word(true, [1, 5, 0], [0, 1, 0], 7);
        assert!(targets(&t).is_none(), "another factor");
        t.blend[0] = blend_word(false, [1, 15, 0], [0, 1, 0], 7);
        assert!(targets(&t).is_none(), "off");
        (t.blend[0], t.colors[1]) = (blend_word(true, [1, 15, 0], [0, 1, 0], 7), 1);
        assert!(targets(&t).is_none(), "a second target");
    }

    #[test]
    fn the_looks_and_the_parts() {
        assert_eq!([look_of(""), look_of("0.5"), look_of("0.5 0.25"), look_of("2 -1"), look_of("x 0.5")], [[1.0, 1.0], [0.5, 1.0], [0.5, 0.25], [1.0, 0.0], [1.0, 0.5]]);
        assert_eq!([0, 1, 2, 3, 4, 5].map(|n| parts(n).len()), [0, 0, 1, 2, 3, 0]);
    }
}
