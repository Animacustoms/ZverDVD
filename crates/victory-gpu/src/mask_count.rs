//! mac: `VICTORY_MASK_COUNT=1` (off by default), log only.
//!
//! Newer lists' method 0x470 `(u64)` is the title's per-draw sample mask:
//! 16 bits for each pixel of a 2x2 quad (pixel i = bits 16i..16i+15), full =
//! all ones; the title uses 25/50/75 % masks in complementary pairs for its
//! dithered level-of-detail crossfades (`notes/borrow-sweep.md`, "Method
//! 0x470 mask count"). The host ignores it today. With the switch on, each
//! list's current mask is tracked (full again at its creation and each
//! reset; the title's state flush sets it, and nothing says it carries over
//! from one list to the next), and each draw recorded is counted under it.
//! At each backend's frame line (every 5 s: the D3D12 host's or Metal's)
//! one line says, per presented frame: the
//! 0x470 calls and their values, the draws under each value, the draws under
//! non-full masks and the pipelines (pixel and vertex or mesh shader hashes)
//! with the most of those. Draws a list records before its first 0x470 are
//! counted as full and also on their own, in case the title's mask does carry
//! over. Nothing else changes; off, each hook is one cached load.
//!
//! Metal host alone: each pipeline first drawn under a non-full mask is named
//! once, with its depth and stencil state, and a second line says, when it
//! changes, which stencil bits any pipeline made so far tests, writes and
//! leaves alone, how many there are, and whether a program was given a view of
//! a stencil plane; and how many add or subtract up to a limit, which goes by
//! the whole value, bits left alone too. The first line counts the clears of a
//! stencil plane, which take every bit. Two bits nobody uses would do to draw the ten masks by the
//! stencil test, with the title's programs as they are.
//!
//! Draws are what the title records: direct, indexed and mesh draws, and an
//! indirect execution of a draw or mesh signature as one.

// Draws reach it from the Windows build's lists (the D3D12 host's and Metal's).
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use crate::object::This;

const NAME: &str = "VICTORY_MASK_COUNT";

/// The mask that keeps every sample.
pub(crate) const FULL: u64 = u64::MAX;

/// Pipelines named in a line.
const TOP: usize = 10;

/// Whether the switch is on, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(NAME);
        if on {
            tracing::info!(
                "{NAME}=1: list method 0x470 (the sample mask) and the draws under each mask are counted \
                 and logged at each frame line; nothing else changes"
            );
        }
        on
    })
}

/// A pipeline's (pixel, vertex or mesh) shader hashes, 0 for none.
pub(crate) type ShaderHashes = (u64, u64);

/// A list as the counter sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Track {
    /// The last 0x470 value since the list's start; `None` before its first.
    mask: Option<u64>,
    /// The bound pipeline's shader hashes, taken when it was bound (the
    /// title may release it while the list still records; the WinMac
    /// port's #77, GPL-3.0).
    shaders: ShaderHashes,
    /// It has drawn under a non-full mask since its start.
    drew: bool,
}

/// A pipeline's depth and stencil state, as Metal has it (`MTLCompareFunction`,
/// `MTLStencilOperation`: 0 keep).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stencil {
    /// The depth target has a stencil plane.
    pub(crate) plane: bool,
    /// The depth test is on and is written.
    pub(crate) depth_write: bool,
    pub(crate) depth_compare: u64,
    pub(crate) on: bool,
    /// Per face: stencil fail, depth fail and pass, and the compare.
    pub(crate) faces: [[u64; 4]; 2],
    pub(crate) read_mask: u8,
    pub(crate) write_mask: u8,
}

impl Stencil {
    /// The bits its test looks at: none where both faces always (7) or never
    /// (0) pass.
    fn tests(&self) -> u8 {
        if self.on && self.faces.iter().any(|f| !matches!(f[3], 0 | 7)) { self.read_mask } else { 0 }
    }

    /// Whether it adds or subtracts one up to a limit (`IncrementClamp` 3,
    /// `DecrementClamp` 4): that goes by all eight bits, whatever its masks.
    fn clamps(&self) -> bool {
        self.writes() != 0 && self.faces.iter().any(|f| f[..3].iter().any(|op| matches!(op, 3 | 4)))
    }

