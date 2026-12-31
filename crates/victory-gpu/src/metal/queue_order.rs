//! mac: `VICTORY_QUEUE_ORDER=1|2|3` (log only, off by default): whether the
//! title's compute lists run as late with us as its console would run them,
//! or behind graphics lists that would there have run beside them.
//!
//! A list of a compute queue starts, on the console, as soon as a graphics
//! list has written the value it waits for. Here the pump ([`crate::hold`])
//! gives every ready segment of the graphics queue to the one Metal queue
//! first, and the compute segment behind them: what those graphics segments
//! read of what the compute writes is the frame's before. This counts them.
//!
//! Every segment gets a number as the pump gives it. Of a segment two
//! distances are counted, in graphics segments with commands:
//!
//! - `gap` (of one with a wait whose writer is known): those between the
//!   segment that wrote the value it waits for and this one;
//! - `late`: those since it could have run: since the latest of that write,
//!   the title's call that submitted it, and the segment before it in its own
//!   queue. (A list submitted when graphics lists had gone already has a gap
//!   on the console too, but is not late.) **More than 0 is no fault yet**:
//!   on the console those would have run beside it. It is the list of the
//!   suspects; whether one of them read what the compute was still to write
//!   is said by the value 2 or 3.
//!
//! The writer is the first of the writes from which on the wait held. One
//! whose value no segment seen here wrote is `unknown` (the processor's, or
//! from before): its `late` is counted from the other two. Fence Waits are
//! not seen: a segment behind one may be told later than it was. `lost`: given,
//! but not known to have been submitted: to be 0, else no number here holds. `held`: from
//! the title's `ExecuteCommandLists` to the pump's giving it.
//!
//! `2`: with every late compute segment, which graphics segments of its
//! lateness touch what it touches ([`crate::list::queue_reads`]), as far as
//! root views, tables and targets tell. `3`: the resources programs take from
//! the heap too, by the translations of `VICTORY_LIGHT_SETS` (their own key
//! of the cache: to be warmed first). Both read every fourth frame's lists,
//! and turn off what `VICTORY_FRAME_SEAM` does (`VICTORY_ARGS_PLAN`, small
//! passes as kernels, `VICTORY_METAL_SUBMIT_AHEAD`): no times by them. `1`
//! changes nothing of what is recorded or given.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::hold::ValueWait;
use crate::list::queue_reads::{Case, Side};

/// `VICTORY_QUEUE_ORDER`'s value, 0 to 3.
pub(crate) fn level() -> u8 {
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let level = rule(std::env::var("VICTORY_QUEUE_ORDER").ok().as_deref());
        if level != 0 {
            tracing::info!(level, "VICTORY_QUEUE_ORDER: how many graphics segments go before a compute segment that could have run (\"queue order\" lines, every 5 s; log only). late above 0 is no fault by itself: the console would run those beside it; only readers of what the compute writes are (\"queue order reads\", values 2 and 3)");
        }
        level
    })
}

fn rule(value: Option<&str>) -> u8 {
    value.and_then(|v| v.trim().parse().ok()).filter(|n| (1..=3).contains(n)).unwrap_or(0)
}

pub(crate) fn on() -> bool {
    level() != 0
}

/// The most graphics segments and writes looked back over.
const BACK: usize = 4096;
/// Of those, the last ones of which what they touch is kept.
const SIDES: usize = 256;
/// The most late segments kept for a line's counting.
const CASES: usize = 4096;
/// The writes kept of an address.
const WRITES: usize = 8;
/// The addresses kept before the old ones go.
const ADDRESSES: usize = 1 << 16;
/// The waits said with their numbers.
const LARGEST: usize = 3;

/// A segment, as the pump gives it.
pub(crate) struct Given<'a> {
    /// Tells it from the others under way.
    pub(crate) id: usize,
    pub(crate) waits: &'a [ValueWait],
    /// The values it stores at its end: address, value, bytes.
    pub(crate) writes: Vec<(u64, u64, usize)>,
    /// It has commands for the GPU.
    pub(crate) commands: bool,
}

/// A segment the title submitted and the pump has not given yet.
struct Waiting {
    id: usize,
    /// The number of the last one given then.
    after: u64,
    since: Instant,
    side: Option<Arc<Side>>,
}

