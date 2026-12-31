//! mac (`VICTORY_POOL_QUEUE=1` beside `VICTORY_POOL_WAIT=1`, off by default;
//! log only): whether what the title's main thread waits for stood in the
//! pool's queue or had not been put there yet.
//!
//! The notes are the loader's (`victory_loader::pool_queue`, `Pool::way`). The
//! main thread leaves here which wait of it ended with which signal
//! ([`Letter`], no lock, no memory asked for); a thread of ours goes back
//! along the jobs from the signal to the beginning of the wait and writes,
//! every 5 s and each minute for all since the start, a line "pool wait, the
//! queue":
//!
//! - jobs put into the queue a frame, by how many threads that are not the
//!   pool's, and how many of the pool's threads had no job at that moment (of
//!   one put in 16);
//! - jobs that stood in it, by kind (a graph's node; the others by the weight
//!   the title gives them) and time: jobs a frame and their ms, added up over
//!   the jobs; `straight`: those begun with no note, which the thread that
//!   released them went on to;
//! - `lost`: notes that could not be kept. With many of them the rest is not
//!   to be believed;
//! - the price of the notes on the title's threads, without the calls' thunks,
//!   and of this thread;
//! - by place where the main thread waited (as in the line "pool wait", in the
//!   frames looked at), ms a frame that add up to its waits: `ran` jobs on the
//!   way; `not yet put`: the job whose thread put it into the queue was over,
//!   and it was not there yet; `queued`; `taken`: by the pool, its function not called yet;
//!   `no note`: between two jobs the later of which did not stand in the queue;
//!   `lost track`: what was before is not known; `held`: the jobs of `not yet
//!   put`, by function, and what ran on the thread that put them there.
//!
//! From a job that stood in the queue the way goes back to the one whose
//! thread put it there, from one that did not to the one before it on its
//! thread. Where that is not known it goes by the dependents jobs were seen with:
//! `past a guess` is all of the waits that lies before the first such step
//! (counted in the parts above too).
//!
//! To be believed only if `lost` is small, what was put is what stood in the
//! queue and was lost, and `no note`, `lost track`, `past a guess` and `not
//! signalled by a job known` are a small part of the waits.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

use victory_loader::pool_queue::{COUNTS, KINDS, Read, SWITCH, UNDER_US};
use victory_loader::pool_wait::Way;

/// The callers that tell places apart.
const CALLERS: usize = 3;
const LETTERS: usize = 256;
/// Places named in a line, and jobs held at one.
const PLACES_NAMED: usize = 5;
const HELD_NAMED: usize = 5;

/// The switch; without the other it does nothing, and the line at the start says so.
pub fn on() -> bool {
    super::pool_wait::on() && victory_loader::pool_wait::wanted(std::env::var(SWITCH).ok().as_deref())
}

/// One wait of the main thread in a frame looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Letter {
    pub place: [usize; CALLERS],
    pub frame: u64,
    /// When it began and when it was signalled; not by a job of the pool: when it was over.
    pub from: u64,
    pub at: u64,
    /// The signalling thread's slot and which of its jobs; `None`: no job of the pool's.
    pub by: Option<[u64; 2]>,
}

/// Letters from one thread to one other.
struct Letterbox {
    words: [[AtomicU64; 8]; LETTERS],
    written: AtomicU64,
    read: AtomicU64,
    /// Those there was no room for.
    dropped: AtomicU64,
}

impl Letterbox {
    const fn new() -> Letterbox {
        Letterbox {
            words: [const { [const { AtomicU64::new(0) }; 8] }; LETTERS],
            written: AtomicU64::new(0),
            read: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        }
    }

    fn post(&self, letter: &Letter) {
        let n = self.written.load(Relaxed);
        if n - self.read.load(Acquire) >= LETTERS as u64 {
            self.dropped.fetch_add(1, Relaxed);
            return;
        }
        let [a, b, c] = letter.place.map(|at| at as u64);
        let [slot, number] = letter.by.unwrap_or([u64::MAX; 2]);
        let words = [a, b, c, letter.frame, letter.from, letter.at, slot, number];
        self.words[n as usize % LETTERS].iter().zip(words).for_each(|(to, word)| to.store(word, Relaxed));
        self.written.store(n + 1, Release);
    }

    fn take(&self) -> Option<Letter> {
        let n = self.read.load(Relaxed);
        if n == self.written.load(Acquire) {
            return None;
        }
        let [a, b, c, frame, from, at, slot, number] = self.words[n as usize % LETTERS].each_ref().map(|word| word.load(Relaxed));
        self.read.store(n + 1, Release);
        let by = (slot != u64::MAX).then_some([slot, number]);
        Some(Letter { place: [a, b, c].map(|at| at as usize), frame, from, at, by })
    }
}

