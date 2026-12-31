//! mac (`VICTORY_AUDIO_COUNT=1`, off by default, log only): three counts of
//! the title's sound. Nothing is decoded another way.
//!
//! - XMA: whether frames are lost where one input buffer of a voice ends and
//!   the next begins. A frame is read from one buffer only
//!   (`victory_formats::xma::read_frame`); one that begins in a buffer and
//!   ends in the next is dropped, 512 samples of it. Counted: inputs that
//!   ended; those that ended within a frame; and of the inputs begun after
//!   such a one, those that open with the rest of a frame (the frame was
//!   lost) and those that do not (the title gives it again whole, or the end
//!   was no frame). Also inputs whose first packet has no frame beginning in
//!   it: the place read from then is not a frame's. ("Within a frame" may be
//!   too many: an end with fewer than 15 bits left counts as one. The rest
//!   of a frame in the next input is the sure sign.)
//! - Opus: packets decoded, those that failed, the streams they were of, how
//!   much sound they made for each second (as many streams played at once)
//!   and the time it took, with `VICTORY_APU_THREADS` or without.
//! - Levels, before the title mixes and after: the peak, the samples from
//!   0.9 on, those at the limit (1) or past it and the flat tops they make,
//!   in each decoded Opus packet, XMA block and convolution, and in what the
//!   title writes to the stream's channels (`VICTORY_AUDIO_STEADY` wraps
//!   those). Only counts, no sound, is kept. What is flat in the last and
//!   not in the others, the title's own mix has cut.
//!
//! A line each every 5 s (the levels': every second) while there is something
//! to count.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use victory_formats::xma;

const LINE_EVERY: Duration = Duration::from_secs(5);
/// The levels': what is heard at a moment is looked up by its second.
const LEVELS_EVERY: Duration = Duration::from_secs(1);

/// Whether the switch is set; read and said once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_AUDIO_COUNT").is_ok_and(|v| v.trim() == "1");
        if on {
            tracing::info!("VICTORY_AUDIO_COUNT=1: frames lost between XMA inputs, the Opus streams and the sound's levels are counted");
        }
        on
    })
}

/// How long since the last line of `since`, where that is long enough for another; the first call only begins.
fn due(since: &Mutex<Option<Instant>>, every: Duration) -> Option<f64> {
    // (Whoever finds another writing the line leaves it to that one.)
    let mut since = since.try_lock().ok()?;
    let now = Instant::now();
    let passed = now.duration_since(*since.get_or_insert(now));
    if passed < every {
        return None;
    }
    *since = Some(now);
    Some(passed.as_secs_f64())
}

// XMA.

/// What one read of a voice's input met.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Read {
    /// The read was an input's first, of a voice that has decoded before: that input's first packet says a frame
    /// begun before it ends in it.
    opens_with_rest: bool,
    /// (The same read:) no frame begins in the first packet.
    opens_without: bool,
    first: bool,
    /// No frame came of it.
    ended: bool,
    /// And one begins there whose end is not in this input.
    cut: bool,
}

impl Read {
    /// A read of `data` at bit `at` that gave a frame or did not (`got`); `first`: the input's first.
    pub(super) fn of(data: &[u8], at: usize, got: bool, first: bool) -> Read {
        let head = first.then(|| xma::packet(data, 0)).flatten();
        Read {
            opens_with_rest: head.is_some_and(|p| p.first_frame_bit > 0),
            opens_without: head.is_some_and(|p| p.frames == 0),
            first,
            ended: !got,
            cut: !got && xma::frame_is_cut(data, at),
        }
    }
}

/// [`Read`]s since the last line: inputs that ended; within a frame; begun after such a one with the rest of a frame;
/// without; inputs whose first packet has no frame.
static XMA_INPUTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// Adds a read to `counts`; `cut` is the voice's: its last input ended within a frame.
fn add_read(counts: &[AtomicU64; 5], read: Read, cut: &mut bool) {
    let add = |i: usize| counts[i].fetch_add(1, Relaxed);
    if read.first {
        if std::mem::take(cut) {
            add(if read.opens_with_rest { 2 } else { 3 });
        }
        if read.opens_without {
            add(4);
        }
    }
    if read.ended {
        add(0);
        if read.cut {
            add(1);
            *cut = true;
        }
    }
}

/// An input ended with its last whole frame: no read finds that out.
pub(super) fn input_ended() {
    XMA_INPUTS[0].fetch_add(1, Relaxed);
}

