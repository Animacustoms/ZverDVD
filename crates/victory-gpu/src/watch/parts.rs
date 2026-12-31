//! mac: the lock of the guards' state, whole or in parts by address (`VICTORY_GUARD_SHARDS`, off by default).
//!
//! Every page of title memory belongs to one part: 4 MiB in a row, 64 parts, round again after 256 MiB. Each part has its own
//! [`Guards`] behind its own lock, with what is known of its pages alone. An operation takes the parts of **all** the pages it
//! touches before it does anything, and of the pages showing the same memory elsewhere ([`Over::twins`]): so any two
//! operations with a page in common still go one after the other, as with the one lock, and only those with none go at once.
//!
//! - Parts are taken by rising number, each once, and no thread takes a second set while it holds one: no two threads can
//!   wait for each other.
//! - Which pages show the same memory is known under the lock only: taken, looked at, and if a part is missing all are let go
//!   and taken again with it ([`super::guards`]).
//! - What is not of one page (the counts of takes, links and trackers, the dirty bits) is stepped while a part of the page
//!   concerned is held, and read so.
//!
//! Without the switch there is one part, which is the lock as it was. `=count`: the same, with the line. `=1`: the 64.
//!
//! The idea and the size of a part are Florida's (v0.10.2, `crates/fds-gpu/src/watch.rs`, GUARD_SHARDS, GPL-3.0-or-later);
//! theirs makes the protection calls outside of the lock, ours under it, as before.

use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};

use super::Guards;

pub(super) const MOST: usize = 64;

static GUARDS: [RwLock<Guards>; MOST] = [const { RwLock::new(Guards::NEW) }; MOST];

/// How title memory is divided: into `parts` (1 or 64), a page's part by its number without the lowest `shift` bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) parts: usize,
    shift: u32,
    counted: bool,
}

fn shape_of(value: Option<&str>) -> Shape {
    let parts = if value.map(str::trim) == Some("1") { MOST } else { 1 };
    Shape { parts, shift: 6, counted: matches!(value.map(str::trim), Some("1" | "count")) }
}

/// Read once, before the handler of write faults is there (`super::install`).
#[inline]
pub(super) fn shape() -> Shape {
    static SHAPE: OnceLock<Shape> = OnceLock::new();
    *SHAPE.get_or_init(|| {
        #[allow(unused_mut)]
        let mut shape = shape_of(std::env::var("VICTORY_GUARD_SHARDS").ok().as_deref());
        // Tests: with 0 pages next to each other are of different parts, and every test of the guards is one of their borders.
        #[cfg(test)]
        if let Some(shift) = std::env::var("VICTORY_TEST_GUARD_SHIFT").ok().and_then(|v| v.trim().parse().ok()) {
            shape.shift = shift;
        }
        if shape.counted {
            tracing::info!(
                parts = shape.parts,
                "VICTORY_GUARD_SHARDS: the lock of the guards on title memory is in this many parts by address (the \"guard lock\" line after the frame summary)"
            );
        }
        shape
    })
}

/// Whether the lock is in parts.
#[inline]
pub(super) fn split() -> bool {
    shape().parts > 1
}

#[inline]
fn part_of(page: usize) -> usize {
    let shape = shape();
    if shape.parts == 1 { 0 } else { page >> shape.shift & (shape.parts - 1) }
}

/// Whether two pages lie in one run of pages of a part.
pub(super) fn together(a: usize, b: usize) -> bool {
    a >> shape().shift == b >> shape().shift
}

/// The pages `[first, last)` by part: (part, first, last), every part once at the most. In the order of the addresses, but
/// where the range goes round all the parts: then every part with the whole range, of which it knows its own pages.
pub(super) struct Pieces {
    at: usize,
    last: usize,
    shape: Shape,
    round: Option<usize>,
}

pub(super) fn pieces(first: usize, last: usize) -> Pieces {
    pieces_as(shape(), first, last)
}

fn pieces_as(shape: Shape, first: usize, last: usize) -> Pieces {
    let round = first < last && (shape.parts == 1 || ((last - 1) >> shape.shift) - (first >> shape.shift) >= shape.parts);
    Pieces { at: first, last, shape, round: round.then_some(0) }
}

impl Iterator for Pieces {
    type Item = (usize, usize, usize);
    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= self.last {
            return None;
        }
        if let Some(part) = self.round {
            self.round = Some(part + 1);
            return (part < self.shape.parts).then_some((part, self.at, self.last));
        }
        let piece = self.at >> self.shape.shift;
        let (from, end) = (self.at, ((piece + 1) << self.shape.shift).min(self.last));
        self.at = end;
        Some((piece & (self.shape.parts - 1), from, end))
    }
}