    /// The bits it may change: none where every operation keeps them.
    fn writes(&self) -> u8 {
        if self.on && self.faces.iter().any(|f| f[..3].iter().any(|&op| op != 0)) { self.write_mask } else { 0 }
    }
}

/// The stencil bits in use by all pipelines made so far.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct Bits {
    pipelines: u64,
    with_plane: u64,
    testing: u64,
    writing: u64,
    clamping: u64,
    tested: u8,
    written: u8,
    /// A view of a stencil plane was made for a program.
    viewed: bool,
}

impl Bits {
    fn made(&mut self, s: &Stencil) {
        self.pipelines += 1;
        self.with_plane += u64::from(s.plane);
        self.testing += u64::from(s.tests() != 0);
        self.writing += u64::from(s.writes() != 0);
        self.clamping += u64::from(s.clamps());
        self.tested |= s.tests();
        self.written |= s.writes();
    }

    fn line(&self) -> String {
        format!(
            "{NAME}: stencil: {} graphics pipelines so far, {} over a stencil plane, {} test it, {} write it, {} of them up to a limit; bits tested {:#04x}, \
             written {:#04x}, left alone {:#04x}; a program was given a view of a stencil plane: {}",
            self.pipelines,
            self.with_plane,
            self.testing,
            self.writing,
            self.clamping,
            self.tested,
            self.written,
            !(self.tested | self.written),
            self.viewed,
        )
    }
}

/// The counts since the last line.
#[derive(Default, Debug)]
struct Window {
    /// Per mask value: the 0x470 calls with it and the draws recorded under
    /// it (a list's draws before its first 0x470 under [`FULL`]).
    masks: HashMap<u64, [u64; 2]>,
    /// All draws recorded.
    draws: u64,
    /// Draws before their list's first 0x470.
    unset: u64,
    /// Draws under a non-full mask.
    masked: u64,
    /// Per (pixel, vertex or mesh) shader hash, 0 for none: draws under a
    /// non-full mask.
    pipelines: HashMap<(u64, u64), u64>,
    /// Clears of a stencil plane (Metal host alone), and those recorded after a
    /// draw under a non-full mask in the same list.
    clears: [u64; 2],
}

impl Window {
    fn call(&mut self, mask: u64) {
        self.masks.entry(mask).or_default()[0] += 1;
    }

    /// A draw under `mask` by a pipeline of `shaders`; only draws under a
    /// non-full mask are counted by pipeline.
    fn draw(&mut self, mask: Option<u64>, shaders: ShaderHashes) {
        self.draws += 1;
        if mask.is_none() {
            self.unset += 1;
        }
        let mask = mask.unwrap_or(FULL);
        self.masks.entry(mask).or_default()[1] += 1;
        if mask != FULL {
            self.masked += 1;
            *self.pipelines.entry(shaders).or_default() += 1;
        }
    }

    /// The line's text, with every count per frame over `frames` frames.
    fn line(&self, frames: f64) -> String {
        let frames = frames.max(1.0);
        let per = |n: u64| n as f64 / frames;
        let calls: u64 = self.masks.values().map(|[c, _]| c).sum();
        let called = self.masks.values().filter(|[c, _]| *c > 0).count();
        // Most calls first, then most draws, then by value: a stable order.
        let mut masks: Vec<(&u64, &[u64; 2])> = self.masks.iter().collect();
        masks.sort_unstable_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let masks = masks
            .iter()
            .map(|(m, [c, d])| format!("{m:#018x} {:.1} calls {:.1} draws", per(*c), per(*d)))
            .collect::<Vec<_>>()
            .join("; ");
        let mut pipelines: Vec<(&(u64, u64), &u64)> = self.pipelines.iter().collect();
        pipelines.sort_unstable_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let hash = |h: u64| {
            if h == 0 {
                "-".to_owned()
            } else {
                format!("{h:016x}")
            }
        };
        let top = pipelines
            .iter()
            .take(TOP)
            .map(|((ps, vs), n)| format!("{}/{} {:.1}", hash(*ps), hash(*vs), per(**n)))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{NAME}: 0x470 {:.1} calls/frame, {called} values ({masks}); {:.1} of {:.1} draws/frame \
             under non-full masks, {:.1} before their list's first 0x470; clears of a stencil plane \
             {:.1}/frame, {:.1} after such a draw in their list; {} pipelines, top PS/VS by \
             draws/frame under non-full masks: {top}",
            per(calls),
            per(self.masked),
            per(self.draws),
            per(self.unset),
            per(self.clears[0]),
            per(self.clears[1]),
            self.pipelines.len(),
        )
    }
}