/// Counts a voice's read, and writes the line.
pub(super) fn xma_read(read: Read, cut: &mut bool) {
    static SINCE: Mutex<Option<Instant>> = Mutex::new(None);
    add_read(&XMA_INPUTS, read, cut);
    if let Some(seconds) = due(&SINCE, LINE_EVERY) {
        tracing::info!("{}", xma_words(std::array::from_fn(|i| XMA_INPUTS[i].swap(0, Relaxed)), seconds));
    }
}

fn xma_words([ended, cut, lost, again, without]: [u64; 5], seconds: f64) -> String {
    format!(
        "XMA inputs (VICTORY_AUDIO_COUNT, {seconds:.1} s): ended {ended}, within a frame {cut}; the next one opened with the frame's rest \
         {lost} (each a frame lost, 512 samples), did not {again}; first packet with no frame {without}"
    )
}

// Opus.

/// Since the last line: packets, those that failed, samples for each channel given to the title, and the time (ns).
static OPUS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// The streams the packets were of, a bit each (a title may ask for 500; two connections' streams of one number are one here).
static OPUS_STREAMS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// Of the packets timed on a core too ([`opus_on_core`]), for one channel and for two: how many, and their nanoseconds by the
/// clock and on a core.
static OPUS_CORE: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
/// (A prime: a mix's voices come by turns.)
const OPUS_CORE_EVERY: u64 = 61;

/// Whether the packet about to be decoded is one to time on a core too.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn opus_core_turn() -> bool {
    static TURN: AtomicU64 = AtomicU64::new(0);
    TURN.fetch_add(1, Relaxed).is_multiple_of(OPUS_CORE_EVERY)
}

/// Such a packet, for `channels`, took `clock`, and `core` nanoseconds of its thread on a core.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn opus_on_core(channels: usize, clock: Duration, core: u64) {
    let at = 3 * usize::from(channels == 2);
    for (count, n) in OPUS_CORE[at..at + 3].iter().zip([1, clock.as_nanos() as u64, core]) {
        count.fetch_add(n, Relaxed);
    }
}

/// A packet of `stream` that gave `frames` samples for each channel in `took`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn opus_packet(stream: u32, failed: bool, frames: u32, took: Duration) {
    static SINCE: Mutex<Option<Instant>> = Mutex::new(None);
    for (count, n) in OPUS.iter().zip([1, u64::from(failed), u64::from(frames), took.as_nanos() as u64]) {
        count.fetch_add(n, Relaxed);
    }
    if let Some(word) = OPUS_STREAMS.get(stream as usize / 64) {
        word.fetch_or(1 << (stream % 64), Relaxed);
    }
    if let Some(seconds) = due(&SINCE, LINE_EVERY) {
        let streams = OPUS_STREAMS.iter().map(|w| w.swap(0, Relaxed).count_ones()).sum();
        let core = std::array::from_fn(|i| OPUS_CORE[i].swap(0, Relaxed));
        tracing::info!("{}{}", opus_words(std::array::from_fn(|i| OPUS[i].swap(0, Relaxed)), streams, seconds), opus_core_words(core));
    }
}

fn opus_words([packets, failed, frames, ns]: [u64; 4], streams: u32, seconds: f64) -> String {
    let per = |n: u64| n as f64 / seconds.max(1e-9);
    format!(
        "Opus (VICTORY_AUDIO_COUNT, {seconds:.1} s): streams heard of {streams}, as many at once as {:.1}; packets {:.0} a second, failed \
         {failed}; decoding {:.1} ms a second",
        per(frames) / 48_000.0,
        per(packets),
        per(ns) / 1e6,
    )
}

fn opus_core_words([one, one_clock, one_core, two, two_clock, two_core]: [u64; 6]) -> String {
    let us = |ns: u64, n: u64| ns as f64 / n.max(1) as f64 / 1e3;
    format!(
        " by the clock; one packet in {OPUS_CORE_EVERY} was timed on a core too, each: mono {:.1} us by the clock, {:.1} on a core ({one}), \
         stereo {:.1} and {:.1} ({two})",
        us(one_clock, one),
        us(one_core, one),
        us(two_clock, two),
        us(two_core, two),
    )
}

// Levels: where the sound's shape is lost.

/// The places a level is counted at ([`levels`]).
#[derive(Clone, Copy)]
pub(crate) enum Place {
    /// What the title writes to the stream's channels: its whole mix, after its own limiter.
    Out,
    /// A decoded Opus packet, before the title mixes it.
    Opus,
    /// A block of an XMA voice as the title gets it, 16 bits.
    Xma,
    /// A convolution's input and its output, our gain in it.
    ConvolvedIn,
    ConvolvedOut,
}

