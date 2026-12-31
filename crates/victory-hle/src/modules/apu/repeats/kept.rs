//! What caches of decoded Opus packets would have (`VICTORY_OPUS_REPEATS=1`, log only): empty ones, that hold hashes and sizes
//! and no sample, beside the game. Six: 64, 128 and 256 MiB, each keeping a packet from the first time it is decoded, and from
//! the second.
//!
//! A packet is kept only behind the one before it in its stream, so that whatever is had is had from its sound's first packet
//! on; sounds that begin with the same packet are one group, and go together, the one not heard for the longest first. A group
//! takes no more than an eighth of a cache. A packet's room is its samples and a quarter of a decoder's state: with every
//! fourth packet the state would be kept as well, so that a new packet behind had ones can be decoded.
//!
//! Such new packets are counted apart: at the end of what is kept of the sound, or in the middle of it, where another went on
//! otherwise.
//!
//! The title's thread leaves [`Record`]s; a thread of ours takes them ten times a second and does all the rest. Times between
//! two of one packet are therefore true to a tenth of a second.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// Records that wait at the most (some two seconds of them): more are lost, and the line says so.
pub(super) const MOST_RECORDS: usize = 1 << 14;
const LOOK_EVERY: Duration = Duration::from_millis(100);
const LINE_EVERY: Duration = Duration::from_secs(5);
const MIB: usize = 1 << 20;
/// A decoder's state for one channel and for two, by its fields; one is kept with every [`STATE_EVERY`]th packet.
const STATE: [u32; 2] = [20 << 10, 32 << 10];
const STATE_EVERY: u32 = 4;
/// The part of a cache a group may have.
const GROUP: usize = 8;
/// Seconds between a packet and the same one again, for the line.
const AFTER: [u32; 4] = [2, 5, 15, 60];

/// A decoded packet. `before` and `way`: the hash of its stream's packets up to it and with it; `root`: of the first alone.
#[derive(Clone, Copy, Debug)]
pub(super) struct Record {
    pub(super) stream: u32,
    /// `None`: the stream's first.
    pub(super) before: Option<u64>,
    pub(super) way: u64,
    pub(super) root: u64,
    pub(super) room: Room,
}

/// The bytes it would take, its part of the states in them.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Room {
    bytes: u32,
    stereo: bool,
}

/// For `samples` of all `channels` together.
pub(super) fn room(samples: usize, channels: usize) -> Room {
    let stereo = channels == 2;
    Room { bytes: samples as u32 * 4 + STATE[usize::from(stereo)] / STATE_EVERY, stereo }
}

#[derive(Default)]
struct Group {
    bytes: usize,
    /// When it was last used.
    tick: u64,
    ways: Vec<u64>,
}

/// Since the last line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    had: u64,
    /// New packets behind had ones: at the end of what is kept, in the middle, and where what was before it had gone meanwhile.
    end: u64,
    middle: u64,
    gone: u64,
}

/// An empty cache.
struct Empty {
    budget: usize,
    /// Kept from the second time on.
    second: bool,
    used: usize,
    /// What is kept, and whether something is kept behind it.
    ways: HashMap<u64, bool>,
    groups: HashMap<u64, Group>,
    order: BTreeSet<(u64, u64)>,
    /// The streams whose last packet was had.
    having: HashMap<u32, u64>,
    counts: Counts,
}

impl Empty {
    fn new(budget: usize, second: bool) -> Empty {
        Empty {
            budget,
            second,
            used: 0,
            ways: HashMap::new(),
            groups: HashMap::new(),
            order: BTreeSet::new(),
            having: HashMap::new(),
            counts: Counts::default(),
        }
    }

    /// The group `root`, used at `tick`.
    fn used_now(&mut self, root: u64, tick: u64) -> &mut Group {
        let group = self.groups.entry(root).or_default();
        if group.tick != tick || group.ways.is_empty() {
            self.order.remove(&(group.tick, root));
            self.order.insert((tick, root));
            group.tick = tick;
        }
        group
    }

