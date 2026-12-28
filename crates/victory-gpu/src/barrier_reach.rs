//! mac: `VICTORY_METAL_BARRIER_REACH=1|count` (off by default): a barrier waits for a dispatch that needs it.
//!
//! A barrier of the title's in a compute encoder holds every dispatch behind it until every one before it is done, whatever
//! memory they use. With the switch, where the stream ends with a barrier and the next dispatch touches nothing that a
//! dispatch since the last point of order wrote, and writes nothing one of them touched, the dispatch is recorded ahead of
//! the barrier and the barrier stays at the stream's end for the next one. Two of the title's barriers that meet so are one.
//! `count` decides and counts the same and records everything as before.
//!
//! **What the barrier names decides nothing:** the title counts on a barrier between dispatches that share other memory than
//! it names (WinMac's finding). Only what the dispatches themselves reach does ([`Run`]).
//!
//! **What a dispatch reaches** (`list/metal/reach.rs`) is title memory, not our buffers and textures: the views its tables'
//! records name and its root views, whole, a texture with all its levels. An indirect dispatch reads its records too, and
//! never goes ahead itself. It cannot be told, and the barrier stays, for a program that
//! - has no translation, or names nothing;
//! - reads title memory at addresses it computes, takes views from the heap itself, or marks what it writes;
//! - indexes an array of views in a table, or takes a view from a table in any way but at one fixed place that its container
//!   lists ([`tables_fixed`]): the container lists only the array's first;
//! - traces rays.
//!
//! **One memory at two addresses:** the title's pool of render targets shows a physical page at several addresses, and there
//! (`metal::poolheap`) our textures share memory as well. So a span is compared by its addresses and by the physical pages
//! under them ([`Range`]), a texture by whole pages, as `poolheap` lays its targets over each other by a common page. WinMac
//! compares addresses alone. If the page table is busy when it is asked, the dispatch is one that cannot be told.
//!
//! **What it does not see:** a record the title writes into a table after the dispatch was recorded, and pages it maps under
//! an address after that (a list run again later). Both are as with WinMac's.
//!
//! After WinMac's `WINMAC_METAL_BARRIER_REACH` (31266d0), GPL-3.0-or-later: the rule and its place; the arrays in tables, the
//! physical pages, `count` and the hinted barriers are ours.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, RwLock};

use victory_shader::resource::{self, Role, Source};
use victory_shader::{NativeProgram, ResourceType, RootType};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    Count,
    On,
}

fn mode_of(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::On,
        Some("count") => Mode::Count,
        _ => Mode::Off,
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: the mode on this thread, whatever the process's is.
    pub(crate) static TEST_MODE: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    #[cfg(test)]
    if let Some(mode) = TEST_MODE.get() {
        return mode;
    }
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_METAL_BARRIER_REACH").ok();
        let mode = mode_of(value.as_deref());
        // The bridge sends no barrier between two dispatches of one of its groups. It would find this side by side: a program
        // of a group, the barrier, another of the group, where one of no group stood between them in the title's order.
        if mode == Mode::On && std::env::var("VICTORY_METAL_BARRIER_FREE").is_ok_and(|v| !v.trim().is_empty()) {
            tracing::warn!("VICTORY_METAL_BARRIER_REACH=1 does nothing with VICTORY_METAL_BARRIER_FREE: together a barrier that is needed would go");
            return Mode::Off;
        }
        match mode {
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => {
                tracing::warn!(?value, "VICTORY_METAL_BARRIER_REACH is 1 or count: it does nothing")
            }
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_METAL_BARRIER_REACH=count: the dispatches that need not wait for the barrier before them are counted, all is recorded as before"),
            Mode::On => tracing::info!("VICTORY_METAL_BARRIER_REACH=1: a dispatch that touches nothing the ones before it wrote is recorded ahead of the barrier before it"),
        }
        mode
    })
}

const PAGE: u64 = 1 << 16;

/// Title memory from `from` to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) from: u64,
    pub(crate) to: u64,
    /// A texture's: on Metal it may lie over another that shares a page with it, wherever in the page.
    pub(crate) texture: bool,
}

impl Span {
    pub(crate) fn buffer(from: u64, len: u64) -> Self {
        Self { from, to: from.saturating_add(len), texture: false }
    }