const PLACES: [&str; 5] = ["written out", "Opus", "XMA", "convolution in", "convolution out"];

/// Of one piece of sound.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Levels {
    samples: u64,
    /// From 0.9 on, whatever comes above.
    near: u64,
    /// At the limit (1, or the last step of 16 bits) or past it.
    at: u64,
    /// Past 1: floats only.
    over: u64,
    /// Flat tops: two or more neighbours of a channel at the limit or past it on one side.
    flat: u64,
    /// Not a number, or infinite.
    broken: u64,
    peak: f32,
}

/// The last step of 16 bits is 32767 / 32768.
const LIMIT: f32 = 0.999_96;

impl Levels {
    /// Interleaved `samples` of `channels`.
    fn of(samples: impl Iterator<Item = f32>, channels: usize) -> Levels {
        let mut l = Levels::default();
        // The channel's sample before: -1 or 1 at the limit, 0 below; and whether that top is counted.
        let mut before = [(0i8, false); 2];
        for (i, v) in samples.enumerate() {
            let last = &mut before[i % channels.clamp(1, 2)];
            l.samples += 1;
            let a = v.abs();
            if !a.is_finite() {
                l.broken += 1;
                *last = (0, false);
                continue;
            }
            l.peak = l.peak.max(a);
            if a < 0.9 {
                *last = (0, false);
                continue;
            }
            l.near += 1;
            if a < LIMIT {
                *last = (0, false);
                continue;
            }
            l.at += 1;
            l.over += u64::from(a > 1.0);
            let side = if v < 0.0 { -1 } else { 1 };
            let again = last.0 == side;
            if again && !last.1 {
                l.flat += 1;
            }
            *last = (side, again);
        }
        l
    }
}

/// Since the last line, a row for each [`Place`]: pieces, pieces with a sample at the limit, then [`Levels`]' samples,
/// near, at, over, flat and broken.
static LEVELS: [[AtomicU64; 8]; 5] = [const { [const { AtomicU64::new(0) }; 8] }; 5];
/// The peaks' bits (floats from 0 on sort as their bits do).
static PEAKS: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

/// Counts a piece of sound, interleaved `samples` of `channels`, and writes the line. Asked for only where [`on`].
pub(crate) fn levels(place: Place, samples: impl Iterator<Item = f32>, channels: usize) {
    static SINCE: Mutex<Option<Instant>> = Mutex::new(None);
    let l = Levels::of(samples, channels);
    if l.samples == 0 {
        return;
    }
    let row = &LEVELS[place as usize];
    for (sum, n) in row.iter().zip([1, u64::from(l.at > 0), l.samples, l.near, l.at, l.over, l.flat, l.broken]) {
        if n > 0 {
            sum.fetch_add(n, Relaxed);
        }
    }
    PEAKS[place as usize].fetch_max(l.peak.to_bits(), Relaxed);
    if let Some(seconds) = due(&SINCE, LEVELS_EVERY) {
        let rows = std::array::from_fn(|p| std::array::from_fn(|i| LEVELS[p][i].swap(0, Relaxed)));
        tracing::info!("{}", level_words(rows, std::array::from_fn(|p| f32::from_bits(PEAKS[p].swap(0, Relaxed))), seconds));
    }
}

