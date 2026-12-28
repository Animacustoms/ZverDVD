//! mac (`VICTORY_METAL_INT_CLEARS=1`, off by default; from winmac-macos
//! 1e076848, `clear_rtv`, GPL-3.0-or-later): a render target of an integer
//! format is cleared with integers.
//!
//! D3D12 converts the clear's float colour to the format, saturated: R32_UINT
//! cleared to +inf holds all ones. Here a clear of rectangles wrote the
//! floats' bits, and one of the whole target went as a pass' clear colour,
//! which does not land as all ones where the float is past what the format
//! holds. With the switch both write the integers, by the clear programs an
//! unordered view's clear takes already; a whole clear only where its colour
//! is past what a pass' clear colour is trusted with, between barriers, the
//! rest wait for their pass as before.
//!
//! What it changed there: a depth of field pass no longer drew large blocks.
//! Not seen in this port.
use super::format::mtl::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(test)]
    if let Some(on) = TEST_ON.get() {
        return on;
    }
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_INT_CLEARS");
        if on {
            tracing::info!(
                "VICTORY_METAL_INT_CLEARS=1: render targets of integer formats are cleared with integers (\"integer clear\" says \
                 the first 16, then each 4096th)"
            );
        }
        on
    })
}

#[cfg(test)]
thread_local! {
    /// Tests: the switch on this thread, whatever the process's is.
    pub(super) static TEST_ON: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The numbers a format's channels are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Numbers {
    /// Floats, or normalized.
    Float,
    Unsigned,
    Signed,
}

impl Numbers {
    pub(super) fn of(format: u64) -> Self {
        match format {
            R8_UINT | R16_UINT | R32_UINT | RG8_UINT | RG16_UINT | RG32_UINT | RGBA8_UINT | RGBA16_UINT | RGBA32_UINT | RGB10A2_UINT => {
                Self::Unsigned
            }
            R8_SINT | R16_SINT | R32_SINT | RG8_SINT | RG16_SINT | RG32_SINT | RGBA8_SINT | RGBA16_SINT | RGBA32_SINT => Self::Signed,
            _ => Self::Float,
        }
    }

    /// What is added to the bridge's float clear program for the one that writes these.
    pub(super) fn program(self) -> u64 {
        match self {
            Self::Float => 0,
            Self::Unsigned => 1,
            Self::Signed => 2,
        }
    }

    /// The colour as the clear program's four words: a float's bits, or the integer it is converted to (cut toward zero,
    /// saturated to 32 bits, a NaN as 0; a narrower format's own bounds are the write's).
    pub(super) fn words(self, colour: [f32; 4]) -> [u32; 4] {
        match self {
            Self::Float => colour.map(f32::to_bits),
            Self::Unsigned => colour.map(|c| c as u32),
            Self::Signed => colour.map(|c| (c as i32) as u32),
        }
    }

    /// Whether a pass' clear colour is not to be trusted with `colour`: past the whole numbers a float holds one by one, a
    /// NaN, or below 0 where there is no sign.
    pub(super) fn past_a_pass(self, colour: [f32; 4]) -> bool {
        self != Self::Float && colour.iter().any(|&c| c.is_nan() || c.abs() >= 16_777_216.0 || (self == Self::Unsigned && c < 0.0))
    }
}

/// Clears with integers so far (log only).
static SAID: AtomicU64 = AtomicU64::new(0);

