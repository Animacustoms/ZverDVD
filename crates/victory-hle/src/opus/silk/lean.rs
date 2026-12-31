//! `VICTORY_OPUS_LEAN`: steps of the SILK decoder written to do less for the same samples. ZverDVD's own
//! (GPL-3.0-or-later), after the crate's functions they stand for (BSD-3-Clause). SILK is computed in whole numbers, so
//! the order of a sum says nothing: it is the same modulo 2^32 whichever way it is taken.

use super::define::QUANT_LEVEL_ADJUST_Q10;
use super::macros::*;

/// The sum of eight products, wrapping.
#[inline(always)]
pub(super) fn dot8(a: &[i16; 8], b: &[i16; 8]) -> i32 {
    #[cfg(target_arch = "arm64ec")]
    // SAFETY: NEON, which every ARM64 has; eight numbers of each.
    unsafe {
        use std::arch::aarch64::*;
        let (a, b) = (vld1q_s16(a.as_ptr()), vld1q_s16(b.as_ptr()));
        let low = vmull_s16(vget_low_s16(a), vget_low_s16(b));
        vaddvq_s32(vmlal_s16(low, vget_high_s16(a), vget_high_s16(b)))
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE2, which every x86-64 has; eight numbers of each.
    unsafe {
        use std::arch::x86_64::*;
        let pairs = _mm_madd_epi16(_mm_loadu_si128(a.as_ptr().cast()), _mm_loadu_si128(b.as_ptr().cast()));
        let two = _mm_add_epi32(pairs, _mm_shuffle_epi32::<0b01_00_11_10>(pairs));
        _mm_cvtsi128_si32(_mm_add_epi32(two, _mm_shuffle_epi32::<0b00_00_00_01>(two)))
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "arm64ec")))]
    {
        a.iter().zip(b).fold(0i32, |sum, (&a, &b)| sum.wrapping_add(a as i32 * b as i32))
    }
}

/// `silk_lpc_analysis_filter` for sixteen taps.
pub(super) fn lpc_analysis_16(out: &mut [i16], input: &[i16], b: &[i16], len: usize) {
    const D: usize = 16;
    assert!(len >= D);
    let mut newest_last = [[0i16; 8]; 2];
    for (to, &tap) in newest_last.as_flattened_mut().iter_mut().zip(b[..D].iter().rev()) {
        *to = tap;
    }
    out[..D].fill(0);
    for (out, window) in out[D..len].iter_mut().zip(input[..len].windows(D + 1)) {
        let (past, now) = (window.as_chunks::<8>().0, window[D]);
        let sum = dot8(&past[0], &newest_last[0]).wrapping_add(dot8(&past[1], &newest_last[1]));
        *out = silk_sat16(silk_rshift_round(((now as i32) << 12).wrapping_sub(sum), 12)) as i16;
    }
}

/// The excitation of a frame, `silk_decode_core`'s first loop: each number is worked out before it is put away.
pub(super) fn excitation(exc_q14: &mut [i32], pulses: &[i16], offset_q10: i32, mut seed: i32) {
    for (exc, &pulse) in exc_q14.iter_mut().zip(pulses) {
        seed = silk_rand(seed);
        let pulse = pulse as i32;
        let value = (pulse << 14) - pulse.signum() * (QUANT_LEVEL_ADJUST_Q10 << 4) + (offset_q10 << 4);
        *exc = if seed < 0 { -value } else { value };
        seed = silk_add32_ovflw(seed, pulse);
    }
}

#[cfg(test)]
mod tests {
    use super::super::sigproc_fix::silk_lpc_analysis_filter;
    use super::*;

    fn numbers(n: usize, mut seed: i32) -> Vec<i16> {
        let mut to: Vec<i16> = (0..n)
            .map(|_| {
                seed = silk_rand(seed);
                (seed >> 16) as i16
            })
            .collect();
        // The least there is beside itself: the products' sums go round.
        to.iter_mut().step_by(5).for_each(|v| *v = i16::MIN);
        to
    }

    #[test]
    fn eight_products_are_summed_as_one_by_one() {
        let (a, b) = (numbers(400, 1), numbers(400, 2));
        for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0).chain([(&[i16::MIN; 8], &[i16::MIN; 8])]) {
            let one_by_one = a.iter().zip(b).fold(0i32, |sum, (&a, &b)| sum.wrapping_add(a as i32 * b as i32));
            assert_eq!(dot8(a, b), one_by_one);
        }
    }

    #[test]
    fn the_lean_analysis_filter_is_the_crates() {
        let (input, taps) = (numbers(480, 3), numbers(16, 4));
        for len in [16, 17, 100, 338, 480] {
            let (mut old, mut new) = (vec![7i16; 480], vec![7i16; 480]);
            silk_lpc_analysis_filter(&mut old, &input, &taps, len, 16, 0);
            lpc_analysis_16(&mut new, &input, &taps, len);
            assert_eq!(old, new, "{len}");
        }
    }
}