#[derive(Default)]
struct Counter {
    lists: HashMap<usize, Track>,
    window: Window,
    /// The states of the pipelines made with these shaders (Metal host alone).
    states: HashMap<ShaderHashes, Vec<Stencil>>,
    /// Those drawn under a non-full mask so far.
    masked: HashSet<ShaderHashes>,
    bits: Bits,
    bits_said: Bits,
}

fn with(f: impl FnOnce(&mut Counter)) {
    static COUNTER: Mutex<Option<Counter>> = Mutex::new(None);
    let mut counter = COUNTER.lock().unwrap_or_else(|e| e.into_inner());
    f(counter.get_or_insert_with(Counter::default));
}

impl Counter {
    fn reset(&mut self, list: usize, shaders: ShaderHashes) {
        self.lists.insert(list, Track { shaders, ..Default::default() });
    }

    fn pipeline(&mut self, list: usize, shaders: ShaderHashes) {
        self.lists.entry(list).or_default().shaders = shaders;
    }

    fn mask(&mut self, list: usize, mask: u64) {
        self.lists.entry(list).or_default().mask = Some(mask);
        self.window.call(mask);
    }

    /// A draw into `list`; the line that names its pipeline where it is that
    /// one's first under a non-full mask.
    fn draw(&mut self, list: usize) -> Option<String> {
        let track = self.lists.get(&list).copied().unwrap_or_default();
        self.window.draw(track.mask, track.shaders);
        let mask = track.mask.filter(|&m| m != FULL)?;
        if let Some(t) = self.lists.get_mut(&list) {
            t.drew = true;
        }
        if !self.masked.insert(track.shaders) {
            return None;
        }
        let states = self.states.get(&track.shaders).map_or(&[][..], Vec::as_slice);
        let (ps, vs) = track.shaders;
        Some(format!("{NAME}: pipeline {} under a mask, first {mask:#018x}: {ps:016x}/{vs:016x}, its states {states:?}", self.masked.len()))
    }

    /// A clear of a stencil plane in `list`.
    fn stencil_cleared(&mut self, list: usize) {
        let after = self.lists.get(&list).is_some_and(|t| t.drew);
        self.window.clears[0] += 1;
        self.window.clears[1] += u64::from(after);
    }

    /// A graphics pipeline made of `shaders`.
    fn made(&mut self, shaders: ShaderHashes, state: Stencil) {
        self.bits.made(&state);
        let states = self.states.entry(shaders).or_default();
        if !states.contains(&state) {
            states.push(state);
        }
    }
}

/// A list created or reset with `pipeline`: its mask is full again.
pub(crate) fn reset(list: This, pipeline: This) {
    let shaders = shaders(pipeline);
    with(|c| c.reset(list as usize, shaders));
}

/// `SetPipelineState`.
pub(crate) fn pipeline(list: This, pipeline: This) {
    let shaders = shaders(pipeline);
    with(|c| c.pipeline(list as usize, shaders));
}

/// Method 0x470.
pub(crate) fn mask(list: This, mask: u64) {
    with(|c| c.mask(list as usize, mask));
}

/// A draw recorded into `list`.
pub(crate) fn draw(list: This) {
    let mut first = None;
    with(|c| first = c.draw(list as usize));
    if let Some(line) = first {
        tracing::info!("{line}");
    }
}

/// A graphics pipeline made on Metal of `shaders`, with this state.
pub(crate) fn made(shaders: ShaderHashes, state: Stencil) {
    with(|c| c.made(shaders, state));
}

/// A stencil plane is cleared in `list` (Metal).
pub(crate) fn stencil_cleared(list: This) {
    with(|c| c.stencil_cleared(list as usize));
}

/// A program is given a view of a texture's stencil plane.
pub(crate) fn stencil_viewed() {
    with(|c| c.bits.viewed = true);
}

