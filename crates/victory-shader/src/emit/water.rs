//! macOS port: fixes in the console code of a few of the title's programs,
//! before they are translated (`VICTORY_WATER_FIX=1`, `VICTORY_FOG_FIX=1`;
//! off by default, and then every translation is the one without them).
//! [`Options::code_fixes`] asks for them, for one program at a time: the host
//! sets it by the program's hash ([`water_fix_for`], [`fog_fix_for`]) and the
//! shader cache keys on it.
//!
//! Ported from WinMac 54821e1 (GPL-3.0-or-later,
//! `crates/winmac-shader/src/emit/water.rs`), which ported them from earlier
//! GPL-3.0-or-later projects and credits Nerr, aqu1nex, TibixDev, iceboerg00
//! and PoolBoyVI for the water's, geektechniquestudios and rinsrevenge for the
//! fog's. The stretches are theirs, word for word. Changed here: the options
//! carry the request (theirs is a thread's state), and [`code_fits`] says
//! whether a program is the build they are written for.
//!
//! Two kinds, each keyed by the length and the FNV-1a of the program's GFX10
//! code as stored, so another build of a program is left as it is:
//!
//! - [`CODE`]: stretches of console code replaced before anything reads the
//!   program (as [`super::postfx`] does). Each gives the same result on the
//!   console; on the host it fills what would otherwise come from memory
//!   nothing wrote (a group's shared words when its thread 0 is a dry pixel),
//!   takes no election across a console wave the host runs as two, or covers
//!   each 128x128 block of the water's resolve with both of its triangles.
//! - CS_TemporalResolve2_Water's two five-tap fallback searches
//!   ([`fallback_load`]): they take a neighbour's reflected radiance without
//!   the ray-ID test the program makes at its centre and its 85 guided taps.
//!   Where no ray was traced (an object in front of the water) the texel was
//!   never written and holds what another pass left in aliased memory:
//!   coloured specks along every edge between water and what stands in it. The
//!   lowering (`lower::water`) reads the ray ID at the same texel and takes
//!   black where it is rejected.
//!
//! [`Options::code_fixes`]: super::Options::code_fixes

use crate::NativeProgram;

/// A replaced stretch: in the program whose code is `len` bytes with FNV-1a
/// `fnv`, the bytes `from..to` become `words`, then `s_nop` up to `to`.
/// Only the words that are not the program's own are written down here.
struct Code {
    len: usize,
    fnv: u64,
    from: usize,
    to: usize,
    words: &'static [Word],
}

/// What a stretch has in one place, or in the next few.
#[derive(Clone, Copy)]
enum Word {
    /// This word.
    New(u32),
    /// So many words of the program stay as they are.
    Own(usize),
    /// The word the program has at this byte offset, before any stretch.
    At(usize),
}

use Word::{At, New, Own};

const S_NOP: u32 = 0xBF80_0000;
const NOP: Word = New(S_NOP);

