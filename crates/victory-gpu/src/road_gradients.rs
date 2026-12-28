//! mac (`VICTORY_ROAD_GRADIENTS=1`, off by default): the four-layer ground
//! material reads its layers' normal maps with gradients made where all its
//! pixels still run.
//!
//! Each layer's normal map is read in a branch of its own, at one of two
//! coordinate pairs made before all of them; which of the two is chosen in
//! the branch, into registers of the layer's own. A neighbouring pixel may
//! have left that layer out, and then the level the host takes for the read,
//! from the difference of the coordinates between the two, is made with a
//! pixel that never got there and holds something else: a wrong level on the
//! pixels along the layer's edge.
//!
//! The finding is vodka-macos's (643a8c3c by skuzadev, adapted from #1566 by
//! @rison1337, GPL-3.0, `crates/larp-shader/src/emit/bitcode/opt.rs`,
//! `road_normal_gradients`): the program, the four reads, and that the
//! gradients of both pairs belong where the pairs are made, each read taking
//! those of the pair it reads at. Theirs is a pass of the translator, and
//! does not find our translation's reads. Here the change is made in the
//! program's console code, as [`crate::road_normals`] makes its own, and for
//! its reasons: the translator and its cache's key are untouched, and only
//! this program is translated anew.
//!
//! What is put in: where the pairs are made, for each of the four coordinates
//! `x`, in registers the program does not use,
//!
//! ```text
//! v_mov_b32 v120, x quad_perm:[0,0,0,0]
//! v_sub_f32 <dx>, x quad_perm:[1,1,1,1], v120
//! v_sub_f32 <dy>, x quad_perm:[2,2,2,2], v120
//! ```
//!
//! (the form in which this program makes other gradients itself, there with
//! `ds_swizzle_b32`); after each layer's choice of a pair, the same choice of
//! its gradients; and `image_sample_d` for `image_sample`. With
//! `VICTORY_ROAD_NORMAL_BIAS=<n>` too, the gradients are made 2^n times as
//! long, which is what that bias stands for, and nothing else of it is done.
//!
//! `VICTORY_ROAD_GRADIENTS=2` (ours, beyond vodka's finding) does it for the
//! other twelve reads of the layers' branches whose level is made the same
//! way too, three a layer ([`OTHERS`], [`DETAILS`]). The mask and the colour
//! are read at the layer's own pair, as the normal map is: the same picked
//! gradients serve them. The fine detail is read at that pair times a scale
//! for each coordinate and a length, all three the same in every pixel: its
//! gradients are the picked ones times the same, in registers of their own.
//! The bias is the normal maps' alone: with it the eight gradients stay as
//! they are, and the picked ones are made longer right before the normal map's
//! read, the last of the layer's four.

use crate::road_normals::{CODE_LEN, PROGRAM, Place, READS, moved, with_program};
use std::sync::OnceLock;
use victory_shader::gfx10::{Encoding, decode};

/// The instruction after which both coordinate pairs are final and every pixel
/// runs again: they stay as they are to the last layer's choice.
const JOIN: Place<1> = Place::new(0x41CC, 0xA7D0_9EC9_8AD1_B55D);

/// Each layer's choice of a pair, two `v_cndmask_b32` of two words, v's then
/// u's, in the order of [`READS`]. All choose of the same two pairs, each by a
/// mask of its own.
const PICKS: [Place<4>; 4] = [
    Place::new(0x4478, 0x6D7C_2C94_5FAB_1C34),
    Place::new(0x4AD0, 0xE7DF_53DF_1497_20C8),
    Place::new(0x511C, 0xC405_0FDD_2DE3_BC56),
    Place::new(0x576C, 0x09CC_CBFF_DB2A_EFFE),
];

/// The first of the eight registers of their gradients: x and y of each. (The
/// program uses v0 to v110, `VICTORY_ROAD_NORMAL_BIAS` alone v111.)
const GRADIENTS: u32 = 112;

/// The first of the four registers a read takes its gradients from, the first
/// also for what the gradients are made with.
const PICKED: u32 = 120;

/// The first of the four registers a layer's detail read takes its gradients
/// from.
const DETAIL: u32 = 124;

