//! mac (`VICTORY_TABLE_REPEATS=1`, off by default; log only): how often a table of the title's names what one made before did.
//!
//! The title writes its descriptor tables anew each frame, at other places of its ring, and every slot of them a program
//! reads is made again in our heap. Were tables kept by what they hold, one that says what an earlier one said would need no
//! slot made. Whether many do is what this counts, for the stages whose arguments go by the plan (`VICTORY_ARGS_PLAN=1`).
//!
//! A table here is what one stage's call reads of one root parameter's table: (offset, record) pairs. In two frames of every
//! [`EVERY`] each such table is noted; the first gives the keys known before, the second the figures. The weight is the
//! changed slots, which alone cost time. Every 5 s a line "table repeats", per frame counted:
//!
//! - changed slots in tables met earlier in the frame, on any thread, and of the others in tables met in the frame before:
//!   at most (the records are the same) and at least (and no memory was wrapped since, every texture shows the levels it
//!   showed, and none of its slots is new). The least is near nothing wherever memory is wrapped often, so what parts the two
//!   is said by why: a changed slot of a texture, or another epoch of the wraps (or level) alone;
//! - the most for tables without a texture, where only the epoch parts the two;
//! - the same for tables with a constant buffer view and without one, and the share of changed slots in those with one;
//! - for tables that hold constants and other views: repeats of the rest without the constants, for a table that would be
//!   split; and the constants whose address and size the frame before had too;
//! - tables, different ones, slots of a table, and the slots all different ones would take.
//!
//! Two programs that read other slots of one table count as two tables, which makes the repeats fewer than they are. A frame
//! is the time between the title's waits for one: some of the neighbour's recording may fall in it. The heap of samplers is
//! left out: its tables hardly change.
//!
//! Tables with a view the usual way makes (typed, or of a shape that does not go by its words) are left out and counted
//! apart. A view that a wrap holds only in part is made the usual way too, which is not seen here.
//!
//! In the frames that are not counted, one slot in [`TIMED`] of a thread made straight from its record
//! (`VICTORY_SLOT_DIRECT=1`) is timed by part ([`PART_NAMES`]), from reading its record to storing its key, and another one
//! as a whole, with the clock read at its ends alone: the processor does the parts of a slot side by side, and each reading
//! makes it finish first what came before, so the parts add up to more than the whole. The parts say what weighs, the whole
//! what a slot costs. And one sync in [`TIMED`] of a thread (one call that makes changed slots) is timed too: its waits for
//! `BUILDING` and the stripes' locks, its slots, noting the wraps' uses, the rest, for each slot it made, of any kind.
//! What reading the clock costs is taken off. The clock is the processor's counter, not `Instant`, which under Wine is a
//! call that takes about as long as a slot; its steps are 42 ns on an M1, so only the mean of many thousands says something.
//!
//! Each thread keeps its own notes; they are gone through by a thread of their own. Without the switch a stage's call costs
//! one load and so does a slot made.

#![cfg_attr(not(windows), allow(dead_code))]

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const SWITCH: &str = "VICTORY_TABLE_REPEATS";
/// Two frames in this many are counted, one after the other.
const EVERY: u64 = 64;
/// Frames after which no list of the two is recorded any more.
const SETTLED: u64 = 4;
/// One slot in this many of a thread is timed.
const TIMED: u32 = 64;

#[inline]
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(SWITCH);
        if on {
            tracing::info!("{SWITCH}=1: in two frames of every {EVERY} the tables the stages read are noted, and how many say what earlier ones said; nothing else changes");
        }
        on
    })
}

/// What a record names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Empty,
    Constant,
    Buffer,
    /// A texture, or an entry of the view table.
    Texture,
    /// A buffer view the usual way makes.
    Usual,
}

const CONSTANT: u8 = 1;
const OTHER: u8 = 2;
const USUAL: u8 = 4;
const TEXTURE: u8 = 8;

/// One table as a stage's call read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Table {
    /// When, for the order over the threads.
    at: u64,
    /// Its key by the records alone.
    records: u64,
    /// And by the wraps' epoch and its textures' levels; 0: a changed slot holds a texture, whose level is not known.
    sure: u64,
    /// Of the records that are no constants.
    rest: u64,
    slots: u16,
    changed: u16,
    changed_constants: u16,
    flags: u8,
}