/// A pipeline's (pixel, vertex or mesh) shader hashes, 0 for none.
pub(crate) fn shaders(pipeline: This) -> ShaderHashes {
    let hash = |stages: &[&str]| {
        stages
            .iter()
            .find_map(|stage| crate::pipeline::stage_hash(pipeline, stage))
            .unwrap_or(0)
    };
    (hash(&["pixel"]), hash(&["vertex", "mesh"]))
}

/// The window's draws, draws before their list's first 0x470, draws under
/// non-full masks, and 0x470 calls (tests).
#[cfg(test)]
pub(crate) fn counts() -> [u64; 4] {
    let mut out = [0; 4];
    with(|c| {
        let w = &c.window;
        out = [w.draws, w.unset, w.masked, w.masks.values().map(|m| m[0]).sum()];
    });
    out
}

/// At the frame line: logs the window's line over `frames` presented frames
/// and starts the next; nothing while the switch is off.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let mut window = Window::default();
    let mut bits = None;
    with(|c| {
        std::mem::swap(&mut c.window, &mut window);
        if c.bits != c.bits_said {
            c.bits_said = c.bits;
            bits = Some(c.bits);
        }
    });
    tracing::info!("{}", window.line(frames));
    if let Some(bits) = bits {
        tracing::info!("{}", bits.line());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: u64 = 0xffff_0000_0000_ffff;
    const QUARTER: u64 = 0xffff;

    #[test]
    fn draws_count_under_the_mask_set() {
        let mut w = Window::default();
        w.draw(None, (1, 2));
        w.call(HALF);
        w.draw(Some(HALF), (0xa, 0xb));
        w.draw(Some(HALF), (0xa, 0xb));
        w.draw(Some(QUARTER), (0xc, 0));
        w.call(FULL);
        w.draw(Some(FULL), (1, 2));
        assert!(!w.pipelines.contains_key(&(1, 2)), "full draws are not counted by pipeline");
        assert_eq!(w.draws, 5);
        assert_eq!(w.unset, 1);
        assert_eq!(w.masked, 3);
        assert_eq!(w.masks[&FULL], [1, 2]);
        assert_eq!(w.masks[&HALF], [1, 2]);
        assert_eq!(w.masks[&QUARTER], [0, 1]);
        assert_eq!(w.pipelines[&(0xa, 0xb)], 2);
        assert_eq!(w.pipelines[&(0xc, 0)], 1);
    }

    #[test]
    fn the_line_is_per_frame_and_ordered() {
        let mut w = Window::default();
        for _ in 0..4 {
            w.call(FULL);
        }
        w.call(HALF);
        w.call(HALF);
        for _ in 0..6 {
            w.draw(Some(HALF), (0xedc1cad8ffb79bc9, 0x58d926085fca4999));
        }
        w.draw(Some(HALF), (0x12, 0));
        w.draw(Some(FULL), (0, 0));
        w.clears = [2, 1];
        assert_eq!(
            w.line(2.0),
            "VICTORY_MASK_COUNT: 0x470 3.0 calls/frame, 2 values (0xffffffffffffffff 2.0 calls 0.5 draws; \
             0xffff00000000ffff 1.0 calls 3.5 draws); 3.5 of 4.0 draws/frame under non-full masks, 0.0 \
             before their list's first 0x470; clears of a stencil plane 1.0/frame, 0.5 after such a draw in their list; 2 pipelines, top PS/VS by draws/frame under non-full masks: \
             edc1cad8ffb79bc9/58d926085fca4999 3.0, 0000000000000012/- 0.5"
        );
    }

    #[test]
    fn at_most_ten_pipelines_and_ties_by_hash() {
        let mut w = Window::default();
        for ps in 1..=12u64 {
            w.draw(Some(HALF), (ps, 0));
        }
        w.draw(Some(HALF), (7, 0));
        let line = w.line(1.0);
        let top = line.split("masks: ").nth(1).unwrap();
        let named: Vec<&str> = top.split(", ").collect();
        assert_eq!(named.len(), TOP);
        assert_eq!(named[0], "0000000000000007/- 2.0");
        assert_eq!(named[1], "0000000000000001/- 1.0");
        assert!(line.contains("12 pipelines"));
    }

    #[test]
    fn an_empty_window_still_says_so() {
        assert_eq!(
            Window::default().line(0.0),
            "VICTORY_MASK_COUNT: 0x470 0.0 calls/frame, 0 values (); 0.0 of 0.0 draws/frame under \
             non-full masks, 0.0 before their list's first 0x470; clears of a stencil plane 0.0/frame, 0.0 after such a draw in their list; 0 pipelines, top PS/VS by draws/frame \
             under non-full masks: "
        );
    }

    #[test]
    fn a_pipeline_is_named_at_its_first_draw_under_a_mask() {
        let mut c = Counter::default();
        let s = Stencil { plane: true, on: true, faces: [[0, 0, 2, 7]; 2], read_mask: 0xff, write_mask: 0x0f, ..Default::default() };
        c.made((5, 6), s);
        c.made((5, 6), s);
        c.reset(0x1000, (5, 6));
        assert!(c.draw(0x1000).is_none(), "no mask");
        c.mask(0x1000, HALF);
        let line = c.draw(0x1000).expect("named");
        assert!(line.contains("pipeline 1 under a mask, first 0xffff00000000ffff: 0000000000000005/0000000000000006"), "{line}");
        assert_eq!(line.matches("write_mask: 15").count(), 1, "one state, though made twice: {line}");
        assert!(c.draw(0x1000).is_none(), "once");
        c.stencil_cleared(0x1000);
        c.stencil_cleared(0x2000);
        assert_eq!(c.window.clears, [2, 1], "one behind the draws under the mask");
        c.reset(0x1000, (5, 6));
        c.stencil_cleared(0x1000);
        assert_eq!(c.window.clears, [3, 1], "a list begun anew");
    }

    #[test]
    fn stencil_bits_count_where_they_are_used() {
        let mut b = Bits::default();
        let s = Stencil { plane: true, on: true, faces: [[0, 0, 0, 7]; 2], read_mask: 0xff, write_mask: 0xff, ..Default::default() };
        b.made(&s);
        assert_eq!((b.tested, b.written, b.testing, b.writing), (0, 0, 0, 0), "always passes and keeps");
        b.made(&Stencil { faces: [[0, 0, 2, 7]; 2], write_mask: 0x10, ..s });
        b.made(&Stencil { faces: [[0, 0, 0, 7], [0, 0, 0, 2]], read_mask: 0x03, ..s });
        b.made(&Stencil { on: false, faces: [[2, 2, 2, 2]; 2], ..s });
        assert_eq!((b.tested, b.written, b.testing, b.writing, b.pipelines), (0x03, 0x10, 1, 1, 4));
        assert!(b.line().contains("left alone 0xec"), "{}", b.line());
        assert_eq!(b.clamping, 0);
        b.made(&Stencil { faces: [[0, 0, 0, 7], [0, 4, 0, 7]], write_mask: 0x10, ..s });
        b.made(&Stencil { faces: [[0, 0, 3, 7]; 2], write_mask: 0, ..s });
        assert_eq!((b.clamping, b.written), (1, 0x10), "the second writes nothing");
        assert!(b.line().contains("2 write it, 1 of them up to a limit"), "{}", b.line());
    }

    #[test]
    fn masks_are_per_list_and_full_again_after_a_reset() {
        let mut c = Counter::default();
        let (a, b) = (0x1000, 0x2000);
        c.reset(a, (5, 0));
        c.reset(b, (6, 0));
        c.mask(a, HALF);
        c.draw(a);
        c.draw(b);
        c.pipeline(a, (7, 0));
        c.draw(a);
        assert_eq!(c.window.masked, 2, "only list a's draws are masked");
        assert_eq!(c.window.unset, 1, "list b has no 0x470 yet");
        assert_eq!(c.window.pipelines[&(5, 0)], 1);
        assert_eq!(c.window.pipelines[&(7, 0)], 1);
        c.reset(a, (8, 0));
        c.draw(a);
        assert_eq!(c.window.masked, 2, "a reset list is full again");
        assert_eq!(c.window.unset, 2);
        // A list never seen (made before the counter): full, its pipeline unknown.
        c.mask(0x3000, QUARTER);
        c.draw(0x3000);
        assert_eq!(c.window.pipelines[&(0, 0)], 1);
    }
}
