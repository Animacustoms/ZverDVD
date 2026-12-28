//! mac: `VICTORY_ASKED_COUNT=1` (off by default), log only, Metal's lists.
//!
//! Two things the title asks of a list that the host takes and does nothing
//! with: a shading rate coarser than a pixel (`RSSetShadingRate`, 0x3e0, or
//! 0x3f0 in newer lists; the vodka port counts its calls, `ee7f16fb`), and
//! visibility queries, all answered "visible" (`crate::queries` counts
//! those; how many there are is known). This says what is drawn under them:
//! the draws, their programs and the size of what they draw into, the passes
//! they are in, and for queries what kind of draws and how many a query has.
//!
//! What it does not see: a rate a vertex or mesh program gives by itself, or
//! an image of rates (its method, 0x400 in newer lists, is not ours: a call
//! of it is a "method not implemented" warning); whether the title looks at
//! a query's answer; time. The time of a pass is in the bridge's "gpu by
//! render pipeline" lines (`VICTORY_METAL_GPU_TIMES=1`), which name a pass
//! by its first pipeline, as the passes here are.
//!
//! A pass here is the draws between two `OMSetRenderTargets` of one list.
//! The bridge's can be more (a dispatch or a copy between draws ends one).
//! Draws are what the title records: a draw whose pipeline is not made yet
//! counts too, and an indirect execution is one, however many it runs.
//!
//! A list keeps its own counts, under the lock its recording has anyway, and
//! adds them to the shared ones once, at its Close. Off, a list has nothing
//! here: a draw tests one pointer.

// Draws reach it from the Windows build's lists (Metal's).
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::{Mutex, OnceLock};

pub(crate) use crate::mask_count::ShaderHashes;

const NAME: &str = "VICTORY_ASKED_COUNT";

/// Programs or passes named in a line.
const TOP: usize = 10;

/// The most vertices of a draw that can be a box around something.
const BOX: u64 = 36;

/// Whether the switch is on, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(NAME);
        if on {
            tracing::info!(
                "{NAME}=1: the draws under a coarse shading rate and inside visibility queries are counted and \
                 logged at each frame line; nothing else changes"
            );
        }
        on
    })
}

/// What a draw draws, as the title gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Draw {
    /// Vertices or indices, of all its instances.
    Vertices(u64),
    Mesh,
    Indirect,
}

/// Why a draw is counted by its program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Why {
    /// A `D3D12_SHADING_RATE` other than 0, one a pixel.
    Rate(u32),
    Query,
}

type Size = (u32, u32);

/// Counts by key: few keys, and the same one many times in a row.
#[derive(Debug)]
struct Counts<K, const N: usize>(Vec<(K, [u64; N])>);

impl<K, const N: usize> Default for Counts<K, N> {
    fn default() -> Self {
        Counts(Vec::new())
    }
}

impl<K: Copy + Ord, const N: usize> Counts<K, N> {
    fn add(&mut self, key: K, n: [u64; N]) {
        // (From the end: a run of draws is of the key added last.)
        let at = self.0.iter().rposition(|(k, _)| *k == key).unwrap_or_else(|| {
            self.0.push((key, [0; N]));
            self.0.len() - 1
        });
        for (sum, n) in self.0[at].1.iter_mut().zip(n) {
            *sum += n;
        }
    }

    fn append(&mut self, other: Self) {
        for (key, n) in other.0 {
            self.add(key, n);
        }
    }

    /// Those of `which`, most first, then by key.
    fn top(&self, which: impl Fn(&K) -> bool) -> Vec<(K, [u64; N])> {
        let mut top: Vec<_> = self.0.iter().filter(|(k, _)| which(k)).copied().collect();
        top.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top
    }
}

/// What lists add up.
#[derive(Default, Debug)]
struct Window {
    draws: u64,
    /// `RSSetShadingRate` calls by rate and its two combiners.
    calls: Counts<(u32, [u32; 2]), 1>,
    /// Draws by why, program (pixel, vertex or mesh) and target size.
    programs: Counts<(Why, ShaderHashes, Size), 1>,
    /// Passes with such draws by why (any rate is one), the pass's first
    /// program and target size: passes, their draws, those that count.
    passes: Counts<(bool, ShaderHashes, Size), 3>,
    /// Draws in queries: of up to [`BOX`] vertices, of more, mesh, indirect.
    kinds: [u64; 4],
    /// Queries ended by their draws: none, 1, 2 to 7, more.
    queries: [u64; 4],
    /// Queries begun in a list that did not end them, and ended unbegun.
    unpaired: u64,
}