#[derive(Default)]
struct Notes {
    tables: Vec<Table>,
    constants: Vec<u64>,
}

/// A thread's notes of the two frames.
type Own = Arc<Mutex<[Notes; 2]>>;

static ALL: Mutex<Vec<Own>> = Mutex::new(Vec::new());
/// The first frame of the pair last noted and not gone through yet, plus one (0: none).
static PENDING: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn mix(x: u64) -> u64 {
    let x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ x >> 31
}

/// Which of the two counted frames `frame` is.
fn counted(frame: u64) -> Option<usize> {
    (frame >= EVERY && frame % EVERY < 2).then_some((frame % EVERY) as usize)
}

/// One stage's call, in a frame counted.
pub(crate) struct Stage {
    which: usize,
    at: u64,
    epoch: u64,
    /// By root parameter.
    tables: Vec<(u8, Table)>,
    constants: Vec<u64>,
}

/// A stage goes through its slots; `None` without the switch and in the frames not counted. `epoch`: the wraps'.
#[inline]
pub(crate) fn begin(epoch: impl FnOnce() -> u64) -> Option<Stage> {
    if !on() {
        return None;
    }
    let frame = crate::frame::current();
    let Some(which) = counted(frame) else {
        settled(frame);
        return None;
    };
    PENDING.store(frame - which as u64 + 1, Relaxed);
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    let at = BEGAN.get_or_init(Instant::now).elapsed().as_nanos() as u64;
    Some(Stage { which, at, epoch: epoch(), tables: Vec::with_capacity(8), constants: Vec::new() })
}

impl Stage {
    /// A slot of root parameter `parameter`'s table, at `offset` in it, holding `record` of `class`; `changed`: it is to be
    /// made; `shown`: the level and the mip handle's texture its slot shows, if it is not.
    pub(crate) fn slot(&mut self, parameter: u8, offset: u64, record: [u32; 3], class: Class, changed: bool, shown: impl FnOnce() -> u64) {
        let i = self.tables.iter().position(|t| t.0 == parameter).unwrap_or_else(|| {
            // (No key is 0: a table without a record that counts has the seed alone.)
            let seed = Table { at: self.at, records: 1, sure: mix(self.epoch) | 1, rest: 1, ..Table::default() };
            self.tables.push((parameter, seed));
            self.tables.len() - 1
        });
        let t = &mut self.tables[i].1;
        let what = if class == Class::Empty { 0 } else { mix(u64::from(record[1]) | u64::from(record[2]) << 32) };
        // (A sum: programs may read one table in another order.)
        let key = mix(what ^ (offset << 1 | 1));
        t.records = t.records.wrapping_add(key);
        t.slots += 1;
        t.changed += u16::from(changed);
        if class == Class::Constant {
            t.flags |= CONSTANT;
            t.changed_constants += u16::from(changed);
            self.constants.push(what);
        } else {
            t.rest = t.rest.wrapping_add(key);
            if class != Class::Empty {
                t.flags |= match class {
                    Class::Usual => USUAL,
                    Class::Texture => OTHER | TEXTURE,
                    _ => OTHER,
                };
            }
        }
        if t.sure != 0 {
            t.sure = match class {
                Class::Texture if changed => 0,
                Class::Texture => t.sure.wrapping_add(mix(key ^ mix(shown()))) | 1,
                _ => t.sure.wrapping_add(key) | 1,
            };
        }
    }

    pub(crate) fn done(self) {
        thread_local! {
            static MINE: Own = {
                let own = Own::default();
                lock(&ALL).push(own.clone());
                own
            };
        }
        MINE.with(|mine| {
            let notes = &mut lock(mine)[self.which];
            notes.tables.extend(self.tables.iter().map(|t| t.1));
            notes.constants.extend_from_slice(&self.constants);
        });
    }
}

/// Goes through the pair noted last once its lists are recorded, on a thread of its own.
fn settled(frame: u64) {
    let pending = PENDING.load(Relaxed);
    if pending == 0 || frame < pending - 1 + SETTLED || PENDING.compare_exchange(pending, 0, Relaxed, Relaxed).is_err() {
        return;
    }
    let work = || {
        let mut both = [Notes::default(), Notes::default()];
        for own in lock(&ALL).iter() {
            let mut own = lock(own);
            for (all, own) in both.iter_mut().zip(own.iter_mut()) {
                all.tables.append(&mut own.tables);
                all.constants.append(&mut own.constants);
            }
        }
        let [before, mut now] = both;
        lock(&SUMS).add(&before, &mut now);
    };
    // (Without a thread the notes stay, and are counted with the next pair's.)
    let _ = std::thread::Builder::new().name("victory-table-repeats".into()).spawn(work);
}