    fn pages(&self) -> (u64, u64) {
        (self.from & !(PAGE - 1), self.to.checked_next_multiple_of(PAGE).unwrap_or(u64::MAX))
    }
}

/// A stretch of memory, by title address (`space` 0) or by physical page (`space`: the section, `from` and `to` in it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    space: usize,
    from: u64,
    to: u64,
}

/// The physical pages under whole pages of addresses, those in a row as one; whether the first and the last address page has one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Pages {
    ranges: Vec<Range>,
    first: bool,
    last: bool,
}

/// `pages`: each address page that shows a physical one, in order, with its section and its number there.
fn physical((from, to): (u64, u64), pages: &[(usize, [usize; 2])]) -> Pages {
    let mut out = Pages {
        first: pages.first().is_some_and(|p| p.0 as u64 == from),
        last: pages.last().is_some_and(|p| p.0 as u64 + PAGE == to),
        ..Pages::default()
    };
    for &(_, [section, index]) in pages {
        let at = index as u64 * PAGE;
        match out.ranges.last_mut() {
            Some(r) if r.space == section && r.to == at => r.to += PAGE,
            _ => out.ranges.push(Range { space: section, from: at, to: at + PAGE }),
        }
    }
    out
}

/// `span` by its addresses, and by the pages under it: a buffer's to the byte, a texture's whole.
fn ranges(span: Span, pages: &Pages, out: &mut Vec<Range>) {
    out.push(Range { space: 0, from: span.from, to: span.to });
    let begin = out.len();
    out.extend_from_slice(&pages.ranges);
    if span.texture || begin == out.len() {
        return;
    }
    let (from, to) = span.pages();
    if pages.last
        && let Some(r) = out.last_mut()
    {
        r.to -= to - span.to;
    }
    if pages.first {
        out[begin].from += span.from - from;
    }
}

/// Why it cannot be told what a dispatch reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    Untranslated,
    /// Its tables are indexed, or it traces rays ([`tables_fixed`]).
    Tables,
    /// Memory at computed addresses, the heap itself, marks.
    Memory,
    /// A root view, a table or a record that is not found.
    Place,
    /// The title's page table is busy.
    Busy,
    /// A record of a view that is gone: our slot may show it still.
    Gone,
    /// A record that is no view's, or empty: our slot may show what was there before.
    Blank,
    /// More stretches than are compared ([`MOST`]).
    Much,
}

const WHYS: [&str; 8] = [
    "no translation",
    "a table indexed or not told",
    "computed addresses or the heap itself",
    "a view or its memory not found",
    "the page table busy",
    "the record of a view that is gone",
    "a record that is no view's",
    "too many stretches",
];

/// What one dispatch reaches.
#[derive(Default)]
pub(crate) struct Access {
    reads: Vec<Range>,
    writes: Vec<Range>,
    why: Option<Why>,
}

impl Access {
    pub(crate) fn clear(&mut self) {
        self.reads.clear();
        self.writes.clear();
        self.why = None;
    }

    pub(crate) fn untold(&mut self, why: Why) {
        self.why.get_or_insert(why);
    }

    pub(crate) fn touch(&mut self, span: Span, written: bool) {
        /// Spans of pages kept a thread.
        const KEPT: usize = 1 << 14;
        thread_local! {
            /// By address pages, of one state of the title's page table.
            static PAGES: RefCell<(u64, HashMap<(u64, u64), Pages>)> = RefCell::new(Default::default());
        }
        if span.to <= span.from || self.why.is_some() {
            return;
        }
        let out = if written { &mut self.writes } else { &mut self.reads };
        // Before the table is read: what changes meanwhile makes it another state.
        let state = crate::metal::poolheap::pages_state();
        let key = span.pages();
        let told = PAGES.with_borrow_mut(|(of, kept)| {
            if *of != state || kept.len() >= KEPT {
                kept.clear();
                *of = state;
            }
            if let Some(pages) = kept.get(&key) {
                ranges(span, pages, out);
                return true;
            }
            let Some(pages) = crate::metal::poolheap::pages_under(key.0 as usize, key.1 as usize) else { return false };
            let pages = physical(key, &pages);
            ranges(span, &pages, out);
            kept.insert(key, pages);
            true
        });
        if !told {
            self.untold(Why::Busy);
        }
        // (A buffer over thousands of pages that are not in a row: comparing them all would cost more than a barrier.)
        if self.reads.len() + self.writes.len() > MOST {
            self.untold(Why::Much);
        }
    }
}

