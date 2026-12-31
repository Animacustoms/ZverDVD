//! `VICTORY_OPUS_LEAN`: steps of the CELT decoder written to do less for the same samples. ZverDVD's own
//! (GPL-3.0-or-later), after the crate's functions of the same names (BSD-3-Clause).
//!
//! Each sum is added in the crate's order, so every float is the crate's to the bit. What is added in another order is
//! whole numbers (`resynth`), where the order says nothing.

use super::pvq::{MAX_PVQ_N, exp_rotation1_scalar};
use super::{COMBFILTER_MAXPERIOD, COMBFILTER_MINPERIOD, PREFILTER_GAINS};
#[cfg(target_arch = "arm64ec")]
use crate::neon_sse::*;
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;
use std::sync::atomic::{AtomicU64, Ordering};

/// The most `quant_all_bands` folds from.
pub(super) const MAX_NORM: usize = 800;

/// What a frame's bands are worked out in, kept from frame to frame: only `norm` is read where it may not have been
/// written, and is cleared for that.
pub struct BandScratch {
    pub(super) norm: [f32; MAX_NORM],
    pub(super) norm2: [f32; MAX_NORM],
    pub(super) lowband: [f32; MAX_PVQ_N],
    pub(super) pulses: [i32; MAX_PVQ_N],
    pub(super) order: [f32; MAX_PVQ_N],
}

impl BandScratch {
    pub(super) fn new() -> Box<Self> {
        Box::new(Self {
            norm: [0.0; MAX_NORM],
            norm2: [0.0; MAX_NORM],
            lowband: [0.0; MAX_PVQ_N],
            pulses: [0; MAX_PVQ_N],
            order: [0.0; MAX_PVQ_N],
        })
    }
}

/// `g[0]·x + g[1]·(x+1 + x-1) + g[2]·(x+2 + x-2)`, four numbers from `at`.
#[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
#[inline(always)]
unsafe fn taps(at: *const f32, g: [__m128; 3]) -> [__m128; 3] {
    [
        _mm_mul_ps(g[0], _mm_loadu_ps(at)),
        _mm_mul_ps(g[1], _mm_add_ps(_mm_loadu_ps(at.add(1)), _mm_loadu_ps(at.sub(1)))),
        _mm_mul_ps(g[2], _mm_add_ps(_mm_loadu_ps(at.add(2)), _mm_loadu_ps(at.sub(2)))),
    ]
}