/// The pages an operation is about: runs `[first, last)` and single ones; with `twins`, those that show the same memory too.
#[derive(Clone, Copy)]
pub(super) struct Over<'a> {
    runs: &'a [(usize, usize)],
    pages: &'a [usize],
    parts: u64,
    twins: bool,
}

impl<'a> Over<'a> {
    pub(super) fn runs(runs: &'a [(usize, usize)]) -> Self {
        Self { runs, pages: &[], parts: 0, twins: true }
    }

    pub(super) fn pages(pages: &'a [usize]) -> Self {
        Self { runs: &[], pages, parts: 0, twins: true }
    }

    /// The pages of these parts, a bit each, alone.
    pub(super) fn parts(parts: u64) -> Self {
        Self { runs: &[], pages: &[], parts, twins: false }
    }

    pub(super) fn and_pages(self, pages: &'a [usize]) -> Self {
        Self { pages, ..self }
    }

    /// For what looks at and changes nothing of the pages showing the same memory.
    pub(super) fn alone(self) -> Self {
        Self { twins: false, ..self }
    }

    /// The parts of the pages themselves, a bit each.
    pub(super) fn mask(&self) -> u64 {
        if !split() {
            return 1;
        }
        let runs = self.runs.iter().flat_map(|&(first, last)| pieces(first, last)).fold(self.parts, |mask, (part, ..)| mask | 1 << part);
        self.pages.iter().fold(runs, |mask, &page| mask | 1 << part_of(page))
    }

    /// The parts of the pages showing the same memory, as the held `parts` know them.
    pub(super) fn twins(&self, parts: &impl Kept) -> u64 {
        if !self.twins || !split() {
            return 0;
        }
        let mut mask = 0;
        let mut add = |others: &[usize]| others.iter().for_each(|&page| mask |= 1 << part_of(page));
        for &(first, last) in self.runs {
            parts.each(first, last, |part, a, b| part.alias_of.range(a..b).for_each(|(_, others)| add(others)));
        }
        for &page in self.pages {
            add(parts.links(page));
        }
        mask
    }
}

/// Parts held, for looking.
pub(super) trait Kept {
    /// Part number `part`, which must be held.
    fn part(&self, part: usize) -> &Guards;

    #[inline]
    fn at(&self, page: usize) -> &Guards {
        self.part(part_of(page))
    }

    fn protected(&self, page: usize) -> bool {
        self.at(page).protected.contains(&page)
    }

    fn held(&self, page: usize) -> bool {
        self.at(page).holders.contains_key(&page)
    }

    fn busy(&self, page: usize) -> bool {
        self.at(page).busy.iter().any(|&(a, b)| (a..b).contains(&page)) || super::shared_writes::has(page)
    }

    fn links(&self, page: usize) -> &[usize] {
        self.at(page).alias_of.get(&page).map_or(&[], Vec::as_slice)
    }

    /// `look` at every part with pages of `[first, last)`, with those pages.
    fn each(&self, first: usize, last: usize, mut look: impl FnMut(&Guards, usize, usize))
    where
        Self: Sized,
    {
        for (part, a, b) in pieces(first, last) {
            look(self.part(part), a, b);
        }
    }

    /// Whether `look` finds something in one of those parts.
    fn any(&self, first: usize, last: usize, look: impl Fn(&Guards, usize, usize) -> bool) -> bool
    where
        Self: Sized,
    {
        pieces(first, last).any(|(part, a, b)| look(self.part(part), a, b))
    }

    /// The pages showing the same memory as those of `[first, last)`.
    fn linked(&self, first: usize, last: usize) -> Vec<usize>
    where
        Self: Sized,
    {
        let mut out = Vec::new();
        self.each(first, last, |part, a, b| out.extend(part.alias_of.range(a..b).flat_map(|(_, others)| others.iter().copied())));
        out
    }
}

/// The parts of `mask`, each held by its `G`. A few in place, so that a take of one costs what it did; more than that apart.
pub(super) struct Parts<G> {
    mask: u64,
    few: [Option<G>; 4],
    more: Vec<Option<G>>,
    #[cfg(test)]
    one: Option<OneSet>,
}

/// Tests: this thread holds a set of parts. A second one beside it is what two threads could wait for each other over.
#[cfg(test)]
struct OneSet;

