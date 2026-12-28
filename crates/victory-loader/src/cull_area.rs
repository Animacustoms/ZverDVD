//! mac: `VICTORY_CULL_AREA_FIX=1` (off by default; from WinMac #676, `apps/winmac/src/cull_area.rs`, GPL-3.0-or-later): the
//! far corners of the title's full-detail area in 64-bit floats.
//!
//! Once a frame the title takes the corners of its view at the near and the far end, and makes the area from them in which
//! things are drawn at full detail. It finds a corner by inverting camera x projection x viewport in 32-bit floats: the near
//! end is a twentieth of a unit away and the far one some 10,000 units, and with the upscaler's jitter in the projection the
//! inverse is another one every frame. With the camera standing still a far corner moves by hundreds of units from one frame
//! to the next, and things at the edge of the area, flowers beside the player, are gone for single frames.
//!
//! The title's function runs as it is. Then the far point it wrote is worked out again from the same three matrices in
//! 64-bit floats and written over it. Only the eight calls that make this area lead to ours. The function and the code with
//! the calls are known by their hashes, all compared before one call is changed; none of the title's code is stored here
//! (docs/asset-policy.md).
//!
//! WinMac's author saw no small things vanish in 80 minutes on an M5 Ultra, among other changes; not compared off and on.

/// The switch.
pub const SWITCH: &str = "VICTORY_CULL_AREA_FIX";

/// `corner(view, x, y, near, far)`, to its `ret` (build 1.0.2.1): the place of the viewport's `(x, y)` in the world at depth 0
/// and at depth 1, four floats each, `w` 1. Where, how long, the hash; and the code from the first to the last call of it
/// for the area of five points, and for the one of eight.
const KNOWN: [(usize, usize, u64); 3] =
    [(0x55C_A220, 0x3C4, 0x50F0_F85C_1E64_7A6C), (0xA1_C6C9, 0x5C, 0x519D_8E53_3559_47F8), (0xA1_C8AB, 0x6E, 0xA75F_C6FB_1EC1_20D7)];
/// The eight calls.
const CALLS: [usize; 8] = [0xA1_C6C9, 0xA1_C6E6, 0xA1_C703, 0xA1_C720, 0xA1_C8AB, 0xA1_C8CD, 0xA1_C8EF, 0xA1_C914];
/// Where the view keeps its camera, projection and viewport matrices.
const MATRICES: [usize; 3] = [0x40, 0x80, 0x200];

type Matrix = [[f64; 4]; 4];

fn widened(m: &[f32; 16]) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| m[r * 4 + c].into()))
}

fn product(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..4).map(|k| a[r][k] * b[k][c]).sum()))
}

/// Gauss-Jordan with partial pivoting; `None` for a matrix with no inverse.
fn inverse(m: &Matrix) -> Option<Matrix> {
    let mut a = *m;
    let mut inv: Matrix = std::array::from_fn(|r| std::array::from_fn(|c| f64::from(u8::from(r == c))));
    for col in 0..4 {
        let pivot = (col..4).max_by(|&x, &y| a[x][col].abs().total_cmp(&a[y][col].abs()))?;
        a.swap(pivot, col);
        inv.swap(pivot, col);
        let d = a[col][col];
        if d == 0.0 || !d.is_finite() {
            return None;
        }
        for c in 0..4 {
            a[col][c] /= d;
            inv[col][c] /= d;
        }
        for r in (0..4).filter(|&r| r != col) {
            let k = a[r][col];
            for c in 0..4 {
                a[r][c] -= k * a[col][c];
                inv[r][c] -= k * inv[col][c];
            }
        }
    }
    Some(inv)
}

/// The place in the world that camera, projection and viewport put at `(x, y)` of the viewport at depth 1, with `w` 1 as the
/// title's function gives it. `None` where there is none: the title's own answer stays then.
fn far_point([camera, projection, viewport]: &[[f32; 16]; 3], x: f32, y: f32) -> Option<[f32; 4]> {
    let to_viewport = product(&product(&widened(camera), &widened(projection)), &widened(viewport));
    let from_viewport = inverse(&to_viewport)?;
    let at = [f64::from(x), f64::from(y), 1.0, 1.0];
    let h: [f64; 4] = std::array::from_fn(|c| (0..4).map(|k| at[k] * from_viewport[k][c]).sum());
    if h[3] == 0.0 {
        return None;
    }
    let point = [(h[0] / h[3]) as f32, (h[1] / h[3]) as f32, (h[2] / h[3]) as f32, 1.0];
    point.iter().all(|v| v.is_finite()).then_some(point)
}