static BOX: Letterbox = Letterbox::new();

/// Leaves a wait of the main thread for the thread that writes the line.
pub(super) fn post(letter: &Letter) {
    if victory_loader::pool_queue::armed() {
        BOX.post(letter);
    }
}

#[derive(Default, Clone)]
struct Place {
    waits: u64,
    ticks: u64,
    /// Of a [`Way`]: ran, before, queued, taken, untold, lost.
    parts: [u64; 6],
    guessed: u64,
    jobs: u64,
    /// Waits, and their ticks, with no job of the pool's that signalled, or one no longer kept.
    unseen: [u64; 2],
    held: HashMap<(usize, usize), [u64; 2]>,
}

/// What a line is made of.
#[derive(Default, Clone)]
struct Sums {
    frames: u64,
    looked: u64,
    /// The pool's threads' counts, and those of the others.
    counts: [Read; 2],
    lost: u64,
    dropped: u64,
    /// This thread's own work, ticks.
    own: u64,
    places: HashMap<[usize; CALLERS], Place>,
}

impl Sums {
    fn add(&mut self, letter: &Letter, way: Option<Way>) {
        let p = self.places.entry(letter.place).or_default();
        let ticks = letter.at.saturating_sub(letter.from);
        p.waits += 1;
        p.ticks += ticks;
        let Some(way) = way else {
            p.unseen[0] += 1;
            p.unseen[1] += ticks;
            return;
        };
        p.jobs += way.jobs;
        p.guessed += way.guessed;
        p.parts.iter_mut().zip([way.ran, way.before, way.queued, way.taken, way.untold, way.lost]).for_each(|(sum, n)| *sum += n);
        for (job, by, ticks) in way.held {
            let held = p.held.entry((job, by)).or_default();
            held[0] += 1;
            held[1] += ticks;
        }
    }

    /// `per_ms`: ticks in a millisecond; `threads`: of the pool; `base`: the image's.
    fn line(&self, what: &str, per_ms: f64, threads: usize, base: usize) -> String {
        let ms = |ticks: u64| ticks as f64 / per_ms;
        let (frames, looked) = (self.frames.max(1) as f64, self.looked.max(1) as f64);
        let name = |at: usize| match at.checked_sub(base) {
            _ if at == 0 => "another thread".to_owned(),
            Some(offset) if offset < 1 << 30 => format!("+{offset:#x}"),
            _ => format!("{at:#x}"),
        };
        let all = Read(std::array::from_fn::<_, COUNTS, _>(|i| self.counts[0].0[i] + self.counts[1].0[i]));
        let [idle, asked] = all.idle();
        let mut s = format!(
            "pool wait, the queue{what}: {} frames, {} looked at; put into it {:.0} jobs a frame ({:.0} by threads that are not the pool's), \
             with {:.1} of {threads} threads having no job at that moment; begun straight {:.0}; lost {} ({:.2} %)",
            self.frames,
            self.looked,
            all.puts() as f64 / frames,
            self.counts[1].puts() as f64 / frames,
            idle as f64 / asked.max(1) as f64,
            all.straight() as f64 / frames,
            self.lost,
            self.lost as f64 / all.puts().max(1) as f64 * 100.0
        );
        let times = |kind: usize| std::array::from_fn::<_, { UNDER_US.len() + 1 }, _>(|time| all.stood(kind, time));
        let whole = |of: &[[u64; 2]]| of.iter().fold([0, 0], |sum, n| [sum[0] + n[0], sum[1] + n[1]]);
        let every: Vec<_> = (0..KINDS.len()).flat_map(times).collect();
        let [n, ticks] = whole(&every);
        let _ = write!(s, "; stood in it {:.0} a frame, {:.2} ms added up", n as f64 / frames, ms(ticks) / frames);
        for (kind, named) in KINDS.iter().enumerate() {
            let of = times(kind);
            let [n, ticks] = whole(&of);
            let _ = write!(s, "; {named} {:.0}, {:.2} ms (", n as f64 / frames, ms(ticks) / frames);
            for (time, [n, ticks]) in of.iter().enumerate() {
                match UNDER_US.get(time) {
                    Some(under) => _ = write!(s, "<{under} us "),
                    None => s.push_str("longer "),
                }
                let _ = write!(s, "{:.0} {:.2} ms, ", *n as f64 / frames, ms(*ticks) / frames);
            }
            s.truncate(s.len() - 2);
            s.push(')');
        }
        let _ = write!(
            s,
            "; the notes' price {:.2} ms a frame over the title's threads, without the calls' thunks, and {:.2} ms of the thread that writes this",
            ms(all.price()) / frames,
            ms(self.own) / frames
        );
        if self.dropped != 0 {
            let _ = write!(s, "; waits not looked back from, no room: {}", self.dropped);
        }
        let mut places: Vec<_> = self.places.iter().collect();
        places.sort_by_key(|(at, p)| (std::cmp::Reverse(p.ticks), **at));
        let of = |ticks: u64| ms(ticks) / looked;
        for (at, p) in places.iter().take(PLACES_NAMED) {
            let callers: Vec<String> = at.iter().take_while(|&&c| c != 0).map(|c| format!("+{c:#x}")).collect();
            let callers = if callers.is_empty() { "outside the title's image".to_owned() } else { callers.join("<") };
            let [ran, before, queued, taken, untold, lost] = p.parts.map(of);
            let _ = write!(
                s,
                " | at {callers}: {:.2} waits, {:.2} ms a frame to the signal: ran {ran:.2}, not yet put {before:.2}, queued {queued:.2}, taken \
                 {taken:.2}, no note {untold:.2}, lost track {lost:.2}",
                p.waits as f64 / looked,
                of(p.ticks)
            );
            if p.unseen[0] != 0 {
                let _ = write!(s, ", not signalled by a job known {:.2}", of(p.unseen[1]));
            }
            let _ = write!(s, "; past a guess {:.2}", of(p.guessed));
            let _ = write!(s, "; {:.0} jobs on the way", p.jobs as f64 / (p.waits - p.unseen[0]).max(1) as f64);
            let mut held: Vec<_> = p.held.iter().collect();
            held.sort_by_key(|(names, [_, ticks])| (std::cmp::Reverse(*ticks), **names));
            for (i, ((job, by), [n, ticks])) in held.iter().take(HELD_NAMED).enumerate() {
                let first = if i == 0 { "; held" } else { "," };
                let _ = write!(s, "{first} {} put by {} x{n} {:.2} ms", name(*job), name(*by), of(*ticks));
            }
        }
        if places.len() > PLACES_NAMED {
            let rest: u64 = places.iter().skip(PLACES_NAMED).map(|(_, p)| p.ticks).sum();
            let _ = write!(s, " | {} other places: {:.2} ms a frame", places.len() - PLACES_NAMED, of(rest));
        }
        s
    }
}

