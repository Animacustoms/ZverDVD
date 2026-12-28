//! mac: `VICTORY_METAL_OCCLUSION_QUERIES=1` or `=count` (off by default), Metal's lists: the title's visibility
//! queries (occlusion and binary occlusion) answered by the GPU, where they are all told "visible" without it
//! (`list.rs`, `query_value`; how many there are: `crate::queries`).
//!
//! From WinMac #313 by froziiik (GPL-3.0-or-later): a query's draws are counted by Metal
//! (`setVisibilityResultMode:offset:`) in stretches, each with a count of its own in a shared buffer. A stretch ends
//! where a query begins or ends and where the pass does, and its count goes to every query open over it. What becomes of
//! a query is written down as steps among the list's bottom-of-pipe writes (`Segment::after`), so they are taken in the
//! order of submission once the GPU is done, and a query's place used twice in one submission has the right answer each
//! time. Of our own: `=count`; one buffer a pass; a count the GPU did not write is not a zero; and a query any draw of
//! which was not recorded, or was left out by the bridge, is never "hidden"; nor is one of a list that was sent again
//! while its first run was not paid for (both runs count into one buffer). One draw left out only the GPU sees: a pulled
//! mesh draw with no room in its ring (`VICTORY_METAL_MESH_PULL`: "overflows" in the bridge's line). Once that line has
//! any, the bridge calls no pass's counts whole for the rest of the run.
//!
//! `=count`: the same is done, the title is told "visible" as before. Both log, every 5 s in which a query was resolved,
//! how many the GPU saw something of, how many nothing, and how many it cannot say of.
//!
//! What stays as it was: the answers land when the submission is done, by the CPU. Work of the GPU's in the same or the
//! next submission that reads them there reads the ones before.

// The Windows build's lists (Metal's) are what use it.
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed},
};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const NAME: &str = "VICTORY_METAL_OCCLUSION_QUERIES";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    /// The GPU counts, the title is told "visible".
    Count,
    On,
}

fn read(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::On,
        Some("count") => Mode::Count,
        _ => Mode::Off,
    }
}

/// The switch, read once.
pub(crate) fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = read(std::env::var(NAME).ok().as_deref());
        match mode {
            Mode::Off => {}
            Mode::Count => tracing::info!("{NAME}=count: the GPU counts what the title's visibility queries see; the title is told \"visible\""),
            Mode::On => tracing::info!("{NAME}=1: the title's visibility queries are answered with what the GPU counted"),
        }
        mode
    })
}

/// What a query is answered without a count: a million samples, as without the switch.
pub(crate) const VISIBLE: u64 = 1 << 20;

/// In an answer: something of the query was not counted.
const LOST: u64 = 1 << 63;

/// What a count is before the GPU writes it: no count is that high, and [`LOST`] is in it.
pub(crate) const UNWRITTEN: u64 = u64::MAX;

/// A query heap's answers, one a query. Held by the heap and by every segment with steps that name them.
pub(crate) struct Answers(Box<[AtomicU64]>);

impl Answers {
    pub(crate) fn new(count: u32) -> Answers {
        Answers((0..count).map(|_| AtomicU64::new(LOST)).collect())
    }

    /// Where the answer of query `index` is; none past the heap's end.
    pub(crate) fn at(&self, index: u32) -> Option<u64> {
        self.0.get(index as usize).map(|answer| std::ptr::from_ref(answer) as u64)
    }
}

/// What becomes of a query, once the GPU has run the segment that has it (`queue::Written::Query`). All but `Tell` are
/// steps of the answer they are written at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The query begins: no sample yet.
    Begin,
    /// The samples of a stretch of it, from the `count` at this address, unless the word at `part` is not 0: then the
    /// pass's counts are not whole (a draw was left out, or the pass was sent again and is counted anew).
    Add { count: u64, part: u64 },
    /// Something of it was not counted.
    Lost,
    /// `=count`: it is resolved; only said.
    Say,
    /// It is resolved: the title's memory gets the answer at this address, or whether there was any (`binary`).
    Tell { from: u64, binary: bool },
}

/// Queries resolved: the GPU saw something, nothing, cannot say.
static SAID: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

impl Step {
    /// Takes the step at `at`; the value for the title's memory, if it is for that.
    ///
    /// `at` (or `Tell`'s `from`) is an address [`Answers::at`] gave and `Add`'s are of words of a visibility buffer,
    /// all held by the segment the step is of, which is held until its writes are made.
    pub(crate) fn take(self, at: u64) -> Option<u64> {
        // SAFETY: as above, 8-byte aligned.
        let answer = |at: u64| unsafe { &*(at as *const AtomicU64) };
        match self {
            Step::Begin => answer(at).store(0, Relaxed),
            Step::Add { count, part } => {
                // The count first: where the pass is not sent again by the time `part` is read, the count was of the
                // run being paid for.
                let count = answer(count).load(Acquire);
                if count & LOST != 0 || answer(part).load(Acquire) != 0 {
                    answer(at).fetch_or(LOST, Relaxed);
                } else {
                    answer(at).fetch_add(count, Relaxed);
                }
            }
            Step::Lost => {
                answer(at).fetch_or(LOST, Relaxed);
            }
            Step::Say => {
                said(answer(at).load(Relaxed), &SAID);
            }
            Step::Tell { from, binary } => {
                let samples = said(answer(from).load(Relaxed), &SAID);
                return Some(if binary { u64::from(samples != 0) } else { samples });
            }
        }
        None
    }
}