    /// `known`: it was decoded before.
    fn packet(&mut self, r: &Record, known: bool, tick: u64) {
        let having = self.having.remove(&r.stream);
        if self.ways.contains_key(&r.way) {
            self.counts.had += 1;
            self.having.insert(r.stream, r.way);
            self.used_now(r.root, tick);
            return;
        }
        // (A stream begun again is behind nothing.)
        if let (Some(_), Some(before)) = (having, r.before) {
            match self.ways.get(&before) {
                Some(false) => self.counts.end += 1,
                Some(true) => self.counts.middle += 1,
                None => self.counts.gone += 1,
            }
        }
        let bytes = r.room.bytes as usize;
        let group = self.groups.get(&r.root).map_or(0, |g| g.bytes);
        if (self.second && !known) || r.before.is_some_and(|before| !self.ways.contains_key(&before)) || group + bytes > self.budget / GROUP {
            return;
        }
        while self.used + bytes > self.budget {
            let Some(&oldest) = self.order.iter().find(|(_, root)| *root != r.root) else { return };
            self.order.remove(&oldest);
            if let Some(gone) = self.groups.remove(&oldest.1) {
                self.used -= gone.bytes;
                for way in gone.ways {
                    self.ways.remove(&way);
                }
            }
        }
        if let Some(followed) = r.before.and_then(|before| self.ways.get_mut(&before)) {
            *followed = true;
        }
        self.ways.insert(r.way, false);
        self.used += bytes;
        let group = self.used_now(r.root, tick);
        group.bytes += bytes;
        group.ways.push(r.way);
    }

    fn words(&mut self, packets: u64) -> String {
        let c = std::mem::take(&mut self.counts);
        format!(
            "; {} MiB from the {} time: had {:.1} %, new ones behind them {} at the end, {} in the middle, {} with it gone; holds {} MiB, {} sounds",
            self.budget / MIB,
            if self.second { "second" } else { "first" },
            c.had as f64 * 100.0 / packets.max(1) as f64,
            c.end,
            c.middle,
            c.gone,
            self.used / MIB,
            self.groups.len()
        )
    }
}

/// All that the thread has.
struct Books {
    /// The packets decoded so far, and when last, in tenths of a second.
    known: HashMap<u64, u32>,
    empty: Vec<Empty>,
    packets: u64,
    stereo: u64,
    /// Decoded before, by [`AFTER`]; the last: later than all.
    again: [u64; AFTER.len() + 1],
    let_go: u64,
}

impl Books {
    fn new() -> Books {
        let empty = [64, 128, 256].into_iter().flat_map(|mib| [false, true].map(|second| Empty::new(mib * MIB, second))).collect();
        Books { known: HashMap::new(), empty, packets: 0, stereo: 0, again: [0; AFTER.len() + 1], let_go: 0 }
    }

    /// `now`: tenths of a second since the thread began.
    fn packet(&mut self, r: &Record, now: u32) {
        self.packets += 1;
        self.stereo += u64::from(r.room.stereo);
        if self.known.len() >= super::KEPT {
            self.known.clear();
            self.let_go += 1;
        }
        let last = self.known.insert(r.way, now);
        if let Some(last) = last {
            let after = now.saturating_sub(last);
            self.again[AFTER.iter().position(|&s| after < s * 10).unwrap_or(AFTER.len())] += 1;
        }
        for empty in &mut self.empty {
            empty.packet(r, last.is_some(), u64::from(now));
        }
    }

    /// The line, and the counts begin anew; `None`: no packet since the last.
    fn line(&mut self, secs: f64, lost: u64) -> Option<String> {
        let packets = std::mem::take(&mut self.packets);
        if packets == 0 {
            return None;
        }
        let share = |n: u64| n as f64 * 100.0 / packets as f64;
        let again = std::mem::take(&mut self.again);
        let mut line = format!(
            "Opus kept (VICTORY_OPUS_REPEATS, empty caches, {secs:.1} s): {packets} packets, stereo {:.1} %; decoded before {:.1} %: within 2 s {:.1}, 5 s {:.1}, 15 s {:.1}, 60 s {:.1}, later {:.1}; \
             records lost {lost}, what was heard let go of {} times; room: samples and a decoder's state with every fourth packet",
            share(std::mem::take(&mut self.stereo)),
            share(again.iter().sum()),
            share(again[0]),
            share(again[1]),
            share(again[2]),
            share(again[3]),
            share(again[4]),
            self.let_go
        );
        for empty in &mut self.empty {
            line += &empty.words(packets);
        }
        Some(line)
    }
}

/// Begins the thread; once.
pub(super) fn start() {
    if let Err(error) = std::thread::Builder::new().name("opus repeats".into()).spawn(run) {
        tracing::warn!(%error, "VICTORY_OPUS_REPEATS: no thread for the empty caches: no \"Opus kept\" lines");
    }
}