const CODE: &[Code] = &[
    // CS_TV_Tiled 5dc3b25986622949 (transmission volumetrics for water): thread 0 alone writes
    // the tile's two shared words; a tile whose thread 0 is dry reads words nothing wrote. Every
    // water lane writes the same two constants instead (the `v_cmpx` at 0x224).
    Code {
        len: 14528,
        fnv: 0xdd96_a4a9_16a1_62b7,
        from: 0x224,
        to: 0x228,
        words: &[NOP],
    },
    // TV_Tiled_LocalLights 6f225b641c5b0708: the same tile and words (the `v_cmpx` at 0x238).
    Code {
        len: 22592,
        fnv: 0x8ea4_3934_218a_8a8f,
        from: 0x238,
        to: 0x23c,
        words: &[NOP],
    },
    // TV_Tiled_LocalLights again: the light-bit loop carries the bits still to visit through
    // v105 and reads them back with `v_readfirstlane`; a host wave with none of the region's
    // lanes reads a v105 nothing wrote and loops to the limit. The scalar moves itself.
    Code {
        len: 22592,
        fnv: 0x8ea4_3934_218a_8a8f,
        from: 0x3030,
        to: 0x3044,
        words: &[
            New(0xBED8_0300), // 3030 s_mov_b32 s88, s0
            Own(1),           // the branch to 0x3040
            New(0xBED8_0306), // 3038 s_mov_b32 s88, s6
                              // 303c, 3040 s_nop
        ],
    },
    // CS_TransmissionVolumetrics 6871d6e4b3ac9a10: both copies of the body begin as
    // CS_TV_Tiled's tile does (black 16x16 blocks of render pixels along the waterline).
    Code {
        len: 44800,
        fnv: 0x19f9_5310_bb6c_3a94,
        from: 0x1c0,
        to: 0x1c4,
        words: &[NOP],
    },
    Code {
        len: 44800,
        fnv: 0x19f9_5310_bb6c_3a94,
        from: 0x58b8,
        to: 0x58bc,
        words: &[NOP],
    },
    // CS_TransmissionVolumetrics_VolumePortalsOnly a10179ab7eda0dc3: the same two copies.
    Code {
        len: 44032,
        fnv: 0x3167_8bb5_96b1_579e,
        from: 0x1c0,
        to: 0x1c4,
        words: &[NOP],
    },
    Code {
        len: 44032,
        fnv: 0x3167_8bb5_96b1_579e,
        from: 0x5728,
        to: 0x572c,
        words: &[NOP],
    },
    // VS_WaterResolveTiled_Variant 24abbd85477b8da6: the corner of each vertex of a 128x128
    // block without vcc (v3 = ((place + 1) >> 1) & 2 added to v0), so the block's second
    // triangle covers it and the water's stencil and colour have no diamond holes.
    Code {
        len: 704,
        fnv: 0x38bf_6bf8_a176_2414,
        from: 0x1a4,
        to: 0x1dc,
        words: &[
            At(0x1a8), // 1a4, 1a8, 1ac: the program's own, a word earlier
            At(0x1ac),
            At(0x1b0),
            At(0x1b4),        // 1b0 v3 = the block
            New(0x1608_0686), // 1b4 v_mul_u32_u24 v4, 6, v3: 6 * block
            New(0x4C06_0900), // 1b8 v_sub_nc_u32 v3, v0, v4: the place in the block
            At(0x1c4),        // 1bc: the program's own, earlier
            New(0x4A06_0681), // 1c0 v_add_nc_u32 v3, 1, v3
            New(0x2C06_0681), // 1c4 v_lshrrev_b32 v3, 1, v3
            At(0x1e4),        // 1c8 v3 &= 2
            New(0x4A00_0700), // 1cc v_add_nc_u32 v0, v0, v3
            Own(2),
            // 1d8 s_nop
        ],
    },
    // TV_GenerateTiles 1aa247ed3653b616, the water's tile lists (dark blocks on the water):
    // each allocation elects one lane that adds the lane count; a console wave the host runs as
    // two takes slots the other half reserved. Here every lane adds 1 and takes the atomic's
    // own result as its slot.
    Code {
        len: 2112,
        fnv: 0x377a_8d97_4fb8_631f,
        from: 0x6c8,
        to: 0x700,
        words: &[
            NOP,              // 6c8, the election: every lane goes on
            Own(1),           // 6cc
            New(0xBE82_0381), // 6d0 s_mov_b32 s2, 1, for the count of lanes
            Own(5),           // 6d4..6e4: the atomic add
            New(0x7E0C_0280), // 6e8 v_mov_b32 v6, 0, for the lane's number (6e8, 6ec)
            NOP,
            Own(1),           // 6f0
            New(0xBE82_0380), // 6f4 s_mov_b32 s2, 0, for the first lane's result
            New(0x7E0A_0305), // 6f8 v_mov_b32 v5, v5: its own result
                              // 6fc s_nop
        ],
    },
    Code {
        len: 2112,
        fnv: 0x377a_8d97_4fb8_631f,
        from: 0x72c,
        to: 0x76c,
        words: &[
            NOP,              // 72c, the election, as above
            Own(1),           // 730
            New(0xBE82_0381), // 734 s_mov_b32 s2, 1
            Own(7),           // 738..750: the atomic add, then a constant's load
            New(0x7E0C_0280), // 754 v_mov_b32 v6, 0 (754, 758)
            NOP,
            Own(1),           // 75c
            New(0xBE83_0380), // 760 s_mov_b32 s3, 0
            New(0x7E0A_0305), // 764 v_mov_b32 v5, v5
                              // 768 s_nop
        ],
    },
    // CS_GenerateRayCoords 022eb4531da1421b, the atmospheric fog's classifier: rectangular
    // patches of the previous frame's sky while panning past a bright sky.
    // Each group emits a 2x2 block of fog reconstruction tiles into one of two compacted lists
    // (an atomic reservation, then a store of the packed x:y). The final group can extend one
    // tile past the visible grid on either axis; a padded lane then takes a list slot and valid
    // tiles are left out of the indirect reconstruction. Each lane past the grid is masked after
    // the barriers and the intermediate texture writes and before the reservation, with the
    // dimensions of the list stride (s[12:13], the constants at 0xb90). The last instruction
    // keeps its offset: a PC-relative lookup table follows the code.
    Code {
        len: 2240,
        fnv: 0x344d_95a2_00f6_26b7,
        from: 0x708,
        to: 0x718,
        words: &[
            New(0xBF88_002A), // 708 s_cbranch_execz 0x7b4 (the same exit, after the last barrier)
            New(0xF424_0318), // 70c s_buffer_load_dwordx2 s[12:13], s[48:51]: width, height
            At(0x778),        // 710, at the offset the program loads them from
            New(0xBF8C_C07F), // 714 s_waitcnt lgkmcnt(0)
        ],
    },
    Code {
        len: 2240,
        fnv: 0x344d_95a2_00f6_26b7,
        from: 0x750,
        to: 0x75c,
        words: &[
            New(0x7DA8_000C), // 750 v_cmpx_gt_u32 s12, v0 (x < width)
            New(0x7DA8_0A0D), // 754 v_cmpx_gt_u32 s13, v5 (y < height)
            New(0xBF88_0016), // 758 s_cbranch_execz 0x7b4 (exit before the atomic and store)
        ],
    },
    Code {
        len: 2240,
        fnv: 0x344d_95a2_00f6_26b7,
        from: 0x76c,
        to: 0x780,
        words: &[
            Own(1),
            New(0x0011_0081), // 770 v2 = s4 ? 0 : 1 (folds the list-select XOR)
            At(0x754),        // 774 the packing of x:y the stretch above took the place of
            At(0x758),
            At(0x750), // 77c and an unused output channel's zero, from there too
        ],
    },
    Code {
        len: 2240,
        fnv: 0x344d_95a2_00f6_26b7,
        from: 0x798,
        to: 0x79c,
        words: &[
            New(0x9304_0D0C), // 798 s_mul_i32 s4, s12, s13 (the list stride)
        ],
    },
];