/// Changed slots: all, in tables met in the frame, and of the others in tables met the frame before; at most and at least.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Repeats {
    changed: u64,
    most: [u64; 2],
    least: [u64; 2],
}

#[derive(Debug, Default)]
struct Sums {
    frames: u64,
    /// Tables without a constant and with one.
    by: [Repeats; 2],
    /// Of tables with constants and others: the changed slots that are no constants, and those of a rest met before.
    mixed: Repeats,
    /// Tables without a texture (`most` alone).
    plain: Repeats,
    /// Changed slots in tables whose records were met but that are not sure: for a changed texture, and for the epoch or a level.
    unsure: [u64; 2],
    usual: u64,
    /// Constants read, and those the frame before had.
    constants: [u64; 2],
    tables: u64,
    slots: u64,
    different: u64,
    room: u64,
}

static SUMS: Mutex<Sums> = Mutex::new(Sums {
    frames: 0,
    by: [Repeats { changed: 0, most: [0; 2], least: [0; 2] }; 2],
    mixed: Repeats { changed: 0, most: [0; 2], least: [0; 2] },
    plain: Repeats { changed: 0, most: [0; 2], least: [0; 2] },
    unsure: [0; 2],
    usual: 0,
    constants: [0; 2],
    tables: 0,
    slots: 0,
    different: 0,
    room: 0,
});

/// Keys met: in the frame before, and in this one so far.
struct Met {
    before: HashSet<u64>,
    now: HashSet<u64>,
}

impl Met {
    fn new(before: &Notes, key: impl Fn(&Table) -> Option<u64>) -> Met {
        Met { before: before.tables.iter().filter(|t| t.flags & USUAL == 0).filter_map(key).collect(), now: HashSet::new() }
    }

    /// Whether `key` was met: in the frame (0), or, if not, in the frame before (1).
    fn meet(&mut self, key: u64) -> Option<usize> {
        if !self.now.insert(key) { Some(0) } else { self.before.contains(&key).then_some(1) }
    }
}

impl Sums {
    fn add(&mut self, before: &Notes, now: &mut Notes) {
        if before.tables.is_empty() || now.tables.is_empty() {
            return;
        }
        now.tables.sort_by_key(|t| t.at);
        let mixed = |t: &Table| t.flags & (CONSTANT | OTHER) == CONSTANT | OTHER;
        let mut records = Met::new(before, |t| Some(t.records));
        let mut sure = Met::new(before, |t| (t.sure != 0).then_some(t.sure));
        let mut rest = Met::new(before, |t| mixed(t).then_some(t.rest));
        self.frames += 1;
        for t in &now.tables {
            let changed = u64::from(t.changed);
            self.tables += 1;
            self.slots += u64::from(t.slots);
            if t.flags & USUAL != 0 {
                self.usual += changed;
                continue;
            }
            if !records.now.contains(&t.records) {
                self.different += 1;
                self.room += u64::from(t.slots);
            }
            let by = &mut self.by[usize::from(t.flags & CONSTANT != 0)];
            by.changed += changed;
            let met = records.meet(t.records);
            let surely = if t.sure == 0 { None } else { sure.meet(t.sure) };
            if let Some(when) = met {
                by.most[when] += changed;
            }
            if let Some(when) = surely {
                by.least[when] += changed;
            }
            if met.is_some() && surely.is_none() {
                self.unsure[usize::from(t.sure != 0)] += changed;
            }
            if t.flags & TEXTURE == 0 {
                self.plain.changed += changed;
                if let Some(when) = met {
                    self.plain.most[when] += changed;
                }
            }
            if mixed(t) {
                let others = changed - u64::from(t.changed_constants);
                self.mixed.changed += others;
                if let Some(when) = rest.meet(t.rest) {
                    self.mixed.most[when] += others;
                }
            }
        }
        let known: HashSet<u64> = before.constants.iter().copied().collect();
        self.constants[0] += now.constants.len() as u64;
        self.constants[1] += now.constants.iter().filter(|c| known.contains(c)).count() as u64;
    }