#[cfg(test)]
thread_local! {
    static HAS_A_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
impl OneSet {
    fn new() -> Self {
        assert!(!HAS_A_SET.with(|h| h.replace(true)), "a second set of parts of the guards is taken by a holder of one");
        Self
    }
}

#[cfg(test)]
impl Drop for OneSet {
    fn drop(&mut self) {
        HAS_A_SET.with(|h| h.set(false));
    }
}

/// One part held for changing; `VICTORY_GUARD_LIFT` knows by whom, from the take to the end, however that comes.
pub(super) struct Alone {
    guards: RwLockWriteGuard<'static, Guards>,
    part: usize,
}

impl Alone {
    fn new(part: usize, guards: RwLockWriteGuard<'static, Guards>) -> Self {
        super::lift::held(part);
        Self { guards, part }
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        // (Before the lock is let go: that comes with the field, after this.)
        super::lift::gone(self.part);
    }
}

impl Deref for Alone {
    type Target = Guards;
    #[inline]
    fn deref(&self) -> &Guards {
        &self.guards
    }
}

impl DerefMut for Alone {
    #[inline]
    fn deref_mut(&mut self) -> &mut Guards {
        &mut self.guards
    }
}

/// Parts held for changing.
pub(super) type Sole = Parts<Alone>;
/// Parts held with others that look.
pub(super) type Shared = Parts<RwLockReadGuard<'static, Guards>>;

impl<G> Parts<G> {
    /// Takes the parts of `mask` by rising number.
    fn take(mask: u64, lock: impl Fn(usize) -> G) -> Self {
        let n = mask.count_ones() as usize;
        let mut parts = Self {
            mask,
            few: [None, None, None, None],
            more: Vec::with_capacity(if n > 4 { n } else { 0 }),
            #[cfg(test)]
            one: Some(OneSet::new()),
        };
        let mut left = mask;
        for i in 0..n {
            let held = Some(lock(left.trailing_zeros() as usize));
            left &= left - 1;
            if n > 4 {
                parts.more.push(held);
            } else {
                parts.few[i] = held;
            }
        }
        parts
    }

    /// Where the hold of `part` is. A part that is not held is a fault of ours: its pages are not to be looked at.
    #[inline]
    fn place(&self, part: usize) -> usize {
        assert!(self.mask >> part & 1 != 0, "part {part} of the guards is not held: {:#x}", self.mask);
        (self.mask & ((1 << part) - 1)).count_ones() as usize
    }

    /// Counted for the line, `again`: how often it was begun again.
    pub(super) fn counted(&self, again: u64) {
        took(self.mask, again);
    }

    /// All of them let go.
    pub(super) fn let_go(&mut self) {
        self.mask = 0;
        self.few = [None, None, None, None];
        self.more.clear();
        #[cfg(test)]
        drop(self.one.take());
    }
}

impl<G: Deref<Target = Guards>> Kept for Parts<G> {
    #[inline]
    fn part(&self, part: usize) -> &Guards {
        let i = self.place(part);
        (if self.more.is_empty() { &self.few[i] } else { &self.more[i] }).as_ref().expect("held until let go")
    }
}

impl<G: DerefMut<Target = Guards>> Parts<G> {
    #[inline]
    pub(super) fn part_mut(&mut self, part: usize) -> &mut Guards {
        let i = self.place(part);
        (if self.more.is_empty() { &mut self.few[i] } else { &mut self.more[i] }).as_mut().expect("held until let go")
    }

    #[inline]
    pub(super) fn at_mut(&mut self, page: usize) -> &mut Guards {
        self.part_mut(part_of(page))
    }
}

/// The parts of `mask` for changing; `waited` is told of each that was not free, from when.
pub(super) fn sole(mask: u64, waited: impl Fn(std::time::Instant)) -> Sole {
    super::lift::about_to_hold();
    Parts::take(mask, |part| match GUARDS[part].try_write() {
        Ok(held) => Alone::new(part, held),
        Err(TryLockError::Poisoned(e)) => Alone::new(part, e.into_inner()),
        Err(TryLockError::WouldBlock) => {
            let started = std::time::Instant::now();
            let waits = super::lift::waiting(part);
            let held = Alone::new(part, GUARDS[part].write().unwrap_or_else(|e| e.into_inner()));
            drop(waits);
            waited(started);
            held
        }
    })
}

/// [`sole`], shared with others that look.
pub(super) fn shared(mask: u64, waited: impl Fn(std::time::Instant)) -> Shared {
    Parts::take(mask, |part| match GUARDS[part].try_read() {
        Ok(held) => held,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            let started = std::time::Instant::now();
            let waits = super::lift::waiting(part);
            let held = GUARDS[part].read().unwrap_or_else(|e| e.into_inner());
            drop(waits);
            waited(started);
            held
        }
    })
}