/// The most stretches a run is compared by: with more it is one that cannot be told.
const MOST: usize = 1024;

/// The dispatches since the last point of order: a barrier for everything that was kept, or anything but dispatches and
/// barriers.
#[derive(Default)]
pub(crate) struct Run {
    reads: Vec<Range>,
    writes: Vec<Range>,
    /// Something in it is not told.
    untold: bool,
    /// A barrier the last dispatch went ahead of, and whether it is one for everything. (With `count` it is before that
    /// dispatch in the stream, and none stands behind it.)
    ahead_of: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The first of a run.
    First,
    /// No barrier before it.
    Free,
    /// It need not wait for the barrier.
    Ahead,
    /// It touches what one before it wrote, or writes what one touched.
    Conflict,
    /// What it reaches is not told.
    Untold,
    /// What one before it reaches is not told.
    UntoldBefore,
    /// It has nothing to wait for, but its records are read on the GPU before it: it stays.
    Indirect,
}

fn meet(a: &[Range], b: &[Range]) -> bool {
    a.iter().any(|a| b.iter().any(|b| a.space == b.space && a.from < b.to && b.from < a.to))
}

impl Run {
    /// A dispatch that reaches `next` is recorded now. `goes_on`: since the last one told here nothing but barriers was
    /// recorded; `barrier`: the stream ends with one, and whether it is for everything (no hint narrows it). The second:
    /// two barriers became one.
    pub(crate) fn dispatch(&mut self, mode: Mode, goes_on: bool, barrier: Option<bool>, next: &Access, may_go: bool) -> (Verdict, bool) {
        let left = self.ahead_of.take().filter(|_| goes_on);
        // With `count` the barrier it would have stood behind is behind the one the stream has, or alone.
        let (barrier, joined) = match (barrier, left) {
            (Some(b), Some(l)) if mode == Mode::Count => (Some(b || l), true),
            (None, Some(l)) if mode == Mode::Count => (Some(l), false),
            _ => (barrier, false),
        };
        let verdict = match (goes_on, barrier) {
            (false, _) => Verdict::First,
            (true, None) => Verdict::Free,
            _ if next.why.is_some() => Verdict::Untold,
            _ if self.untold => Verdict::UntoldBefore,
            _ if meet(&self.writes, &next.reads) || meet(&self.writes, &next.writes) || meet(&self.reads, &next.writes) => Verdict::Conflict,
            _ if !may_go => Verdict::Indirect,
            _ => Verdict::Ahead,
        };
        match verdict {
            Verdict::Ahead => self.ahead_of = barrier,
            Verdict::Free => {}
            // Whatever is before a barrier for everything is done for who comes after it.
            _ if barrier == Some(true) => self.clear(),
            // What was recorded before this one is not told, and nothing orders it.
            Verdict::First => {
                self.clear();
                self.untold = true;
            }
            // (Behind a narrower barrier: what is before it may still run.)
            _ => {}
        }
        self.record(next);
        (verdict, joined)
    }

    fn clear(&mut self) {
        self.reads.clear();
        self.writes.clear();
        self.untold = false;
    }

    /// The stretches the next dispatch is compared with, each of its own with each.
    pub(crate) fn stretches(&self) -> usize {
        self.reads.len() + self.writes.len()
    }

    fn record(&mut self, next: &Access) {
        // (Before the comparing below, which is of each with each; what is there already counts too.)
        self.untold |= next.why.is_some() || self.stretches() + next.reads.len() + next.writes.len() > MOST;
        if self.untold {
            return;
        }
        for (mine, more) in [(&mut self.reads, &next.reads), (&mut self.writes, &next.writes)] {
            for r in more {
                if !mine.contains(r) {
                    mine.push(*r);
                }
            }
        }
    }
}

