//! mac (`VICTORY_OPUS_LEAN`): the crate's decoder, the copy of it and the copy doing less, against one another. The
//! sound is of no title.

use std::time::Instant;

use opus_pure::{Application, Bandwidth, OpusEncoder, Signal};

use super::super::sound_sse::{Opus, Way};
use super::workers::floats;

const WAYS: [Way; 3] = [Way::Crate, Way::Sse, Way::Lean];

struct Dice(u32);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % n
    }
}

/// A voice of a sort (pulses at a pitch that wanders, through a resonance), music, clicks and silence by turns.
fn sound(channels: usize, frames: usize) -> Vec<f32> {
    let mut dice = Dice(0x2545_f491);
    let (mut pulse, mut low, mut band) = (0f32, 0f32, 0f32);
    let mut to = Vec::with_capacity(frames * channels);
    for i in 0..frames {
        let t = i as f32 / 48_000.0;
        let noise = dice.below(20_001) as f32 / 10_000.0 - 1.0;
        let part = (t / 0.35) as usize % 6;
        pulse += (120.0 + 35.0 * (t * 5.0).sin()) / 48_000.0;
        let beat = if pulse >= 1.0 { 1.0 } else { 0.0 };
        pulse -= beat;
        low += 0.09 * band;
        band += 0.09 * (beat * 6.0 + 0.03 * noise - low) - 0.03 * band;
        let tone = |f: f32| (f * t * std::f32::consts::TAU).sin();
        for c in 0..channels {
            let aside = 1.0 - 0.6 * c as f32;
            to.push(match part {
                0 | 1 => 0.5 * low * aside,
                2 => 0.2 * (tone(220.0) + tone(554.4 + 3.0 * c as f32) + tone(3_322.0)),
                3 => 0.3 * noise * if i % 4_801 < 300 { 1.0 } else { 0.05 },
                4 => 0.15 * noise * aside + 0.4 * low,
                _ => 0.0,
            });
        }
    }
    to
}

fn same(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()))
}

fn encoder(channels: usize, application: Application) -> OpusEncoder {
    OpusEncoder::new(48_000, channels, application).unwrap()
}

/// SILK, both layers, CELT: by the packet's first byte (RFC 6716, 3.1).
fn mode_of(packet: &[u8]) -> usize {
    match packet[0] >> 3 {
        0..=11 => 0,
        12..=15 => 1,
        _ => 2,
    }
}

/// One stream for a decoder of `channels`, whose rate, bandwidth, frame length, kind and channels change as it goes,
/// with losses of one to nine packets, packets cut short and packets with wrong bytes. Returns how many whole packets
/// of each mode there were. Each packet is decoded with the float control word `word` (what the system does in between
/// may leave another).
fn a_changing_stream(channels: usize, packets: usize, seed: u32, word: u64) -> [usize; 3] {
    let mut dice = Dice(seed);
    let pcm = [sound(1, 6 * 48_000), sound(2, 6 * 48_000)];
    let mut encoders = [1, 2].map(|c| [encoder(c, Application::Audio), encoder(c, Application::Voip)]);
    let mut decoders = WAYS.map(|way| Opus::which(way, channels).unwrap());
    let mut out = WAYS.map(|_| vec![0f32; 5_760 * channels]);
    let mut packet = [0u8; 4_000];
    let mut modes = [0; 3];
    let (mut at, mut lost, mut coded, mut kind, mut frames) = (0, 0, 0, 0, 960);
    for number in 0..packets {
        if dice.below(9) == 0 {
            (coded, kind) = (dice.below(2), dice.below(2));
            let e = &mut encoders[coded][kind];
            e.bitrate_bps = [9_000, 14_000, 22_000, 32_000, 48_000, 96_000, 160_000][dice.below(7)];
            e.signal_type = [None, Some(Signal::Voice), Some(Signal::Music)][dice.below(3)];
            e.force_bandwidth = [
                None,
                Some(Bandwidth::Narrowband),
                Some(Bandwidth::Mediumband),
                Some(Bandwidth::Wideband),
                Some(Bandwidth::Superwideband),
                Some(Bandwidth::Fullband),
            ][dice.below(6)];
            frames = [120, 240, 480, 960, 960, 960, 1_920, 2_880][dice.below(8)];
        }
        let per = coded + 1;
        if (at + frames) * per > pcm[coded].len() {
            at = 0;
        }
        let piece = &pcm[coded][at * per..(at + frames) * per];
        at += frames;
        let Ok(n) = encoders[coded][kind].encode(piece, frames, &mut packet) else { continue };
        if lost == 0 && dice.below(40) == 0 {
            lost = 1 + dice.below(9);
        }
        let mut data = &packet[..n];
        // (The room given says how long a lost packet was.)
        let mut room = 5_760;
        if lost > 0 {
            lost -= 1;
            data = &[];
            room = [frames, 5_760][usize::from(dice.below(20) == 0)];
        } else {
            match dice.below(60) {
                0 => data = &packet[..1 + dice.below(n)],
                // (Not where sums are checked: a wrong packet's may go past 32 bits in the crate as well.)
                1 if !cfg!(debug_assertions) => {
                    for _ in 0..3 {
                        let wrong = dice.below(n);
                        if wrong > 0 {
                            packet[wrong] ^= 1 + dice.below(255) as u8;
                        }
                    }
                    data = &packet[..n];
                }
                _ => modes[mode_of(data)] += 1,
            }
        }
        let got = [0, 1, 2].map(|way| {
            floats::set(word);
            decoders[way].decode(data, room, &mut out[way][..room * channels])
        });
        let said = || format!("to {channels} channels, seed {seed}, packet {number} ({per} channels, frames of {frames}, {} bytes)", data.len());
        assert_eq!((got[0], got[1]), (got[2], got[2]), "{}", said());
        let kept = got[2].unwrap_or(0) * channels;
        for way in [0, 1] {
            let bad = (0..kept).find(|&i| !same(&out[way][i..=i], &out[2][i..=i]));
            assert_eq!(bad, None, "the first other sample against {:?}, {}", WAYS[way], said());
        }
        if dice.below(400) == 0 {
            decoders.iter_mut().for_each(Opus::reset);
        }
    }
    modes
}

