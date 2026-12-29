//! mac (`VICTORY_GLASS_SMOOTH=<1 to 50>`, off by default): neighbouring rays
//! count more in the reflections on glass.
//!
//! The title traces its reflections on glass at half size each way, and one
//! compute program (`CS_TemporalResolve1_Alpha`) makes them full size and blends
//! them with the frames before. A pixel without a ray of its own, or without a
//! past, takes the mean of the nine nearest rays, each with the weight
//! `1 / (1 + 5 d2)` (`d2`: the squared distance in pixels), so mostly one ray's
//! value, and then keeps nearly all of what it has each frame. On glass that
//! moves the past often does not fit, and one frame's noise stays as small
//! blocks. Paint and road have two filters of their own there, glass has none.
//!
//! The switch divides that 5, a literal in five places of the program (the loops
//! for few rays and for many): no pass more and no instruction more. The finding,
//! the program and the places are WinMac's (7eaa5905 by 2vv22mchg6-star,
//! GPL-3.0-or-later). It has not seen or measured it in the title; in its model
//! of the formula `5` halves the grain in motion and takes about a fifth of the
//! finest detail of a reflection at rest.
//!
//! Theirs changes the code inside the translator. Here it is changed in the
//! program's container, as [`crate::road_normals`] makes its own and for its
//! reasons: the translator and its cache's key are untouched, so every other
//! program is read from the cache as before, and this one has an entry of its own
//! for each value. Only the container with the hash below is changed, and only
//! if the words at every place are the ones expected ([`Place`]); the log says
//! which. The switches that list programs by their hash and can list this one
//! know the changed copy by [`listed`].

use crate::road_normals::{Place, with_stage};
use std::sync::OnceLock;

/// `CS_TemporalResolve1_Alpha` (its container's BLAKE3's start).
const PROGRAM: &str = "34992f2b65a789a5";

/// Its code's length in bytes.
const CODE_LEN: usize = 9728;

/// The five `v_fma_f16` that make `1 + 5 d2`; the last word of each is the 5.
const PLACES: [Place<3>; 5] = [
    Place::new(0xADC, 0xC58D_89B3_602E_674B),
    Place::new(0xBFC, 0xC58D_89B3_602E_674B),
    Place::new(0xD2C, 0xC58D_89B3_602E_674B),
    Place::new(0x104C, 0x4070_08F7_29D4_AE82),
    Place::new(0x12FC, 0x4070_08F7_29D4_AE82),
];

/// Where a compute program's record is named in the native payload
/// (`victory_shader::native`).
const COMPUTE: usize = 0x60;

/// The changed copy's BLAKE3, once it is made.
static COPY: OnceLock<[u8; 32]> = OnceLock::new();

/// The switch's value: how many times as much the neighbours count, over 1 and
/// at most 50. `None`: off.
fn rule(value: Option<&str>) -> Result<Option<f32>, ()> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Ok(None) };
    match value.parse::<f32>() {
        Ok(0.0 | 1.0) => Ok(None),
        Ok(n) if n > 1.0 && n <= 50.0 => Ok(Some(n)),
        _ => Err(()),
    }
}

fn times() -> Option<f32> {
    static TIMES: OnceLock<Option<f32>> = OnceLock::new();
    *TIMES.get_or_init(|| {
        let value = std::env::var("VICTORY_GLASS_SMOOTH").ok();
        let n = rule(value.as_deref()).unwrap_or_else(|()| {
            tracing::warn!(value, "VICTORY_GLASS_SMOOTH: not a number from 1 to 50: off");
            None
        });
        if let Some(n) = n {
            tracing::info!("VICTORY_GLASS_SMOOTH={n}: neighbouring rays count more in the reflections on glass, a line when their program is met");
        }
        n
    })
}

/// The changed copy of the container passed, whose BLAKE3 is `digest`: with the
/// switch on and for the one program. [`crate::road_normals::container`] asks.
pub(crate) fn container(bytes: &[u8], digest: &blake3::Hash) -> Option<Vec<u8>> {
    let n = times()?;
    if !digest.to_hex().starts_with(PROGRAM) {
        return None;
    }
    match changed(bytes, n) {
        Ok(changed) => {
            COPY.get_or_init(|| *blake3::hash(&changed).as_bytes());
            tracing::info!(program = PROGRAM, n, "VICTORY_GLASS_SMOOTH: applied: five weights of neighbouring rays");
            Some(changed)
        }
        Err(why) => {
            tracing::warn!(program = PROGRAM, why, "VICTORY_GLASS_SMOOTH: NOT applied");
            None
        }
    }
}

/// The hash a switch's list has for `container`: its own, or the title's for the
/// changed copy.
pub(crate) fn listed(container: &[u8]) -> String {
    let hash = blake3::hash(container);
    if COPY.get() == Some(hash.as_bytes()) { PROGRAM.to_owned() } else { hash.to_hex()[..16].to_owned() }
}

fn changed(bytes: &[u8], n: f32) -> Result<Vec<u8>, &'static str> {
    with_stage(bytes, COMPUTE, 0, |code| {
        if code.len() != CODE_LEN {
            return Err("the code's length is another");
        }
        if !PLACES.iter().all(|place| place.known(code)) {
            return Err("the code's words are others");
        }
        smooth(code, n);
        Ok(Vec::new())
    })
}