/// CS_TemporalResolve2_Water 9a33a94e28209a2f, by its code's length and FNV-1a.
const WATER_RESOLVE: (usize, u64) = (78_528, 0x50dd_1599_dd20_8467);

/// The byte offsets of its two five-tap fallback searches' radiance loads.
const FALLBACK_LOADS: &[usize] = &[
    0x12244, 0x12294, 0x122d0, 0x12314, 0x1236c, 0x1246c, 0x124bc, 0x124f8, 0x1253c, 0x12594,
];

/// (root parameter, dword in its table) of the radiance it searches and of the ray IDs.
pub(super) const RADIANCE: (u8, u32) = (1, 13 * 8);
pub(super) const RAY_ID: (u8, u32) = (1, 6 * 8);

/// Set in a texel's ray ID when its ray is rejected (also the no-ray sentinel); the centre and
/// the guided taps test it before taking radiance.
pub(super) const REJECT_BIT: u32 = 1 << 29;

/// The programs the water's fixes are for, by the first 16 hex digits of their container's
/// BLAKE3 (as the shader cache names them).
const WATER: [&str; 7] = [
    "9a33a94e28209a2f",
    "5dc3b25986622949",
    "6f225b641c5b0708",
    "6871d6e4b3ac9a10",
    "a10179ab7eda0dc3",
    "24abbd85477b8da6",
    "1aa247ed3653b616",
];

/// The fog classifier.
const FOG: [&str; 1] = ["022eb4531da1421b"];