/// `comb_filter_inplace` on `buf[at..at + n]`, whose past lies before `at` in the same buffer.
#[allow(clippy::too_many_arguments)]
pub(super) fn comb_filter(
    buf: &mut [f32],
    at: usize,
    t0: usize,
    t1: usize,
    n: usize,
    g0: f32,
    g1: f32,
    tapset0: i32,
    tapset1: i32,
    window: &[f32],
    overlap: usize,
) {
    if g0 == 0.0 && g1 == 0.0 {
        return;
    }
    // (A stream's longest period is 1022, so the upper bound changes none.)
    let t0 = t0.clamp(COMBFILTER_MINPERIOD, COMBFILTER_MAXPERIOD - 2);
    let t1 = t1.clamp(COMBFILTER_MINPERIOD, COMBFILTER_MAXPERIOD - 2);
    let same = g0 == g1 && t0 == t1 && tapset0 == tapset1;
    let g0 = PREFILTER_GAINS[tapset0 as usize].map(|g| g0 * g);
    let g1 = PREFILTER_GAINS[tapset1 as usize].map(|g| g1 * g);
    let over = if same { 0 } else { overlap.min(n) };
    let window = &window[..over];
    // Four at a time read up to five places past `idx - t`: with a period of 15 and more, none that they write.
    const { assert!(COMBFILTER_MINPERIOD >= 8) };
    assert!(at >= t0.max(t1) + 2 && at + n <= buf.len());

    let mut i = 0;
    #[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
    // SAFETY: from `at - t - 2` to `at + n`, asked for above; four of the window below `over`.
    unsafe {
        let p = buf.as_mut_ptr().add(at);
        let v0 = [_mm_set1_ps(g0[0]), _mm_set1_ps(g0[1]), _mm_set1_ps(g0[2])];
        let one = _mm_set1_ps(1.0);
        let v1 = [_mm_set1_ps(g1[0]), _mm_set1_ps(g1[1]), _mm_set1_ps(g1[2])];
        while i + 4 <= over {
            let w = _mm_loadu_ps(window.as_ptr().add(i));
            let f = _mm_mul_ps(w, w);
            let [a, b, c] = taps(p.add(i).sub(t0), v0);
            let old = _mm_mul_ps(_mm_sub_ps(one, f), _mm_add_ps(_mm_add_ps(a, b), c));
            let [a, b, c] = taps(p.add(i).sub(t1), v1);
            let new = _mm_mul_ps(f, _mm_add_ps(_mm_add_ps(a, b), c));
            _mm_storeu_ps(p.add(i), _mm_add_ps(_mm_add_ps(_mm_loadu_ps(p.add(i)), old), new));
            i += 4;
        }
        if i == over {
            while i + 4 <= n {
                let [a, b, c] = taps(p.add(i).sub(t1), v1);
                let s = _mm_loadu_ps(p.add(i));
                _mm_storeu_ps(p.add(i), _mm_add_ps(_mm_add_ps(_mm_add_ps(s, a), b), c));
                i += 4;
            }
        }
    }
    while i < n {
        let idx = at + i;
        let s = buf[idx];
        let [a, b, c] = [
            g1[0] * buf[idx - t1],
            g1[1] * (buf[idx - t1 + 1] + buf[idx - t1 - 1]),
            g1[2] * (buf[idx - t1 + 2] + buf[idx - t1 - 2]),
        ];
        buf[idx] = if i < over {
            let f = window[i] * window[i];
            let old = g0[0] * buf[idx - t0]
                + g0[1] * (buf[idx - t0 + 1] + buf[idx - t0 - 1])
                + g0[2] * (buf[idx - t0 + 2] + buf[idx - t0 - 2]);
            s + (1.0 - f) * old + f * (a + b + c)
        } else {
            s + a + b + c
        };
        i += 1;
    }
}

/// `haar1`: each pair stands alone, so the pairs next to one another are taken together.
pub(super) fn haar1(x: &mut [f32], n0: usize, stride: usize) {
    let scale = std::f32::consts::FRAC_1_SQRT_2;
    let turn = |a: &mut f32, b: &mut f32| {
        let (first, second) = (scale * *a, scale * *b);
        *a = first + second;
        *b = first - second;
    };
    let x = &mut x[..2 * stride * (n0 >> 1)];
    if stride == 1 {
        for [a, b] in x.as_chunks_mut::<2>().0 {
            turn(a, b);
        }
    } else {
        for group in x.chunks_exact_mut(2 * stride) {
            let (left, right) = group.split_at_mut(stride);
            for (a, b) in left.iter_mut().zip(right) {
                turn(a, b);
            }
        }
    }
}

/// `alg_quant_resynth_scalar`. The squares are of whole numbers and their sum is at most the square of the 128 pulses
/// a band may have, which a float holds exactly: summed as whole numbers it is the same.
pub(super) fn resynth(y: &[i32], x: &mut [f32], gain: f32) {
    let sum = y.iter().fold(0i32, |sum, &v| sum.wrapping_add(v.wrapping_mul(v)));
    let g = gain / (1e-15 + sum as f32).sqrt();
    for (x, &y) in x.iter_mut().zip(y) {
        *x = y as f32 * g;
    }
}