/// The literal at each of the places made `5 / n`.
fn smooth(code: &mut [u8], n: f32) {
    let falloff = u32::from(half(5.0 / n)).to_le_bytes();
    for place in &PLACES {
        code[place.at + 8..][..4].copy_from_slice(&falloff);
    }
}

/// `v` as a 16-bit float, rounded down; `v` is between 2^-14 and 65504.
fn half(v: f32) -> u16 {
    (((v.to_bits() >> 13) & 0x3_FFFF) - (112 << 10)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_is_only_ever_made_smoother() {
        for off in [None, Some(""), Some("0"), Some("1"), Some(" 1.0 ")] {
            assert_eq!(rule(off), Ok(None), "{off:?}");
        }
        assert_eq!([rule(Some("5")), rule(Some(" 1.5 ")), rule(Some("50"))], [5.0, 1.5, 50.0].map(|n| Ok(Some(n))));
        for wrong in ["0.5", "-2", "51", "NaN", "inf", "on"] {
            assert_eq!(rule(Some(wrong)), Err(()), "{wrong}");
        }
        assert_eq!([1.0, 0.5, 5.0, 0.25, 0.1].map(half), [0x3C00, 0x3800, 0x4500, 0x3400, 0x2E66]);
    }

    /// Made-up code: the last word of each place changes, and no other.
    #[test]
    fn five_literals_change_and_nothing_else() {
        let plain = vec![0xABu8; CODE_LEN];
        let mut code = plain.clone();
        smooth(&mut code, 5.0);
        for place in &PLACES {
            assert_eq!(code[place.at + 8..][..4], [0x00, 0x3C, 0, 0]);
            code[place.at + 8..][..4].copy_from_slice(&[0xAB; 4]);
        }
        assert!(code == plain);
    }

    #[test]
    fn other_programs_are_left_alone() {
        let bytes = b"any other program";
        let hash = blake3::hash(bytes);
        assert!(container(bytes, &hash).is_none());
        assert!(changed(bytes, 5.0).is_err());
        assert_eq!(listed(bytes), hash.to_hex()[..16]);
        assert!(PLACES.iter().all(|p| p.at + 12 <= CODE_LEN && !p.known(&vec![0; CODE_LEN])));
    }

    /// The title's own program (`VICTORY_TEST_DUMP_DIR`, a folder of dumps with
    /// `<hash>.compute.cdxil`): its changed container still parses, five words of
    /// the program are others and nothing else of the container's, and both
    /// translate, to different programs that take the same inputs.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs VICTORY_TEST_DUMP_DIR"]
    fn the_titles_program_has_five_other_words() {
        let dir = std::path::PathBuf::from(std::env::var_os("VICTORY_TEST_DUMP_DIR").expect("the dumps' folder"));
        let bytes = std::fs::read(dir.join(format!("{PROGRAM}.compute.cdxil"))).expect("the program's dump");
        assert!(blake3::hash(&bytes).to_hex().starts_with(PROGRAM));
        let native = |bytes: &[u8]| {
            let c = victory_shader::Container::parse(bytes).unwrap();
            let others: Vec<Vec<u8>> = c.parts.iter().filter(|p| p.fourcc != victory_shader::FourCC::DXIL).map(|p| p.data.to_vec()).collect();
            let mut all = victory_shader::native_programs(c.part(victory_shader::FourCC::DXIL).unwrap().data).unwrap();
            assert_eq!(all.len(), 1);
            (others, all.remove(0))
        };
        let words = |code: &[u8]| code.chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect::<Vec<_>>();
        let translate = |bytes: &[u8]| crate::shader_cache::host_shader_with(bytes, crate::shader_cache::runtime_options()).0.expect("translates");
        let (others, was) = native(&bytes);
        let plain = translate(&bytes);
        for n in [2.0f32, 5.0, 50.0] {
            let copy = changed(&bytes, n).expect("the program is the one expected");
            let (o, mut is) = native(&copy);
            assert_eq!(o, others);
            let (before, after) = (words(&was.code), words(&is.code));
            let differ: Vec<usize> = (0..before.len()).filter(|&i| before[i] != after[i]).collect();
            assert_eq!((before.len(), differ), (after.len(), PLACES.iter().map(|p| p.at / 4 + 2).collect()));
            assert!(PLACES.iter().all(|p| before[p.at / 4 + 2] == 0x4500 && after[p.at / 4 + 2] == u32::from(half(5.0 / n))));
            is.code.clone_from(&was.code);
            assert_eq!(is, was, "nothing else of the program changed");
            let smooth = translate(&copy);
            assert_ne!(smooth.dxil, plain.dxil);
            assert_eq!(smooth.user_data, plain.user_data);
        }
        // One bit another at any of the places, and it is left alone.
        for place in &PLACES {
            for bit in 0..96 {
                let mut other = was.code.clone();
                other[place.at + bit / 8] ^= 1 << (bit % 8);
                assert!(!place.known(&other), "{:#x}, bit {bit}", place.at);
            }
        }
    }
}