/// Whether `VICTORY_WATER_FIX` is for the program whose container has the BLAKE3 `hash` (its
/// first 16 hex digits).
pub fn water_fix_for(hash: &str) -> bool {
    WATER.contains(&hash)
}

/// Whether `VICTORY_FOG_FIX` is for the program whose container has the BLAKE3 `hash`.
pub fn fog_fix_for(hash: &str) -> bool {
    FOG.contains(&hash)
}

/// The length and FNV-1a of a program's code, as the fixes are keyed.
fn key(code: &[u8]) -> (usize, u64) {
    let fnv = code.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    (code.len(), fnv)
}

/// Whether a fix is written for this very code.
fn fits(code: &[u8]) -> bool {
    let len = code.len();
    (len == WATER_RESOLVE.0 || CODE.iter().any(|c| c.len == len)) && {
        let key = key(code);
        key == WATER_RESOLVE || CODE.iter().any(|c| (c.len, c.fnv) == key)
    }
}

/// Whether the program in `container` has the very code a fix is written for: with
/// [`super::Options::code_fixes`] it is translated with the fix, any other as it is. For the
/// host's log.
pub fn code_fits(container: &[u8]) -> bool {
    super::native_of(container).is_ok_and(|native| fits(&native.code))
}

/// The fixes for `native`, in its console code before anything reads it.
pub(super) fn apply(native: &mut NativeProgram, on: bool) {
    if !on || !fits(&native.code) {
        return;
    }
    let key = key(&native.code);
    let own = native.code.clone();
    for c in CODE.iter().filter(|c| (c.len, c.fnv) == key) {
        replace(&mut native.code, &own, c);
    }
}

/// Writes one stretch into `code`; `own` is the code before any of them.
fn replace(code: &mut [u8], own: &[u8], c: &Code) {
    let mut at = c.from;
    for &word in c.words {
        match word {
            New(word) => code[at..at + 4].copy_from_slice(&word.to_le_bytes()),
            At(from) => code[at..at + 4].copy_from_slice(&own[from..from + 4]),
            Own(_) => {}
        }
        at += 4 * word.places();
    }
    for word in code[at..c.to].chunks_exact_mut(4) {
        word.copy_from_slice(&S_NOP.to_le_bytes());
    }
}

impl Word {
    /// How many words of the stretch it stands for.
    fn places(self) -> usize {
        match self {
            Own(words) => words,
            New(_) | At(_) => 1,
        }
    }
}

/// Whether `native` is the water's resolve, whose fix is the lowering's ([`fallback_load`]).
/// No stretch of [`CODE`] is in it, so its key is the same before and after [`apply`].
pub(super) fn is_resolve(native: &NativeProgram) -> bool {
    native.code.len() == WATER_RESOLVE.0 && key(&native.code) == WATER_RESOLVE
}

