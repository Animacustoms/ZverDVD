//! mac (`VICTORY_METAL_GEOMETRY_WAIT`, off by default): a pass whose vertices
//! may read what the pixels before it wrote waits for them.
//!
//! With `VICTORY_METAL_RR_FRAG_WAIT=2` or `3` a render pass right after another
//! waits for that one's pixels before its fragment stage alone, so that its
//! geometry overlaps their shading. Where its vertex or mesh programs read what
//! those pixels wrote, a target or an unordered view, they read too early: in a
//! probe of two draws (M1 Max, 26 December 2026) 72.6 % of a million words. Not
//! known is whether the title has such a pair at all. It says so itself where it
//! has: with a barrier whose side before is a write of a pass and whose side
//! after is a read by geometry ([`says`]).
//!
//! - `count`: such barriers are marked in their word ([`Stream::BARRIER_GEOMETRY_NAMED_BIT`],
//!   [`Stream::BARRIER_GEOMETRY_WITHIN_BIT`]), the bridge counts the passes behind them
//!   whose geometry did not wait, and a line every 5 s says what the title named,
//!   the pixel program before and the vertex programs after. Every pass waits as without it.
//! - `1`: a pass behind a barrier that names the vertices waits with all its
//!   stages, and so does what the bridge runs of its geometry as compute (the
//!   mesh pull, the pass prep); the passes after it wait for its vertices.
//! - `all`: also behind one that has them within a wider side: every draw's
//!   work, all shading, all but pixels, everything. Many a target goes to "all
//!   shading" though pixels alone read it, so this gives back most of what the
//!   overlap won: for a comparison of the picture.
//!
//! Every mode has a line more for the two programs of [`WATCHED`], whatever
//! their pairs' counts are: the first line has room for the most frequent alone.
//!
//! The groups of a call are read for this alone; the barrier recorded stays the
//! one for everything it always was, and nothing is ever left out for it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use crate::barrier_classes::Raw;

/// What is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
pub(crate) enum Mode {
    Off,
    Count,
    Named,
    All,
}

fn mode_of(value: Option<&str>) -> Result<Mode, String> {
    // (Word for word, as the bridge reads it.)
    match value {
        None | Some("" | "0") => Ok(Mode::Off),
        Some("count") => Ok(Mode::Count),
        Some("1") => Ok(Mode::Named),
        Some("all") => Ok(Mode::All),
        Some(other) => Err(other.to_owned()),
    }
}

/// Whether the barriers are marked (every mode but off).
pub(crate) fn on() -> bool {
    mode() != Mode::Off
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match mode_of(std::env::var("VICTORY_METAL_GEOMETRY_WAIT").ok().as_deref()) {
        Ok(Mode::Off) => Mode::Off,
        Ok(mode) => {
            tracing::info!(
                "VICTORY_METAL_GEOMETRY_WAIT: barriers from a pass's writes to its geometry's reads are {}",
                match mode {
                    Mode::Named => "waited for where the title names the vertices",
                    Mode::All => "waited for, wherever the vertices are within the side after",
                    _ => "counted (every pass waits as without it)",
                }
            );
            mode
        }
        Err(other) => {
            tracing::warn!("VICTORY_METAL_GEOMETRY_WAIT={other}: unknown (count, 1, all): off");
            Mode::Off
        }
    })
}

/// What a barrier says of the geometry after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Says {
    /// Nothing written by a pass is read by geometry after it.
    #[default]
    Nothing,
    /// The vertices are within its side after.
    Within,
    /// They are named there.
    Named,
}

