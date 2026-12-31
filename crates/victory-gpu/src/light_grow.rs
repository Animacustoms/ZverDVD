//! mac (`VICTORY_LIGHT_GROW=1`, off by default): the title's lamps are drawn
//! into its light grid a little larger, so that no tile they touch is missed.
//!
//! The title bins its lamps by drawing a shape round each into a grid with a
//! pixel for every tile of 32x32, and asks for conservative rasterization:
//! every pixel touched. Metal has none and takes the pixels whose middle is
//! covered, so a lamp that touches a tile and not its middle is dropped from
//! all of it: a dark square that moves with the camera. The pixel program
//! (`5ad3a82b1c3cc63a`) tests the lamp's own record against the tile again, so
//! a shape that is too large costs that test and lights nothing it should not.
//!
//! The way is vodka-macos's (pull request 65 by tyomechka, `light_vs.rs`,
//! GPL-3.0, for which it names HybridMac and WinMac #643): the four vertex
//! programs that make the shapes make them larger, in instructions added to
//! the title's own code before the first use of the lamp's radius. What is
//! added is ours:
//!
//! - How much: vodka adds 0.045 of the lamp's depth to the radius, a number for
//!   one size and one angle. Here it is worked out for each vertex from the
//!   numbers the program has anyway. A tile is `tile / height` of the picture's
//!   half height at depth 1, which is `1 / |the matrix's row of y|`: half a
//!   tile's diagonal at the lamp's middle, and a twentieth more. So it follows
//!   the render size and the lens.
//! - Where: the half ball's shape begins at the lamp and the cone's comes to a
//!   point there, and a larger radius moves neither. The two are moved back
//!   along the lamp's axis too: the half ball's by the same length, the cone's
//!   by it over the sine of its angle (four times it at most).
//!
//! The change is made in the programs' console code, in their containers, as
//! [`crate::road_normals`] makes its own and for its reasons: the translator and
//! its cache's key are untouched, and these four programs have entries of their
//! own. The code ends in padding, which the added words push out: its length
//! stays. No branch crosses a place where words are added. Only containers with
//! the hashes below are changed, and only if the words there are the ones
//! expected ([`Place`]: no word of the programs is written down here); the log
//! says which. `VICTORY_METAL_LIGHT_TILES` is another way to the same end, by
//! repeated draws: not to be set with this one.
//!
//! What stays as it is: a lamp whose middle (a cone's point) is behind the
//! camera is not made larger, for the length is 0 there. And a camera just
//! outside a shape may be inside the larger one: what that does hangs on which
//! sides the title draws, which the log says ([`pipeline`]).

use crate::road_normals::{Place, with_stage};
use std::sync::OnceLock;

/// The pixel program the shapes are drawn with.
const PIXEL: &str = "5ad3a82b1c3cc63a";

/// Where a vertex program's record is named in the native payload
/// (`victory_shader::native`).
const VERTEX: usize = 0x28;

const S_ENDPGM: u32 = 0xBF81_0000;
/// What the code is filled up with behind its end (`s_code_end`).
const S_CODE_END: u32 = 0xBF9F_0000;

/// Half a square's diagonal in halves of its side, and a twentieth more: 1.485.
const HALF_DIAGONAL: u32 = 0x3FBE_147B;
/// The smallest sine the cone's way back is divided by: 0.25.
const LEAST_SINE: u32 = 0x3E80_0000;

/// A source that is a literal, the word after the instruction; and 0.
const LITERAL: u32 = 255;
const ZERO: u32 = 128;
/// A vector register as a first source.
const V: u32 = 256;

const MUL: u32 = 8;
const ADD: u32 = 3;
const MAX: u32 = 16;
const FMAC: u32 = 43;
const MOV: u32 = 1;
const CVT_F32_I32: u32 = 5;
const RCP: u32 = 42;
const RSQ: u32 = 46;

/// `op vdst, src`
const fn one(op: u32, vdst: u32, src: u32) -> u32 {
    0x7E00_0000 | vdst << 17 | op << 9 | src
}

