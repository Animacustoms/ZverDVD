//! mac: `VICTORY_OPUS_REPEATS=1` (off by default, log only): how much of the title's Opus is decoded for nothing.
//!
//! A packet's samples hang on every packet of its stream before it. So a packet was decoded before, with the same
//! samples, only where the whole way to it from the stream's beginning was the same: a sound begun again, such as a shot.
//! Each stream carries a hash of its packets since it began; the hashes heard before are kept. This says what keeping
//! decoded sounds could save at most, and nothing is kept here.
//!
//! A stream's beginning is not told of where the title goes on to another sound without resetting, and then counts as
//! no repeat; streams of two connections with one number are taken for one. The hash has 64 bits; what it says is for
//! a log.
//!
//! What keeping them would save with the memory there is, empty caches say ([`kept`]): the title's thread only leaves a
//! short record of each packet for a thread of ours. Not for a run to measure: every packet is hashed.
//!
//! No clock is read on the title's thread, and its float control word is given back after a line: the title's
//! mixer computes by it.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::workers::floats;

mod kept;

/// Packets between two lines.
const LINE_EVERY: u64 = 20_000;
/// Hashes kept at the most; full, they are let go of all at once, and the line says how often that was.
const KEPT: usize = 1 << 20;
const BEGINNING: u64 = 0xcbf2_9ce4_8422_2325;

/// Whether the switch is set; read and said once.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    if let Some(on) = ON.get() {
        return *on;
    }
    let _floats = floats::keep();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_OPUS_REPEATS").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("VICTORY_OPUS_REPEATS=1: Opus packets decoded before in the same way, not asked for or silent are counted, and what caches of decoded packets would have (\"Opus kept\", every 5 s; not a run to measure)");
            kept::start();
        }
        on
    })
}

#[derive(Default)]
struct Heard {
    /// By stream: the hash of its packets since it began.
    ways: HashMap<u32, Way>,
    /// For [`kept`]'s thread.
    records: Vec<kept::Record>,
    lost: u64,
    before: HashSet<u64>,
    counts: Counts,
}

/// A stream's way: its hash, and the one of its first packet alone.
#[derive(Clone, Copy)]
struct Way {
    hash: u64,
    root: u64,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct Counts {
    packets: u64,
    bytes: u64,
    again: u64,
    /// Of which the title takes no sample.
    unasked: u64,
    /// Whose samples are all 0.
    silent: u64,
    let_go: u64,
}

impl Heard {
    fn packet(&mut self, stream: u32, packet: &[u8], asked: bool, silent: bool, room: kept::Room) {
        let way = self.ways.entry(stream).or_insert(Way { hash: BEGINNING, root: 0 });
        let before = way.hash;
        // (FNV-1a, the length first: two packets are not one longer.)
        for byte in (packet.len() as u32).to_le_bytes().iter().chain(packet) {
            way.hash = (way.hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        if before == BEGINNING {
            way.root = way.hash;
        }
        let way = *way;
        if self.records.len() < kept::MOST_RECORDS {
            self.records.push(kept::Record { stream, before: (before != BEGINNING).then_some(before), way: way.hash, root: way.root, room });
        } else {
            self.lost += 1;
        }
        if self.before.len() >= KEPT {
            self.before.clear();
            self.counts.let_go += 1;
        }
        let new = self.before.insert(way.hash);
        self.counts.packets += 1;
        self.counts.bytes += packet.len() as u64;
        self.counts.again += u64::from(!new);
        self.counts.unasked += u64::from(!asked);
        self.counts.silent += u64::from(silent);
    }
}

static HEARD: Mutex<Option<Heard>> = Mutex::new(None);

/// A packet was decoded to `samples`, of which the title asked for `frames` frames.
pub(super) fn packet(stream: u32, packet: &[u8], frames: u32, samples: &[f32], channels: usize) {
    let _floats = floats::keep();
    let silent = samples.iter().all(|&s| s == 0.0);
    let mut heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    let heard = heard.get_or_insert_default();
    heard.packet(stream, packet, frames != 0, silent, kept::room(samples.len(), channels));
    let c = heard.counts;
    if c.packets.is_multiple_of(LINE_EVERY) {
        let share = |n: u64| n as f64 * 100.0 / c.packets as f64;
        tracing::info!(
            "Opus so far: {} packets of {} bytes on average; decoded before in the same way {:.1} %, no sample asked for {:.1} %, silent {:.1} %; what was heard let go of {} times",
            c.packets,
            c.bytes / c.packets,
            share(c.again),
            share(c.unasked),
            share(c.silent),
            c.let_go,
        );
    }
}

/// The stream begins anew: activated or reset.
pub(super) fn begins(stream: u32) {
    let _floats = floats::keep();
    if let Some(heard) = &mut *HEARD.lock().unwrap_or_else(|e| e.into_inner()) {
        heard.ways.remove(&stream);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_begun_again_is_heard_before_and_only_that() {
        let mut heard = Heard::default();
        heard.packet(1, b"ab", true, false, kept::Room::default());
        heard.packet(1, b"c", true, false, kept::Room::default());
        // On another stream the same way; then elsewhere on.
        heard.packet(2, b"ab", true, true, kept::Room::default());
        heard.packet(2, b"c", false, false, kept::Room::default());
        heard.packet(2, b"d", true, false, kept::Room::default());
        assert_eq!(heard.counts, Counts { packets: 5, bytes: 7, again: 2, unasked: 1, silent: 1, let_go: 0 });
        // The same bytes cut otherwise, and the same packet later in a stream, are other ways.
        heard.packet(3, b"a", true, false, kept::Room::default());
        heard.packet(3, b"bc", true, false, kept::Room::default());
        heard.packet(1, b"ab", true, false, kept::Room::default());
        assert_eq!(heard.counts.again, 2);
        // Begun again.
        heard.ways.remove(&1);
        heard.packet(1, b"ab", true, false, kept::Room::default());
        assert_eq!(heard.counts.again, 3);
    }
}