/// What the record `r` says. One not told (a group of a kind not known, no
/// sync on a side) says nothing: this only ever adds waits.
pub(crate) fn says(r: &Raw) -> Says {
    // `D3D12_BARRIER_SYNC`. Before: all, draw, pixel shading, depth stencil, render target, all shading.
    const PASS: u32 = 0x1 | 0x2 | 0x10 | 0x20 | 0x40 | 0x1000;
    // After: index input, vertex shading; all, draw, all shading, all but pixel shading, indirect arguments
    // (the bridge's own prep reads those ahead of the geometry).
    const NAMED: u32 = 0x4 | 0x8;
    const WITHIN: u32 = 0x1 | 0x2 | 0x1000 | 0x2000 | 0x800;
    // `D3D12_BARRIER_ACCESS`; 0 is common access, anything's. A pass writes targets, depth, unordered views; geometry
    // reads vertices, constants, indices, unordered views, shader resources, indirect arguments.
    const WRITES: u32 = 0x8 | 0x10 | 0x20;
    const READS: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x80 | 0x200;
    let (written, read) = (r.accesses.0 == 0 || r.accesses.0 & WRITES != 0, r.accesses.1 == 0 || r.accesses.1 & READS != 0);
    if !r.told || r.syncs.0 & PASS == 0 || !written || !read {
        return Says::Nothing;
    }
    match r.syncs.1 {
        s if s & NAMED != 0 => Says::Named,
        s if s & WITHIN != 0 => Says::Within,
        _ => Says::Nothing,
    }
}

/// Of a barrier of the older kind, by the states before and after.
pub(crate) fn says_states(before: u32, after: u32) -> Says {
    // Render target, unordered access, depth write; vertex and constant buffer, index buffer; all but pixel shaders,
    // indirect arguments, unordered access.
    if before & (0x4 | 0x8 | 0x10) == 0 {
        Says::Nothing
    } else if after & (0x1 | 0x2) != 0 {
        Says::Named
    } else if after & (0x40 | 0x200 | 0x8) != 0 {
        Says::Within
    } else {
        Says::Nothing
    }
}

/// The two sides of a record as they are shown: the syncs, the accesses.
type Sides = ((u32, u32), (u32, u32));
/// What lies between the pass before and the pass after, in the list.
/// Compute work or a copy there orders the two in any case (it waits for all
/// before it, and geometry waits for it); only a pass right behind the other
/// reads too early.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Between {
    /// Barriers alone (and what the bridge itself puts there).
    Barriers,
    /// No pass before it in what the list has recorded since its last cut.
    #[default]
    Unknown,
    /// Work of the title's or of ours.
    Work,
}
/// A pair of passes: what the title said, what lies between, the sides, the
/// last pixel program before the barrier, and a vertex program of the pass
/// after it.
type Pair = (Says, Between, Sides, String, String);

/// What a list recorded last of this.
#[derive(Default)]
pub(crate) struct Seen {
    /// The last program of the last draw's pipeline (a pipeline without a pixel program has its vertex program there).
    last: String,
    /// The same as it was before the pass that is open.
    before: String,
    /// The barriers since the last pass: at most [`MOST`] different ones.
    between: Vec<(Says, Sides)>,
    /// Those before the pass that is open, and what else lies there.
    open: Vec<(Says, Sides)>,
    open_behind: Between,
}

const MOST: usize = 4;

/// The vertex programs with a line of their own: the glow of a lamp
/// (`VS_corona`) and what an eye gives back of one
/// (`VS_corona_eye_retroreflection`), which read the depth for how much of the
/// lamp is seen.
const WATCHED: [&str; 2] = ["9453de2c1f865e27", "cc6fad3e96a90a14"];

/// What was seen of one of them.
#[derive(Default)]
struct Watched {
    /// How often a pass went over to a pipeline of it (its draws in a row are one).
    taken: u64,
    /// Of these, in passes with no such barrier since the pass before, by what lay between.
    unnamed: [u64; 3],
    /// The others, in all their pairs (one is in as many as its pass has kinds of barriers).
    pairs: HashMap<Pair, u64>,
}

static WATCH: Mutex<Option<[Watched; WATCHED.len()]>> = Mutex::new(None);

impl Seen {
    /// The title's barrier with these records; what is the most it says.
    pub(crate) fn barrier(&mut self, records: &[Raw]) -> Says {
        let mut most = Says::Nothing;
        for r in records {
            let one = says(r);
            if one == Says::Nothing {
                continue;
            }
            most = most.max(one);
            // (With `1` only what is waited for is written down: this runs beside the title's recording.)
            if one == Says::Within && mode() == Mode::Named {
                continue;
            }
            let of = (one, (r.syncs, r.accesses));
            if self.between.len() < MOST && !self.between.contains(&of) {
                self.between.push(of);
            }
        }
        BARRIERS[most as usize].fetch_add(1, Relaxed);
        most
    }