/// How far two points are apart.
fn apart(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

#[cfg(windows)]
mod hook {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

    pub(super) type Corner = unsafe extern "system" fn(*const u8, f32, f32, *mut [f32; 4], *mut [f32; 4]) -> u64;

    /// The title's function, set before a call can reach [`corner`].
    pub(super) static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    /// Far points written, and the farthest one was from the title's (a float's bits; log only).
    static WRITTEN: AtomicU64 = AtomicU64::new(0);
    static FARTHEST: AtomicU32 = AtomicU32::new(0);

    /// In place of the title's function in the eight calls, whose callers get its answer.
    pub(super) unsafe extern "system" fn corner(view: *const u8, x: f32, y: f32, near: *mut [f32; 4], far: *mut [f32; 4]) -> u64 {
        // SAFETY: set by `place` to the function whose code was compared, before the calls were changed; its caller's
        // arguments.
        let answer = unsafe { std::mem::transmute::<usize, Corner>(ORIGINAL.load(Acquire))(view, x, y, near, far) };
        // SAFETY: the view the function has just read the same three matrices from.
        let matrices = MATRICES.map(|at| unsafe { view.add(at).cast::<[f32; 16]>().read_unaligned() });
        let Some(point) = far_point(&matrices, x, y) else { return answer };
        // SAFETY: the point the title's function has just written.
        let theirs = unsafe { far.replace(point) };
        // (Positive floats are in the order of their bits; a distance that is no number is not kept.)
        let distance = apart(&theirs, &point);
        if distance.is_finite() {
            FARTHEST.fetch_max(distance.to_bits(), Relaxed);
        }
        let written = WRITTEN.fetch_add(1, Relaxed) + 1;
        if written.is_power_of_two() && written >= 256 {
            let farthest = f32::from_bits(FARTHEST.swap(0, Relaxed));
            tracing::info!(written, farthest, "{SWITCH}: far corners worked out anew (farthest: from the title's, in units, since the line before)");
        }
        answer
    }

    /// # Safety
    /// As [`at_start`].
    pub(super) unsafe fn place(base: usize, size: usize) -> Result<(), String> {
        for (at, len, hash) in KNOWN {
            // SAFETY: inside the mapped image, checked first.
            let same = at + len <= size && crate::title_guards::fnv1a(unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }) == hash;
            if !same {
                return Err(format!("title+{at:#x} is not the code expected (another build?)"));
            }
        }
        ORIGINAL.store(base + KNOWN[0].0, Release);
        for (done, at) in CALLS.into_iter().enumerate() {
            // SAFETY: a direct call in the code just compared, to a function of `corner`'s signature.
            unsafe {
                let old = ((base + at) as *const [u8; 5]).read_unaligned();
                crate::detour::call_site(base + at, &old, corner as *const () as usize)
            }
            // (Each call is right by itself: those that lead to ours stay.)
            .map_err(|e| format!("only {done} of {} calls lead to ours: {e}", CALLS.len()))?;
        }
        Ok(())
    }

    /// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        if value.map(str::trim) != Some("1") {
            return None;
        }
        // SAFETY: the caller's promise.
        Some(match unsafe { place(base, size) } {
            Ok(()) => "on: the far corners of the full-detail area are worked out in 64-bit floats".into(),
            Err(why) => format!("not applied: {why}"),
        })
    }
}