/// Each layer's reads of its mask and of its colour, `image_sample` at the pair
/// chosen, in the order of [`READS`].
const OTHERS: [[Place<3>; 2]; 4] = [
    [Place::new(0x44C4, 0x5D8F_902B_ABD0_86EA), Place::new(0x45B4, 0xE643_6A76_E6D8_DD7F)],
    [Place::new(0x4B1C, 0xBC6C_19BA_C55A_D6CC), Place::new(0x4C0C, 0x893D_4C0A_53B5_8DE9)],
    [Place::new(0x5168, 0x3EA6_22D1_9F43_E519), Place::new(0x5258, 0xA53A_DADD_C908_EE32)],
    [Place::new(0x57C0, 0xED85_FF1E_A143_DDA6), Place::new(0x58AC, 0xD98B_3B1F_3A71_D779)],
];

/// A layer's read of its fine detail, in a branch inside the layer's.
struct Detail {
    /// Two `v_mul_legacy_f32` in a row: the pair chosen, u and v in either
    /// order, each by a scalar register.
    scaled: Place<2>,
    /// Two more: both by the length, a vector register.
    lengthened: Place<2>,
    /// `image_sample` of an array of textures there.
    read: Place<3>,
}

/// In the order of [`READS`].
const DETAILS: [Detail; 4] = [
    Detail {
        scaled: Place::new(0x47FC, 0x00B0_F1F3_5B0E_5CA0),
        lengthened: Place::new(0x4818, 0x9DE6_CCB4_22B1_3357),
        read: Place::new(0x4824, 0x80EF_90A7_EEE7_2337),
    },
    Detail {
        scaled: Place::new(0x4E54, 0xE783_4D61_02E2_9331),
        lengthened: Place::new(0x4E70, 0x8AF6_E9DC_6E4E_EEEF),
        read: Place::new(0x4E7C, 0x224D_13F9_CD45_C3D6),
    },
    Detail {
        scaled: Place::new(0x54A4, 0x6971_A860_0F10_E218),
        lengthened: Place::new(0x54C0, 0xE2A1_892F_BEDF_40C2),
        read: Place::new(0x54CC, 0x35E0_ED39_3114_4BCF),
    },
    Detail {
        scaled: Place::new(0x5AAC, 0x739C_4D83_DBC5_67DA),
        lengthened: Place::new(0x5B00, 0x0067_9F70_3361_C83D),
        read: Place::new(0x5B08, 0x1BE8_28E8_D728_6CDB),
    },
];

/// Words put into the code before the instruction at a place, in the stead of
/// the next so many words.
type Change = (usize, usize, Vec<u32>);

/// Which of the layers' reads take gradients made before their branches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Reads {
    /// `VICTORY_ROAD_GRADIENTS=1`: the four of normal maps.
    Normals,
    /// `=2`: all sixteen.
    All,
}

impl Reads {
    fn count(self) -> usize {
        match self {
            Reads::Normals => 4,
            Reads::All => 16,
        }
    }

    /// How many vector registers the changed program has.
    fn registers(self) -> u32 {
        match self {
            Reads::Normals => PICKED + 4,
            Reads::All => DETAIL + 4,
        }
    }
}

/// What `VICTORY_ROAD_GRADIENTS` asks for. Read once.
pub(crate) fn asked() -> Option<Reads> {
    static ON: OnceLock<Option<Reads>> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = rule(std::env::var("VICTORY_ROAD_GRADIENTS").ok().as_deref());
        match on {
            Some(Reads::Normals) => {
                tracing::info!("VICTORY_ROAD_GRADIENTS=1: the ground's normal maps are read with gradients made before their branches, a line when its program is met");
            }
            Some(Reads::All) => {
                tracing::info!("VICTORY_ROAD_GRADIENTS=2: all sixteen reads of the ground's four layers take gradients made before their branches, a line when its program is met");
            }
            None => {}
        }
        on
    })
}

fn rule(value: Option<&str>) -> Option<Reads> {
    match value?.trim() {
        "1" => Some(Reads::Normals),
        "2" => Some(Reads::All),
        _ => None,
    }
}