/// The samples to tell of `answer`, counted by what it is.
fn said(answer: u64, counts: &[AtomicU64; 3]) -> u64 {
    let (which, samples) = match answer {
        0 => (1, 0),
        a if a & LOST != 0 => (2, VISIBLE),
        a => (0, a),
    };
    counts[which].fetch_add(1, Relaxed);
    samples
}

/// A frame was presented: the line, every 5 s in which a query was resolved.
pub(crate) fn presented() {
    if mode() == Mode::Off {
        return;
    }
    static SINCE: Mutex<Option<(Instant, u64)>> = Mutex::new(None);
    let frame = crate::frame::current();
    let mut since = SINCE.lock().unwrap_or_else(|e| e.into_inner());
    let (began, from) = *since.get_or_insert((Instant::now(), frame));
    if began.elapsed() < Duration::from_secs(5) {
        return;
    }
    *since = Some((Instant::now(), frame));
    let [seen, hidden, unknown] = [0, 1, 2].map(|i| SAID[i].swap(0, Relaxed));
    if seen + hidden + unknown > 0 {
        tracing::info!(
            seen,
            hidden,
            unknown,
            frames = frame.saturating_sub(from),
            told = if mode() == Mode::On { "the GPU's" } else { "all visible" },
            "visibility queries by the GPU's counts, 5 s"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_has_two_values() {
        assert_eq!([None, Some(""), Some("0"), Some("on")].map(read), [Mode::Off; 4]);
        assert_eq!([Some("1"), Some(" count ")].map(read), [Mode::On, Mode::Count]);
    }

    /// Two queries, one inside the other, over three stretches; the inner one's place is used again before the first
    /// use is resolved for good: each resolve tells of the use before it.
    #[test]
    fn a_query_is_the_sum_of_its_stretches() {
        let answers = Answers::new(2);
        let [outer, inner] = [0, 1].map(|i| answers.at(i).expect("a query"));
        assert_eq!(answers.at(2), None, "past the heap's end");
        let counts = [10u64, 5, 3, 0];
        let whole = 0u64;
        let add = |i: usize| Step::Add { count: &raw const counts[i] as u64, part: &raw const whole as u64 };
        let tell = |from| Step::Tell { from, binary: false };
        assert_eq!(tell(outer).take(0), Some(VISIBLE), "never begun");
        for (at, step) in [
            (outer, Step::Begin),
            (outer, add(0)),
            (inner, Step::Begin),
            (outer, add(1)),
            (inner, add(1)),
            (outer, add(2)),
        ] {
            assert_eq!(step.take(at), None, "{step:?} is not for the title's memory");
        }
        assert_eq!(tell(outer).take(0), Some(18));
        assert_eq!(tell(inner).take(0), Some(5));
        assert_eq!(Step::Tell { from: inner, binary: true }.take(0), Some(1));
        // Used again, and nothing seen.
        Step::Begin.take(inner);
        add(3).take(inner);
        assert_eq!(tell(inner).take(0), Some(0));
        assert_eq!(Step::Tell { from: inner, binary: true }.take(0), Some(0));
    }

    /// What was not counted is visible, whatever else was counted of it, until the query begins again.
    #[test]
    fn a_query_not_counted_whole_is_visible() {
        let answers = Answers::new(1);
        let at = answers.at(0).expect("a query");
        let tell = Step::Tell { from: at, binary: false };
        let (none, unwritten, some) = (0u64, UNWRITTEN, 1u64);
        let add = |count: &u64, part: &u64| Step::Add { count: std::ptr::from_ref(count) as u64, part: std::ptr::from_ref(part) as u64 };
        for lost in [Step::Lost, add(&unwritten, &none), add(&none, &some)] {
            Step::Begin.take(at);
            add(&none, &none).take(at);
            assert_eq!(tell.take(0), Some(0), "counted whole");
            lost.take(at);
            assert_eq!(tell.take(0), Some(VISIBLE), "{lost:?}");
            lost.take(at);
            assert_eq!(tell.take(0), Some(VISIBLE), "{lost:?} twice");
        }
    }

    #[test]
    fn answers_are_counted_by_what_they_are() {
        let counts = [const { AtomicU64::new(0) }; 3];
        assert_eq!([7, 0, LOST, LOST | 7, 1].map(|a| said(a, &counts)), [7, 0, VISIBLE, VISIBLE, 1]);
        assert_eq!(counts.map(|c| c.into_inner()), [2, 1, 2]);
    }
}