/// A list's run, and the dispatch about to be recorded (kept for its room).
#[derive(Default)]
pub(crate) struct Reach {
    pub(crate) run: Run,
    pub(crate) next: Access,
    /// How many barriers the stream had made one with the one before when a dispatch last went ahead.
    pub(crate) joined: Option<u32>,
}

/// By [`Verdict`]; barriers that became one; the reasons ([`Why`]); the time, in nanoseconds.
static VERDICTS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
static JOINED: AtomicU64 = AtomicU64::new(0);
static UNTOLD: [AtomicU64; WHYS.len()] = [const { AtomicU64::new(0) }; WHYS.len()];
static TOOK: AtomicU64 = AtomicU64::new(0);
/// The longest single one, and the most stretches a run had: the comparing is of each with each, which a mean does not show.
static LONGEST: AtomicU64 = AtomicU64::new(0);
static STRETCHES: AtomicU64 = AtomicU64::new(0);
/// Compute programs whose tables are told, and those whose are not, since the start.
static PROGRAMS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub(crate) fn counted(verdict: Verdict, joined: bool, next: &Access, stretches: usize, took: std::time::Duration) {
    VERDICTS[verdict as usize].fetch_add(1, Relaxed);
    JOINED.fetch_add(u64::from(joined), Relaxed);
    if let Some(why) = next.why {
        UNTOLD[why as usize].fetch_add(1, Relaxed);
    }
    let took = took.as_nanos() as u64;
    TOOK.fetch_add(took, Relaxed);
    LONGEST.fetch_max(took, Relaxed);
    STRETCHES.fetch_max(stretches as u64, Relaxed);
    say();
}

fn say() {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(5);
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
    let next = NEXT.load(Relaxed);
    if now < next || NEXT.compare_exchange(next, now + 5, Relaxed, Relaxed).is_err() {
        return;
    }
    let take = |n: &AtomicU64| n.swap(0, Relaxed);
    let v = VERDICTS.each_ref().map(take);
    let [first, free, ahead, conflict, untold, before, indirect] = v;
    let reasons: Vec<String> = WHYS.iter().zip(&UNTOLD).map(|(name, n)| format!("{name} {}", take(n))).collect();
    let on = mode() == Mode::On;
    tracing::info!(
        "barriers by reach (5 s; VICTORY_METAL_BARRIER_REACH={}): of {} dispatches {first} begin a run, {free} have no barrier before them, {ahead} {} \
         ahead of it, so {} barriers {} one with the next; it stays before {conflict} for what they touch, before {untold} that are not told, before {before} \
         behind one that is not told, before {indirect} indirect ones; not told: {}; compute programs told since the start {}, not told {}; the most stretches of memory in a run {} (past {MOST} it is not told); it took {:.2} ms, the longest one {:.3} ms",
        if on { "1" } else { "count" },
        v.iter().sum::<u64>(),
        if on { "went" } else { "could go" },
        take(&JOINED),
        if on { "became" } else { "would become" },
        reasons.join(", "),
        PROGRAMS[0].load(Relaxed),
        PROGRAMS[1].load(Relaxed),
        take(&STRETCHES),
        take(&TOOK) as f64 / 1e6,
        take(&LONGEST) as f64 / 1e6,
    );
}

/// By the first 8 bytes of a container's BLAKE3: whether its program's tables are told.
static FIXED: RwLock<Option<HashMap<u64, bool>>> = RwLock::new(None);

/// The compute program of `container` is translated: its tables are looked at, with the switch.
pub(crate) fn note(container: &[u8], program: &NativeProgram) {
    if mode() == Mode::Off || program.stage != victory_shader::HwStage::Cs {
        return;
    }
    let hash = blake3::hash(container);
    let key = u64::from_be_bytes(std::array::from_fn(|i| hash.as_bytes()[i]));
    if FIXED.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|m| m.contains_key(&key)) {
        return;
    }
    let fixed = tables_fixed(program);
    if FIXED.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(key, fixed).is_none() {
        PROGRAMS[usize::from(!fixed)].fetch_add(1, Relaxed);
    }
}

/// Whether the tables of the program with this hash (16 hex digits) are told.
pub(crate) fn told(hash: &str) -> bool {
    let Ok(key) = u64::from_str_radix(hash, 16) else { return false };
    FIXED.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|m| m.get(&key) == Some(&true))
}