#[derive(Default)]
struct Queue {
    kind: u32,
    waiting: VecDeque<Waiting>,
    /// The number of its last one given.
    last: u64,
}

struct Write {
    seq: u64,
    value: u64,
    bytes: usize,
    compute: bool,
}

/// What decides since when a segment could have run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Since {
    Write,
    Call,
    Queue,
}

/// 0, 1, 2-3, 4-7, 8 and more; and the most.
#[derive(Default, Debug, PartialEq, Eq)]
struct Spread([u64; 5], u64);

impl Spread {
    fn add(&mut self, n: u64) {
        let at = match n {
            0 => 0,
            1 => 1,
            2..=3 => 2,
            4..=7 => 3,
            _ => 4,
        };
        self.0[at] += 1;
        self.1 = self.1.max(n);
    }
}

impl std::fmt::Display for Spread {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let [a, b, c, d, e] = self.0;
        write!(f, "0={a} 1={b} 2-3={c} 4-7={d} 8+={e}, largest={}", self.1)
    }
}

/// One type of queue since the last line.
#[derive(Default)]
struct Row {
    segments: u64,
    with_wait: u64,
    known: u64,
    unknown: u64,
    /// Of `known`, those whose value a compute segment wrote.
    by_compute: u64,
    gap: Spread,
    late: Spread,
    held_us: Vec<u32>,
}

/// A late compute segment, for the line.
struct Late {
    late: u64,
    since: Since,
    from: u64,
    seq: u64,
    address: u64,
}

#[derive(Default)]
struct State {
    seq: u64,
    /// The numbers of the graphics segments with commands, and what they touch.
    graphics: VecDeque<(u64, Option<Arc<Side>>)>,
    queues: HashMap<usize, Queue>,
    writes: HashMap<u64, VecDeque<Write>>,
    /// Graphics, compute.
    rows: [Row; 2],
    others: u64,
    /// Given, but not known to have been submitted.
    lost: u64,
    largest: Vec<Late>,
    /// For [`crate::list::queue_reads`] (values 2 and 3).
    cases: Vec<Case>,
    /// Whether they are kept.
    sides: bool,
    sides_ns: u64,
}

impl State {
    fn pushed(&mut self, queue: usize, kind: u32, id: usize, since: Instant, side: Option<Arc<Side>>) {
        let after = self.seq;
        let q = self.queues.entry(queue).or_default();
        q.kind = kind;
        q.waiting.push_back(Waiting { id, after, since, side });
    }

    /// The write from which on `wait` held: its number, and whether a compute
    /// segment's.
    fn writer(&self, wait: &ValueWait) -> Option<(u64, bool)> {
        let of = self.writes.get(&wait.address)?;
        of.iter()
            .rev()
            .take_while(|w| w.bytes >= usize::from(wait.bytes) && wait.holds_for(w.value) == Some(true))
            .last()
            .map(|w| (w.seq, w.compute))
    }

    /// How many graphics segments went after `from`.
    fn since(&self, from: u64) -> usize {
        self.graphics.len() - self.graphics.partition_point(|&(seq, _)| seq <= from)
    }

