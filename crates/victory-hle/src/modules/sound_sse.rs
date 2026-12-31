//! mac (`VICTORY_SOUND_SSE=1`, off by default): the sound decoders' and the
//! convolution's arithmetic on several numbers at once with SSE2, which every
//! x86-64 has, and in the native ARM64 build with NEON. Their fast ways of before want AVX, which a program under an
//! ARM64 Wine is not told of. The operations and their order stay, so the
//! sound is the same to the bit: XMA (`victory_formats::xma`), Opus
//! ([`crate::opus`], a copy of the crate's decoder) and the convolution
//! (`dsp::convolve`).

use std::sync::OnceLock;

/// Whether the switch is set; read, said and given to the XMA decoder once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    // (The first call may be on the title's mixer thread, and the log's clock and locks take its flushing: `floats::keep`.)
    let _floats = super::apu::floats::keep();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_SOUND_SSE").is_ok_and(|v| v.trim() == "1") && victory_formats::xma::set_sse(true);
        if on {
            tracing::info!("VICTORY_SOUND_SSE=1: XMA, Opus and the convolution are computed with {}, the same samples", if cfg!(target_arch = "x86_64") { "SSE2" } else { "NEON" });
        }
        on
    })
}

/// mac (`VICTORY_OPUS_LEAN=1`, off by default, only with `VICTORY_SOUND_SSE=1`): the copy of the Opus decoder clears and
/// copies less and works on more numbers at once, for the same samples ([`crate::opus`]). Read and said once.
fn lean() -> bool {
    static LEAN: OnceLock<bool> = OnceLock::new();
    let _floats = super::apu::floats::keep();
    *LEAN.get_or_init(|| {
        let asked = std::env::var("VICTORY_OPUS_LEAN").is_ok_and(|v| v.trim() == "1");
        match (asked, on()) {
            (true, true) => tracing::info!("VICTORY_OPUS_LEAN=1: Opus is decoded with fewer clears and copies, the same samples"),
            (true, false) => tracing::warn!("VICTORY_OPUS_LEAN=1 does nothing without VICTORY_SOUND_SSE=1"),
            _ => {}
        }
        asked && on()
    })
}

/// The ways to decode Opus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Crate,
    Sse,
    Lean,
}

/// An Opus stream's decoder: the crate's, or with the switches the copy whose transform is written for SSE2, or that
/// copy doing less.
pub(crate) enum Opus {
    Crate(opus_pure::OpusDecoder),
    Sse(Box<crate::opus::OpusDecoder>),
}

impl Opus {
    /// Of 48 kHz; none where the decoder refuses.
    pub(crate) fn new(channels: usize) -> Option<Opus> {
        Self::which(if lean() { Way::Lean } else if on() { Way::Sse } else { Way::Crate }, channels)
    }

    pub(crate) fn which(way: Way, channels: usize) -> Option<Opus> {
        if way == Way::Crate {
            return opus_pure::OpusDecoder::new(48_000, channels).ok().map(Opus::Crate);
        }
        let mut decoder = Box::new(crate::opus::OpusDecoder::new(48_000, channels).ok()?);
        if way == Way::Lean {
            decoder.set_lean();
        }
        Some(Opus::Sse(decoder))
    }

    pub(crate) fn channels(&self) -> usize {
        match self {
            Opus::Crate(d) => d.channels(),
            Opus::Sse(d) => d.channels(),
        }
    }

    pub(crate) fn reset(&mut self) {
        match self {
            Opus::Crate(d) => drop(d.reset_state()),
            Opus::Sse(d) => drop(d.reset_state()),
        }
    }

    /// The packet's samples for each channel; none where it is bad.
    pub(crate) fn decode(&mut self, packet: &[u8], frames: usize, pcm: &mut [f32]) -> Option<usize> {
        match self {
            Opus::Crate(d) => d.decode(packet, frames, pcm).ok(),
            Opus::Sse(d) => d.decode(packet, frames, pcm).ok(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_pure::{Application, OpusEncoder};
    use std::time::{Duration, Instant};

    /// Sound of no title: a chord that slides, noise, and a click now and then (short blocks), with silence between.
    fn sound(channels: usize, frames: usize) -> Vec<f32> {
        let mut seed = 0x2545_f491u32;
        (0..frames * channels)
            .map(|i| {
                let (t, c) = ((i / channels) as f32 / 48_000.0, (i % channels) as f32);
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = seed as f32 / u32::MAX as f32 - 0.5;
                let tone = |f: f32| ((f + 40.0 * t) * t * std::f32::consts::TAU + c).sin();
                let click = if (i / channels) % 7_001 < 40 { 0.8 } else { 0.0 };
                if t.fract() > 0.9 { 0.0 } else { 0.2 * (tone(110.0) + tone(277.2) + tone(1_661.2)) + 0.15 * noise + click * noise }
            })
            .collect()
    }

    /// Packets of `sound`, of every kind of frame a stream may have, decoded both ways: each float's bits, and the time.
    fn opus_both_ways(seconds: usize, frames_of: &[usize]) -> [Duration; 2] {
        let mut took = [Duration::ZERO; 2];
        for channels in [1, 2] {
            let pcm = sound(channels, seconds * 48_000);
            for application in [Application::Audio, Application::Voip, Application::RestrictedLowDelay] {
                for &frames in frames_of {
                    let mut encoder = OpusEncoder::new(48_000, channels, application).unwrap();
                    let mut ways = [Way::Crate, Way::Sse].map(|way| Opus::which(way, channels).unwrap());
                    let mut out = [vec![0f32; 5_760 * channels], vec![0f32; 5_760 * channels]];
                    let mut packet = [0u8; 4_000];
                    for (at, piece) in pcm.chunks_exact(frames * channels).enumerate() {
                        let n = encoder.encode(piece, frames, &mut packet).unwrap();
                        // One in fifty is lost, one damaged.
                        let data = match at % 100 {
                            30 => &packet[..0],
                            80 => &packet[..n / 2],
                            _ => &packet[..n],
                        };
                        let mut got = [None; 2];
                        for way in [at % 2, 1 - at % 2] {
                            let began = Instant::now();
                            got[way] = ways[way].decode(data, 5_760, &mut out[way]);
                            took[way] += began.elapsed();
                        }
                        assert_eq!(got[0], got[1], "{channels} channels, frames of {frames}, packet {at}");
                        let kept = got[0].unwrap_or(0) * channels;
                        let same = out[0][..kept].iter().zip(&out[1][..kept]).all(|(a, b)| a.to_bits() == b.to_bits());
                        assert!(same, "{channels} channels, frames of {frames}, packet {at}: other samples");
                        if at % 500 == 499 {
                            ways.iter_mut().for_each(Opus::reset);
                        }
                    }
                }
            }
        }
        took
    }

    #[test]
    fn opus_decodes_the_same_with_sse() {
        opus_both_ways(2, &[120, 240, 480, 960, 1_920, 2_880]);
    }

    /// `test --release -p victory-hle sound_sse_opus_throughput -- --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark"]
    fn sound_sse_opus_throughput() {
        opus_both_ways(5, &[960]);
        for _ in 0..5 {
            let [old, new] = opus_both_ways(30, &[960]).map(|t| t.as_secs_f64() * 1e3);
            println!("Opus: {old:.1} ms before, {new:.1} ms with VICTORY_SOUND_SSE ({:.2} times as fast)", old / new);
        }
    }
}