/// `op vdst, src, v<vsrc>`
const fn two(op: u32, vdst: u32, src: u32, vsrc: u32) -> u32 {
    op << 25 | vdst << 17 | vsrc << 9 | src
}

/// `v_fma_f32 v<to>, -v<by>, v<of>, v<to>`
const fn less(to: u32, by: u32, of: u32) -> [u32; 2] {
    [0xD54B_0000 | to, 1 << 29 | (V + to) << 18 | (V + of) << 9 | (V + by)]
}

/// The registers [`reach`] works with.
#[derive(Clone, Copy)]
struct Reach {
    /// The lamp's middle: this vector register and the two after it.
    middle: u32,
    /// Where the length is left.
    out: u32,
    /// Three more that hold nothing at the place.
    free: [u32; 3],
    /// Scalars: the picture's height, and a tile's side (a whole number).
    height: u32,
    tile: u32,
}

/// Leaves in `out` half a tile's diagonal at the depth of the lamp's middle, in
/// the world's lengths; 0 for a middle behind the camera. The matrix is in
/// s[0:15], its row of y in s1, s5, s9 and of w in s3, s7, s11, s15.
const fn reach(r: Reach) -> [u32; 20] {
    let Reach { middle, out, free: [a, b, side], height, tile } = r;
    [
        0xBF8C_C07F, // s_waitcnt lgkmcnt(0): the scalars are there
        one(MOV, a, 1),
        one(MOV, b, 5),
        two(MUL, a, 1, a),
        two(FMAC, a, 5, b),
        one(MOV, b, 9),
        two(FMAC, a, 9, b),
        two(MUL, a, height, a),
        two(MUL, a, height, a),
        one(CVT_F32_I32, side, tile),
        one(RSQ, a, V + a),
        two(MUL, a, V + a, side), // half a tile's side at depth 1
        two(MUL, out, 3, middle),
        two(FMAC, out, 7, middle + 1),
        two(FMAC, out, 11, middle + 2),
        two(ADD, out, 15, out), // the middle's depth
        two(MAX, out, ZERO, out),
        two(MUL, out, V + out, a),
        two(MUL, out, LITERAL, out),
        HALF_DIAGONAL,
    ]
}

/// The words of `parts`, one after the other.
fn join(parts: &[&[u32]]) -> Vec<u32> {
    parts.concat()
}

/// One of the programs.
struct Program {
    /// Its container's BLAKE3's start.
    hash: &'static str,
    /// Its code's length in bytes.
    len: usize,
    /// The places words are added before, in order.
    places: &'static [Place<4>],
    /// The words for each.
    words: fn() -> Vec<Vec<u32>>,
}

const PROGRAMS: [Program; 4] = [
    // A ball, in a cube.
    Program { hash: "a67d0bcde30cead3", len: 704, places: &[Place::new(0x148, 0x2F8E_CEDB_D118_2B29)], words: ball },
    // A line with a radius, in a box.
    Program { hash: "445209c4ba12b9b4", len: 960, places: &[Place::new(0x184, 0x1024_6286_06F6_40F4)], words: line },
    // Half a ball, in a box.
    Program { hash: "2ddb7155cc11676b", len: 896, places: &[Place::new(0x180, 0x80C4_2F03_FCE4_1055)], words: half_ball },
    // A cone, in a pyramid with a flat end.
    Program {
        hash: "7f4b62129572a14d",
        len: 960,
        places: &[Place::new(0x1A0, 0xE964_DD46_48EA_D078), Place::new(0x1E0, 0x4B6D_49E1_8EC3_70CE)],
        words: cone,
    },
];

fn ball() -> Vec<Vec<u32>> {
    // The tile and the height are loaded after the place: into two scalars the program is done with.
    let load = [
        0xF420_0608, 0xFA00_0518, // s_buffer_load_dword s24, s[16:19], 0x518
        0xF420_064A, 0xFA00_0048, // s_buffer_load_dword s25, s[20:23], 0x48
    ];
    let reach = reach(Reach { middle: 5, out: 10, free: [8, 9, 12], height: 25, tile: 24 });
    vec![join(&[&load, &reach, &[two(ADD, 0, V, 10)]])]
}