#[cfg(windows)]
pub use hook::at_start;

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera at `c` turned by `yaw` about z, with the title's projection carrying `jitter` and its 416x240 viewport.
    fn view(c: [f64; 3], yaw: f64, jitter: [f32; 2]) -> [[f32; 16]; 3] {
        let (s, k) = yaw.sin_cos();
        let r = [[k, 0.0, s], [s, 0.0, -k], [0.0, 1.0, 0.0]];
        let t: [f64; 3] = std::array::from_fn(|j| -(0..3).map(|i| c[i] * r[i][j]).sum::<f64>());
        let row = |v: [f64; 3], w: f32| [v[0] as f32, v[1] as f32, v[2] as f32, w];
        let camera = [row(r[0], 0.0), row(r[1], 0.0), row(r[2], 0.0), row(t, 1.0)].concat();
        let projection = [
            1.218_750_1, 0.0, 0.0, 0.0, //
            0.0, 2.166_667, 0.0, 0.0, //
            jitter[0], jitter[1], -1.000_005, -1.0, //
            0.0, 0.0, -0.050_000_25, 0.0,
        ];
        let viewport = [
            208.0, 0.0, 0.0, 0.0, //
            0.0, -120.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            208.0, 120.0, 0.0, 1.0,
        ];
        [camera.try_into().unwrap(), projection, viewport]
    }

    /// 64 frames of a camera that stands still at one of three places, the jitter up to half a pixel of 1120x624 either way.
    fn frames() -> [Vec<[[f32; 16]; 3]>; 3] {
        [([300.0, 200.0, 30.0], 0.3), ([-3805.5, -6096.5, 12.5], 1.1), ([2000.0, -900.0, 60.0], 2.4)].map(|(place, yaw)| {
            let mut seed = 1u32;
            let mut half = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
            };
            (0..64).map(|_| view(place, yaw, [half() * 2.0 / 1120.0, half() * 2.0 / 624.0])).collect()
        })
    }

    fn largest_step(points: &[[f32; 4]]) -> f32 {
        points.windows(2).map(|w| apart(&w[0], &w[1])).fold(0.0, f32::max)
    }

    /// The jitter itself moves a point 10,000 units away by some 15.
    #[test]
    fn a_still_camera_keeps_its_far_corners() {
        for frames in frames() {
            let points: Vec<_> = frames.iter().map(|m| far_point(m, 416.0, 0.0).unwrap()).collect();
            assert!(largest_step(&points) < 40.0, "{}", largest_step(&points));
        }
    }

    #[test]
    fn far_corners_lie_on_the_far_plane() {
        let c = [-3805.496_f64, -6096.4756, 2592.5566];
        let yaw = 0.7_f64;
        let m = view(c, yaw, [0.0; 2]);
        let p = |i: usize| f64::from(m[1][i]);
        // Depth 1 is (z p10 + p14) / (z p11) = 1, so z = p14 / (p11 - p10).
        let z = p(14) / (p(11) - p(10));
        for (x, y, ndc) in [(0.0, 0.0, [-1.0, 1.0]), (416.0, 0.0, [1.0, 1.0]), (416.0, 240.0, [1.0, -1.0]), (0.0, 240.0, [-1.0, -1.0])] {
            let seen = [ndc[0] * -z / p(0), ndc[1] * -z / p(5), z];
            let (s, k) = yaw.sin_cos();
            let want = [c[0] + k * seen[0] + s * seen[2], c[1] + s * seen[0] - k * seen[2], c[2] + seen[1]];
            let got = far_point(&m, x, y).unwrap();
            for i in 0..3 {
                assert!((f64::from(got[i]) - want[i]).abs() < 0.05, "({x}, {y}): {got:?} against {want:?}");
            }
            assert_eq!(got[3], 1.0);
        }
    }

    #[test]
    fn a_view_with_no_inverse_is_left_to_the_title() {
        assert_eq!(far_point(&[[0.0; 16]; 3], 1.0, 1.0), None);
        let mut m = view([0.0; 3], 0.0, [0.0; 2]);
        m[0][0] = f32::NAN;
        assert_eq!(far_point(&m, 1.0, 1.0), None);
    }

    #[cfg(windows)]
    #[test]
    fn it_is_off_without_the_switch_and_refuses_another_build() {
        let other = vec![0u8; 0x100];
        // SAFETY: nothing past its end is read: the size is checked first.
        let start = |value| unsafe { at_start(value, other.as_ptr() as usize, other.len()) };
        assert_eq!([None, Some("0"), Some("")].map(start), [None, None, None]);
        assert!(start(Some(" 1 ")).is_some_and(|line| line.starts_with("not applied: title+0x55ca220")));
    }

    /// For the tests that write the title's function's place.
    #[cfg(windows)]
    static HOOKED: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The callers get what the title's function answers, with a far point of ours and without.
    #[cfg(windows)]
    #[test]
    fn the_callers_get_the_titles_answer() {
        use std::sync::atomic::Ordering::{AcqRel, Release};
        const ANSWER: u64 = 0xA5A5_0004_0000_0000;
        unsafe extern "system" fn title(_: *const u8, x: f32, y: f32, _: *mut [f32; 4], far: *mut [f32; 4]) -> u64 {
            // SAFETY: the test's point.
            unsafe { far.write([7.0; 4]) };
            ANSWER + (x + y) as u64
        }
        let _alone = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
        let was = hook::ORIGINAL.swap(title as *const () as usize, AcqRel);
        let mut answers = [0; 2];
        for (answer, m) in answers.iter_mut().zip([view([300.0, 200.0, 30.0], 0.3, [0.0; 2]), [[0.0; 16]; 3]]) {
            let mut seen = [0u8; 0x400];
            for (at, m) in MATRICES.into_iter().zip(&m) {
                seen[at..at + 64].copy_from_slice(&m.map(f32::to_le_bytes).concat());
            }
            let (mut near, mut far) = ([0.0; 4], [0.0; 4]);
            // SAFETY: a view with the three matrices and two points; the function is the above.
            *answer = unsafe { hook::corner(seen.as_ptr(), 416.0, 240.0, &mut near, &mut far) };
            assert_eq!(far == [7.0; 4], m[0] == [0.0; 16], "ours, or the title's where there is none");
        }
        hook::ORIGINAL.store(was, Release);
        assert_eq!(answers, [ANSWER + 656; 2]);
    }

    /// The title's own function, from the user's image (`VICTORY_TEST_TITLE_IMAGE`): the camera stands still and its far
    /// corner jumps; through ours the near one is the title's to the bit, and the far one keeps its place. And of the code
    /// with the calls nothing but where the eight lead is changed.
    #[cfg(windows)]
    #[test]
    fn the_titles_far_corner_jumps_and_ours_does_not() {
        use crate::hot_code::title_tests::{Copy, file};
        let Some(file) = file() else { return };
        let _alone = HOOKED.lock().unwrap_or_else(|e| e.into_inner());
        let image = Copy::new(&file);
        KNOWN.iter().for_each(|&(at, len, _)| image.page_in(at, len));
        // The one number it reads from elsewhere.
        const ONE: usize = 0x5FC_6ED8;
        image.page_in(ONE, 4);
        // SAFETY: just paged in.
        assert_eq!(unsafe { ((image.base + ONE) as *const f32).read() }, 1.0);
        // SAFETY: code paged in above, which nothing writes while it is read.
        let codes = || KNOWN.map(|(at, len, _)| unsafe { std::slice::from_raw_parts((image.base + at) as *const u8, len) }.to_vec());
        let before = codes();
        // SAFETY: nothing runs in the copy, whose size holds all the places.
        unsafe { hook::place(image.base, usize::MAX) }.expect("placed");
        for ((at, len, _), (before, after)) in KNOWN.into_iter().zip(before.iter().zip(&codes())) {
            for i in (0..len).filter(|&i| before[i] != after[i]) {
                assert!(CALLS.iter().any(|&call| (call + 1..call + 5).contains(&(at + i))), "{:#x} is another byte", at + i);
            }
            let calls = CALLS.iter().filter(|&&call| (at..at + len).contains(&call));
            assert!(calls.clone().all(|&call| before[call - at] == 0xE8 && before[call - at..][..5] != after[call - at..][..5]));
        }

        #[repr(C, align(16))]
        struct View([u8; 0x400]);
        #[repr(C, align(16))]
        struct Point([f32; 4]);
        // SAFETY: the title's function, which is as it was.
        let title = unsafe { std::mem::transmute::<usize, hook::Corner>(image.base + KNOWN[0].0) };
        for frames in frames() {
            let mut points = [Vec::new(), Vec::new()];
            for m in &frames {
                let mut seen = View([0; 0x400]);
                for (at, m) in MATRICES.into_iter().zip(m) {
                    seen.0[at..at + 64].copy_from_slice(&m.map(f32::to_le_bytes).concat());
                }
                let ask = |f: hook::Corner| {
                    let (mut near, mut far) = (Point([9.0; 4]), Point([9.0; 4]));
                    // SAFETY: a view with the three matrices it reads, and two points, aligned as the title's are.
                    unsafe { f(seen.0.as_ptr(), 416.0, 0.0, &mut near.0, &mut far.0) };
                    (near.0, far.0)
                };
                let (theirs, ours) = (ask(title), ask(hook::corner));
                assert_eq!(theirs.0.map(f32::to_bits), ours.0.map(f32::to_bits), "the near one");
                assert_eq!(Some(ours.1), far_point(m, 416.0, 0.0));
                points[0].push(theirs.1);
                points[1].push(ours.1);
            }
            let [theirs, ours] = points.map(|p| largest_step(&p));
            println!("a still camera's far corner moves between two frames by up to {theirs:.1} units, with the switch by {ours:.1}");
            assert!(theirs > 200.0 && ours < 40.0, "{theirs} and {ours}");
        }
    }
}