    /// `given` is the next to go to the GPU, of `queue` if that is known.
    fn given(&mut self, queue: Option<usize>, given: &Given, now: Instant) {
        self.seq += 1;
        let seq = self.seq;
        let first = |q: &Queue| q.waiting.front().is_some_and(|w| w.id == given.id);
        // (Order within a queue never changes: it is the first of its queue.)
        let queue = queue.filter(|q| self.queues.get(q).is_some_and(first)).or_else(|| self.queues.iter().find(|(_, q)| first(q)).map(|(&q, _)| q));
        let Some((kind, last, w)) = queue.and_then(|q| self.queues.get_mut(&q)).and_then(|q| {
            let w = q.waiting.pop_front()?;
            Some((q.kind, std::mem::replace(&mut q.last, seq), w))
        }) else {
            self.lost += 1;
            return;
        };
        let compute = kind == 2;
        if kind == 0 || compute {
            // The last of its waits to be met decides.
            let writers: Vec<_> = given.waits.iter().map(|wait| (wait.address, self.writer(wait))).collect();
            let met = writers.iter().filter_map(|&(address, w)| w.map(|(seq, compute)| (seq, compute, address))).max();
            let known = met.filter(|_| writers.iter().all(|(_, w)| w.is_some()));
            let (mut from, mut since) = (w.after, Since::Call);
            if last > from {
                (from, since) = (last, Since::Queue);
            }
            if let Some((at, ..)) = met.filter(|m| m.0 > from) {
                (from, since) = (at, Since::Write);
            }
            let late = self.since(from) as u64;
            let gap = known.map(|(at, by_compute, _)| (self.since(at) as u64, by_compute));
            let row = &mut self.rows[usize::from(compute)];
            row.segments += 1;
            row.held_us.push(now.saturating_duration_since(w.since).as_micros().min(u128::from(u32::MAX)) as u32);
            if !given.waits.is_empty() {
                row.with_wait += 1;
                match gap {
                    Some((gap, by_compute)) => {
                        row.known += 1;
                        row.by_compute += u64::from(by_compute);
                        if compute || by_compute {
                            row.gap.add(gap);
                        }
                    }
                    None => row.unknown += 1,
                }
            }
            if compute && given.commands {
                row.late.add(late);
                if late != 0 {
                    self.largest.push(Late { late, since, from, seq, address: met.map_or(0, |m| m.2) });
                    self.largest.sort_by(|a, b| b.late.cmp(&a.late));
                    self.largest.truncate(LARGEST);
                    let at = self.graphics.len() - late as usize;
                    // (Kept only: they are met on a thread of their own, not under this lock.)
                    if self.sides && self.cases.len() < CASES {
                        let from = at.max(self.graphics.len().saturating_sub(SIDES));
                        self.cases.push((w.side.clone(), self.graphics.range(from..).map(|(_, side)| side.clone()).collect()));
                    }
                }
            }
        } else {
            self.others += 1;
        }
        if kind == 0 && given.commands {
            self.graphics.push_back((seq, w.side));
            if let Some(old) = self.graphics.len().checked_sub(SIDES + 1) {
                self.graphics[old].1 = None;
            }
            if self.graphics.len() > BACK {
                self.graphics.pop_front();
            }
        }
        for &(address, value, bytes) in &given.writes {
            let of = self.writes.entry(address).or_default();
            of.push_back(Write { seq, value, bytes, compute });
            if of.len() > WRITES {
                of.pop_front();
            }
        }
        if self.writes.len() > ADDRESSES {
            self.writes.retain(|_, of| of.back().is_some_and(|w| w.seq + BACK as u64 > seq));
        }
    }

    /// The line, taking the counts.
    fn line(&mut self, frames: u64) -> String {
        let [gfx, compute] = &mut self.rows;
        let held = |row: &mut Row| {
            row.held_us.sort_unstable();
            let at = |k: usize| f64::from(row.held_us.get(k).copied().unwrap_or(0)) / 1e3;
            format!("held ms p50={:.2} max={:.2}", at(row.held_us.len() / 2), at(row.held_us.len().saturating_sub(1)))
        };
        let (held_compute, held_gfx) = (held(compute), held(gfx));
        let largest: Vec<String> = self
            .largest
            .iter()
            .map(|l| {
                let since = match l.since {
                    Since::Write => "write",
                    Since::Call => "call",
                    Since::Queue => "queue",
                };
                format!("{:#x} late={} since={since} from seq={} waiter seq={}", l.address, l.late, l.from, l.seq)
            })
            .collect();
        let line = format!(
            "queue order (5 s, {frames} frames): compute segments={} with a wait={} writer known={} unknown={}; late {}; gap {}; {}; \
             gfx segments={} with a wait={} writer known={} unknown={} of them on a compute segment's write={} gap {}; {}; \
             others={} lost={}; largest: {}",
            compute.segments,
            compute.with_wait,
            compute.known,
            compute.unknown,
            compute.late,
            compute.gap,
            held_compute,
            gfx.segments,
            gfx.with_wait,
            gfx.known,
            gfx.unknown,
            gfx.by_compute,
            gfx.gap,
            held_gfx,
            self.others,
            self.lost,
            if largest.is_empty() { "-".to_owned() } else { largest.join(", ") },
        );
        self.rows = Default::default();
        self.largest.clear();
        (self.others, self.lost) = (0, 0);
        line
    }
}

fn state() -> std::sync::MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The title submitted segment `id` to `queue`, of type `kind`, by a call that
/// began at `since`; `side`: what it touches (values 2 and 3).
pub(crate) fn pushed(queue: usize, kind: u32, id: usize, since: Instant, side: Option<Arc<Side>>) {
    state().pushed(queue, kind, id, since, side);
}

