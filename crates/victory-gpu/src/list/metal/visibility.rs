//! mac: `VICTORY_METAL_OCCLUSION_QUERIES` (`crate::occlusion`; from WinMac #313 by froziiik, GPL-3.0-or-later): a list's
//! visibility queries as it is recorded. Without the switch no query is ever open here: a draw, a pass's beginning and
//! its end test one field each.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::{Recording, Segment, This};
use crate::metal::SharedBuffer;
use crate::metal::stream::Kind;
use crate::occlusion::{Answers, Step, UNWRITTEN};
use crate::queue::Written;

/// Stretches a pass can have; what comes after them is not counted.
const STRETCHES: usize = 256;

/// Buffers kept for later passes.
const IDLE_MOST: usize = 32;
static IDLE: Mutex<Vec<SharedBuffer>> = Mutex::new(Vec::new());

/// Where in a pass's buffer the word is that says its counts are not whole: behind them.
const PART: usize = STRETCHES * 8;

/// A pass's visibility buffer, a count of 8 bytes for each stretch and the word at [`PART`]: the segment's until the GPU
/// has run it and its steps are taken. One a pass: what Metal does at a pass's beginning to the counts of another in the
/// same buffer is not said where the results are "reset".
pub(super) struct Counts(SharedBuffer);

impl Counts {
    fn take() -> Option<Counts> {
        let idle = IDLE.lock().unwrap_or_else(|e| e.into_inner()).pop();
        let counts = idle.or_else(|| crate::metal::metal()?.new_buffer(PART + 8)).map(Counts)?;
        counts.part().store(0, Ordering::Relaxed);
        Some(counts)
    }

    fn part(&self) -> &AtomicU64 {
        // SAFETY: inside the shared buffer, aligned; it lives while `self` does.
        unsafe { &*((self.0.cpu + PART) as *const AtomicU64) }
    }
}

impl Segment {
    /// The segment is about to be sent. A second time, its passes count into the buffers of the first run, which may
    /// not be paid for yet: from here on neither run's counts are answers.
    #[inline]
    pub(crate) fn counts_sent(&self) {
        if !self.query_counts.is_empty() && self.query_counts_sent.swap(true, Ordering::AcqRel) {
            self.query_counts.iter().for_each(|counts| counts.part().store(1, Ordering::Release));
        }
    }
}

impl Drop for Counts {
    fn drop(&mut self) {
        {
            let mut idle = IDLE.lock().unwrap_or_else(|e| e.into_inner());
            if idle.len() < IDLE_MOST {
                idle.push(self.0);
                return;
            }
        }
        if let Some(m) = crate::metal::metal() {
            m.release(self.0.handle);
        }
    }
}

struct Open {
    answers: Arc<Answers>,
    index: u32,
    binary: bool,
    /// A draw of it did not reach Metal, or a stretch had no room.
    lost: bool,
}

#[derive(Default)]
pub(super) struct Queries {
    open: Vec<Open>,
    /// The open pass's stretches so far, in the segment's last [`Counts`] (none: it has no buffer yet).
    used: Option<usize>,
    /// The step that adds the stretch under way.
    counting: Option<Step>,
}

impl Queries {
    /// Whether the open pass or the next one has to do with a query.
    pub(super) fn any(&self) -> bool {
        !self.open.is_empty() || self.used.is_some()
    }
}

/// Whether `words`, whole commands of a stream, draw.
fn draws(words: &[u64]) -> bool {
    let mut at = 0;
    while let Some(&word) = words.get(at) {
        let kind = word & 0xffff;
        if [Kind::Draw, Kind::DrawIndexed, Kind::DrawMesh, Kind::DrawGeometry].iter().any(|k| *k as u64 == kind)
            || kind == Kind::Indirect as u64 && words.get(at + 1) != Some(&2)
        {
            return true;
        }
        at += ((word >> 16) & 0xffff).max(1) as usize;
    }
    false
}

impl Recording {
    /// Writes down `step` of query `index` of `answers`, which the segment holds from here on.
    fn query_step(&mut self, answers: &Arc<Answers>, index: u32, step: Step) {
        let Some(at) = answers.at(index) else { return };
        self.hold_answers(answers);
        self.current.after.push((at, Written::Query(step), 8));
    }

    pub(super) fn hold_answers(&mut self, answers: &Arc<Answers>) {
        if !self.current.query_answers.iter().any(|held| Arc::ptr_eq(held, answers)) {
            self.current.query_answers.push(answers.clone());
        }
    }

    pub(super) fn query_begins(&mut self, answers: Arc<Answers>, index: u32, binary: bool) {
        if answers.at(index).is_none() {
            return;
        }
        self.stop_counting();
        self.queries.open.retain(|o| !(Arc::ptr_eq(&o.answers, &answers) && o.index == index));
        self.query_step(&answers, index, Step::Begin);
        self.queries.open.push(Open { answers, index, binary, lost: false });
        self.start_counting();
    }