    fn line(&self) -> String {
        let frames = self.frames.max(1) as f64;
        let share = |part: u64, of: u64| 100.0 * part as f64 / of.max(1) as f64;
        let repeats = |r: &Repeats| {
            format!(
                "{:.0} changed slots a frame, of them in tables met earlier in the frame {:.0}..{:.0} %, in the frame before {:.0}..{:.0} %",
                r.changed as f64 / frames,
                share(r.least[0], r.changed),
                share(r.most[0], r.changed),
                share(r.least[1], r.changed),
                share(r.most[1], r.changed)
            )
        };
        let sum = |a: [u64; 2], b: [u64; 2]| [a[0] + b[0], a[1] + b[1]];
        let [without, with] = &self.by;
        let all = Repeats { changed: without.changed + with.changed, most: sum(without.most, with.most), least: sum(without.least, with.least) };
        format!(
            "table repeats ({SWITCH}=1; {} frames counted): {}; of the changed slots {:.0} % are met but not sure for a changed texture, {:.0} % for the wraps' epoch or a level alone; \
             tables without textures: {:.0} changed slots, met earlier in the frame up to {:.0} %, in the frame before up to {:.0} %; tables without constants: {}; with constants ({:.0} % of the changed slots): {}; \
             of tables with constants and others, the others: {:.0} changed slots, a rest met earlier in the frame up to {:.0} %, in the frame before up to {:.0} %; \
             constants read {:.0} times a frame, {:.0} % of the times ones the frame before had; {:.0} tables a frame, {:.0} different, {:.1} slots each, {:.0} slots for all the different ones; \
             left out: {:.0} changed slots in tables with a view the usual way makes",
            self.frames,
            repeats(&all),
            share(self.unsure[0], all.changed),
            share(self.unsure[1], all.changed),
            self.plain.changed as f64 / frames,
            share(self.plain.most[0], self.plain.changed),
            share(self.plain.most[1], self.plain.changed),
            repeats(without),
            share(with.changed, all.changed),
            repeats(with),
            self.mixed.changed as f64 / frames,
            share(self.mixed.most[0], self.mixed.changed),
            share(self.mixed.most[1], self.mixed.changed),
            self.constants[0] as f64 / frames,
            share(self.constants[1], self.constants[0]),
            self.tables as f64 / frames,
            self.different as f64 / frames,
            self.slots as f64 / self.tables.max(1) as f64,
            self.room as f64 / frames,
            self.usual as f64 / frames
        )
    }
}

/// The parts of a slot made from its record, in their order.
pub(crate) const READ: usize = 0;
pub(crate) const SHAPE: usize = 1;
pub(crate) const PAGES: usize = 2;
pub(crate) const WRAP: usize = 3;
pub(crate) const MAKE: usize = 4;
pub(crate) const TAKE: usize = 5;
pub(crate) const SIDE: usize = 6;
pub(crate) const HELD: usize = 7;
pub(crate) const ENTRY: usize = 8;
pub(crate) const TABLES: usize = 9;
pub(crate) const KEY: usize = 10;
const PARTS: usize = 11;
const PART_NAMES: [&str; PARTS] = [
    "reading the record and the key",
    "shape and words",
    "naming the pages",
    "finding the wrap",
    "putting it together",
    "taking it apart",
    "noting the wrap and stand-in",
    "what the slot held",
    "the entry",
    "address and stride tables",
    "the key",
];

/// Constants and buffers, and those written light (`VICTORY_SLOT_LIGHT`) apart.
const KINDS: usize = 4;
const KIND_NAMES: [&str; KINDS] = ["constants", "buffers", "constants written light", "buffers written light"];
/// Of slots timed by part, by kind: how many, and the clock's steps in each part.
static PART_STEPS: [[AtomicU64; PARTS + 1]; KINDS] = [const { [const { AtomicU64::new(0) }; PARTS + 1] }; KINDS];
/// Of slots timed as a whole: how many, and the steps.
static WHOLE_STEPS: [[AtomicU64; 2]; KINDS] = [const { [const { AtomicU64::new(0) }; 2] }; KINDS];

/// A slot being timed, by part or as a whole.
pub(crate) struct Parts {
    last: u64,
    whole: bool,
    steps: [u64; PARTS],
}