/// Lengths and pulses whose turn is kept: a band has at most 176 places, and is only turned with fewer than half as
/// many pulses.
const LENGTHS: usize = 177;
const PULSES: usize = 89;
/// The cosine and sine of each turn that has been asked for, one beside the other; 0: not yet (a cosine here is above
/// 0.7).
static TURNS: [AtomicU64; 3 * LENGTHS * PULSES] = [const { AtomicU64::new(0) }; 3 * LENGTHS * PULSES];

/// What `exp_rotation` turns by: the same calls with the same numbers, made once.
fn turn_of(length: usize, k: i32, spread: usize) -> (f32, f32) {
    const SPREAD_FACTOR: [i32; 3] = [15, 10, 5];
    let k_at = k as usize;
    let place = (length < LENGTHS && k_at < PULSES).then(|| &TURNS[(spread * LENGTHS + length) * PULSES + k_at]);
    if let Some(place) = place {
        let kept = place.load(Ordering::Relaxed);
        if kept != 0 {
            return (f32::from_bits((kept >> 32) as u32), f32::from_bits(kept as u32));
        }
    }
    let factor = SPREAD_FACTOR[spread];
    let gain = (length as f32) / (length as f32 + factor as f32 * k as f32);
    let theta = 0.5 * gain * gain;
    let c = (0.5 * std::f32::consts::PI * theta).cos();
    let s = (0.5 * std::f32::consts::PI * theta).sin();
    if let Some(place) = place {
        place.store(u64::from(c.to_bits()) << 32 | u64::from(s.to_bits()), Ordering::Relaxed);
    }
    (c, s)
}

/// `exp_rotation` the way the decoder turns (`dir` below 0).
pub(super) fn exp_rotation(x: &mut [f32], length: usize, stride: usize, k: i32, spread: i32) {
    if 2 * k >= length as i32 || spread <= 0 || spread > 3 {
        return;
    }
    let (c, s) = turn_of(length, k, spread as usize - 1);
    let mut stride2 = 0;
    if length >= 8 * stride {
        stride2 = 1;
        while (stride2 * stride2 + stride2) * stride + (stride >> 2) < length {
            stride2 += 1;
        }
    }
    let block = length / stride;
    for i in 0..stride {
        let x = &mut x[i * block..][..block];
        if stride2 != 0 {
            exp_rotation1(x, stride2, s, c);
        }
        exp_rotation1(x, 1, c, s);
    }
}

/// `exp_rotation1` over all of `x`, both passes four at a time where four do not meet one another.
fn exp_rotation1(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    if stride < 4 || len < 2 * stride {
        exp_rotation1_scalar(x, len, stride, c, s);
        return;
    }
    let ms = -s;
    let turn = |x: &mut [f32], i: usize| {
        let (x1, x2) = (x[i], x[i + stride]);
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 + ms * x2;
    };
    #[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
    let four = |x: &mut [f32], i: usize| {
        assert!(i + stride + 4 <= x.len());
        // SAFETY: four from `i` and four from `i + stride`, asked for above; they do not overlap, `stride` being 4 at
        // the least.
        unsafe {
            let p = x.as_mut_ptr().add(i);
            let (vc, vs, vms) = (_mm_set1_ps(c), _mm_set1_ps(s), _mm_set1_ps(ms));
            let (x1, x2) = (_mm_loadu_ps(p), _mm_loadu_ps(p.add(stride)));
            _mm_storeu_ps(p.add(stride), _mm_add_ps(_mm_mul_ps(vc, x2), _mm_mul_ps(vs, x1)));
            _mm_storeu_ps(p, _mm_add_ps(_mm_mul_ps(vc, x1), _mm_mul_ps(vms, x2)));
        }
    };
    let mut i = 0;
    #[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
    while i + 4 <= len - stride {
        four(x, i);
        i += 4;
    }
    while i < len - stride {
        turn(x, i);
        i += 1;
    }
    let mut left = len - 2 * stride;
    #[cfg(any(target_arch = "x86_64", target_arch = "arm64ec"))]
    while left >= 4 {
        left -= 4;
        four(x, left);
    }
    while left > 0 {
        left -= 1;
        turn(x, left);
    }
}