impl Window {
    fn append(&mut self, other: Window) {
        self.draws += other.draws;
        self.calls.append(other.calls);
        self.programs.append(other.programs);
        self.passes.append(other.passes);
        for (sum, n) in self.kinds.iter_mut().zip(other.kinds) {
            *sum += n;
        }
        for (sum, n) in self.queries.iter_mut().zip(other.queries) {
            *sum += n;
        }
        self.unpaired += other.unpaired;
    }

    /// The lines' text, every count per frame over `frames` frames.
    fn lines(&self, frames: f64) -> Vec<String> {
        let frames = frames.max(1.0);
        let per = |n: u64| n as f64 / frames;
        let is_rate = |why: &Why| matches!(why, Why::Rate(_));
        let coarse: u64 = self.programs.0.iter().filter(|((why, ..), _)| is_rate(why)).map(|(_, [n])| n).sum();
        let calls = list(self.calls.top(|_| true), usize::MAX, |((rate, [a, b]), [n])| {
            let combined = if (*a, *b) == (0, 0) { String::new() } else { format!(" combiners {a},{b}") };
            format!("{}{combined} {:.2}", rate_name(*rate), per(*n))
        });
        let mut lines = vec![format!(
            "{NAME}: shading rate calls/frame: {calls}; {:.1} of {:.1} draws/frame under a coarse rate",
            per(coarse),
            per(self.draws)
        )];
        let programs = |lines: &mut Vec<String>, what: &str, which: &dyn Fn(&Why) -> bool| {
            let top = self.programs.top(|(why, ..)| which(why));
            if top.is_empty() {
                return;
            }
            let n = top.len();
            let named = list(top, TOP, |((why, shaders, size), [n])| {
                let rate = if let Why::Rate(rate) = why { format!("{} ", rate_name(*rate)) } else { String::new() };
                format!("{rate}{} {}x{} {:.2}", names(*shaders), size.0, size.1, per(*n))
            });
            lines.push(format!("{NAME}: {what}, {n} programs, top PS/VS, target, draws/frame: {named}"));
        };
        let passes = |lines: &mut Vec<String>, what: &str, rate: bool| {
            let top = self.passes.top(|(r, ..)| *r == rate);
            if top.is_empty() {
                return;
            }
            let all: u64 = top.iter().map(|(_, [passes, ..])| passes).sum();
            let named = list(top, TOP, |((_, first, size), [passes, draws, counted])| {
                format!("{} {}x{} {:.2} ({:.1} of {:.1})", names(*first), size.0, size.1, per(*passes), per(*counted), per(*draws))
            });
            lines.push(format!(
                "{NAME}: passes with draws {what} {:.2}/frame, by first PS/VS, target, passes/frame (those draws of all in them): {named}",
                per(all)
            ));
        };
        programs(&mut lines, "under a coarse rate", &is_rate);
        passes(&mut lines, "under a coarse rate", true);
        if self.queries != [0; 4] || self.kinds != [0; 4] || self.unpaired != 0 {
            let [boxes, larger, mesh, indirect] = self.kinds.map(per);
            let [none, one, few, many] = self.queries.map(per);
            lines.push(format!(
                "{NAME}: in visibility queries, draws/frame: {boxes:.1} of up to {BOX} vertices, {larger:.1} of more, \
                 {mesh:.1} mesh, {indirect:.1} indirect; queries/frame by draws: none {none:.1}, one {one:.1}, 2-7 {few:.1}, \
                 8+ {many:.1}; unpaired {:.1}",
                per(self.unpaired)
            ));
        }
        programs(&mut lines, "in visibility queries", &|why| *why == Why::Query);
        passes(&mut lines, "in visibility queries", false);
        lines
    }
}