/// What `look` sums up over all parts, one after the other; none where one of them is not free.
pub(super) fn sum_if_free(look: impl Fn(&Guards) -> [usize; 2]) -> Option<[usize; 2]> {
    let mut sum = [0; 2];
    for part in &GUARDS[..shape().parts] {
        let [a, b] = look(&*part.try_read().ok()?);
        sum = [sum[0] + a, sum[1] + b];
    }
    Some(sum)
}

/// The parts somebody holds at this moment, a bit each.
#[cfg(test)]
pub(super) fn not_free() -> u64 {
    (0..shape().parts).filter(|&part| matches!(GUARDS[part].try_write(), Err(TryLockError::WouldBlock))).fold(0, |mask, part| mask | 1 << part)
}

/// Whether two pages are of different parts.
#[cfg(test)]
pub(super) fn apart(a: usize, b: usize) -> bool {
    part_of(a) != part_of(b)
}

/// `f` on every part, one after the other, each taken as any other take ([`super::guards`]: a fault inside must find the
/// thread holding).
#[cfg(feature = "diagnostics")]
pub(super) fn every(mut f: impl FnMut(&mut Guards)) {
    for part in 0..shape().parts {
        f(super::guards(Over::parts(1 << part)).part_mut(part));
    }
}

const TAKES: usize = 0;
const HELD: usize = 1;
const AGAIN: usize = 2;
const ALL: usize = 3;
/// Since the last [`line`], with the switch: takes for changing, the parts they held, takes begun again (a page showing the
/// same memory in another part, or a block opened under the lock), takes of every part.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Blocks opened by a fault under the lock, and those of them for which the list of 64 had no room.
static OPENED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// The longest look at all guarded blocks for those, in microseconds: everyone who asks for the lock waits for it.
static LONGEST_LOOK: AtomicU64 = AtomicU64::new(0);
/// Microseconds waited, by who waited (`crate::delivery_log::Who`).
static WAITED: [AtomicU64; crate::delivery_log::WHOS] = [const { AtomicU64::new(0) }; crate::delivery_log::WHOS];
/// Write faults on guarded blocks; those of blocks only textures watch and no shader may write; and of these, those whose
/// 4 KiB no texture has a byte of (what `VICTORY_WATCH_SUBPAGES` would be for).
static BESIDE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

#[inline]
pub(super) fn counted() -> bool {
    shape().counted
}

fn took(mask: u64, again: u64) {
    if counted() {
        COUNTS[TAKES].fetch_add(1, Relaxed);
        COUNTS[HELD].fetch_add(u64::from(mask.count_ones()), Relaxed);
        COUNTS[AGAIN].fetch_add(again, Relaxed);
        COUNTS[ALL].fetch_add(u64::from(mask == u64::MAX), Relaxed);
    }
}

pub(super) fn waited(who: crate::delivery_log::Who, us: u64) {
    if counted() {
        WAITED[who as usize].fetch_add(us, Relaxed);
    }
}

/// A block was opened by a fault under the lock (rare: counted always).
pub(super) fn opened(listed: bool) {
    OPENED[0].fetch_add(1, Relaxed);
    OPENED[1].fetch_add(u64::from(!listed), Relaxed);
}

/// All guarded blocks were looked at, in `us` microseconds.
pub(super) fn looked_at_all(us: u64) {
    LONGEST_LOOK.fetch_max(us.max(1), Relaxed);
}

pub(super) fn beside(textures_alone: bool, outside: bool) {
    BESIDE[0].fetch_add(1, Relaxed);
    BESIDE[1].fetch_add(u64::from(textures_alone), Relaxed);
    BESIDE[2].fetch_add(u64::from(textures_alone && outside), Relaxed);
}

/// The switch's line for a frame summary over `frames` frames; none without it.
pub(super) fn line(frames: f64) -> Option<String> {
    let shape = shape();
    if !shape.counted {
        return None;
    }
    let since = |n: &AtomicU64| n.swap(0, Relaxed);
    let mut line = text(shape.parts, frames.max(1.0), COUNTS.each_ref().map(since), WAITED.each_ref().map(since), BESIDE.each_ref().map(since));
    line += &opened_text(OPENED.each_ref().map(since), since(&LONGEST_LOOK));
    Some(line)
}