/// The changed copy of the program's container, with the gradients of a bias
/// of `n` levels if there is one; `None`, and a warning, if its code is
/// another.
pub(crate) fn container(bytes: &[u8], n: Option<f32>, reads: Reads) -> Option<Vec<u8>> {
    let (mut places, all) = (0, reads.count());
    let made = with_program(bytes, reads.registers(), |code| {
        places = found(code, reads);
        gradients(code, n, reads)
    });
    match made {
        Ok(changed) => {
            tracing::info!(program = PROGRAM, bias = n, "VICTORY_ROAD_GRADIENTS: the fix is applied at {places} of {all} reads");
            Some(changed)
        }
        Err(why) => {
            tracing::warn!(program = PROGRAM, why, "VICTORY_ROAD_GRADIENTS: NOT applied: {places} of {all} reads found");
            None
        }
    }
}

/// How many of the reads asked for are there as expected: a normal map's with
/// its layer's choice, a detail's with what makes its coordinates.
fn found(code: &[u8], reads: Reads) -> usize {
    let normals = PICKS.iter().zip(&READS).filter(|(pick, read)| pick.known(code) && read.known(code)).count();
    if reads == Reads::Normals {
        return normals;
    }
    let others = OTHERS.iter().flatten().filter(|read| read.known(code)).count();
    let details = DETAILS.iter().filter(|d| d.scaled.known(code) && d.lengthened.known(code) && d.read.known(code)).count();
    normals + others + details
}

/// `image_sample_d` (opcode 0x22 for 0x20) for an `image_sample` of three
/// words: four gradients, from register `from` on, before its own addresses,
/// all but the first in two more words of addresses, not in one.
fn by_gradients([w0, w1, w2]: [u32; 3], from: u32) -> [u32; 4] {
    [
        w0 & !(0x7F << 18 | 3 << 1) | 0x22 << 18 | 2 << 1,
        w1 & !0xFF | from,
        (from + 1) | (from + 2) << 8 | (from + 3) << 16 | (w1 & 0xFF) << 24,
        w2,
    ]
}

/// `v_mul_f32 r, 2^n, r` for `count` registers from `first` on.
fn longer_by(n: f32, first: u32, count: u32) -> impl Iterator<Item = u32> {
    (first..first + count).flat_map(move |r| [0x1000_00FF | r << 17 | r << 9, n.exp2().to_bits()])
}

/// `v_mov_b32 dst, src quad_perm:[lane; 4]`, or with `less`,
/// `v_sub_f32 dst, src quad_perm:[lane; 4], less`: whatever EXEC says of that
/// lane.
fn of_lane(dst: u32, src: u32, lane: u32, less: Option<u32>) -> [u32; 2] {
    let first = match less {
        None => 0x7E00_0200 | dst << 17,
        Some(less) => 0x0800_0000 | dst << 17 | less << 9,
    };
    [first | 0xFA, 0xFF04_0000 | (lane * 0x55) << 8 | src]
}

/// The program's code with the change made; what was put in, for [`moved`].
fn gradients(code: &mut Vec<u8>, n: Option<f32>, reads: Reads) -> Result<Vec<(usize, usize)>, &'static str> {
    if code.len() != CODE_LEN {
        return Err("the code's length is another");
    }
    if !JOIN.known(code) || found(code, reads) != reads.count() {
        return Err("the code's words are others");
    }
    gradients_known(code, n, reads)
}