fn line() -> Vec<Vec<u32>> {
    let reach = reach(Reach { middle: 5, out: 20, free: [11, 12, 17], height: 21, tile: 22 });
    vec![join(&[&reach, &[two(ADD, 0, V, 20)]])]
}

fn half_ball() -> Vec<Vec<u32>> {
    let reach = reach(Reach { middle: 5, out: 20, free: [10, 12, 13], height: 21, tile: 22 });
    // Back along the axis in v[17:19] by the length, the radius in v11 larger by it twice.
    let larger = two(ADD, 11, V + 11, 20);
    vec![join(&[&reach, &less(5, 20, 17), &less(6, 20, 18), &less(7, 20, 19), &[larger, larger]])]
}

fn cone() -> Vec<Vec<u32>> {
    let sine = vec![two(MAX, 19, LITERAL, 8), LEAST_SINE];
    let reach = reach(Reach { middle: 9, out: 20, free: [13, 18, 21], height: 21, tile: 22 });
    // Back along the axis in v[5:7] by the length over the sine, the radius in v0 larger by both.
    let back = [one(RCP, 19, V + 19), two(MUL, 19, V + 19, 20)];
    let larger = [two(ADD, 0, V, 20), two(ADD, 0, V, 19)];
    vec![sine, join(&[&reach, &back, &less(9, 19, 5), &less(10, 19, 6), &less(11, 19, 7), &larger])]
}

/// A pipeline of the title's is made with these programs, and `MTLCullMode`,
/// `MTLWinding` and `MTLDepthClipMode`: for one that draws the lamps a line,
/// with the switch or without. A larger shape may take in a camera that stood
/// just outside: where the title draws the shapes' near side alone, that lamp
/// would then be missed whole.
pub(crate) fn pipeline(vertex: &str, pixel: &str, state: [u64; 3]) {
    if pixel == PIXEL {
        tracing::info!(vertex, "the lamps' shapes in the light grid are drawn with {}", sides(state));
    }
}

fn sides([cull, winding, clip]: [u64; 3]) -> String {
    format!(
        "{}, front {}, depth {}",
        match cull {
            0 => "both sides",
            1 => "the far side alone (front culled)",
            _ => "the near side alone (back culled)",
        },
        if winding == 0 { "clockwise" } else { "counterclockwise" },
        if clip == 0 { "clipped" } else { "clamped" }
    )
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::mac_switches::setting(std::env::var("VICTORY_LIGHT_GROW").ok().as_deref(), false);
        if on {
            tracing::info!("VICTORY_LIGHT_GROW=1: the lamps' shapes are drawn half a tile larger into the light grid, a line when each of the four programs is met");
            if crate::mac_switches::light_tile_steps() > 1 {
                tracing::warn!("VICTORY_LIGHT_GROW=1 with VICTORY_METAL_LIGHT_TILES: the lamps' draws are repeated too, for nothing");
            }
        }
        on
    })
}

/// The changed copy of the container passed, whose BLAKE3 is `digest`: with the
/// switch on and for the four programs. [`crate::road_normals::container`] asks.
pub(crate) fn container(bytes: &[u8], digest: &blake3::Hash) -> Option<Vec<u8>> {
    if !on() {
        return None;
    }
    let hex = digest.to_hex();
    let program = PROGRAMS.iter().find(|p| hex.starts_with(p.hash))?;
    match changed(bytes, program) {
        Ok(changed) => {
            tracing::info!(program = program.hash, "VICTORY_LIGHT_GROW: the fix is applied: the shape reaches every tile the lamp touches");
            Some(changed)
        }
        Err(why) => {
            tracing::warn!(program = program.hash, why, "VICTORY_LIGHT_GROW: NOT applied");
            None
        }
    }
}

fn changed(bytes: &[u8], program: &Program) -> Result<Vec<u8>, &'static str> {
    with_stage(bytes, VERTEX, 0, |code| {
        if code.len() != program.len {
            return Err("the code's length is another");
        }
        if !program.places.iter().all(|place| place.known(code)) {
            return Err("the code's words are others");
        }
        let at: Vec<usize> = program.places.iter().map(|place| place.at).collect();
        *code = with_words(code, &at, &(program.words)())?;
        Ok(Vec::new())
    })
}