fn level_words(rows: [[u64; 8]; 5], peaks: [f32; 5], seconds: f64) -> String {
    let mut line = format!("levels (VICTORY_AUDIO_COUNT, {seconds:.1} s)");
    for ((name, [pieces, with, samples, near, at, over, flat, broken]), peak) in PLACES.iter().zip(rows).zip(peaks) {
        if pieces > 0 {
            line += &format!(
                "; {name}: peak {peak:.5}, pieces {pieces}, at the limit {with}, samples {samples}, from 0.9 {near}, at the limit {at}, \
                 past it {over}, flat tops {flat}, no number {broken}"
            );
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_tell_a_cut_top_from_a_loud_one() {
        let of = |v: &[f32], channels| Levels::of(v.iter().copied(), channels);
        assert_eq!(of(&[], 2), Levels::default());
        // Loud, whole: one touch of the limit is no flat top.
        assert_eq!(of(&[0.5, 0.95, 1.0, 0.95, -0.2], 1), Levels { samples: 5, near: 3, at: 1, peak: 1.0, ..Default::default() });
        // Cut: three in a row are one top, and one on the other side is another.
        assert_eq!(of(&[1.0, 1.0, 1.0, -1.0, -1.0, 0.0], 1), Levels { samples: 6, near: 5, at: 5, flat: 2, peak: 1.0, ..Default::default() });
        // Neighbours are a channel's own: left is cut, right touches once.
        assert_eq!(of(&[1.0, 1.0, 1.0, 0.0], 2), Levels { samples: 4, near: 3, at: 3, flat: 1, peak: 1.0, ..Default::default() });
        assert_eq!(of(&[1.5, f32::NAN, 1.5], 1), Levels { samples: 3, near: 2, at: 2, over: 2, broken: 1, peak: 1.5, ..Default::default() });
        // 16 bits: both ends are the limit, a step inside is not.
        let pcm = [i16::MAX, i16::MIN, i16::MAX - 1].map(|v| f32::from(v) / 32768.0);
        assert_eq!(of(&pcm, 1), Levels { samples: 3, near: 3, at: 2, peak: 1.0, ..Default::default() });
    }

    #[test]
    fn the_levels_line_names_only_the_places_heard() {
        let mut rows = [[0; 8]; 5];
        rows[Place::Out as usize] = [500, 2, 480_000, 90, 7, 0, 3, 0];
        assert_eq!(
            level_words(rows, [1.0, 0.0, 0.0, 0.0, 0.0], 5.0),
            "levels (VICTORY_AUDIO_COUNT, 5.0 s); written out: peak 1.00000, pieces 500, at the limit 2, samples 480000, from 0.9 90, \
             at the limit 7, past it 0, flat tops 3, no number 0"
        );
    }

    /// A packet's header: `frames` begin in it, the first at `first_frame_bit`.
    fn packet(frames: u32, first_frame_bit: u32) -> Vec<u8> {
        let mut data = vec![0; xma::PACKET_BYTES];
        data[..4].copy_from_slice(&(frames << 26 | first_frame_bit << 11).to_be_bytes());
        data
    }

    #[test]
    fn a_frame_lost_between_two_inputs_is_told_from_one_given_again() {
        let counts = [const { AtomicU64::new(0) }; 5];
        let seen = || std::array::from_fn::<u64, 5, _>(|i| counts[i].load(Relaxed));
        let mut cut = false;
        // A frame of 200 bits that begins 100 bits before the end.
        let mut data = packet(1, 0);
        let at = data.len() * 8 - 100;
        for bit in 0..15 {
            if 200 >> (14 - bit) & 1 == 1 {
                data[(at + bit) / 8] |= 0x80 >> ((at + bit) % 8);
            }
        }
        let read = Read::of(&data, at, false, false);
        assert_eq!(read, Read { ended: true, cut: true, ..Default::default() });
        add_read(&counts, read, &mut cut);
        assert!(cut);
        assert_eq!(seen(), [1, 1, 0, 0, 0]);
        // The next input opens with its rest: lost.
        add_read(&counts, Read::of(&packet(1, 100), 132, true, true), &mut cut);
        assert!(!cut);
        assert_eq!(seen(), [1, 1, 1, 0, 0]);
        // The same end, and an input that begins with a frame: given again.
        add_read(&counts, read, &mut cut);
        add_read(&counts, Read::of(&packet(1, 0), 32, true, true), &mut cut);
        assert_eq!(seen(), [2, 2, 1, 1, 0]);
        // An end that is no frame's (padding), then an input that opens with a rest: nothing lost of this voice's.
        add_read(&counts, Read::of(&packet(1, 0), at, false, false), &mut cut);
        add_read(&counts, Read::of(&packet(1, 100), 132, true, true), &mut cut);
        assert_eq!(seen(), [3, 2, 1, 1, 0]);
        add_read(&counts, Read::of(&packet(0, 0x7fff), 32, true, true), &mut cut);
        assert_eq!(seen(), [3, 2, 1, 1, 1]);
    }

    #[test]
    fn the_lines_say_the_counts() {
        assert_eq!(
            xma_words([40, 3, 2, 1, 0], 5.0),
            "XMA inputs (VICTORY_AUDIO_COUNT, 5.0 s): ended 40, within a frame 3; the next one opened with the frame's rest 2 (each a \
             frame lost, 512 samples), did not 1; first packet with no frame 0"
        );
        assert_eq!(
            opus_core_words([2, 60_000, 30_000, 1, 40_000, 25_000]),
            " by the clock; one packet in 61 was timed on a core too, each: mono 30.0 us by the clock, 15.0 on a core (2), stereo 40.0 and 25.0 (1)"
        );
        assert_eq!(
            opus_words([500, 1, 480_000, 250_000_000], 7, 5.0),
            "Opus (VICTORY_AUDIO_COUNT, 5.0 s): streams heard of 7, as many at once as 2.0; packets 100 a second, failed 1; decoding \
             50.0 ms a second"
        );
    }
}