#[cfg(test)]
pub(crate) fn tell(hash: &str, fixed: bool) {
    let key = u64::from_str_radix(hash, 16).expect("a hash");
    FIXED.write().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(key, fixed);
}

/// Whether every view `program` uses is one its container lists, taken from a table at that one place or built around a root
/// view's address. (A view of the heap itself or of memory shows in the translation, `HostShader::heap` and `memory`; here it
/// is one that is not told.)
fn tables_fixed(program: &NativeProgram) -> bool {
    let Ok((p, Ok(lanes))) = victory_shader::range::build(&program.code, program.wave64, program.vgprs) else { return false };
    if p.blocks.iter().flat_map(|b| &b.insts).any(|i| i.name().starts_with("image_bvh")) {
        return false;
    }
    let Ok(found) = resource::track(&p, &program.layout, program.stage, Some(&lanes)) else { return false };
    let listed = |root: RootType, user_data: u8, place: Option<u32>| {
        program.used.iter().any(|u| {
            u.root == root && u.user_data == user_data && u.kind != ResourceType::Sampler && place.is_none_or(|place| u.table_offset_dwords == place)
        })
    };
    let leaf = |source: &Source| match *source {
        Source::Loaded { load, first } => found.scalar.iter().find(|s| s.0 == load).is_some_and(|(_, a)| {
            a.dynamic.is_none()
                && !found.waterfall.loads.contains(&load)
                && a.offset.is_multiple_of(4)
                && program.layout.get(a.param).is_some_and(|r| r.root == RootType::Table && listed(r.root, r.user_data, Some(a.offset / 4 + u32::from(first))))
        }),
        Source::Built { ref address, .. } => {
            program.layout.get(address.param).is_some_and(|r| r.root == RootType::Descriptor && listed(r.root, r.user_data, None))
        }
        _ => false,
    };
    found.descriptors.iter().filter(|d| d.role == Role::Resource).all(|d| {
        let leaves = d.source.leaves();
        !leaves.is_empty() && leaves.into_iter().all(leaf)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(reads: &[(u64, u64)], writes: &[(u64, u64)]) -> Access {
        let of = |spans: &[(u64, u64)]| spans.iter().map(|&(from, to)| Range { space: 0, from, to }).collect();
        Access { reads: of(reads), writes: of(writes), why: None }
    }

    fn untold() -> Access {
        Access { why: Some(Why::Memory), ..Access::default() }
    }

    const WHOLE: Option<bool> = Some(true);

    #[test]
    fn a_dispatch_goes_ahead_only_of_what_it_does_not_meet() {
        let mut run = Run::default();
        let mut say = |goes_on, barrier, next: &Access| run.dispatch(Mode::On, goes_on, barrier, next, true).0;
        assert_eq!(say(false, WHOLE, &access(&[(0, 16)], &[(16, 32)])), Verdict::First);
        // Both may read one memory.
        assert_eq!(say(true, WHOLE, &access(&[(0, 16)], &[(32, 48)])), Verdict::Ahead);
        // What the first wrote is not forgotten: the barrier still stands behind the second alone.
        assert_eq!(say(true, WHOLE, &access(&[(31, 33)], &[])), Verdict::Conflict);
        // That barrier stayed: the two before it are done.
        assert_eq!(say(true, WHOLE, &access(&[], &[(16, 31)])), Verdict::Ahead);
        // A write of what was read, and one of what was written.
        assert_eq!(say(true, WHOLE, &access(&[], &[(32, 33)])), Verdict::Conflict);
        assert_eq!(say(true, WHOLE, &access(&[], &[(32, 33)])), Verdict::Conflict);
        // With no barrier between, the title says they need none; the next is held to both.
        assert_eq!(say(true, None, &access(&[], &[(64, 80)])), Verdict::Free);
        assert_eq!(say(true, WHOLE, &access(&[(79, 80)], &[])), Verdict::Conflict);
    }

    #[test]
    fn what_is_not_told_keeps_its_barrier_and_the_next_ones() {
        let mut run = Run::default();
        let mut say = |goes_on, barrier, next: &Access, may_go| run.dispatch(Mode::On, goes_on, barrier, next, may_go).0;
        let other = |n: u64| access(&[], &[(n * 100, n * 100 + 1)]);
        // A run behind a pass with no barrier: what the pass wrote is not told.
        assert_eq!(say(false, None, &other(1), true), Verdict::First);
        assert_eq!(say(true, WHOLE, &other(2), true), Verdict::UntoldBefore);
        assert_eq!(say(true, WHOLE, &other(3), true), Verdict::Ahead);
        assert_eq!(say(true, WHOLE, &untold(), true), Verdict::Untold);
        assert_eq!(say(true, WHOLE, &other(4), true), Verdict::UntoldBefore);
        // An indirect one stays, and is done behind the barrier it left before it.
        assert_eq!(say(true, WHOLE, &other(5), false), Verdict::Indirect);
        assert_eq!(say(true, WHOLE, &other(4), true), Verdict::Ahead);
    }

    /// A barrier with a hint may be none in a compute encoder: what is before it is not done.
    #[test]
    fn a_narrower_barrier_is_no_point_of_order() {
        let mut run = Run::default();
        let mut say = |goes_on, barrier, next: &Access| run.dispatch(Mode::On, goes_on, barrier, next, true).0;
        assert_eq!(say(false, WHOLE, &access(&[], &[(0, 16)])), Verdict::First);
        assert_eq!(say(true, Some(false), &access(&[(0, 16)], &[(16, 32)])), Verdict::Conflict);
        assert_eq!(say(true, WHOLE, &access(&[(0, 16)], &[])), Verdict::Conflict);
        assert_eq!(say(false, Some(false), &access(&[], &[(0, 16)])), Verdict::First);
        assert_eq!(say(true, WHOLE, &access(&[], &[(64, 65)])), Verdict::UntoldBefore);
    }

    /// `count` says what `1` would do though the barriers stay where they were.
    #[test]
    fn counting_follows_the_barrier_it_does_not_move() {
        let mut run = Run::default();
        let mut say = |goes_on, barrier, next: &Access| run.dispatch(Mode::Count, goes_on, barrier, next, true);
        assert_eq!(say(false, WHOLE, &access(&[], &[(0, 16)])), (Verdict::First, false));
        assert_eq!(say(true, WHOLE, &access(&[], &[(16, 32)])), (Verdict::Ahead, false));
        // The stream has none here; `1` would have the one put back.
        assert_eq!(say(true, None, &access(&[], &[(32, 48)])), (Verdict::Ahead, false));
        // Here it would meet the title's next.
        assert_eq!(say(true, WHOLE, &access(&[(0, 1)], &[])), (Verdict::Conflict, true));
        assert_eq!(say(true, None, &access(&[(0, 1)], &[])), (Verdict::Free, false));
        assert_eq!(say(true, WHOLE, &access(&[(0, 1)], &[])), (Verdict::Ahead, false));
        assert_eq!(say(false, WHOLE, &access(&[(0, 1)], &[])), (Verdict::First, false));
    }

    #[test]
    fn a_run_of_too_much_is_not_told() {
        let mut run = Run::default();
        let many: Vec<_> = (0..=MOST as u64).map(|i| (i * 2, i * 2 + 1)).collect();
        assert_eq!(run.dispatch(Mode::On, false, WHOLE, &access(&[], &many), true).0, Verdict::First);
        assert_eq!(run.dispatch(Mode::On, true, WHOLE, &access(&[(1 << 40, (1 << 40) + 1)], &[]), true).0, Verdict::UntoldBefore);
    }

    /// Two spans at addresses apart that show one physical page meet; buffers side by side in the page do not.
    #[test]
    fn one_page_at_two_addresses_is_one_memory() {
        const A: u64 = 0x10_0000;
        const B: u64 = 0x90_0000;
        let of = |span: Span, first_page: usize| {
            let (from, to) = span.pages();
            let shown: Vec<_> = (from..to).step_by(PAGE as usize).enumerate().map(|(k, at)| (at as usize, [7, first_page + k])).collect();
            let mut out = Vec::new();
            ranges(span, &physical((from, to), &shown), &mut out);
            out
        };
        let one = of(Span::buffer(A + 0x100, 0x100), 3);
        assert_eq!(one, [Range { space: 0, from: A + 0x100, to: A + 0x200 }, Range { space: 7, from: 3 * PAGE + 0x100, to: 3 * PAGE + 0x200 }]);
        assert!(meet(&one, &of(Span::buffer(B + 0x1ff, 1), 3)));
        assert!(!meet(&one, &of(Span::buffer(B + 0x200, 0x100), 3)));
        assert!(!meet(&one, &of(Span::buffer(B + 0x100, 0x100), 4)));
        // A texture has the whole page.
        assert!(meet(&one, &of(Span { from: B + 0x8000, to: B + 0x9000, texture: true }, 3)));
        // Over two pages in a row: one stretch, cut at both ends.
        assert_eq!(of(Span::buffer(A + 0x10, PAGE), 3)[1..], [Range { space: 7, from: 3 * PAGE + 0x10, to: 4 * PAGE + 0x10 }]);
        // Pages not in a row, and an end that shows none, are not cut.
        let span = Span::buffer(A + 0x10, 2 * PAGE);
        let shown = [(A as usize, [7, 3]), ((A + PAGE) as usize, [7, 9])];
        let mut out = Vec::new();
        ranges(span, &physical(span.pages(), &shown), &mut out);
        assert_eq!(out[1..], [Range { space: 7, from: 3 * PAGE + 0x10, to: 4 * PAGE }, Range { space: 7, from: 9 * PAGE, to: 10 * PAGE }]);
        // Memory with no page of the kind is its addresses alone.
        out.clear();
        ranges(span, &physical(span.pages(), &[]), &mut out);
        assert_eq!(out, [Range { space: 0, from: span.from, to: span.to }]);
    }

    /// A compute program with one table at s0 whose container lists an unordered view at each of `listed` (in dwords).
    fn program(words: &[u32], listed: &[u32]) -> NativeProgram {
        use victory_shader::native::{ComputeIo, StageIo};
        use victory_shader::{HwStage, RootParam, UsedResource};
        NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 8,
            layout: vec![RootParam { root: RootType::Table, table_offset_dwords: 0, sgprs: 1, base_register: 0, user_data: 0, slot: 0 }],
            used: listed
                .iter()
                .map(|&at| UsedResource {
                    kind: ResourceType::Uav,
                    root: RootType::Table,
                    table_offset_dwords: at,
                    lower_bound: 0,
                    stride: 4,
                    dwords: 4,
                    user_data: 0,
                    slot: 0,
                })
                .collect(),
            io: StageIo::Cs(ComputeIo { rsrc2: 2 << 1, threads: [1, 1, 1] }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        }
    }

    /// The view at dword `offset / 4` of the table: loaded, and written through.
    fn writes_at(offset: u32) -> [u32; 6] {
        [
            0xBE81_0380,           // s_mov_b32 s1, 0
            0xF408_0100,           // s_load_dwordx4 s[4:7], s[0:1], offset
            0xFA00_0000 | offset,  //
            0xE070_0000,           // buffer_store_dword v0, s[4:7], 0
            0x8001_0000,           //
            0xBF81_0000,           // s_endpgm
        ]
    }

    #[test]
    fn a_view_is_told_only_at_a_place_the_container_lists() {
        assert!(tables_fixed(&program(&writes_at(0), &[0])));
        assert!(tables_fixed(&program(&writes_at(32), &[0, 8])));
        // The second of an array of which the first is listed.
        assert!(!tables_fixed(&program(&writes_at(32), &[0])));
        assert!(!tables_fixed(&program(&writes_at(0), &[])));
        // Code that does not decode.
        assert!(!tables_fixed(&program(&[0xffff_ffff], &[0])));
    }

    #[test]
    fn the_switch() {
        assert_eq!([None, Some("0"), Some("1"), Some("count"), Some("yes")].map(mode_of), [Mode::Off, Mode::Off, Mode::On, Mode::Count, Mode::Off]);
        tell("00000000000000a1", true);
        tell("00000000000000a2", false);
        assert_eq!(["00000000000000a1", "00000000000000a2", "00000000000000a3", "x"].map(told), [true, false, false, false]);
    }
}