/// The first `most` of `items` as `text` says them, and how many are left.
fn list<T>(items: Vec<T>, most: usize, text: impl Fn(&T) -> String) -> String {
    if items.is_empty() {
        return "none".to_owned();
    }
    let mut said: Vec<String> = items.iter().take(most).map(text).collect();
    if items.len() > most {
        said.push(format!("{} more", items.len() - most));
    }
    said.join(", ")
}

/// `D3D12_SHADING_RATE`: the logarithms of a sample's width and height in
/// pixels, two bits each.
fn rate_name(rate: u32) -> String {
    match rate {
        0..=15 => format!("{}x{}", 1 << (rate >> 2), 1 << (rate & 3)),
        other => format!("{other:#x}"),
    }
}

fn names((pixel, vertex): ShaderHashes) -> String {
    let name = |hash: u64| if hash == 0 { "-".to_owned() } else { format!("{hash:016x}") };
    format!("{}/{}", name(pixel), name(vertex))
}

/// The pass a list is in.
#[derive(Default, Debug)]
struct Pass {
    first: Option<ShaderHashes>,
    size: Option<Size>,
    draws: u64,
    /// Its draws under a coarse rate, and in a query.
    counted: [u64; 2],
}

/// A list's own counts and state, from its Reset to its Close.
#[derive(Default, Debug)]
pub(crate) struct List {
    /// The rate set last; a list begins with one a pixel.
    rate: u32,
    /// Queries begun and not ended: heap and index, and their draws yet.
    open: Vec<((usize, u32), u64)>,
    pass: Pass,
    /// The pipeline drawn with last and its programs. (Only a pipeline let
    /// go and another made at its address inside one list would be misnamed.)
    last: Option<(usize, ShaderHashes)>,
    counts: Window,
}

/// What a new or reset list has: nothing without the switch.
pub(crate) fn new_list() -> Option<Box<List>> {
    on().then(Box::default)
}

impl List {
    /// `RSSetShadingRate(rate, combiners)`; no combiners are two that keep it.
    pub(crate) fn rate(&mut self, rate: u32, combiners: Option<[u32; 2]>) {
        self.rate = rate;
        self.counts.calls.add((rate, combiners.unwrap_or_default()), [1]);
    }

    /// `BeginQuery` of a visibility query.
    pub(crate) fn begin(&mut self, heap: usize, index: u32) {
        self.open.push(((heap, index), 0));
    }

    /// `EndQuery` of a visibility query.
    pub(crate) fn end(&mut self, heap: usize, index: u32) {
        let Some(at) = self.open.iter().rposition(|(query, _)| *query == (heap, index)) else {
            self.counts.unpaired += 1;
            return;
        };
        let draws = self.open.swap_remove(at).1;
        let bucket = match draws {
            0 => 0,
            1 => 1,
            2..=7 => 2,
            _ => 3,
        };
        self.counts.queries[bucket] += 1;
    }

    /// `OMSetRenderTargets`: what is drawn next is another pass.
    pub(crate) fn targets(&mut self) {
        let pass = std::mem::take(&mut self.pass);
        for (counted, rate) in pass.counted.into_iter().zip([true, false]) {
            if counted > 0 {
                let key = (rate, pass.first.unwrap_or_default(), pass.size.unwrap_or_default());
                self.counts.passes.add(key, [1, pass.draws, counted]);
            }
        }
    }

    /// A draw with the pipeline at `pipeline`, whose programs `shaders`
    /// says, into targets of the size `size` says (asked at a pass's first
    /// draw that counts).
    pub(crate) fn draw(&mut self, pipeline: usize, draw: Draw, shaders: impl FnOnce() -> ShaderHashes, size: impl FnOnce() -> Size) {
        self.counts.draws += 1;
        self.pass.draws += 1;
        let (rate, query) = (self.rate != 0, !self.open.is_empty());
        if !rate && !query && self.pass.first.is_some() {
            return;
        }
        let shaders = match self.last {
            Some((last, shaders)) if last == pipeline => shaders,
            _ => shaders(),
        };
        self.last = Some((pipeline, shaders));
        self.pass.first.get_or_insert(shaders);
        if !rate && !query {
            return;
        }
        let size = *self.pass.size.get_or_insert_with(size);
        if rate {
            self.pass.counted[0] += 1;
            self.counts.programs.add((Why::Rate(self.rate), shaders, size), [1]);
        }
        if query {
            self.pass.counted[1] += 1;
            self.counts.programs.add((Why::Query, shaders, size), [1]);
            let kind = match draw {
                Draw::Vertices(n) if n <= BOX => 0,
                Draw::Vertices(_) => 1,
                Draw::Mesh => 2,
                Draw::Indirect => 3,
            };
            self.counts.kinds[kind] += 1;
            for (_, draws) in &mut self.open {
                *draws += 1;
            }
        }
    }