    /// A pass begins; `between` as `Stream::between_passes` has it.
    pub(crate) fn pass(&mut self, between: Option<bool>) {
        self.open_behind = match between {
            Some(true) => Between::Barriers,
            Some(false) => Between::Work,
            None => Between::Unknown,
        };
        self.open = std::mem::take(&mut self.between);
        if !self.open.is_empty() {
            self.before.clone_from(&self.last);
        }
    }

    /// A draw of the open pass runs other programs: the geometry's, whether it
    /// reads anything but its own indices and root constants, and the last one.
    pub(crate) fn drawn(&mut self, geometry: &str, reads: bool, last: &str) {
        if let Some(i) = WATCHED.iter().position(|w| *w == geometry) {
            let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
            self.watched(&mut watch.get_or_insert_with(Default::default)[i], geometry);
        }
        if reads && !self.open.is_empty() {
            let mut pairs = PAIRS.lock().unwrap_or_else(|e| e.into_inner());
            let pairs = pairs.get_or_insert_with(HashMap::new);
            for &(says, sides) in &self.open {
                let pair = (says, self.open_behind, sides, self.before.clone(), geometry.to_owned());
                if pairs.len() < 4096 || pairs.contains_key(&pair) {
                    *pairs.entry(pair).or_insert(0) += 1;
                }
            }
        }
        if self.last != last {
            self.last.clear();
            self.last.push_str(last);
        }
    }
}

impl Seen {
    /// [`Seen::drawn`] for one of [`WATCHED`], whatever it reads.
    fn watched(&self, of: &mut Watched, geometry: &str) {
        of.taken += 1;
        if self.open.is_empty() {
            of.unnamed[self.open_behind as usize] += 1;
        }
        for &(says, sides) in &self.open {
            *of.pairs.entry((says, self.open_behind, sides, self.before.clone(), geometry.to_owned())).or_insert(0) += 1;
        }
    }
}

/// The title's calls: those that say nothing, have the vertices within, name them.
static BARRIERS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static PAIRS: Mutex<Option<HashMap<Pair, u64>>> = Mutex::new(None);

/// A frame was presented: the line, every 5 s.
pub(crate) fn presented() {
    if !on() {
        return;
    }
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if now.duration_since(*last.get_or_insert(now)) < Duration::from_secs(5) {
            return;
        }
        *last = Some(now);
    }
    let [nothing, within, named] = BARRIERS.each_ref().map(|n| n.swap(0, Relaxed));
    let pairs = PAIRS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    tracing::info!(
        "geometry wait (5 s; VICTORY_METAL_GEOMETRY_WAIT): the title's barriers from a pass's writes to geometry's reads: naming the \
         vertices {named}, with them within a wider side {within}, others {nothing}; pairs whose vertices read (the bridge's line says how \
         many did not wait): {}",
        shown(pairs)
    );
    let watch = WATCH.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    tracing::info!("geometry wait, the lamps' glow (5 s): {}", shown_watched(watch));
}

/// Each of [`WATCHED`] with all its pairs, in the order of [`shown`].
fn shown_watched(watch: [Watched; WATCHED.len()]) -> String {
    let each = WATCHED.iter().zip(watch).map(|(name, of)| {
        if of.taken == 0 {
            return format!("{name} not drawn");
        }
        let [barriers, unknown, work] = of.unnamed;
        let mut pairs: Vec<(Pair, u64)> = of.pairs.into_iter().collect();
        sort(&mut pairs);
        let pairs: Vec<String> = pairs.iter().map(|(pair, n)| one(pair, *n)).collect();
        format!(
            "{name} taken {} times; without such a barrier {} (right after a pass {barriers}, list or piece begins {unknown}, work between {work}); pairs: {}",
            of.taken,
            barriers + unknown + work,
            if pairs.is_empty() { "none".to_owned() } else { pairs.join("; ") }
        )
    });
    each.collect::<Vec<_>>().join(" | ")
}

/// Those with nothing but barriers between first, of them those that name the
/// vertices, then by count.
fn sort(pairs: &mut [(Pair, u64)]) {
    pairs.sort_by(|(a, m), (b, n)| a.1.cmp(&b.1).then(b.0.cmp(&a.0)).then(n.cmp(m)).then_with(|| a.cmp(b)));
}