/// The line's end, whole numbers since the last one; nothing where no block was opened under the lock. A look at all blocks
/// can end after the line that counted its blocks: it is said in the next one then.
fn opened_text([opened, past]: [u64; 2], longest_look: u64) -> String {
    let mut text = String::new();
    if opened != 0 || longest_look != 0 {
        text += &format!("; {opened} blocks opened under the lock, {past} of them past the list of 64");
    }
    if longest_look != 0 {
        text += &format!(", the longest look for those {:.2} ms", longest_look as f64 / 1e3);
    }
    text
}

fn text(parts: usize, frames: f64, counts: [u64; 4], waited: [u64; crate::delivery_log::WHOS], beside: [u64; 3]) -> String {
    let [takes, held, again, all] = counts.map(|n| n as f64);
    let mut line = format!(
        "guard lock (VICTORY_GUARD_SHARDS, {parts} parts): waited for {:.2} ms a frame over all threads",
        waited.iter().sum::<u64>() as f64 / 1e3 / frames
    );
    for (name, us) in crate::delivery_log::WHO_NAMES.iter().zip(waited).filter(|(_, us)| *us != 0) {
        line += &format!(", {name} {:.2}", us as f64 / 1e3 / frames);
    }
    line += &format!(
        "; {:.0} takes a frame, {:.1} parts each, {:.1} begun again, {:.1} of all parts; {:.0} write faults a frame, {:.0} on blocks of \
         textures alone, {:.0} of them in 4 KiB no texture has",
        takes / frames,
        held / takes.max(1.0),
        again / frames,
        if parts > 1 { all / frames } else { 0.0 },
        beside[0] as f64 / frames,
        beside[1] as f64 / frames,
        beside[2] as f64 / frames
    );
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn shape(parts: usize, shift: u32) -> Shape {
        Shape { parts, shift, counted: false }
    }

    #[test]
    fn the_switch_divides_or_only_counts() {
        for (value, parts, counted) in [(None, 1, false), (Some("0"), 1, false), (Some("yes"), 1, false), (Some("count"), 1, true), (Some(" 1 "), 64, true)] {
            assert_eq!(shape_of(value), Shape { parts, shift: 6, counted }, "{value:?}");
        }
    }

    /// Every page is in the piece of its own part, once, whatever the range, and no part has two pieces.
    #[test]
    fn a_range_falls_into_one_piece_a_part() {
        for shape in [shape(1, 6), shape(64, 6), shape(64, 0), shape(64, 2)] {
            for (first, last) in [(0, 0), (5, 5), (0, 1), (60, 70), (63, 64), (64, 65), (100, 100 + 64 * 64), (101, 101 + 64 * 64), (3, 9000), (7, usize::MAX >> 16)] {
                let pieces: Vec<_> = pieces_as(shape, first, last).collect();
                let mut parts: Vec<usize> = pieces.iter().map(|p| p.0).collect();
                parts.sort_unstable();
                parts.dedup();
                assert_eq!(parts.len(), pieces.len(), "{shape:?} {first}..{last}: a part twice");
                assert!(parts.iter().all(|&p| p < shape.parts), "{shape:?} {first}..{last}");
                for page in (first..last).take(10_000) {
                    let part = if shape.parts == 1 { 0 } else { page >> shape.shift & 63 };
                    let of = pieces.iter().filter(|&&(p, a, b)| p == part && (a..b).contains(&page)).count();
                    assert_eq!(of, 1, "{shape:?} {first}..{last}: page {page}");
                }
                if first >= last {
                    assert!(pieces.is_empty());
                }
            }
        }
    }

    #[test]
    fn the_line_says_who_waited_and_how_many_parts() {
        let mut waited = [0; crate::delivery_log::WHOS];
        (waited[0], waited[1]) = (30_000, 10_000);
        let line = text(64, 10.0, [2000, 3000, 20, 10], waited, [500, 200, 50]);
        assert!(line.contains("64 parts): waited for 4.00 ms a frame") && line.contains("write faults 3.00, takes 1.00;"), "{line}");
        assert!(line.contains("200 takes a frame, 1.5 parts each, 2.0 begun again, 1.0 of all parts"), "{line}");
        assert!(line.ends_with("50 write faults a frame, 20 on blocks of textures alone, 5 of them in 4 KiB no texture has"), "{line}");
        assert_eq!(opened_text([0, 0], 0), "");
        assert_eq!(opened_text([7, 0], 0), "; 7 blocks opened under the lock, 0 of them past the list of 64");
        assert_eq!(opened_text([70, 6], 123_400), "; 70 blocks opened under the lock, 6 of them past the list of 64, the longest look for those 123.40 ms");
        assert_eq!(opened_text([0, 0], 2_000), "; 0 blocks opened under the lock, 0 of them past the list of 64, the longest look for those 2.00 ms");
    }
}