/// The processor's counter, once all before it is done.
#[cfg(any(target_arch = "aarch64", target_arch = "arm64ec"))]
#[inline]
fn steps() -> u64 {
    let count: u64;
    // SAFETY: waits for the instructions before it and reads a counter user code may read.
    unsafe { std::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) count, options(nostack, preserves_flags)) };
    count
}

/// The processor's counter, once all before it is done.
#[cfg(target_arch = "x86_64")]
#[inline]
fn steps() -> u64 {
    // SAFETY: every x86-64 has both.
    unsafe {
        std::arch::x86_64::_mm_lfence();
        std::arch::x86_64::_rdtsc()
    }
}

/// The counter and the clock when the first slot or sync was timed.
static CLOCKS: OnceLock<(Instant, u64)> = OnceLock::new();

/// How many ns a step of the counter is, by the clock since [`CLOCKS`]; `None` for the first moment.
fn step_ns() -> Option<f64> {
    let (at, first) = CLOCKS.get()?;
    let (passed, count) = (at.elapsed(), steps().saturating_sub(*first));
    (passed > Duration::from_millis(100) && count > 0).then(|| passed.as_nanos() as f64 / count as f64)
}

/// What one reading of the counter costs, in its steps.
fn reading() -> f64 {
    static COST: OnceLock<f64> = OnceLock::new();
    *COST.get_or_init(|| {
        const TIMES: u32 = 4096;
        // (The best of a few: a thread put off meanwhile is no cost of a reading.)
        let one = || {
            let from = steps();
            let mut last = from;
            for _ in 0..TIMES {
                last = std::hint::black_box(steps());
            }
            last.saturating_sub(from) as f64 / f64::from(TIMES)
        };
        (0..5).map(|_| one()).fold(f64::INFINITY, f64::min)
    })
}

/// Whether the thread's next of these, by its count `met`, is timed: the count's place in [`TIMED`], in frames not counted.
#[inline]
fn turn(met: &'static std::thread::LocalKey<Cell<u32>>) -> Option<u32> {
    let n = met.get();
    met.set(n.wrapping_add(1));
    let place = n % TIMED;
    (place % (TIMED / 2) == 0 && counted(crate::frame::current()).is_none()).then_some(place)
}

/// A changed slot is about to be made, perhaps from its record: of [`TIMED`] of the thread's one is timed by part and one as
/// a whole, in frames not counted. (One not made from its record is let go and counts for nothing.)
#[inline]
pub(crate) fn parts() -> Option<Parts> {
    if !on() {
        return None;
    }
    thread_local! {
        static MET: Cell<u32> = const { Cell::new(0) };
    }
    let place = turn(&MET)?;
    CLOCKS.get_or_init(|| (Instant::now(), steps()));
    Some(Parts { last: steps(), whole: place != 0, steps: [0; PARTS] })
}

/// Part `which` of the slot is done.
#[inline]
pub(crate) fn part(parts: &mut Option<Parts>, which: usize) {
    if let Some(p) = parts
        && !p.whole
    {
        let now = steps();
        p.steps[which] = now.saturating_sub(p.last);
        p.last = now;
    }
}

/// The slot is written, light or not (`VICTORY_SLOT_LIGHT`).
#[inline]
pub(crate) fn parts_done(parts: &mut Option<Parts>, constant: bool, light: bool) {
    let Some(p) = parts.take() else { return };
    let kind = usize::from(!constant) + 2 * usize::from(light);
    if p.whole {
        let took = steps().saturating_sub(p.last);
        WHOLE_STEPS[kind][0].fetch_add(1, Relaxed);
        WHOLE_STEPS[kind][1].fetch_add(took, Relaxed);
        return;
    }
    let into = &PART_STEPS[kind];
    into[PARTS].fetch_add(1, Relaxed);
    for (sum, took) in into.iter().zip(p.steps) {
        sum.fetch_add(took, Relaxed);
    }
}