/// Whether the image load at byte `offset` of the water's resolve is one of its fallback
/// radiance loads.
pub(super) fn fallback_load(offset: usize) -> bool {
    FALLBACK_LOADS.contains(&offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stretch_fits_its_words_and_program() {
        for c in CODE {
            assert!(c.from < c.to && c.to <= c.len, "{:#x}..{:#x}", c.from, c.to);
            assert_eq!((c.from % 4, c.to % 4), (0, 0));
            let places: usize = c.words.iter().map(|w| w.places()).sum();
            assert!(places * 4 <= c.to - c.from, "{:#x}", c.from);
            assert_ne!((c.len, c.fnv), WATER_RESOLVE);
            for w in c.words {
                if let At(from) = *w {
                    assert!(from % 4 == 0 && from + 4 <= c.len, "{from:#x}");
                }
            }
        }
        assert!(FALLBACK_LOADS.iter().all(|&o| o % 4 == 0 && o < WATER_RESOLVE.0));
        assert!(FOG.iter().all(|h| !water_fix_for(h)) && WATER.iter().all(|h| !fog_fix_for(h)));
    }

    #[test]
    fn the_fog_fix_keeps_its_last_instruction_and_table_in_place() {
        // Its four stretches lie in the program, apart, and before 0x7b4, where its
        // `s_cbranch_execz`s land: the exit and the code after it are the title's.
        let fog: Vec<_> = CODE.iter().filter(|c| c.len == 2240).collect();
        assert_eq!(fog.len(), 4);
        assert!(fog.windows(2).all(|w| w[0].to <= w[1].from));
        assert!(fog.iter().all(|c| c.to <= 0x7b4 && c.fnv == 0x344d_95a2_00f6_26b7));
        // s_cbranch_execz simm16 jumps to pc + 4 + 4 * simm16.
        assert_eq!(0x708 + 4 + 4 * 0x2A, 0x7b4);
        assert_eq!(0x758 + 4 + 4 * 0x16, 0x7b4);
    }

    /// A word taken from elsewhere is the program's, not what another stretch
    /// left there; what stays, stays; the rest of the stretch is `s_nop`.
    #[test]
    fn a_stretch_takes_the_programs_own_words() {
        let own: Vec<u8> = (0..8u32).flat_map(u32::to_le_bytes).collect();
        let stretch = |from, to, words| Code { len: own.len(), fnv: 0, from, to, words };
        let mut code = own.clone();
        for c in [
            stretch(0, 8, &[New(70), New(71)]),
            stretch(12, 32, &[At(4), Own(1), At(24), NOP]),
        ] {
            replace(&mut code, &own, &c);
        }
        let words: Vec<u32> = code
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
            .collect();
        assert_eq!(words, [70, 71, 2, 1, 4, 6, S_NOP, S_NOP]);
    }

    /// Code of the same length with another FNV-1a, and code of another
    /// length, is not what a fix is written for.
    #[test]
    fn other_code_is_left_as_it_is() {
        for len in [704, 2112, 2240, 14528, WATER_RESOLVE.0, 4096] {
            assert!(!fits(&vec![0; len]), "{len}");
        }
        assert!(!code_fits(b"not a container"));
    }

    /// The FNV-1a of each program's code with its fix, from the table as it
    /// was when it had every word of a stretch (27 December 2026).
    const FIXED: [(&str, u64); 7] = [
        ("5dc3b25986622949", 0x46a3_2d9b_d365_f997),
        ("6f225b641c5b0708", 0x8cd9_c751_98a8_371a),
        ("6871d6e4b3ac9a10", 0x11e9_d932_2172_cc80),
        ("a10179ab7eda0dc3", 0x28b6_29b5_4a0c_5006),
        ("24abbd85477b8da6", 0x2f76_c249_e633_d726),
        ("1aa247ed3653b616", 0xa13e_0a6a_2dc7_6454),
        ("022eb4531da1421b", 0x345e_6041_b8f9_5176),
    ];

    /// The title's programs in `VICTORY_TEST_DUMP_DIR`
    /// (`<hash>.<stage>.cdxil`): each has the code its fix is written for,
    /// becomes the code it is to become, is translated both ways, and only
    /// with the fix differently.
    #[test]
    #[ignore = "a tool: needs VICTORY_TEST_DUMP_DIR"]
    fn the_titles_programs_take_their_fixes() {
        let from = std::env::var("VICTORY_TEST_DUMP_DIR").expect("VICTORY_TEST_DUMP_DIR");
        for hash in WATER.iter().chain(&FOG) {
            let c = ["compute", "vertex"]
                .iter()
                .find_map(|stage| std::fs::read(format!("{from}/{hash}.{stage}.cdxil")).ok())
                .expect(hash);
            assert!(code_fits(&c), "{hash}: other code");
            let mut native = super::super::native_of(&c).expect(hash);
            apply(&mut native, true);
            match FIXED.iter().find(|(h, _)| h == hash) {
                Some((_, fixed)) => assert_eq!(key(&native.code).1, *fixed, "{hash}"),
                None => assert!(is_resolve(&native), "{hash}"),
            }
            let made = |code_fixes| {
                let options = super::super::Options { code_fixes, ..Default::default() };
                super::super::translate_with(&c, options).expect(hash).dxil
            };
            let (plain, fixed) = (made(false), made(true));
            assert_ne!(plain, fixed, "{hash}: the fix changes nothing");
            println!("{hash}: fits, {} bytes without, {} with", plain.len(), fixed.len());
        }
    }
}
