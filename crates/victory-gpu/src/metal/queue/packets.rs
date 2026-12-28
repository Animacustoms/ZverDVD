//! mac: a command buffer's words on their way to the submit worker, and two
//! switches of theirs (both off by default; from winmac-macos 1e076848,
//! `metal/queue/packets.rs` and `metal/queue.rs`, GPL-3.0-or-later).
//!
//! `VICTORY_METAL_PACKET_REUSE=1`: the words of a list whose addresses did
//! not move are not copied into a buffer of the submission's by the
//! submitting thread, and once more where pieces are joined: the piece holds
//! the list, which lives until the GPU has run it anyway, and the submit
//! worker puts the parts together once, into a buffer it keeps, or hands the
//! bridge the list's own words where there is but one. What the bridge gets
//! is the same, word for word. Nothing is held so with
//! `VICTORY_METAL_FIRST_PIECE=1` and `VICTORY_METAL_FENCE_DEPS=causes`,
//! which read a piece's words in one before it goes.
//!
//! `VICTORY_METAL_PACKET_WINDOW=1`: where two pieces or more wait for the
//! submit worker, it joins them into command buffers of up to 88,000 words
//! instead of 56,000: fewer command buffers where it is behind anyway.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use super::{Arc, Segment, SubmitJob, VecDeque};
use crate::metal::Stream;

const REUSE: &str = "VICTORY_METAL_PACKET_REUSE";
const WINDOW: &str = "VICTORY_METAL_PACKET_WINDOW";

fn reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if !crate::switch::on(REUSE) {
            return false;
        }
        let read_in_one = crate::switch::on("VICTORY_METAL_FIRST_PIECE") || crate::metal::fence_causes::on();
        if read_in_one {
            tracing::warn!("{REUSE}=1 does nothing with VICTORY_METAL_FIRST_PIECE=1 or VICTORY_METAL_FENCE_DEPS=causes");
        } else {
            tracing::info!("{REUSE}=1: lists whose addresses did not move go to the submit worker without a copy of their words");
        }
        !read_in_one
    })
}

/// Whether the submit worker joins pieces into longer command buffers where it is behind.
pub(super) fn wider() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(WINDOW);
        if on {
            tracing::info!("{WINDOW}=1: command buffers of up to {WIDER} words instead of {MAX_MERGED_WORDS} where two pieces or more wait");
        }
        on
    })
}

const MAX_MERGED_WORDS: usize = 56_000;
const WIDER: usize = 88_000;

/// The most words of a command buffer the submit worker joins of what waits in `work`, behind the job it has taken.
pub(super) fn window(work: &VecDeque<SubmitJob>, wider: bool) -> usize {
    if wider && work.len() >= 2 && matches!(work.front(), Some(SubmitJob::Batch { words, .. }) if !words.is_empty()) {
        WIDER
    } else {
        MAX_MERGED_WORDS
    }
}

/// Words sent, those of them no thread copied before the worker's own copy, and command buffers past
/// [`MAX_MERGED_WORDS`], since the last line.
static SENT: AtomicU64 = AtomicU64::new(0);
static HELD: AtomicU64 = AtomicU64::new(0);
static LONG: AtomicU64 = AtomicU64::new(0);

/// The frame lines; none without the switches.
pub(crate) fn log(frames: f64) {
    let per = |n: &AtomicU64| n.swap(0, Relaxed) as f64 / frames.max(1.0);
    if reuse() {
        tracing::info!("{REUSE} per frame: {:.0} words sent, {:.0} of them held as their lists have them", per(&SENT), per(&HELD));
    }
    if wider() {
        tracing::info!("{WINDOW} per frame: {:.2} command buffers of more than {MAX_MERGED_WORDS} words", per(&LONG));
    }
}

enum Part {
    /// A list's own words, sealed.
    Recorded(Arc<Segment>),
    Words(Vec<u64>),
}

impl Part {
    fn words(&self) -> &[u64] {
        match self {
            Self::Recorded(segment) => segment.stream.words(),
            Self::Words(words) => words,
        }
    }
}

/// A command buffer's words: `parts` one after another (none without the
/// switch), then `tail`.
pub(super) struct Packet {
    parts: Option<Vec<Part>>,
    /// How many `parts` have.
    before: usize,
    tail: Vec<u64>,
}

impl Packet {
    /// For a piece of `lists` lists, the first of `first` words, `words` in all: one of a single short list is copied, which
    /// costs less than its parts would. `roomy` (`VICTORY_METAL_ROOM=1`): the buffer of a copied one is as long as they are.
    pub(super) fn of(lists: usize, first: usize, words: impl FnOnce() -> usize, roomy: bool) -> Packet {
        Packet::new(reuse() && (lists > 1 || first > 80), || if roomy { words() } else { 0 })
    }

    fn new(held: bool, words: impl FnOnce() -> usize) -> Packet {
        Packet { parts: held.then(Vec::new), before: 0, tail: if held { Vec::new() } else { Vec::with_capacity(words()) } }
    }