fn run() {
    let (began, mut said) = (Instant::now(), Instant::now());
    let mut books = Books::new();
    let mut records = Vec::with_capacity(MOST_RECORDS);
    loop {
        std::thread::sleep(LOOK_EVERY);
        // (Its room goes to the title's thread, which so asks for none after the first time.)
        let lost = match &mut *super::HEARD.lock().unwrap_or_else(|e| e.into_inner()) {
            Some(heard) => {
                std::mem::swap(&mut heard.records, &mut records);
                heard.lost
            }
            None => 0,
        };
        let now = (began.elapsed().as_millis() / 100) as u32;
        for record in records.drain(..) {
            books.packet(&record, now);
        }
        let secs = said.elapsed().as_secs_f64();
        if secs >= LINE_EVERY.as_secs_f64() {
            said = Instant::now();
            if let Some(line) = books.line(secs, lost) {
                tracing::info!("{line}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packets `ways` of one stream from its beginning, each of `bytes`.
    fn sound(stream: u32, ways: &[u64], bytes: u32) -> Vec<Record> {
        let before = |i: usize| i.checked_sub(1).map(|i| ways[i]);
        ways.iter().enumerate().map(|(i, &way)| Record { stream, before: before(i), way, root: ways[0], room: Room { bytes, stereo: false } }).collect()
    }

    fn play(empty: &mut Empty, records: &[Record], known: bool, tick: u64) -> Counts {
        for r in records {
            empty.packet(r, known, tick);
        }
        std::mem::take(&mut empty.counts)
    }

    #[test]
    fn a_sound_is_had_again_and_goes_on_at_its_end_or_in_the_middle() {
        let mut empty = Empty::new(8000, false);
        assert_eq!(play(&mut empty, &sound(1, &[1, 2, 3], 10), false, 1), Counts::default());
        assert_eq!(play(&mut empty, &sound(2, &[1, 2, 3, 4], 10), false, 2), Counts { had: 3, end: 1, ..Counts::default() });
        assert_eq!(play(&mut empty, &sound(1, &[1, 2, 5], 10), false, 3), Counts { had: 2, middle: 1, ..Counts::default() });
        // Begun again behind had ones: nothing to go on from.
        play(&mut empty, &sound(1, &[1, 2], 10), false, 4);
        assert_eq!(play(&mut empty, &sound(1, &[9], 10), false, 4), Counts::default());
        assert_eq!((empty.used, empty.ways.len(), empty.groups.len(), empty.order.len()), (60, 6, 2, 2));
    }

    #[test]
    fn from_the_second_time_on() {
        let mut empty = Empty::new(8000, true);
        play(&mut empty, &sound(1, &[1, 2], 10), false, 1);
        assert_eq!(empty.used, 0);
        assert_eq!(play(&mut empty, &sound(1, &[1, 2], 10), true, 2).had, 0);
        assert_eq!(play(&mut empty, &sound(1, &[1, 2], 10), true, 3).had, 2);
    }

    #[test]
    fn the_sound_not_heard_for_longest_goes_whole_and_one_has_an_eighth_at_most() {
        let mut empty = Empty::new(800, false);
        for root in 0..8 {
            play(&mut empty, &sound(1, &[root * 10, root * 10 + 1], 50), false, root + 1);
        }
        assert_eq!((empty.used, empty.groups.len()), (800, 8));
        // The first is heard again: the second goes.
        assert_eq!(play(&mut empty, &sound(1, &[0, 1], 50), true, 20).had, 2);
        play(&mut empty, &sound(1, &[100], 50), false, 21);
        assert!(empty.ways.contains_key(&0) && !empty.ways.contains_key(&10) && !empty.ways.contains_key(&11));
        assert_eq!((empty.used, empty.groups.len(), empty.order.len()), (750, 8, 8));
        // A long one is kept from its beginning as far as its part goes, and not behind what is not kept.
        play(&mut empty, &sound(2, &[200, 201, 202, 203], 50), false, 22);
        assert!(empty.ways.contains_key(&201) && !empty.ways.contains_key(&202) && !empty.ways.contains_key(&203));
        assert!(empty.used <= 800);
    }

    #[test]
    fn the_line_has_the_times_between() {
        let mut books = Books::new();
        assert_eq!(books.line(5.0, 0), None);
        let mut records = sound(1, &[1, 2], 10);
        records[1].room = room(1920, 2);
        assert_eq!(records[1].room.bytes, 1920 * 4 + 8192);
        for now in [0, 19, 69, 1000] {
            records.iter().for_each(|r| books.packet(r, now));
        }
        let line = books.line(5.0, 3).unwrap();
        assert!(line.contains("8 packets, stereo 50.0 %; decoded before 75.0 %: within 2 s 25.0, 5 s 0.0, 15 s 25.0, 60 s 0.0, later 25.0; records lost 3"), "{line}");
        assert!(line.contains("; 64 MiB from the first time: had 75.0 %, new ones behind them 0 at the end") && line.contains("; 256 MiB from the second time: had 50.0 %"), "{line}");
        assert_eq!(books.line(5.0, 3), None);
    }
}