/// `step`: ns of a step of the counter; `reading`: the steps a reading costs, in every part once. (Taken off the mean: a
/// step is longer than some parts.)
fn parts_line(sums: [[u64; PARTS + 1]; KINDS], whole: [[u64; 2]; KINDS], step: f64, reading: f64) -> String {
    let mean = |sum: u64, n: u64| ((sum as f64 / n.max(1) as f64 - reading) * step).max(0.0);
    let of = |n: [u64; PARTS + 1], whole: [u64; 2]| {
        let each: Vec<String> = PART_NAMES.iter().zip(n).map(|(name, took)| format!("{name} {:.0}", mean(took, n[PARTS]))).collect();
        format!("{:.0} ns a slot ({} timed); by part ({} others): {}", mean(whole[1], whole[0]), whole[0], n[PARTS], each.join(", "))
    };
    let kinds: Vec<String> = (0..KINDS).filter(|&k| sums[k][PARTS] + whole[k][0] > 0).map(|k| format!("{} {}", KIND_NAMES[k], of(sums[k], whole[k]))).collect();
    format!(
        "slots made from their records ({SWITCH}=1, one in {TIMED}; a step of the counter {step:.1} ns, a reading {:.1} ns, taken off): {}",
        reading * step,
        kinds.join("; ")
    )
}

/// The parts of a sync, one call that makes changed slots.
pub(crate) const REST: usize = 0;
pub(crate) const BUILDING: usize = 1;
pub(crate) const STRIPES: usize = 2;
pub(crate) const SLOTS: usize = 3;
pub(crate) const USES: usize = 4;
const SYNC_PARTS: usize = 5;

/// Of syncs timed: how many, their changed slots, their readings of the clock, the steps of each part.
static SYNC_STEPS: [AtomicU64; 3 + SYNC_PARTS] = [const { AtomicU64::new(0) }; 3 + SYNC_PARTS];

/// A sync being timed; poured out when it ends.
pub(crate) struct Sync {
    last: u64,
    slots: u64,
    readings: [u64; SYNC_PARTS],
    steps: [u64; SYNC_PARTS],
}

/// A sync of `slots` changed slots begins: one in [`TIMED`] of the thread's is timed, in frames not counted.
#[inline]
pub(crate) fn sync(slots: usize) -> Option<Sync> {
    if !on() {
        return None;
    }
    thread_local! {
        static MET: Cell<u32> = const { Cell::new(0) };
    }
    turn(&MET).filter(|&place| place == 0)?;
    CLOCKS.get_or_init(|| (Instant::now(), steps()));
    Some(Sync { last: steps(), slots: slots as u64, readings: [0; SYNC_PARTS], steps: [0; SYNC_PARTS] })
}

/// What the sync did since the last of these was `which`.
#[inline]
pub(crate) fn sync_part(sync: &mut Option<Sync>, which: usize) {
    if let Some(s) = sync {
        let now = steps();
        s.steps[which] += now.saturating_sub(s.last);
        s.readings[which] += 1;
        s.last = now;
    }
}

impl Drop for Sync {
    fn drop(&mut self) {
        self.steps[REST] += steps().saturating_sub(self.last);
        self.readings[REST] += 1;
        // (What the readings cost is taken off here, part by part: a sync has as many of them as stripes.)
        let took = |part: usize| (self.steps[part] as f64 - self.readings[part] as f64 * reading()).max(0.0) as u64;
        let head = [1, self.slots, self.readings.iter().sum()];
        for (sum, n) in SYNC_STEPS.iter().zip(head.into_iter().chain((0..SYNC_PARTS).map(took))) {
            sum.fetch_add(n, Relaxed);
        }
    }
}

/// `frames`: the frames the sums are over.
fn sync_line(sums: [u64; 3 + SYNC_PARTS], frames: u64, step: f64) -> String {
    let [syncs, slots, readings, parts @ ..] = sums;
    // One in TIMED of them, in all frames but two of every EVERY.
    let all = |n: u64| n as f64 * f64::from(TIMED) * EVERY as f64 / (EVERY - 2) as f64 / frames.max(1) as f64;
    let each = |part: usize| parts[part] as f64 * step / slots.max(1) as f64;
    let total: u64 = parts.iter().sum();
    format!(
        "syncs of changed slots ({SWITCH}=1, one in {TIMED}: {syncs} timed, {:.1} readings each): about {:.0} a frame with {:.0} changed slots, {:.2} ms of work on all threads together; \
         ns for each slot, of any kind: {:.0}, of them making the slots {:.0}, the stripes' locks {:.0}, BUILDING {:.0}, noting the wraps' uses {:.0}, the rest {:.0}",
        readings as f64 / syncs.max(1) as f64,
        all(syncs),
        all(slots),
        all(total) * step / 1e6,
        total as f64 * step / slots.max(1) as f64,
        each(SLOTS),
        each(STRIPES),
        each(BUILDING),
        each(USES),
        each(REST),
    )
}