/// A pair as the lines have it.
fn one((says, between, (syncs, accesses), before, geometry): &Pair, n: u64) -> String {
    format!(
        "{} {} {n}x sync {:#x}>{:#x} access {:#x}>{:#x} {} -> {geometry}",
        match between {
            Between::Barriers => "barriers alone:",
            Between::Unknown => "list or piece begins:",
            Between::Work => "work between:",
        },
        if *says == Says::Named { "named" } else { "within" },
        syncs.0,
        syncs.1,
        accesses.0,
        accesses.1,
        if before.is_empty() { "(another list)" } else { before.as_str() },
    )
}

/// The pairs in the order of [`sort`]: at most 24.
fn shown(pairs: HashMap<Pair, u64>) -> String {
    let all = pairs.len();
    let alone: u64 = pairs.iter().filter(|(p, _)| p.1 == Between::Barriers).map(|(_, n)| n).sum();
    let mut pairs: Vec<(Pair, u64)> = pairs.into_iter().collect();
    sort(&mut pairs);
    let text = pairs.iter().take(24).map(|(pair, n)| one(pair, *n)).collect::<Vec<_>>().join("; ");
    if text.is_empty() { "none".into() } else { format!("{alone} with barriers alone between; {text} ({all} kinds in all)") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RT: u32 = 0x8;
    const UAV: u32 = 0x10;
    const SRV: u32 = 0x80;
    const NO_ACCESS: u32 = 0x8000_0000;

    fn record(syncs: (u32, u32), accesses: (u32, u32)) -> Raw {
        Raw { resource: 0x1000, syncs, accesses, told: true }
    }

    #[test]
    fn the_switch_has_three_values_and_off() {
        assert_eq!(mode_of(None), Ok(Mode::Off));
        assert_eq!(mode_of(Some("0")), Ok(Mode::Off));
        assert_eq!(mode_of(Some("count")), Ok(Mode::Count));
        assert_eq!(mode_of(Some("1")), Ok(Mode::Named));
        assert_eq!(mode_of(Some("all")), Ok(Mode::All));
        assert_eq!(mode_of(Some("yes")), Err("yes".into()));
    }

    #[test]
    fn a_barrier_says_it_only_from_a_passs_write_to_geometrys_read() {
        // Pixel shading to vertex shading; a target to index input.
        assert_eq!(says(&record((0x10, 0x8), (UAV, SRV))), Says::Named);
        assert_eq!(says(&record((0x40, 0x4 | 0x10), (RT, SRV))), Says::Named);
        assert_eq!(says(&record((0x1, 0x8), (0, 0))), Says::Named, "everything, common access");
        // Named beside a wider bit is named.
        assert_eq!(says(&record((0x40, 0x8 | 0x2000), (RT, SRV))), Says::Named);
        for wide in [0x1, 0x2, 0x1000, 0x2000, 0x800] {
            assert_eq!(says(&record((0x40, wide), (RT, SRV))), Says::Within, "{wide:#x}");
        }
        // Pixels, targets, compute, copies after; compute or no sync before; a read before; nothing read after.
        for after in [0x10, 0x20, 0x40, 0x80, 0x200, 0] {
            assert_eq!(says(&record((0x40, after), (RT, SRV))), Says::Nothing, "{after:#x}");
        }
        assert_eq!(says(&record((0x80, 0x8), (UAV, SRV))), Says::Nothing);
        assert_eq!(says(&record((0, 0x8), (UAV, SRV))), Says::Nothing);
        assert_eq!(says(&record((0x10, 0x8), (SRV, SRV))), Says::Nothing);
        assert_eq!(says(&record((0x40, 0x1), (RT, RT))), Says::Nothing);
        assert_eq!(says(&record((0x40, 0x1), (RT, NO_ACCESS))), Says::Nothing);
        assert_eq!(says(&Raw { told: false, ..record((0x10, 0x8), (UAV, SRV)) }), Says::Nothing);
    }

    #[test]
    fn the_older_kind_goes_by_its_states() {
        assert_eq!(says_states(0x4, 0x1), Says::Named, "target to vertex buffer");
        assert_eq!(says_states(0x8, 0x40 | 0x80), Says::Within, "unordered to all shaders");
        assert_eq!(says_states(0x4, 0x80), Says::Nothing, "target to pixels");
        assert_eq!(says_states(0x400, 0x1), Says::Nothing, "copied to vertices");
    }

    #[test]
    fn a_pair_is_of_the_pass_after_the_barrier_alone_and_of_programs_that_read() {
        let mut seen = Seen::default();
        seen.pass(None);
        seen.drawn("test-vs-a", true, "test-ps-a");
        assert_eq!(seen.barrier(&[record((0x10, 0x10), (UAV, SRV)), record((0x10, 0x8), (UAV, SRV))]), Says::Named);
        seen.pass(Some(true));
        seen.drawn("test-vs-none", false, "test-ps-b");
        seen.drawn("test-vs-b", true, "test-ps-b");
        seen.pass(Some(true));
        seen.drawn("test-vs-c", true, "test-ps-c");
        // (Shared with the other tests of the process: only this test's names are looked at.)
        let pairs = PAIRS.lock().unwrap_or_else(|e| e.into_inner());
        let mine: Vec<_> = pairs.iter().flatten().filter(|(p, _)| p.4.starts_with("test-vs")).collect();
        assert_eq!(mine.len(), 1, "{mine:?}");
        assert_eq!(*mine[0].0, (Says::Named, Between::Barriers, ((0x10, 0x8), (UAV, SRV)), "test-ps-a".to_owned(), "test-vs-b".to_owned()));
        assert_eq!(*mine[0].1, 1);
    }

    #[test]
    fn the_line_has_the_pairs_with_nothing_between_first() {
        let sides = ((0x10, 0x8), (UAV, SRV));
        let pairs = HashMap::from([
            ((Says::Named, Between::Work, sides, "p".to_owned(), "u".to_owned()), 30),
            ((Says::Within, Between::Barriers, sides, "p".to_owned(), "v".to_owned()), 9),
            ((Says::Named, Between::Barriers, sides, String::new(), "w".to_owned()), 2),
        ]);
        assert_eq!(
            shown(pairs),
            "11 with barriers alone between; barriers alone: named 2x sync 0x10>0x8 access 0x10>0x80 (another list) -> w; \
             barriers alone: within 9x sync 0x10>0x8 access 0x10>0x80 p -> v; \
             work between: named 30x sync 0x10>0x8 access 0x10>0x80 p -> u (3 kinds in all)"
        );
        assert_eq!(shown(HashMap::new()), "none");
    }

    /// One of the watched programs is counted whether or not a barrier is before
    /// its pass, and all its pairs are in the line: with `VICTORY_METAL_GEOMETRY_WAIT=1` those that name the vertices
    /// alone, as nothing else is waited for then ([`Seen::barrier`]).
    #[test]
    fn the_watched_programs_have_a_line_with_all_their_pairs() {
        assert_eq!(shown_watched(Default::default()), "9453de2c1f865e27 not drawn | cc6fad3e96a90a14 not drawn");
        let mut watch: [Watched; 2] = Default::default();
        let mut seen = Seen::default();
        seen.pass(Some(true));
        seen.watched(&mut watch[0], WATCHED[0]);
        assert_eq!(
            shown_watched(std::mem::take(&mut watch)),
            "9453de2c1f865e27 taken 1 times; without such a barrier 1 (right after a pass 1, list or piece begins 0, work between 0); pairs: none \
             | cc6fad3e96a90a14 not drawn"
        );
        seen.last = "p".to_owned();
        assert_eq!(seen.barrier(&[record((0x10, 0x8), (UAV, SRV)), record((0x40, 0x1000), (RT, SRV))]), Says::Named);
        seen.pass(Some(false));
        seen.watched(&mut watch[1], WATCHED[1]);
        seen.watched(&mut watch[1], WATCHED[1]);
        let within = if mode() == Mode::Named { "" } else { "; work between: within 2x sync 0x40>0x1000 access 0x8>0x80 p -> cc6fad3e96a90a14" };
        assert_eq!(
            shown_watched(watch),
            format!(
                "9453de2c1f865e27 not drawn | cc6fad3e96a90a14 taken 2 times; without such a barrier 0 (right after a pass 0, list or piece begins 0, \
                 work between 0); pairs: work between: named 2x sync 0x10>0x8 access 0x10>0x80 p -> cc6fad3e96a90a14{within}"
            )
        );
    }
}