#[test]
fn a_lean_opus_stream_is_the_same_to_the_bit() {
    let mut modes = [0; 3];
    let kept = floats::keep();
    // As a thread begins, and with very small numbers flushed, as the title's mixer has it.
    for word in [kept.0, kept.0 | floats::FLUSH] {
        for channels in [1, 2] {
            for seed in [0x9e37_79b9, 0x7f4a_7c15, 0x1234_5678] {
                let of = a_changing_stream(channels, 1_000, seed, word);
                modes.iter_mut().zip(of).for_each(|(all, of)| *all += of);
            }
        }
    }
    println!("whole packets: SILK {}, both {}, CELT {}", modes[0], modes[1], modes[2]);
    assert!(modes.iter().all(|&n| n >= 200), "not every mode was tried: {modes:?}");
}

/// `test --release -p victory-hle opus_lean_throughput -- --ignored --nocapture`: microseconds a packet of 20 ms, the
/// least of seven rounds.
#[test]
#[ignore = "benchmark"]
fn opus_lean_throughput() {
    let kinds = [
        ("SILK, mono, 16 kbit/s", 1, Application::Voip, 16_000, Some(Bandwidth::Wideband), Some(Signal::Voice)),
        ("both layers, mono, 28 kbit/s", 1, Application::Voip, 28_000, Some(Bandwidth::Fullband), Some(Signal::Voice)),
        ("CELT, mono, 48 kbit/s", 1, Application::RestrictedLowDelay, 48_000, None, None),
        ("CELT, mono, 96 kbit/s", 1, Application::RestrictedLowDelay, 96_000, None, None),
        ("CELT, stereo, 128 kbit/s", 2, Application::RestrictedLowDelay, 128_000, None, None),
    ];
    for (name, channels, application, rate, bandwidth, signal) in kinds {
        let mut e = encoder(channels, application);
        (e.bitrate_bps, e.force_bandwidth, e.signal_type) = (rate, bandwidth, signal);
        let mut modes = [0; 3];
        let packets: Vec<Vec<u8>> = sound(channels, 12 * 48_000)
            .chunks_exact(960 * channels)
            .map(|piece| {
                let mut packet = vec![0; 4_000];
                let n = e.encode(piece, 960, &mut packet).unwrap();
                packet.truncate(n);
                modes[mode_of(&packet)] += 1;
                packet
            })
            .collect();
        let mut out = vec![0f32; 5_760 * channels];
        let mut least = [f64::MAX; 3];
        for round in 0..7 {
            for step in 0..3 {
                let at = (round + step) % 3;
                let mut decoder = Opus::which(WAYS[at], channels).unwrap();
                let began = Instant::now();
                for packet in &packets {
                    std::hint::black_box(decoder.decode(packet, 5_760, &mut out));
                }
                least[at] = least[at].min(began.elapsed().as_secs_f64() * 1e6 / packets.len() as f64);
            }
        }
        println!(
            "{name} (packets by mode {modes:?}): {:.2} us with the crate, {:.2} with SOUND_SSE, {:.2} with OPUS_LEAN: {:.2} times as fast as SOUND_SSE",
            least[0],
            least[1],
            least[2],
            least[1] / least[2]
        );
    }
}