/// The lines, with the frame summary; nothing without the switch.
pub(crate) fn log() {
    if !on() {
        return;
    }
    static SAID: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let frame = crate::frame::current();
    let frames = {
        let mut said = lock(&SAID);
        if said.is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(5)) {
            return;
        }
        let before = said.replace((Instant::now(), frame));
        // (The first line is over the frames since the start.)
        frame.saturating_sub(before.map_or(0, |(_, frame)| frame))
    };
    let sums = std::mem::take(&mut *lock(&SUMS));
    if sums.frames > 0 {
        tracing::info!("{}", sums.line());
    }
    let Some(step) = step_ns() else { return };
    let parts = PART_STEPS.each_ref().map(|k| k.each_ref().map(|n| n.swap(0, Relaxed)));
    let whole = WHOLE_STEPS.each_ref().map(|k| k.each_ref().map(|n| n.swap(0, Relaxed)));
    if parts.iter().any(|k| k[PARTS] > 0) || whole.iter().any(|k| k[0] > 0) {
        tracing::info!("{}", parts_line(parts, whole, step, reading()));
    }
    let syncs = SYNC_STEPS.each_ref().map(|n| n.swap(0, Relaxed));
    if syncs[0] > 0 {
        tracing::info!("{}", sync_line(syncs, frames, step));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(at: u64, epoch: u64) -> Stage {
        Stage { which: 0, at, epoch, tables: Vec::new(), constants: Vec::new() }
    }

    fn notes(stages: Vec<Stage>) -> Notes {
        let mut n = Notes::default();
        for s in stages {
            n.tables.extend(s.tables.iter().map(|t| t.1));
            n.constants.extend(s.constants);
        }
        n
    }

    /// A table of a constant and a buffer, both changed.
    fn mixed(at: u64, constant: u32, buffer: u32) -> Stage {
        let mut s = stage(at, 7);
        s.slot(2, 0, [1, constant, 1], Class::Constant, true, || 0);
        s.slot(2, 32, [1, buffer, 2], Class::Buffer, true, || 0);
        s
    }

    /// The order the slots are read in does not matter; the offset, the record and the parameter do.
    #[test]
    fn a_key_is_what_the_table_says() {
        let of = |slots: &[(u8, u64, u32)]| {
            let mut s = stage(0, 1);
            slots.iter().for_each(|&(p, offset, i)| s.slot(p, offset, [1, i, 9], Class::Buffer, true, || 0));
            s.tables.iter().map(|t| t.1.records).collect::<Vec<_>>()
        };
        assert_eq!(of(&[(0, 0, 5), (0, 32, 6)]), of(&[(0, 32, 6), (0, 0, 5)]));
        assert_ne!(of(&[(0, 0, 5), (0, 32, 6)]), of(&[(0, 0, 6), (0, 32, 5)]));
        assert_ne!(of(&[(0, 0, 5)]), of(&[(0, 32, 5)]));
        assert_eq!(of(&[(0, 0, 5), (1, 0, 5)]).len(), 2);
    }

    /// Met in the frame, met the frame before, and new; and without the constant, which is new each frame, the rest repeats.
    #[test]
    fn repeats_are_told_apart() {
        let before = notes(vec![mixed(1, 10, 50), mixed(2, 11, 51)]);
        // As one before; the same again; the constant alone new; all new.
        let mut now = notes(vec![mixed(4, 10, 50), mixed(3, 10, 50), mixed(5, 12, 51), mixed(6, 13, 53)]);
        let mut sums = Sums::default();
        sums.add(&before, &mut now);
        assert_eq!(sums.by[1], Repeats { changed: 8, most: [2, 2], least: [2, 2] });
        assert_eq!(sums.by[0], Repeats::default());
        assert_eq!((sums.mixed.changed, sums.mixed.most), (4, [1, 2]));
        assert_eq!((sums.plain.changed, sums.plain.most, sums.unsure), (8, [2, 2], [0, 0]));
        assert_eq!((sums.constants, sums.tables, sums.different, sums.room), ([4, 2], 4, 3, 6));
        let line = sums.line();
        assert!(line.contains("8 changed slots a frame, of them in tables met earlier in the frame 25..25 %, in the frame before 25..25 %"), "{line}");
    }

    /// A changed texture's level is not known, and a wrap that came since makes every key another one: neither is sure.
    #[test]
    fn the_least_counts_only_what_is_sure() {
        let texture = |at, epoch, changed, level| {
            let mut s = stage(at, epoch);
            s.slot(0, 0, [1, 3, 3], Class::Texture, changed, || level);
            s.slot(0, 32, [1, 4, 4], Class::Buffer, true, || 0);
            s
        };
        let least = |before: Stage, now: Stage| {
            let mut sums = Sums::default();
            sums.add(&notes(vec![before]), &mut notes(vec![now]));
            assert_eq!(sums.plain, Repeats::default());
            (sums.by[0].most[1] > 0, sums.by[0].least[1] > 0, sums.unsure.map(|n| n > 0))
        };
        assert_eq!(least(texture(0, 1, false, 2), texture(1, 1, false, 2)), (true, true, [false, false]));
        assert_eq!(least(texture(0, 1, false, 2), texture(1, 1, false, 0)), (true, false, [false, true]));
        assert_eq!(least(texture(0, 1, false, 2), texture(1, 2, false, 2)), (true, false, [false, true]));
        assert_eq!(least(texture(0, 1, true, 2), texture(1, 1, true, 2)), (true, false, [true, false]));
    }

    /// Tables with a view the usual way makes are left out.
    #[test]
    fn the_usual_ways_tables_are_apart() {
        let table = |at| {
            let mut s = stage(at, 1);
            s.slot(0, 0, [1, 3, 3], Class::Usual, true, || 0);
            s
        };
        let mut sums = Sums::default();
        sums.add(&notes(vec![table(0)]), &mut notes(vec![table(1)]));
        assert_eq!((sums.usual, sums.by, sums.different), (1, [Repeats::default(); 2], 0));
    }

    #[test]
    fn two_frames_of_sixty_four_are_counted() {
        assert_eq!([0, 1, 63, 64, 65, 66, 128].map(counted), [None, None, None, Some(0), Some(1), None, Some(0)]);
    }

    #[test]
    fn the_parts_are_said_by_kind() {
        // Two slots by part, 10 steps of 2 ns more each part; a reading takes 3 steps. Four as a whole, 103 steps each.
        let mut constants: [u64; PARTS + 1] = std::array::from_fn(|k| 2 * (10 * k as u64 + 3));
        constants[PARTS] = 2;
        let none = [0; PARTS + 1];
        let line = parts_line([constants, none, none, none], [[4, 412], [0; 2], [1, 53], [0; 2]], 2.0, 3.0);
        assert!(line.contains("a reading 6.0 ns"), "{line}");
        assert!(line.contains("constants 200 ns a slot (4 timed); by part (2 others): reading the record and the key 0, shape and words 20,"), "{line}");
        assert!(line.contains("the key 200; constants written light 100 ns a slot (1 timed)") && !line.contains("buffers"), "{line}");
    }

    /// 31 syncs timed over 64 frames stand for 64 times as many, and for the two frames not timed.
    #[test]
    fn the_syncs_are_said_by_frame_and_by_slot() {
        let line = sync_line([31, 310, 62, 310, 620, 310, 3100, 620], 64, 2.0);
        assert!(line.contains("about 32 a frame with 320 changed slots, 0.01 ms of work"), "{line}");
        assert!(line.contains("of any kind: 32, of them making the slots 20, the stripes' locks 2, BUILDING 4, noting the wraps' uses 4, the rest 2"), "{line}");
    }

    /// The counter runs, a reading of it costs something and not much, and its step comes out by the clock.
    #[test]
    fn the_counter_runs() {
        CLOCKS.get_or_init(|| (Instant::now(), steps()));
        let from = steps();
        std::thread::sleep(Duration::from_millis(150));
        assert!(steps() > from);
        let step = step_ns().expect("past the first moment");
        assert!(step > 0.01 && step < 1000.0, "{step} ns a step");
        assert!(reading() >= 0.0 && reading() * step < 5000.0, "{} ns a reading", reading() * step);
    }
}