#[cfg(test)]
mod tests {
    use super::super::bands;
    use super::super::comb_filter_inplace;
    use super::*;

    fn numbers(n: usize) -> Vec<f32> {
        let mut seed = 0x2545_f491u32;
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as i32 as f32) / 65_536.0
            })
            .collect()
    }

    fn assert_same(a: &[f32], b: &[f32], what: &str) {
        let bad = a.iter().zip(b).position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(bad, None, "the first other number, {what}");
    }

    #[test]
    fn the_lean_comb_filter_is_the_crates() {
        let window: Vec<f32> = (0..120).map(|i| (i as f32 + 0.5) / 120.0).collect();
        for n in [1, 3, 119, 120, 123, 840] {
            for (t0, t1) in [(15, 15), (15, 1_022), (16, 17), (18, 15), (400, 21), (1_022, 1_022)] {
                for (g0, g1) in [(0.0, 0.0), (0.0, 0.75), (0.5, 0.0), (0.5, 0.5), (0.09375, 0.75)] {
                    for (tap0, tap1) in [(0, 0), (1, 2), (2, 0)] {
                        let mut old = numbers(1_024 + 840);
                        let mut new = old.clone();
                        comb_filter_inplace(&mut old, 1_024, t0, t1, n, g0, g1, tap0, tap1, &window, 120);
                        comb_filter(&mut new, 1_024, t0, t1, n, g0, g1, tap0, tap1, &window, 120);
                        assert_same(&old, &new, &format!("{n} from {t0}, {t1}, {g0}, {g1}, {tap0}, {tap1}"));
                    }
                }
            }
        }
    }

    #[test]
    fn the_lean_haar_steps_are_the_crates() {
        for stride in [1, 2, 4, 8, 16] {
            for pairs in 0..=22 {
                let mut old = numbers(2 * pairs * stride + 5);
                let mut new = old.clone();
                bands::haar1(&mut old, 2 * pairs, stride);
                haar1(&mut new, 2 * pairs, stride);
                assert_same(&old, &new, &format!("{pairs} pairs, stride {stride}"));
            }
        }
    }

    #[test]
    fn the_lean_turns_are_the_crates() {
        // Twice: the second time by the turn that was kept.
        for _ in 0..2 {
            for stride in [1, 2, 4, 8] {
                for block in 1..=22 {
                    let length = stride * block * if stride == 1 { 8 } else { 1 };
                    for k in [1, 2, 5, 11, 40, 87] {
                        for spread in 0..=3 {
                            let mut old = numbers(length);
                            let mut new = old.clone();
                            super::super::pvq::exp_rotation(&mut old, length, -1, stride, k, spread);
                            exp_rotation(&mut new, length, stride, k, spread);
                            assert_same(&old, &new, &format!("{length} by {stride}, {k} pulses, spread {spread}"));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pulses_summed_as_whole_numbers_are_the_same() {
        for n in 2..=176usize {
            for most in [1, 5, 128] {
                // All the pulses a band may have, unevenly over its places.
                let mut y = vec![0i32; n];
                (0..most).for_each(|k| y[k * k % n] += if k * k % n % 3 == 0 { -1 } else { 1 });
                let mut old = vec![0f32; n];
                let mut sum = 0f32;
                for (x, &y) in old.iter_mut().zip(&y) {
                    *x = y as f32;
                    sum += y as f32 * y as f32;
                }
                let g = 0.7 / (1e-15 + sum).sqrt();
                old.iter_mut().for_each(|x| *x *= g);
                let mut new = numbers(n);
                resynth(&y, &mut new, 0.7);
                assert_same(&old, &new, &format!("{n} places, {most} pulses"));
            }
        }
    }
}