    pub(super) fn len(&self) -> usize {
        self.before + self.tail.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(super) fn barrier(&mut self) {
        self.tail.push(Stream::BARRIER_WORD);
    }

    pub(super) fn extend(&mut self, words: &[u64]) {
        self.tail.extend_from_slice(words);
    }

    /// What was put in last, for what is written straight behind it.
    pub(super) fn tail(&mut self) -> &mut Vec<u64> {
        &mut self.tail
    }

    fn part(&mut self, part: Part) {
        let parts = self.parts.get_or_insert_default();
        if !self.tail.is_empty() {
            self.before += self.tail.len();
            parts.push(Part::Words(std::mem::take(&mut self.tail)));
        }
        self.before += part.words().len();
        parts.push(part);
    }

    /// A list's words as they are.
    pub(super) fn segment(&mut self, segment: &Arc<Segment>) {
        if self.parts.is_some() {
            self.part(Part::Recorded(segment.clone()));
        } else {
            self.extend(segment.stream.words());
        }
    }

    /// Words made for this packet.
    pub(super) fn made(&mut self, words: Vec<u64>) {
        if self.parts.is_some() {
            self.part(Part::Words(words));
        } else {
            self.extend(&words);
        }
    }

    /// The packet behind `first`.
    pub(super) fn behind(self, first: &[u64]) -> Packet {
        let mut all = Packet::new(self.parts.is_some(), || first.len() + self.len());
        all.extend(first);
        all.append(self);
        all
    }

    /// `next` behind this one, with a barrier between them.
    pub(super) fn join(&mut self, next: Packet) {
        self.barrier();
        self.append(next);
    }

    fn append(&mut self, next: Packet) {
        if self.parts.is_none() && next.parts.is_none() {
            return self.extend(&next.tail);
        }
        for part in next.parts.into_iter().flatten() {
            self.part(part);
        }
        if !next.tail.is_empty() {
            self.part(Part::Words(next.tail));
        }
    }

    /// The words in one: the packet's own where they lie so, else put together in `scratch`.
    pub(super) fn in_one<'a>(&'a self, scratch: &'a mut Vec<u64>) -> &'a [u64] {
        let parts = self.parts.as_deref().unwrap_or_default();
        match parts {
            [] => return &self.tail,
            [only] if self.tail.is_empty() => return only.words(),
            _ => {}
        }
        scratch.clear();
        scratch.reserve(self.len());
        for part in parts {
            scratch.extend_from_slice(part.words());
        }
        scratch.extend_from_slice(&self.tail);
        debug_assert_eq!(scratch.len(), self.len());
        scratch
    }

    /// Counts it as sent (log only; nothing without the switches).
    pub(super) fn sent(&self) {
        if reuse() {
            let held = |part: &Part| if matches!(part, Part::Recorded(_)) { part.words().len() } else { 0 };
            SENT.fetch_add(self.len() as u64, Relaxed);
            HELD.fetch_add(self.parts.iter().flatten().map(held).sum::<usize>() as u64, Relaxed);
        }
        if wider() {
            LONG.fetch_add(u64::from(self.len() > MAX_MERGED_WORDS), Relaxed);
        }
    }
}

/// The most words the worker's buffer keeps room for from one command buffer to the next (1 MiB).
pub(super) const KEEP: usize = 128 * 1024;

/// Tests: a packet of `words`, as made without the switch.
#[cfg(test)]
pub(super) fn flat(words: &[u64]) -> Packet {
    let mut packet = Packet::new(false, || 0);
    packet.extend(words);
    packet
}

#[cfg(test)]
mod tests {
    use super::super::Owed;
    use super::*;

    fn list(fills: u64) -> Arc<Segment> {
        let mut segment = Segment::default();
        (0..fills).for_each(|k| segment.stream.fill(k + 1, k * 4, 4, 1));
        segment.stream.sealed();
        Arc::new(segment)
    }

    #[test]
    fn a_long_list_alone_goes_with_its_own_words() {
        let list = list(20);
        let mut packet = Packet::new(true, || 0);
        packet.segment(&list);
        let mut scratch = Vec::new();
        assert_eq!(packet.in_one(&mut scratch).as_ptr(), list.stream.words().as_ptr());
        assert_eq!(packet.len(), list.stream.words().len());
        assert_eq!(scratch.capacity(), 0);
    }

    /// Lists, words of the submission's own, barriers, uploads before and a piece joined behind: the same words, held or copied.
    #[test]
    fn a_packet_is_the_same_words_held_or_copied() {
        let (a, b) = (list(9), list(3));
        let bar = Stream::BARRIER_WORD;
        let expected = [&[1, 2][..], a.stream.words(), &[bar, 21, 22, 23], b.stream.words(), &[bar, 31], b.stream.words(), &[41]].concat();
        // (What an earlier command buffer left there.)
        let mut scratch = vec![999; 1000];
        for first in [false, true] {
            for second in [false, true] {
                let mut packet = Packet::new(first, || 0);
                packet.segment(&a);
                packet.barrier();
                packet.made(vec![21, 22]);
                packet.tail().push(23);
                packet.segment(&b);
                let mut packet = packet.behind(&[1, 2]);
                let mut next = Packet::new(second, || 0);
                next.extend(&[31]);
                next.segment(&b);
                next.extend(&[41]);
                packet.join(next);
                assert_eq!(packet.len(), expected.len(), "{first} {second}");
                assert_eq!(packet.in_one(&mut scratch), expected, "{first} {second}");
            }
            let none = Packet::new(first, || 0);
            assert!(none.is_empty() && none.in_one(&mut scratch).is_empty());
        }
    }

    #[test]
    fn the_window_is_wider_only_where_pieces_wait() {
        let batch = |words: &[u64]| SubmitJob::Batch { seq: 1, words: flat(words), keep_bytes: Vec::new(), owed: Owed::default() };
        let mut work = VecDeque::from([batch(&[1])]);
        assert_eq!(window(&work, true), MAX_MERGED_WORDS);
        work.push_back(batch(&[1]));
        assert_eq!((window(&work, false), window(&work, true)), (MAX_MERGED_WORDS, WIDER));
        work.push_front(batch(&[]));
        assert_eq!(window(&work, true), MAX_MERGED_WORDS);
        work.push_front(SubmitJob::Signal { fence: 0, value: 1, pending_id: 0 });
        assert_eq!(window(&work, true), MAX_MERGED_WORDS);
    }
}