/// [`gradients`] once the words are known to be the ones expected.
fn gradients_known(code: &mut Vec<u8>, n: Option<f32>, reads: Reads) -> Result<Vec<(usize, usize)>, &'static str> {
    // The registers of the coordinates: u and v of the pair a layer takes where its choice's bit is set (the
    // instruction's second source), then of the other.
    let [_, v, _, u] = PICKS[0].words(code)?;
    let coordinates = [u >> 9 & 0xFF, v >> 9 & 0xFF, u & 0xFF, v & 0xFF];
    // Of coordinate k the gradient in x, or in y.
    let gradient = |k: u32, y: u32| GRADIENTS + 2 * k + y;
    let mut made = Vec::new();
    for (k, x) in (0..).zip(coordinates) {
        made.extend(of_lane(PICKED, x, 0, None));
        made.extend(of_lane(gradient(k, 0), x, 1, Some(PICKED)));
        made.extend(of_lane(gradient(k, 1), x, 2, Some(PICKED)));
    }
    if let (Some(n), Reads::Normals) = (n, reads) {
        made.extend(longer_by(n, GRADIENTS, 8));
    }
    let mut changes: Vec<Change> = vec![(JOIN.at + 4, 0, made)];
    for (pick, read) in PICKS.iter().zip(&READS) {
        let (chosen, words) = (pick.words(code)?, read.words(code)?);
        // u and v in x, then u and v in y, as the read takes them: v_cndmask_b32.
        let picked = (0..4u32).flat_map(|i| {
            let (coordinate, y) = (i % 2, i / 2);
            let (clear, set) = (gradient(2 + coordinate, y), gradient(coordinate, y));
            [0xD501_0000 | (PICKED + i), (0x100 + clear) | (0x100 + set) << 9 | chosen[1] & !0x3FFFF]
        });
        changes.push((pick.at + 16, 0, picked.collect()));
        // (With all sixteen the bias comes here: the layer's other three reads
        // are behind it, and what is picked is picked anew in the next layer.)
        let mut sample = Vec::new();
        if let (Some(n), Reads::All) = (n, reads) {
            sample.extend(longer_by(n, PICKED, 4));
        }
        sample.extend(by_gradients(words, PICKED));
        changes.push((read.at, 3, sample));
    }
    if reads == Reads::All {
        for read in OTHERS.iter().flatten() {
            changes.push((read.at, 3, by_gradients(read.words(code)?, PICKED).to_vec()));
        }
        for (d, normal) in DETAILS.iter().zip(&READS) {
            // What the layer's u and v are multiplied by, the first source of
            // the one with that coordinate for its second; and the length.
            let [_, w1, w2] = normal.words(code)?;
            let scaled = d.scaled.words(code)?;
            let scale = |of: u32| scaled.iter().find(|w| **w >> 9 & 0xFF == of).map(|w| w & 0x1FF).ok_or("a detail's coordinates are others");
            let scales = [scale(w1 & 0xFF)?, scale(w2 & 0xFF)?];
            let length = d.lengthened.words(code)?[0] >> 9 & 0xFF;
            // `v_mul_legacy_f32 to, by, from`, as the program makes the coordinates.
            let by = |to: u32, by: u32, from: u32| 0x0E00_0000 | to << 17 | from << 9 | by;
            let scaled = (0..4).map(|i| by(DETAIL + i, scales[i as usize % 2], PICKED + i));
            let lengthened = (0..4).map(|i| by(DETAIL + i, 0x100 + length, DETAIL + i));
            changes.push((d.scaled.at, 0, scaled.collect()));
            changes.push((d.lengthened.at, 0, lengthened.collect()));
            changes.push((d.read.at, 3, by_gradients(d.read.words(code)?, DETAIL).to_vec()));
        }
    }
    changes.sort_by_key(|c| c.0);
    let (longer, added) = change(code, &changes)?;
    *code = longer;
    Ok(added)
}