/// Values 2 and 3: a submission took `ns` to put together what its lists touch.
pub(crate) fn sides_took(ns: u64) {
    let mut s = state();
    s.sides = true;
    s.sides_ns += ns;
}

/// The pump gives these to the GPU, in this order (`queue`: of one queue).
pub(crate) fn given<'a>(queue: Option<usize>, segments: impl Iterator<Item = Given<'a>>) {
    let now = Instant::now();
    let mut s = state();
    for segment in segments {
        s.given(queue, &segment, now);
    }
}

/// The lines, every 5 s, from whichever thread has pumped then.
pub(crate) fn report() {
    static LAST: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let (now, frame) = (Instant::now(), crate::frame::current());
    let frames = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let (since, first) = *last.get_or_insert((now, frame));
        if now.duration_since(since) < Duration::from_secs(5) {
            return;
        }
        *last = Some((now, frame));
        frame.saturating_sub(first)
    };
    let (line, cases, sides_ns) = {
        let mut s = state();
        (s.line(frames), std::mem::take(&mut s.cases), std::mem::take(&mut s.sides_ns))
    };
    tracing::info!("{line}");
    if level() >= 2 {
        crate::list::queue_reads::say(cases, level() == 3, sides_ns);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hold::{Held, Item, Joining, World};
    use std::cell::RefCell;

    const GFX: usize = 1;
    const COMPUTE: usize = 2;

    fn ge(address: u64, reference: u64) -> ValueWait {
        ValueWait { address, bytes: 8, comparison: 7, reference, mask: u64::MAX }
    }

    /// A segment: its number, its waits, its writes.
    #[derive(Clone)]
    struct Fake(usize, Vec<ValueWait>, Vec<(u64, u64, usize)>);

    /// The calls of the title: each a queue and its segments, a pump after
    /// each; by the pump that joins pieces or the other.
    fn ran(calls: &[(usize, &[Fake])], joined: bool) -> State {
        let order = RefCell::new(State::default());
        let memory = RefCell::new(HashMap::<u64, u64>::new());
        let now = Instant::now();
        let mut held: Held<Fake> = Held::new();
        let give = |queue: Option<usize>, segments: &[Fake]| {
            for s in segments {
                order.borrow_mut().given(queue, &Given { id: s.0, waits: &s.1, writes: s.2.clone(), commands: true }, now);
                for &(at, value, _) in &s.2 {
                    memory.borrow_mut().insert(at, value);
                }
            }
        };
        for &(queue, segments) in calls {
            for s in segments {
                order.borrow_mut().pushed(queue, if queue == GFX { 0 } else { 2 }, s.0, now, None);
                held.push(queue, Item::Segment(s.clone(), s.1.clone()));
            }
            let read = |at: u64, _: u8| Some(memory.borrow().get(&at).copied().unwrap_or(0));
            let leaves = |s: &Fake, wait: &ValueWait| s.2.iter().rev().find(|w| w.0 == wait.address).map(|w| wait.holds_for(w.1));
            let mut run_joined = |queue: Option<usize>, segments: Vec<(Fake, bool)>| {
                give(queue, &segments.into_iter().map(|(s, _)| s).collect::<Vec<_>>());
            };
            held.pump(&mut World {
                read: &read,
                fence: &|_| 0,
                run: &mut |queue, segments| give(Some(queue), &segments),
                signal: &mut |_, _| {},
                owed: &mut |_, _| false,
                ahead: false,
                met_ahead: &|_| false,
                joining: joined.then_some(Joining { leaves: &leaves, pending_leaves: None, can_join: &|_, _| true, run: &mut run_joined }),
            });
        }
        assert!(held.is_empty());
        order.into_inner()
    }

    #[test]
    fn the_switch_has_three_values() {
        assert_eq!([None, Some(""), Some("0"), Some("4"), Some("on")].map(rule), [0; 5]);
        assert_eq!([Some("1"), Some(" 2 "), Some("3")].map(rule), [1, 2, 3]);
    }

    /// Lada's case: a graphics list that writes the value, two more behind it
    /// in the same call, and a compute list held for the value.
    #[test]
    fn a_compute_list_behind_the_graphics_ones_is_late_by_them() {
        for joined in [false, true] {
            let mut s = ran(
                &[(COMPUTE, &[Fake(1, vec![ge(0x10, 5)], vec![])]), (GFX, &[Fake(2, vec![], vec![(0x10, 5, 8)]), Fake(3, vec![], vec![]), Fake(4, vec![], vec![])])],
                joined,
            );
            let row = &s.rows[1];
            assert_eq!((row.segments, row.with_wait, row.known, row.unknown), (1, 1, 1, 0), "joined {joined}");
            assert_eq!((&row.gap, &row.late), (&Spread([0, 0, 1, 0, 0], 2), &Spread([0, 0, 1, 0, 0], 2)), "joined {joined}");
            assert_eq!(s.largest.iter().map(|l| (l.address, l.late, l.since, l.from, l.seq)).collect::<Vec<_>>(), [(0x10, 2, Since::Write, 1, 4)]);
            assert_eq!(s.lost, 0);
            let line = s.line(100);
            assert!(line.contains("late 0=0 1=0 2-3=1 4-7=0 8+=0, largest=2;") && line.ends_with("largest: 0x10 late=2 since=write from seq=1 waiter seq=4"), "{line}");
            assert!(s.line(1).contains("compute segments=0 with a wait=0"), "the counts are taken");
        }
    }

    /// Graphics lists that had gone before the title submitted the compute
    /// list: a gap, but it is not late.
    #[test]
    fn a_list_submitted_after_them_is_not_late() {
        for joined in [false, true] {
            let s = ran(
                &[(GFX, &[Fake(1, vec![], vec![(0x10, 5, 8)]), Fake(2, vec![], vec![]), Fake(3, vec![], vec![])]), (COMPUTE, &[Fake(4, vec![ge(0x10, 5)], vec![])])],
                joined,
            );
            assert_eq!((s.rows[1].gap.1, &s.rows[1].late), (2, &Spread([1, 0, 0, 0, 0], 0)), "joined {joined}");
        }
    }

    /// What late segments touch is kept for the counting, of the last ones alone.
    #[test]
    fn late_segments_are_kept_for_the_counting() {
        let mut s = State { sides: true, ..State::default() };
        let now = Instant::now();
        s.pushed(COMPUTE, 2, 1, now, Some(Arc::default()));
        for id in 2..SIDES + 12 {
            s.pushed(GFX, 0, id, now, Some(Arc::default()));
            s.given(Some(GFX), &Given { id, waits: &[], writes: vec![], commands: true }, now);
        }
        assert_eq!(s.graphics.iter().filter(|g| g.1.is_some()).count(), SIDES);
        s.given(Some(COMPUTE), &Given { id: 1, waits: &[], writes: vec![], commands: true }, now);
        assert_eq!((s.largest[0].late, s.largest[0].since), (SIDES as u64 + 10, Since::Call));
        let (compute, before) = &s.cases[0];
        assert!(compute.is_some() && before.len() == SIDES && before.iter().all(Option::is_some));
    }

    /// The write that met the wait counts, not a later one that meets it too;
    /// a value the processor wrote has no writer.
    #[test]
    fn the_first_write_that_meets_a_wait_is_its_writer() {
        let mut s = State::default();
        let now = Instant::now();
        let mut go = |queue: usize, id: usize, waits: &[ValueWait], writes: Vec<(u64, u64, usize)>| {
            s.pushed(queue, if queue == GFX { 0 } else { 2 }, id, now, None);
            s.given(Some(queue), &Given { id, waits, writes, commands: true }, now);
        };
        for (id, value) in [(1, 7), (2, 4), (3, 5), (4, 6)] {
            go(GFX, id, &[], vec![(0x10, value, 8)]);
        }
        go(COMPUTE, 5, &[ge(0x10, 5)], vec![(0x20, 1, 8)]);
        go(COMPUTE, 6, &[ge(0x99, 1)], vec![]);
        go(GFX, 7, &[ge(0x20, 1)], vec![]);
        let [gfx, compute] = &s.rows;
        // After 3, which wrote 5: one graphics segment, 4.
        assert_eq!((&compute.gap, compute.known, compute.unknown), (&Spread([0, 1, 0, 0, 0], 1), 1, 1));
        assert_eq!((gfx.with_wait, gfx.by_compute, &gfx.gap), (1, 1, &Spread([1, 0, 0, 0, 0], 0)));
    }
}