    pub(super) fn query_ends(&mut self, answers: &Arc<Answers>, index: u32) {
        self.stop_counting();
        let at = self.queries.open.iter().position(|o| Arc::ptr_eq(&o.answers, answers) && o.index == index);
        // (One this list did not begin has no count.)
        if at.is_none_or(|at| self.queries.open.remove(at).lost) {
            self.query_step(answers, index, Step::Lost);
        }
        self.start_counting();
    }

    /// The list is closed: the queries it leaves open have no count.
    pub(super) fn leave_queries(&mut self) {
        if self.queries.open.is_empty() {
            return;
        }
        self.stop_counting();
        for o in std::mem::take(&mut self.queries.open) {
            self.query_step(&o.answers, o.index, Step::Lost);
        }
    }

    /// Begins a stretch, if a query and a pass are open.
    pub(super) fn start_counting(&mut self) {
        if self.queries.open.is_empty() || self.pass.is_none() {
            return;
        }
        if self.queries.used.is_none()
            && let Some(counts) = Counts::take()
        {
            self.current.query_counts.push(counts);
            self.queries.used = Some(0);
        }
        let (Some(used), Some(counts)) = (self.queries.used.filter(|used| *used < STRETCHES), self.current.query_counts.last()) else {
            self.queries.open.iter_mut().for_each(|o| o.lost = true);
            return;
        };
        let (buffer, offset) = (counts.0.handle, used * 8);
        let (at, part) = ((counts.0.cpu + offset) as u64, (counts.0.cpu + PART) as u64);
        // SAFETY: inside the shared buffer, which nothing else uses: it is this pass's, not submitted yet.
        unsafe { (at as *mut u64).write_volatile(UNWRITTEN) };
        self.queries.used = Some(used + 1);
        self.queries.counting = Some(Step::Add { count: at, part });
        // Whether there was any sample is enough where every query asks no more.
        let exact = self.queries.open.iter().any(|o| !o.binary);
        self.current.stream.visibility(if exact { 2 } else { 1 }, buffer, offset as u64, PART as u64);
        // mac (`VICTORY_METAL_FENCE_DEPS=causes`, log only): the picking behind this pass may read the counts.
        if crate::metal::fence_causes::on() {
            self.current.journal.push(crate::metal::barrier_journal::Event::Apart);
        }
    }

    /// Ends the stretch under way, if there is one: its count is every open query's.
    fn stop_counting(&mut self) {
        let Some(add) = self.queries.counting.take() else { return };
        self.current.stream.visibility(0, 0, 0, 0);
        let open = std::mem::take(&mut self.queries.open);
        for o in &open {
            self.query_step(&o.answers, o.index, add);
        }
        self.queries.open = open;
    }

    /// The open pass is about to end.
    pub(super) fn pass_counted(&mut self) {
        self.stop_counting();
        self.queries.used = None;
    }

    /// Records a draw of the title's: one that does not reach Metal as a draw (its pipeline is not made yet, a kernel
    /// stands for its pass) leaves the queries open over it without a count.
    #[inline]
    pub(super) fn counted_draw(&mut self, draw: impl FnOnce(&mut Recording)) {
        if self.queries.open.is_empty() {
            return draw(self);
        }
        let from = (self.done.len(), self.current.stream.words().len());
        draw(self);
        let drawn = self.done.len() == from.0 && self.current.stream.words().get(from.1..).is_some_and(draws);
        if !drawn {
            self.queries.open.iter_mut().for_each(|o| o.lost = true);
        }
    }
}

/// The answers of query heap `heap`, for a query of D3D12 type `kind`: none without the switch, for a query of another
/// kind, and for a heap that is not one of ours of that kind.
pub(super) fn answers(heap: This, kind: u32) -> Option<Arc<Answers>> {
    if kind > 1 || crate::occlusion::mode() == crate::occlusion::Mode::Off {
        return None;
    }
    crate::query::answers(heap)
}

#[cfg(test)]
mod tests {
    use super::super::PassKey;
    use super::*;

    /// A pass as the recorder opens one, of no targets.
    fn open_pass(r: &mut Recording) {
        r.current.stream.pass(&[], None, None, (64, 64), 1, 1);
        r.pass = Some(PassKey { colors: [None; 8], depth: None, no_target_size: (64, 64) });
        r.start_counting();
    }

    fn triangle(r: &mut Recording) {
        r.counted_draw(|r| r.current.stream.draw(3, 0, 3, 1, 0));
    }