pub(super) fn said(whole: bool, format: u64, size: (u32, u32), colour: [f32; 4], words: [u32; 4]) {
    let n = SAID.fetch_add(1, Ordering::Relaxed);
    if n < 16 || (n + 1).is_multiple_of(4096) {
        tracing::info!(n = n + 1, whole, format, width = size.0, height = size.1, ?colour, ?words, "metal: integer clear");
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::super::*;
    use super::*;
    use crate::list::Rect;

    #[test]
    fn a_colour_is_the_integers_direct3d_makes_of_it() {
        let colour = [f32::INFINITY, -1.0, 2.9, f32::NAN];
        assert_eq!(Numbers::of(R32_UINT).words(colour), [u32::MAX, 0, 2, 0]);
        assert_eq!(Numbers::of(R32_SINT).words(colour), [i32::MAX as u32, u32::MAX, 2, 0]);
        assert_eq!(Numbers::of(R32_FLOAT).words([1.0; 4]), [0x3F80_0000; 4]);
        assert_eq!([R32_FLOAT, RGBA8_UNORM, RGBA16_UINT, RG16_SINT].map(|f| Numbers::of(f).program()), [0, 0, 1, 2]);
        let past = |f, c: f32| Numbers::of(f).past_a_pass([0.0, 0.0, 0.0, c]);
        assert!(past(R32_UINT, f32::INFINITY) && past(R32_UINT, -1.0) && past(R32_SINT, f32::NAN) && past(R32_SINT, -16_777_216.0));
        assert!(!past(R32_UINT, 255.0) && !past(R32_SINT, -1.0) && !past(R32_FLOAT, f32::INFINITY));
    }

    /// Whole clears and clears of a rectangle, of an unsigned and a signed target, read back from the GPU: with the switch
    /// every texel is what Direct3D makes of the colour, and those outside the rectangle stay.
    #[test]
    fn an_integer_target_is_cleared_with_integers() {
        let name = "an_integer_target_is_cleared_with_integers";
        let Some(m) = crate::metal::metal() else {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        };
        /// The switch as the process has it, whatever the test's end.
        struct Back;
        impl Drop for Back {
            fn drop(&mut self) {
                TEST_ON.set(None);
            }
        }
        let _back = Back;
        const W: u32 = 64;
        const H: u32 = 32;
        const TEXELS: usize = (W * H) as usize;
        let out = m.new_buffer((TEXELS * 4).next_multiple_of(1 << 16)).expect("buffer");
        // SAFETY: a texture of 4 bytes a texel; the GPU is idle when it is looked at.
        let texels = || unsafe { std::slice::from_raw_parts(out.cpu as *const u32, TEXELS) }.to_vec();
        let part = Rect { left: 8, top: 4, right: 24, bottom: 20 };
        let inside = |i: usize| (8..24).contains(&(i as u32 % W)) && (4..20).contains(&(i as u32 / W));
        // The texels after a whole clear to `first`, and then one of `part` to `second`.
        let run = |on: bool, dxgi: u32, first: f32, second: Option<f32>| {
            TEST_ON.set(Some(on));
            let target = crate::resource::test_target_written(W.into(), H, dxgi);
            let texture = crate::metal::texture::texture(target).expect("a texture");
            let mut r = Recording::default();
            r.clear_target(&RtvRecord::whole(target), [first, 0.0, 0.0, 0.0], &[]);
            if let Some(second) = second {
                r.clear_target(&RtvRecord::whole(target), [second, 0.0, 0.0, 0.0], std::slice::from_ref(&part));
            }
            r.flush_pending_clears(ClearWhy::Close);
            r.end_pass();
            let s = &mut r.current.stream;
            s.barrier();
            s.download(texture.handle, 0, 0, [0; 3], [W, H, 1], out.handle, 0, u64::from(W) * 4, TEXELS as u64 * 4);
            s.barrier();
            r.close();
            for segment in &r.done {
                let serial = m.submit_words(segment.stream.words()).expect("the stream decodes");
                assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial, "{name}: the GPU did not finish");
            }
            assert_eq!(m.errors(), 0, "{name}: a command buffer ended in an error");
            texels()
        };
        // R32_UINT and R32_SINT.
        for (dxgi, whole, rect) in [(42, u32::MAX, 7), (43, i32::MAX as u32, 7)] {
            let got = run(true, dxgi, f32::INFINITY, None);
            assert_eq!(got.iter().filter(|&&v| v != whole).count(), 0, "{name}: {dxgi}, whole: {:#x}", got[0]);
            let got = run(true, dxgi, f32::INFINITY, Some(7.0));
            let wrong = (0..TEXELS).filter(|&i| got[i] != if inside(i) { rect } else { whole }).count();
            assert_eq!(wrong, 0, "{name}: {dxgi}, a rectangle");
            // A colour a pass is trusted with goes with the pass as before.
            assert!(run(true, dxgi, 5.0, None).iter().all(|&v| v == 5), "{name}: {dxgi}, a small number");
            // Without it, said only: what is wrong is Metal's to choose.
            let (whole, rect) = (run(false, dxgi, f32::INFINITY, None)[0], run(false, dxgi, 5.0, Some(7.0))[(6 * W + 10) as usize]);
            println!("{name}: format {dxgi} without the switch: +inf over the whole gives {whole:#x}, 7 in a rectangle {rect:#x}");
        }
        assert_eq!(run(true, 43, 0.0, Some(-3.0))[(6 * W + 10) as usize], -3i32 as u32, "{name}: a signed rectangle");
        m.release(out.handle);
    }
}