/// Starts the thread that looks back and writes the lines.
#[cfg(windows)]
pub(super) fn start() {
    let thread = std::thread::Builder::new().name("pool queue".to_owned()).spawn(run);
    if let Err(why) = thread {
        tracing::warn!("{SWITCH}: its thread did not start, no lines: {why}");
    }
}

#[cfg(windows)]
fn run() {
    use std::time::{Duration, Instant};
    use victory_loader::{pool_queue, pool_wait};

    const LINE_EVERY: Duration = Duration::from_secs(5);
    const LINES_TO_SUM: u32 = 12;
    let frame = victory_gpu::frame::number;
    let pool = loop {
        if let Some(pool) = pool_wait::pool().filter(|_| pool_queue::armed() && frame() != 0) {
            break pool;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let read = || {
        let counts = pool.slots().iter().map(|s| s.queue.read()).fold(Read::default(), |sum, n| Read(std::array::from_fn(|i| sum.0[i] + n.0[i])));
        [counts, pool_queue::OTHERS.read()]
    };
    let began = (Instant::now(), pool_wait::now());
    let (mut said, mut lines, mut looked) = (Instant::now(), 0u32, u64::MAX);
    let mut before = (frame(), read(), pool_queue::TABLE.lost(), BOX.dropped.load(Relaxed));
    let (mut window, mut all) = (Sums::default(), Sums::default());
    loop {
        // (Often: a thread's last 511 jobs are kept, about a frame's.)
        std::thread::sleep(Duration::from_millis(2));
        let from = pool_wait::now();
        while let Some(letter) = BOX.take() {
            let way = letter.by.and_then(|by| pool.way(by, letter.from, letter.at));
            let new = looked != letter.frame;
            looked = letter.frame;
            for sums in [&mut window, &mut all] {
                sums.looked += u64::from(new);
                sums.add(&letter, way.clone());
            }
        }
        let own = pool_wait::now().saturating_sub(from);
        window.own += own;
        all.own += own;
        if said.elapsed() < LINE_EVERY {
            continue;
        }
        said = Instant::now();
        lines += 1;
        let per_ms = pool_wait::now().saturating_sub(began.1).max(1) as f64 / (began.0.elapsed().as_secs_f64() * 1e3);
        pool_queue::set_ticks_in_us((per_ms / 1e3) as u64);
        let now = (frame(), read(), pool_queue::TABLE.lost(), BOX.dropped.load(Relaxed));
        for sums in [&mut window, &mut all] {
            sums.frames += now.0.saturating_sub(before.0);
            for (sum, (now, before)) in sums.counts.iter_mut().zip(now.1.iter().zip(&before.1)) {
                sum.0.iter_mut().zip(now.0.iter().zip(&before.0)).for_each(|(sum, (now, before))| *sum += now.saturating_sub(*before));
            }
            sums.lost += now.2.saturating_sub(before.2);
            sums.dropped += now.3.saturating_sub(before.3);
        }
        before = now;
        let (threads, base) = (pool.slots().len(), pool_wait::base());
        tracing::info!("{}", window.line("", per_ms, threads, base));
        window = Sums::default();
        if lines.is_multiple_of(LINES_TO_SUM) {
            tracing::info!("{}", all.line(" since the start", per_ms, threads, base));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_come_in_order_and_those_without_room_are_counted() {
        static OURS: Letterbox = Letterbox::new();
        let letter = |n: u64| Letter { place: [1, 2, 3], frame: n, from: 5, at: 9, by: (n % 2 == 0).then_some([4, n]) };
        assert_eq!(OURS.take(), None);
        (0..LETTERS as u64 + 3).for_each(|n| OURS.post(&letter(n)));
        assert_eq!(OURS.dropped.load(Relaxed), 3);
        (0..LETTERS as u64).for_each(|n| assert_eq!(OURS.take(), Some(letter(n))));
        assert_eq!(OURS.take(), None);
        OURS.post(&letter(7));
        assert_eq!(OURS.take(), Some(letter(7)));
    }

    /// 10 ticks a millisecond, two frames looked at of ten.
    #[test]
    fn the_line_tells_the_queue_from_what_was_not_put() {
        let mut sums = Sums { frames: 10, looked: 2, lost: 4, own: 20, ..Sums::default() };
        let counts = &mut sums.counts[0].0;
        (counts[0], counts[1], counts[2], counts[3], counts[5]) = (300, 50, 90, 10, 100);
        // Nodes under 20 us, and of weight 5 the longest.
        (counts[6], counts[7], counts[6 + 2 * 11], counts[7 + 2 * 11]) = (200, 100, 10, 500);
        sums.counts[1].0[0] = 100;
        let letter = |at, by| Letter { place: [0x99, 0x11, 0], frame: 8, from: 100, at, by };
        let way = Way { ran: 40, before: 30, queued: 20, taken: 5, untold: 3, lost: 2, guessed: 8, jobs: 6, held: vec![(0x7000_1000, 0x7000_2000, 20), (0x7000_3000, 0, 10)] };
        sums.add(&letter(200, Some([1, 2])), Some(way));
        sums.add(&letter(140, None), None);
        assert_eq!(
            sums.line("", 10.0, 15, 0x7000_0000),
            "pool wait, the queue: 10 frames, 2 looked at; put into it 40 jobs a frame (10 by threads that are not the pool's), with 9.0 of 15 \
             threads having no job at that moment; begun straight 5; lost 4 (1.00 %); stood in it 21 a frame, 6.00 ms added up; nodes 20, 1.00 ms \
             (<20 us 20 1.00 ms, <100 us 0 0.00 ms, <500 us 0 0.00 ms, longer 0 0.00 ms); weight 16 0, 0.00 ms (<20 us 0 0.00 ms, <100 us 0 0.00 \
             ms, <500 us 0 0.00 ms, longer 0 0.00 ms); weight 5 1, 5.00 ms (<20 us 0 0.00 ms, <100 us 0 0.00 ms, <500 us 0 0.00 ms, longer 1 5.00 \
             ms); other weights 0, 0.00 ms (<20 us 0 0.00 ms, <100 us 0 0.00 ms, <500 us 0 0.00 ms, longer 0 0.00 ms); the notes' price 1.00 ms a \
             frame over the title's threads, without the calls' thunks, and 0.20 ms of the thread that writes this | at +0x99<+0x11: 1.00 waits, \
             7.00 ms a frame to the signal: ran 2.00, not yet put 1.50, queued 1.00, taken 0.25, no note 0.15, lost track 0.10, not signalled by a \
             job known 2.00; past a guess 0.40; 6 jobs on the way; held +0x1000 put by +0x2000 x1 1.00 ms, +0x3000 put by another thread x1 0.50 ms"
        );
    }
}