    /// Every step of the segments, in order; those that add have the count given for their place in the pass.
    fn run(r: &Recording, count: impl Fn(usize, usize) -> u64) {
        for segment in &r.done {
            for (pass, counts) in segment.query_counts.iter().enumerate() {
                for stretch in 0..STRETCHES {
                    let at = (counts.0.cpu + stretch * 8) as *mut u64;
                    // SAFETY: the pass's own buffer; no GPU has it.
                    unsafe {
                        if at.read_volatile() == UNWRITTEN {
                            at.write_volatile(count(pass, stretch));
                        }
                    }
                }
            }
            for &(at, what, bytes) in &segment.after {
                what.write(at as *mut u8, bytes);
            }
        }
    }

    fn told(answers: &Answers, index: u32) -> u64 {
        Step::Tell { from: answers.at(index).expect("a query"), binary: false }.take(0).expect("an answer")
    }

    /// Two queries over two passes with a cut of the list between them: each has the counts of the stretches it was open
    /// over, and the stream turns the counting on and off inside the passes alone.
    #[test]
    fn queries_over_passes_and_cuts_have_their_stretches() {
        let name = "queries_over_passes_and_cuts_have_their_stretches";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        }
        let answers = Arc::new(Answers::new(4));
        let mut r = Recording::default();
        r.query_begins(answers.clone(), 0, false); // before the pass
        assert!(r.current.stream.is_empty(), "{name}: nothing to count yet");
        open_pass(&mut r);
        triangle(&mut r); // stretch 0: query 0
        r.query_begins(answers.clone(), 1, true);
        triangle(&mut r); // stretch 1: both
        r.close();
        open_pass(&mut r);
        triangle(&mut r); // the next segment's stretch 0: both
        r.query_ends(&answers, 1);
        triangle(&mut r); // its stretch 1: query 0
        r.query_ends(&answers, 0);
        triangle(&mut r); // no one's
        r.close();
        let modes: Vec<Vec<u64>> =
            r.done.iter().map(|s| s.stream.operands(Kind::Visibility).iter().map(|o| o[0]).collect()).collect();
        assert_eq!(modes, [vec![2, 0, 2, 0], vec![2, 0, 2, 0]], "{name}");
        assert_eq!(r.done.iter().map(|s| (s.query_counts.len(), s.query_answers.len())).collect::<Vec<_>>(), [(1, 1); 2], "{name}");
        // (Of the places no stretch has, some may be unwritten still from a pass before.)
        run(&r, |_, stretch| [100, 7].get(stretch).copied().unwrap_or(0));
        assert_eq!([0, 1].map(|i| told(&answers, i)), [214, 107], "{name}");
        // Sent once, the counts are the run's; sent again before that run is paid for, no one's.
        let seen = crate::occlusion::VISIBLE;
        for want in [[214, 107], [seen, seen]] {
            r.done.iter().for_each(|s| s.counts_sent());
            run(&r, |_, _| unreachable!("written already"));
            assert_eq!([0, 1].map(|i| told(&answers, i)), want, "{name}: the lists sent");
        }
        // A buffer taken again begins whole.
        r.done.clear();
        let again = Counts::take().expect("a buffer");
        assert_eq!(again.part().load(Ordering::Relaxed), 0, "{name}");
        assert_eq!(told(&answers, 2), crate::occlusion::VISIBLE, "{name}: never asked");
    }

    /// A draw that does not reach Metal, a query left open, one ended unbegun, and more stretches than a pass has room for:
    /// visible. A query with no draw at all is hidden.
    #[test]
    fn what_was_not_counted_is_visible() {
        let name = "what_was_not_counted_is_visible";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        }
        let answers = Arc::new(Answers::new(6));
        let mut r = Recording::default();
        open_pass(&mut r);
        for i in 0..2 {
            r.query_begins(answers.clone(), i, false);
            if i == 1 {
                r.counted_draw(|_| {});
                triangle(&mut r);
            }
            r.query_ends(&answers, i);
        }
        r.query_ends(&answers, 2);
        r.query_begins(answers.clone(), 3, false);
        for _ in 0..STRETCHES {
            r.query_begins(answers.clone(), 4, false);
            r.query_ends(&answers, 4);
        }
        r.query_ends(&answers, 3);
        r.query_begins(answers.clone(), 5, false);
        triangle(&mut r);
        r.leave_queries();
        r.close();
        run(&r, |_, _| 0);
        let seen = crate::occlusion::VISIBLE;
        assert_eq!([0, 1, 2, 3, 4, 5].map(|i| told(&answers, i)), [0, seen, seen, seen, seen, seen], "{name}");
        assert!(!r.queries.any(), "{name}: something stayed open");
    }

    #[test]
    fn a_dispatch_is_not_a_draw() {
        let mut s = crate::metal::Stream::default();
        s.barrier();
        s.visibility(0, 0, 0, 0);
        assert!(!draws(s.words()));
        s.draw_mesh([1, 1, 1], [1, 1, 1]);
        assert!(draws(s.words()));
        assert!(!draws(&[Kind::Indirect as u64 | 2 << 16, 2]) && draws(&[Kind::Indirect as u64 | 2 << 16, 3]));
    }
}