/// `code` with `words` added before the places `at` (in order, all before its
/// end), as long as it was: the padding behind its end makes the room.
fn with_words(code: &[u8], at: &[usize], words: &[Vec<u32>]) -> Result<Vec<u8>, &'static str> {
    let whole = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let padding = code.rchunks_exact(4).take_while(|w| whole(w) == S_CODE_END).count() * 4;
    let end = code.len() - padding;
    if end < 4 || whole(&code[end - 4..end]) != S_ENDPGM {
        return Err("the code does not end as expected");
    }
    if words.iter().map(|w| 4 * w.len()).sum::<usize>() > padding {
        return Err("no room behind the code's end");
    }
    let mut out = Vec::with_capacity(code.len());
    let mut from = 0;
    for (&at, words) in at.iter().zip(words) {
        out.extend_from_slice(code.get(from..at).filter(|_| at < end).ok_or("a place outside the code")?);
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        from = at;
    }
    out.extend_from_slice(&code[from..end]);
    while out.len() < code.len() {
        out.extend_from_slice(&S_CODE_END.to_le_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn text(words: &[u32]) -> Vec<String> {
        let code = bytes(&[words, &[S_ENDPGM]].concat());
        let mut lines: Vec<String> = victory_shader::gfx10::decode(&code).unwrap().iter().map(|i| i.text(false)).collect();
        assert_eq!(lines.pop().as_deref(), Some("s_endpgm"));
        lines
    }

    /// The words are the instructions meant, as LLVM's assembler writes them too
    /// (gfx1030: the ones with which the programs were run in a model, 28 December 2026).
    #[test]
    fn the_added_words_are_the_instructions_meant() {
        let ball = ball().remove(0);
        assert_eq!(
            ball,
            [
                0xF420_0608, 0xFA00_0518, 0xF420_064A, 0xFA00_0048, 0xBF8C_C07F, 0x7E10_0201, 0x7E12_0205, 0x1010_1001, 0x5610_1205,
                0x7E12_0209, 0x5610_1209, 0x1010_1019, 0x1010_1019, 0x7E18_0A18, 0x7E10_5D08, 0x1010_1908, 0x1014_0A03, 0x5614_0C07,
                0x5614_0E0B, 0x0614_140F, 0x2014_1480, 0x1014_110A, 0x1014_14FF, 0x3FBE_147B, 0x0600_1500,
            ]
        );
        let lines = text(&ball);
        assert_eq!(
            lines[3..],
            [
                "v_mov_b32 v8, s1", "v_mov_b32 v9, s5", "v_mul_f32 v8, s1, v8", "v_fmac_f32 v8, s5, v9", "v_mov_b32 v9, s9",
                "v_fmac_f32 v8, s9, v9", "v_mul_f32 v8, s25, v8", "v_mul_f32 v8, s25, v8", "v_cvt_f32_i32 v12, s24", "v_rsq_f32 v8, v8",
                "v_mul_f32 v8, v8, v12", "v_mul_f32 v10, s3, v5", "v_fmac_f32 v10, s7, v6", "v_fmac_f32 v10, s11, v7",
                "v_add_f32 v10, s15, v10", "v_max_f32 v10, 0, v10", "v_mul_f32 v10, v10, v8", "v_mul_f32 v10, lit(0x3fbe147b), v10",
                "v_add_f32 v0, v0, v10",
            ]
        );
        assert_eq!(line().remove(0).last(), Some(&0x0600_2900));
        assert_eq!(
            half_ball().remove(0)[20..],
            [0xD54B_0005, 0x2416_2314, 0xD54B_0006, 0x241A_2514, 0xD54B_0007, 0x241E_2714, 0x0616_290B, 0x0616_290B]
        );
        let cone = cone();
        assert_eq!(cone[0], [0x2026_10FF, 0x3E80_0000]);
        assert_eq!(
            cone[1][20..],
            [0x7E26_5513, 0x1026_2913, 0xD54B_0009, 0x2426_0B13, 0xD54B_000A, 0x242A_0D13, 0xD54B_000B, 0x242E_0F13, 0x0600_2900, 0x0600_2700]
        );
        assert_eq!(HALF_DIAGONAL, 1.485f32.to_bits());
        assert_eq!(LEAST_SINE, 0.25f32.to_bits());
    }

    /// A made-up program: seven words of its own and an end, then padding.
    #[test]
    fn words_go_before_their_places_and_the_padding_makes_the_room() {
        let made = |own: &[u32], padding: usize| bytes(&[own, &[S_ENDPGM][..], &vec![S_CODE_END; padding][..]].concat());
        let own = [1, 2, 3, 4, 5, 6, 7];
        let code = made(&own, 3);
        let added = [vec![10, 11], vec![12]];
        assert_eq!(with_words(&code, &[4, 20], &added).unwrap(), made(&[1, 10, 11, 2, 3, 4, 5, 12, 6, 7], 0));
        assert_eq!(with_words(&code, &[4], &added[1..]).unwrap(), made(&[1, 12, 2, 3, 4, 5, 6, 7], 2));
        assert!(with_words(&made(&own, 2), &[4, 20], &added).is_err(), "no room");
        assert!(with_words(&code, &[4, 32], &added).is_err(), "behind the end");
        assert!(with_words(&code, &[20, 4], &added).is_err(), "out of order");
        assert!(with_words(&bytes(&own), &[4], &added[1..]).is_err(), "no end");
    }

    #[test]
    fn the_line_says_which_sides_are_drawn() {
        assert_eq!(sides([0, 0, 0]), "both sides, front clockwise, depth clipped");
        assert_eq!(sides([1, 1, 1]), "the far side alone (front culled), front counterclockwise, depth clamped");
        assert!(sides([2, 0, 0]).starts_with("the near side alone"));
    }

    #[test]
    fn other_programs_are_left_alone() {
        let bytes = b"any other program";
        assert!(container(bytes, &blake3::hash(bytes)).is_none());
        assert!(changed(bytes, &PROGRAMS[0]).is_err());
    }

    /// The title's own four (`VICTORY_TEST_MESH_DIR`, a folder of dumps with
    /// `<hash>.vertex.cdxil`): each changed container still parses, nothing but
    /// the code is another, no branch goes over a place, and it translates.
    #[test]
    #[ignore = "needs VICTORY_TEST_MESH_DIR"]
    fn the_titles_four_programs_translate_with_larger_shapes() {
        let Some(dir) = std::env::var_os("VICTORY_TEST_MESH_DIR") else { return };
        for program in &PROGRAMS {
            let bytes = std::fs::read(std::path::Path::new(&dir).join(format!("{}.vertex.cdxil", program.hash))).expect("the program's dump");
            assert!(blake3::hash(&bytes).to_hex().starts_with(program.hash));
            let native = |bytes: &[u8]| {
                let c = victory_shader::Container::parse(bytes).unwrap();
                victory_shader::native_programs(c.part(victory_shader::FourCC::DXIL).unwrap().data).unwrap()
            };
            let grown = changed(&bytes, program).expect("the program is the one expected");
            let (was, mut is) = (native(&bytes), native(&grown));
            assert_eq!((was.len(), is.len()), (1, 1));
            assert_eq!(is[0].code.len(), program.len);
            assert_ne!(is[0].code, was[0].code);
            for i in victory_shader::gfx10::decode(&was[0].code).unwrap() {
                assert!(i.offset < program.places[0].at || !i.text(false).contains("branch"), "a branch behind the first place, {:#x}", i.offset);
            }
            is[0].code = was[0].code.clone();
            assert_eq!(is, was, "nothing else of the program changed");
            let options = crate::shader_cache::runtime_options();
            let translate = |bytes: &[u8]| crate::shader_cache::host_shader_with(bytes, options).0.expect("translates");
            let (plain, large) = (translate(&bytes), translate(&grown));
            assert_ne!(large.dxil, plain.dxil);
            assert_eq!(large.user_data, plain.user_data);
            println!("{}: translation {} -> {} bytes", program.hash, plain.dxil.len(), large.dxil.len());
        }
    }
}