    /// The list's end: its counts, and the list is as one just reset.
    fn finish(&mut self) -> Window {
        self.targets();
        let mut list = std::mem::take(self);
        list.counts.unpaired += list.open.len() as u64;
        list.counts
    }

    /// `Close`: the list's counts go to the shared ones.
    pub(crate) fn close(&mut self) {
        let counts = self.finish();
        with(|window| window.append(counts));
    }
}

fn with<R>(f: impl FnOnce(&mut Window) -> R) -> R {
    static WINDOW: Mutex<Option<Window>> = Mutex::new(None);
    f(WINDOW.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Window::default))
}

/// At the frame line: logs what the lists closed since the last one say, over
/// `frames` presented frames; nothing while the switch is off.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    for line in with(std::mem::take).lines(frames) {
        tracing::info!("{line}");
    }
}

/// Of the closed lists: all draws, those under a coarse rate, those in a
/// query, and the queries ended (tests).
#[cfg(all(test, windows))]
pub(crate) fn counts() -> [u64; 4] {
    with(|w| {
        let by = |rate: bool| w.programs.0.iter().filter(|((why, ..), _)| matches!(why, Why::Rate(_)) == rate).map(|(_, [n])| n).sum::<u64>();
        [w.draws, by(true), by(false), w.queries.iter().sum()]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: ShaderHashes = (0xaa, 0xbb);
    const Q: ShaderHashes = (0xcc, 0);

    fn draw(list: &mut List, shaders: ShaderHashes, what: Draw) {
        list.draw(shaders.0 as usize, what, || shaders, || (640, 360));
    }

    #[test]
    fn rates_are_named_as_d3d12_has_them() {
        let names = [0, 1, 4, 5, 6, 9, 10].map(rate_name);
        assert_eq!(names, ["1x1", "1x2", "2x1", "2x2", "2x4", "4x2", "4x4"]);
        assert_eq!(rate_name(0x20), "0x20");
    }

    #[test]
    fn a_draw_counts_under_the_rate_set_last_and_a_reset_list_has_none() {
        let mut list = List::default();
        draw(&mut list, P, Draw::Mesh);
        list.rate(5, None);
        draw(&mut list, Q, Draw::Mesh);
        draw(&mut list, Q, Draw::Indirect);
        list.rate(0, Some([0, 0]));
        draw(&mut list, Q, Draw::Mesh);
        list.rate(5, None);
        let w = list.finish();
        assert_eq!(w.draws, 4);
        assert_eq!(w.programs.0, [((Why::Rate(5), Q, (640, 360)), [2])]);
        assert_eq!(w.calls.0, [((5, [0, 0]), [2]), ((0, [0, 0]), [1])]);
        assert_eq!(w.passes.0, [((true, P, (640, 360)), [1, 4, 2])], "a pass is named by its first draw");
        draw(&mut list, Q, Draw::Mesh);
        assert!(list.finish().programs.0.is_empty(), "the rate is not kept past the list's end");
    }

    #[test]
    fn passes_end_where_targets_are_set() {
        let mut list = List::default();
        list.rate(4, None);
        draw(&mut list, P, Draw::Mesh);
        list.targets();
        list.rate(0, None);
        draw(&mut list, P, Draw::Mesh);
        list.targets();
        list.rate(4, None);
        draw(&mut list, P, Draw::Mesh);
        draw(&mut list, P, Draw::Mesh);
        assert_eq!(list.finish().passes.0, [((true, P, (640, 360)), [2, 3, 3])], "the pass at one a pixel is not one of them");
    }

    #[test]
    fn a_query_has_its_draws_and_their_kinds() {
        let mut list = List::default();
        draw(&mut list, P, Draw::Vertices(36));
        list.begin(1, 7);
        draw(&mut list, Q, Draw::Vertices(36));
        list.end(1, 7);
        list.begin(1, 8);
        list.end(1, 8);
        list.begin(1, 9);
        draw(&mut list, P, Draw::Vertices(37));
        draw(&mut list, P, Draw::Mesh);
        list.begin(2, 9); // of another heap, inside the one of the first
        draw(&mut list, P, Draw::Indirect);
        list.end(1, 9);
        list.end(1, 9); // ended already
        let w = list.finish();
        assert_eq!(w.kinds, [1, 1, 1, 1]);
        assert_eq!(w.queries, [1, 1, 1, 0]);
        assert_eq!(w.unpaired, 2, "one ended twice, one never");
        assert_eq!(w.programs.0, [((Why::Query, Q, (640, 360)), [1]), ((Why::Query, P, (640, 360)), [3])]);
        assert_eq!(w.passes.0, [((false, P, (640, 360)), [1, 5, 4])]);
    }

    #[test]
    fn programs_are_asked_for_only_where_they_are_needed() {
        let mut list = List::default();
        draw(&mut list, P, Draw::Mesh);
        list.draw(9, Draw::Mesh, || panic!("neither first nor counted"), || panic!("not counted"));
        list.rate(5, None);
        draw(&mut list, Q, Draw::Mesh);
        list.draw(Q.0 as usize, Draw::Mesh, || panic!("the pipeline is the last one"), || panic!("the pass has its size"));
        assert_eq!(list.finish().programs.0[0].1, [2]);
    }

    #[test]
    fn the_lines_are_per_frame() {
        let mut w = Window::default();
        for _ in 0..2 {
            let mut list = List::default();
            list.rate(5, Some([0, 3]));
            draw(&mut list, P, Draw::Mesh);
            list.rate(0, None);
            list.targets();
            list.begin(1, 1);
            draw(&mut list, Q, Draw::Vertices(3));
            list.end(1, 1);
            w.append(list.finish());
        }
        assert_eq!(
            w.lines(4.0),
            [
                "VICTORY_ASKED_COUNT: shading rate calls/frame: 1x1 0.50, 2x2 combiners 0,3 0.50; 0.5 of 1.0 draws/frame under a coarse rate",
                "VICTORY_ASKED_COUNT: under a coarse rate, 1 programs, top PS/VS, target, draws/frame: 2x2 00000000000000aa/00000000000000bb 640x360 0.50",
                "VICTORY_ASKED_COUNT: passes with draws under a coarse rate 0.50/frame, by first PS/VS, target, passes/frame (those draws of all in them): \
                 00000000000000aa/00000000000000bb 640x360 0.50 (0.5 of 0.5)",
                "VICTORY_ASKED_COUNT: in visibility queries, draws/frame: 0.5 of up to 36 vertices, 0.0 of more, 0.0 mesh, 0.0 indirect; \
                 queries/frame by draws: none 0.0, one 0.5, 2-7 0.0, 8+ 0.0; unpaired 0.0",
                "VICTORY_ASKED_COUNT: in visibility queries, 1 programs, top PS/VS, target, draws/frame: 00000000000000cc/- 640x360 0.50",
                "VICTORY_ASKED_COUNT: passes with draws in visibility queries 0.50/frame, by first PS/VS, target, passes/frame (those draws of all in them): \
                 00000000000000cc/- 640x360 0.50 (0.5 of 0.5)",
            ]
        );
        assert_eq!(
            Window::default().lines(0.0),
            ["VICTORY_ASKED_COUNT: shading rate calls/frame: none; 0.0 of 0.0 draws/frame under a coarse rate"],
            "that it is never asked is said too"
        );
    }

    #[test]
    fn at_most_ten_are_named() {
        let mut list = List::default();
        list.rate(5, None);
        for ps in 1..=12 {
            draw(&mut list, (ps, 0), Draw::Mesh);
        }
        let lines = list.finish().lines(1.0);
        assert!(lines[1].contains("12 programs") && lines[1].ends_with(", 2 more"), "{}", lines[1]);
    }
}