/// `code` with `changes` made, in the order of their places, and every branch
/// over one made longer; and what [`moved`] takes. A change adds words.
fn change(code: &[u8], changes: &[Change]) -> Result<(Vec<u8>, Vec<(usize, usize)>), &'static str> {
    let list = decode(code).map_err(|_| "the code does not decode")?;
    let added: Vec<(usize, usize)> = changes.iter().map(|(at, less, put)| (at + 4 * less, 4 * (put.len() - less))).collect();
    let (mut out, mut from) = (Vec::with_capacity(code.len() + 512), 0);
    for (at, less, put) in changes {
        if !list.iter().any(|i| i.offset == *at) {
            return Err("a place is not an instruction");
        }
        out.extend_from_slice(&code[from..*at]);
        out.extend(put.iter().flat_map(|w| w.to_le_bytes()));
        from = at + 4 * less;
    }
    out.extend_from_slice(&code[from..]);
    for i in &list {
        match (i.encoding, i.name().unwrap_or("")) {
            (Encoding::Sopp, name) if name == "s_branch" || name.starts_with("s_cbranch_") => {}
            (_, "s_call_b64" | "s_getpc_b64" | "s_setpc_b64" | "s_swappc_b64") => return Err("the code jumps by an address"),
            _ => continue,
        }
        let next = i.offset + 4 * i.words.len();
        let target = next.wrapping_add_signed(4 * isize::from(i.words[0] as u16 as i16));
        // What is put in before an instruction must run whenever that does.
        if changes.iter().any(|(at, less, _)| *less == 0 && *at == target) {
            return Err("a branch lands where words go in");
        }
        let (next, target) = (moved(&added, i.offset) + 4 * i.words.len(), moved(&added, target));
        let by = i16::try_from((target as isize - next as isize) / 4).map_err(|_| "a branch becomes too long")?;
        let word = i.words[0] & !0xFFFF | u32::from(by as u16);
        out[moved(&added, i.offset)..][..4].copy_from_slice(&word.to_le_bytes());
    }
    Ok((out, added))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::road_normals::{S_NOP, made_up_sample};

    #[test]
    fn one_and_two_are_on_and_nothing_else() {
        assert_eq!([Some("1"), Some(" 1 "), Some("2")].map(rule), [Some(Reads::Normals), Some(Reads::Normals), Some(Reads::All)]);
        assert!([None, Some(""), Some("0"), Some("on"), Some("3")].iter().all(|v| rule(*v).is_none()));
    }

    /// Branches over the places, forward and back, and one before them all.
    const BRANCHES: [(usize, usize, u32); 4] =
        [(0x4000, 0x5D00, 0xBF88), (0x4470, 0x4A00, 0xBF88), (0x5E00, 0x4600, 0xBF89), (0x100, 0x200, 0xBF88)];

    /// A made-up program: where the fix goes each layer k chooses u and v (v21
    /// and v20, of the next v31 and v30, ...) of v5 and v6 or of v7 and v8 by
    /// s10 + k and reads there, its detail at those times s60 and s61 (s62 and
    /// s63, ...) and v27 (v37, ...); branches over the places, `s_nop` elsewhere,
    /// `s_endpgm` last.
    fn code() -> Vec<u8> {
        let mut words = vec![S_NOP; CODE_LEN / 4];
        words[CODE_LEN / 4 - 1] = 0xBF81_0000;
        for (k, (pick, read)) in (0..).zip(PICKS.iter().zip(&READS)) {
            let (v, u) = (20 + 10 * k, 21 + 10 * k);
            let of = |clear: u32, set: u32| (0x100 + clear) | (0x100 + set) << 9 | (10 + k) << 18;
            words[pick.at / 4..][..4].copy_from_slice(&[0xD501_0000 | v, of(8, 6), 0xD501_0000 | u, of(7, 5)]);
            words[read.at / 4..][..3].copy_from_slice(&made_up_sample(3, 1, v, [u, v, 0]));
            let [mask, colour] = &OTHERS[k as usize];
            words[mask.at / 4..][..3].copy_from_slice(&made_up_sample(0xE, 1, v + 2, [u, v, 0]));
            words[colour.at / 4..][..3].copy_from_slice(&made_up_sample(7, 1, v + 5, [u, v, 0]));
            // v_mul_legacy_f32: u's first in every other layer, and v's last over the length, as some are.
            let mul = |to: u32, by: u32, from: u32| 0x0E00_0000 | to << 17 | from << 9 | by;
            let mut scaled = [mul(v + 5, 60 + 2 * k, u), mul(v + 6, 61 + 2 * k, v)];
            if k % 2 == 1 {
                scaled.reverse();
            }
            let d = &DETAILS[k as usize];
            words[d.scaled.at / 4..][..2].copy_from_slice(&scaled);
            words[d.lengthened.at / 4..][..2].copy_from_slice(&[mul(v + 5, 0x100 + v + 5, v + 7), mul(v + 7, 0x100 + v + 6, v + 7)]);
            words[d.read.at / 4..][..3].copy_from_slice(&made_up_sample(7, 5, v + 5, [v + 5, v + 7, v + 8]));
        }
        for (at, to, op) in BRANCHES {
            words[at / 4] = op << 16 | u32::from(((to as isize - at as isize - 4) / 4) as i16 as u16);
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn text(code: &[u8]) -> Vec<(usize, String)> {
        decode(code).unwrap().iter().map(|i| (i.offset, i.text(false))).collect()
    }

    /// The code with the change: what it says at each place, and that all else
    /// is as it was, the branches to where they went.
    fn check(n: Option<f32>, reads: Reads) -> Vec<String> {
        let (plain, mut new) = (code(), code());
        let added = gradients_known(&mut new, n, reads).unwrap();
        let mut changed: Vec<usize> = READS.iter().map(|r| r.at).collect();
        if reads == Reads::All {
            changed.extend(OTHERS.iter().flatten().map(|r| r.at));
            changed.extend(DETAILS.iter().map(|d| d.read.at));
        }
        assert_eq!(changed.len(), reads.count());
        assert_eq!(new.len(), plain.len() + added.iter().map(|a| a.1).sum::<usize>());
        let (was, is) = (decode(&plain).unwrap(), decode(&new).unwrap());
        let target = |i: &victory_shader::gfx10::Instruction| (i.offset + 4).wrapping_add_signed(4 * isize::from(i.words[0] as u16 as i16));
        let branch = |i: &victory_shader::gfx10::Instruction| i.name().is_some_and(|n| n.starts_with("s_cbranch"));
        let mut old = std::collections::BTreeSet::new();
        for i in &was {
            if changed.contains(&i.offset) {
                continue;
            }
            let at = moved(&added, i.offset);
            old.insert(at);
            let now = is.iter().find(|j| j.offset == at).expect("still there");
            if branch(i) {
                assert_eq!((now.words[0] >> 16, target(now)), (i.words[0] >> 16, moved(&added, target(i))));
            } else {
                assert_eq!(now.words, i.words);
            }
        }
        assert_eq!(was.iter().filter(|i| branch(i)).count(), BRANCHES.len());
        text(&new).into_iter().filter(|(at, _)| !old.contains(at)).map(|(_, t)| t).collect()
    }

    #[test]
    fn four_reads_take_gradients_made_before_their_branches() {
        let new = check(None, Reads::Normals);
        assert_eq!(new.len(), 12 + 4 * 5);
        // The one pair's u: its gradients in v112 and v113.
        assert!(new[0].starts_with("v_mov_b32 v120, v5 quad_perm:[0,0,0,0]"), "{}", new[0]);
        assert!(new[1].starts_with("v_sub_f32 v112, v5, v120 quad_perm:[1,1,1,1]"), "{}", new[1]);
        assert!(new[2].starts_with("v_sub_f32 v113, v5, v120 quad_perm:[2,2,2,2]"), "{}", new[2]);
        assert!(new[11].starts_with("v_sub_f32 v119, v8, v120 quad_perm:[2,2,2,2]"), "{}", new[11]);
        // The first layer: the choice of its coordinates, made of the gradients.
        assert_eq!(
            new[12..17],
            [
                "v_cndmask_b32 v120, v116, v112, s10",
                "v_cndmask_b32 v121, v118, v114, s10",
                "v_cndmask_b32 v122, v117, v113, s10",
                "v_cndmask_b32 v123, v119, v115, s10",
                "image_sample_d v[20:21], [v120,v121,v122,v123,v21,v20], s[40:47], s[48:51] dmask:0x3 dim:SQ_RSRC_IMG_2D",
            ]
        );
        for (layer, mask) in ["s10", "s11", "s12", "s13"].iter().enumerate() {
            assert!(new[12 + 5 * layer..][..4].iter().all(|t| t.ends_with(&format!(", {mask}"))));
            assert!(new[16 + 5 * layer].starts_with("image_sample_d "));
        }
    }

    /// With the bias the same, and the eight gradients 2^n times as long.
    #[test]
    fn a_bias_makes_the_gradients_longer() {
        let (plain, soft) = (check(None, Reads::Normals), check(Some(1.0), Reads::Normals));
        assert_eq!((&soft[..12], &soft[20..]), (&plain[..12], &plain[12..]));
        for (r, t) in (GRADIENTS..).zip(&soft[12..20]) {
            assert!(twice(r, t), "{t}");
        }
    }

    /// Whether `t` makes register `r` twice as long.
    fn twice(r: u32, t: &str) -> bool {
        t == format!("v_mul_f32 v{r}, 2.0, v{r}") || t == format!("v_mul_f32 v{r}, lit(0x40000000), v{r}")
    }

    /// `=2`: of each layer the choice, the mask's and the colour's read at what
    /// was chosen, the detail's at that times what its coordinates are, and
    /// the normal map's, in the program's order; before them what `=1` makes.
    #[test]
    fn sixteen_reads_take_gradients_made_before_their_branches() {
        let (four, new) = (check(None, Reads::Normals), check(None, Reads::All));
        assert_eq!(new.len(), 12 + 4 * (4 + 2 + 9 + 1));
        assert_eq!(new[..16], four[..16]);
        assert_eq!(
            new[16..28],
            [
                "image_sample_d v[22:24], [v120,v121,v122,v123,v21,v20], s[40:47], s[48:51] dmask:0xe dim:SQ_RSRC_IMG_2D",
                "image_sample_d v[25:27], [v120,v121,v122,v123,v21,v20], s[40:47], s[48:51] dmask:0x7 dim:SQ_RSRC_IMG_2D",
                "v_mul_legacy_f32 v124, s60, v120",
                "v_mul_legacy_f32 v125, s61, v121",
                "v_mul_legacy_f32 v126, s60, v122",
                "v_mul_legacy_f32 v127, s61, v123",
                "v_mul_legacy_f32 v124, v27, v124",
                "v_mul_legacy_f32 v125, v27, v125",
                "v_mul_legacy_f32 v126, v27, v126",
                "v_mul_legacy_f32 v127, v27, v127",
                "image_sample_d v[25:27], [v124,v125,v126,v127,v25,v27,v28], s[40:47], s[48:51] dmask:0x7 dim:SQ_RSRC_IMG_2D_ARRAY",
                "image_sample_d v[20:21], [v120,v121,v122,v123,v21,v20], s[40:47], s[48:51] dmask:0x3 dim:SQ_RSRC_IMG_2D",
            ]
        );
        // The next layer multiplies v first: u's gradients still by u's scale.
        assert_eq!(
            new[34..42],
            [
                "v_mul_legacy_f32 v124, s62, v120",
                "v_mul_legacy_f32 v125, s63, v121",
                "v_mul_legacy_f32 v126, s62, v122",
                "v_mul_legacy_f32 v127, s63, v123",
                "v_mul_legacy_f32 v124, v37, v124",
                "v_mul_legacy_f32 v125, v37, v125",
                "v_mul_legacy_f32 v126, v37, v126",
                "v_mul_legacy_f32 v127, v37, v127",
            ]
        );
        for layer in 0..4 {
            let of = &new[12 + 16 * layer..][..16];
            assert_eq!((&of[..4], &of[15]), (&four[12 + 5 * layer..][..4], &four[16 + 5 * layer]));
            assert_eq!(of.iter().filter(|t| t.starts_with("image_sample_d ")).count(), 4);
        }
    }

    /// `=2` with the bias: only the normal maps' gradients are longer, made so
    /// after the layer's other three reads.
    #[test]
    fn with_all_sixteen_the_bias_is_the_normal_maps_alone() {
        let (plain, soft) = (check(None, Reads::All), check(Some(1.0), Reads::All));
        assert_eq!(soft.len(), plain.len() + 4 * 4);
        assert_eq!(soft[..12], plain[..12]);
        for layer in 0..4 {
            let (of, with) = (&plain[12 + 16 * layer..][..16], &soft[12 + 20 * layer..][..20]);
            assert_eq!((&with[..15], &with[19]), (&of[..15], &of[15]));
            assert!((PICKED..).zip(&with[15..19]).all(|(r, t)| twice(r, t)), "{:?}", &with[15..19]);
        }
    }

    #[test]
    fn other_code_is_left_alone() {
        let mut all = code();
        let before = all.clone();
        assert!([Reads::Normals, Reads::All].iter().all(|&r| found(&all, r) == 0 && gradients(&mut all, None, r).is_err()) && all == before, "a made-up program is not the title's");
        assert!(gradients_known(&mut all[..CODE_LEN / 2].to_vec(), None, Reads::All).is_err(), "no place there");
        // A branch to where words go in would leave them out, or not.
        let to = (JOIN.at + 4 - 0x104) / 4;
        all[0x100..0x104].copy_from_slice(&(0xBF88_0000 | to as u32).to_le_bytes());
        assert_eq!(gradients_known(&mut all, None, Reads::Normals), Err("a branch lands where words go in"));
        assert!(container(b"any other program", None, Reads::All).is_none());
    }

    /// The title's own program, as `road_normals`' test of it takes it
    /// (`VICTORY_TEST_MESH_DIR`): without the bias and with it, its changed
    /// container parses, all the translator reads of it but the code, the
    /// register count and the exports' places is the same, and it translates.
    /// With `VICTORY_TEST_DUMP_DIR` the changed containers and the
    /// translations are written there.
    #[test]
    #[ignore = "needs VICTORY_TEST_MESH_DIR"]
    fn the_titles_program_translates_with_its_reads_by_gradients() {
        use victory_shader::{Container, FourCC, native::StageIo};
        let Some(dir) = std::env::var_os("VICTORY_TEST_MESH_DIR") else { return };
        let bytes = std::fs::read(std::path::Path::new(&dir).join(format!("{PROGRAM}.pixel.cdxil"))).expect("the program's dump");
        assert!(blake3::hash(&bytes).to_hex().starts_with(PROGRAM));
        let native = |bytes: &[u8]| {
            let c = Container::parse(bytes).unwrap();
            let others: Vec<_> = c.parts.iter().filter(|p| p.fourcc != FourCC::DXIL).map(|p| (p.fourcc, p.data.to_vec())).collect();
            let mut all = victory_shader::native_programs(c.part(FourCC::DXIL).unwrap().data).unwrap();
            assert_eq!(all.len(), 1);
            (others, all.remove(0))
        };
        let translate = |bytes: &[u8]| {
            crate::shader_cache::host_shader_with(bytes, crate::shader_cache::runtime_options()).0.expect("translates")
        };
        let (others, was) = native(&bytes);
        let plain = translate(&bytes);
        // One bit another at any of the places, and it is left alone; what only the sixteen need is not asked of the four.
        let of_four = [(JOIN.at, 4)].into_iter().chain(PICKS.iter().map(|p| (p.at + 12, 3))).chain(READS.iter().map(|r| (r.at + 8, 3)));
        let of_all = OTHERS.iter().flatten().map(|r| r.at + 4).chain(DETAILS.iter().flat_map(|d| [d.scaled.at, d.lengthened.at + 4, d.read.at + 8]));
        for (at, left) in of_four.chain(of_all.map(|at| (at, 16))) {
            let mut other = was.code.clone();
            other[at] ^= 1;
            let before = other.clone();
            assert!(gradients(&mut other, None, Reads::All).is_err() && other == before, "{at:#x}");
            assert_eq!(found(&other, Reads::Normals), left.min(4), "{at:#x}");
            assert_eq!(found(&other, Reads::All), if at == JOIN.at { 16 } else { 15 }, "{at:#x}");
            assert_eq!(gradients(&mut other, None, Reads::Normals).is_ok(), left == 16, "{at:#x}");
        }
        let out = std::env::var_os("VICTORY_TEST_DUMP_DIR").map(std::path::PathBuf::from);
        for (n, reads, registers) in [
            (None, Reads::Normals, 124),
            (Some(1.0f32), Reads::Normals, 124),
            (None, Reads::All, 128),
            (Some(1.0), Reads::All, 128),
        ] {
            let changed = container(&bytes, n, reads).expect("applied");
            let (o, mut is) = native(&changed);
            assert_eq!(o, others);
            let mut code = was.code.clone();
            assert_eq!(found(&code, reads), reads.count());
            let added = gradients(&mut code, n, reads).unwrap();
            assert!(is.code == code, "the code is the changed one");
            assert_eq!((is.vgprs, was.vgprs), (registers, 111));
            // The exports' places followed the code: the same instructions are there.
            let (StageIo::Ps { patches: new, .. }, StageIo::Ps { patches: old, .. }) = (&mut is.io, &was.io) else { panic!("a pixel program") };
            assert_eq!(old.len(), 5);
            for (new, old) in new.iter_mut().zip(old) {
                let (to, from) = (new.offset as usize * 4, old.offset as usize * 4);
                assert_eq!(to, moved(&added, from));
                assert_eq!(code[to..to + 24], was.code[from..from + 24]);
                new.offset = old.offset;
            }
            (is.code, is.vgprs) = (was.code.clone(), was.vgprs);
            assert_eq!(is, was, "nothing else of the program changed");
            let made = translate(&changed);
            assert_ne!(made.dxil, plain.dxil);
            assert_eq!(made.user_data, plain.user_data);
            if let Some(out) = &out {
                let name = format!("{}-{}", if reads == Reads::All { "all" } else { "gradients" }, n.unwrap_or(0.0));
                std::fs::write(out.join(format!("{name}.dxil")), &made.dxil).expect("written");
                std::fs::write(out.join(format!("{name}.cdxil")), &changed).expect("written");
            }
            println!("bias {n:?}, {} reads: container {} -> {} bytes, translation {} -> {} bytes", reads.count(), bytes.len(), changed.len(), plain.dxil.len(), made.dxil.len());
        }
    }
}
