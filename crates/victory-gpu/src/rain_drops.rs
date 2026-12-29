//! mac (`VICTORY_RAIN_LAYER=1`, off by default): the title's two pixel programs
//! of falling rain, changed so that their drops can be drawn into a layer of
//! their own (`crate::metal::rain_layer`).
//!
//! A raindrop's refraction and its colour are a program each. Both give the
//! colour to add and, as a second output, how much of what is behind they let
//! through, and move 1 into that output's alpha. The layer needs there what the
//! drop lets through (of the colour's three parts, the green one): one
//! instruction's source is another register. The finding, the programs and the
//! instructions are WinMac's (f59aed94 by 2vv22mchg6-star, GPL-3.0-or-later).
//!
//! Theirs changes the code inside the translator. Here it is changed in the
//! programs' containers, as [`crate::road_normals`] makes its own and for its
//! reasons: the translator and its cache's key are untouched, and these two alone
//! are translated anew. Only containers with the hashes below are changed, only
//! if the instruction is in the code exactly once, and only the draws of a
//! changed one go into the layer ([`changed`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

/// A program: its container's BLAKE3's start, the instruction, and the one in
/// its place.
struct Program {
    hash: &'static str,
    old: u32,
    new: u32,
}

const PROGRAMS: [Program; 2] = [
    // The refraction: `v_mov_b32 v8, 1.0`, from v15 then.
    Program { hash: "89e9ab1395b5d1c9", old: 0x7E10_02F2, new: 0x7E10_030F },
    // The colour: `v_mov_b32 v11, 1.0`, from v1 then.
    Program { hash: "175b7bea0cfc9a9c", old: 0x7E16_02F2, new: 0x7E16_0301 },
];

/// The programs changed in this run, a bit each.
static CHANGED: AtomicU32 = AtomicU32::new(0);

/// Those of them that have a pipeline into the layer, a bit each.
static DRAWN: AtomicU32 = AtomicU32::new(0);

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::mac_switches::setting(std::env::var("VICTORY_RAIN_LAYER").ok().as_deref(), false);
        if on {
            tracing::info!("VICTORY_RAIN_LAYER=1: falling rain goes over the picture after the upscale, a line when each of its two programs is met");
        }
        on
    })
}

/// The changed copy of the container passed, whose BLAKE3 is `digest`: with the
/// switch on and for the two programs. [`crate::road_normals::container`] asks.
pub(crate) fn container(bytes: &[u8], digest: &blake3::Hash) -> Option<Vec<u8>> {
    if !on() {
        return None;
    }
    let hex = digest.to_hex();
    let at = PROGRAMS.iter().position(|p| hex.starts_with(p.hash))?;
    let program = &PROGRAMS[at];
    match crate::road_normals::with_program(bytes, 0, |code| replace(code, program.old, program.new).map(|()| Vec::new())) {
        Ok(copy) => {
            CHANGED.fetch_or(1 << at, Ordering::Release);
            tracing::info!(program = program.hash, "VICTORY_RAIN_LAYER: a program of the drops is changed for the layer");
            Some(copy)
        }
        Err(why) => {
            tracing::warn!(program = program.hash, why, "VICTORY_RAIN_LAYER: NOT changed, its drops stay in the scene");
            None
        }
    }
}

/// Whether `hash` (16 digits, the title's) is a program of the drops that was
/// changed for the layer.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn changed(hash: &str) -> bool {
    PROGRAMS.iter().position(|p| p.hash == hash).is_some_and(|at| CHANGED.load(Ordering::Acquire) & 1 << at != 0)
}

/// A pipeline of `hash`'s into the layer is made ([`crate::pipeline::metal`]).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn drawn(hash: &str) {
    if let Some(at) = PROGRAMS.iter().position(|p| p.hash == hash) {
        DRAWN.fetch_or(1 << at, Ordering::Release);
    }
}

/// Whether both have one: one in the layer and the other in the scene would be
/// put together in the wrong order.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn both_drawn() -> bool {
    DRAWN.load(Ordering::Acquire) == (1 << PROGRAMS.len()) - 1
}

/// The word `old` of `code` made `new`, if it is there exactly once.
fn replace(code: &mut [u8], old: u32, new: u32) -> Result<(), &'static str> {
    let mut at = code.chunks_exact_mut(4).filter(|w| **w == old.to_le_bytes());
    let (Some(word), None) = (at.next(), at.next()) else {
        return Err("the instruction is not in the code exactly once");
    };
    word.copy_from_slice(&new.to_le_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The same move into the same register, from another source.
    #[test]
    fn the_move_takes_another_source_and_nothing_else() {
        const S_ENDPGM: u32 = 0xBF81_0000;
        let text = |word: u32| victory_shader::gfx10::decode(&bytes(&[word, S_ENDPGM])).unwrap()[0].text(false);
        let made: Vec<_> = PROGRAMS.iter().map(|p| (text(p.old), text(p.new))).collect();
        let want = [("v_mov_b32 v8, 1.0", "v_mov_b32 v8, v15"), ("v_mov_b32 v11, 1.0", "v_mov_b32 v11, v1")];
        assert_eq!(made, want.map(|(a, b)| (a.to_owned(), b.to_owned())));
    }

    #[test]
    fn a_word_changes_where_it_is_alone() {
        let mut code = bytes(&[1, 2, 3]);
        assert_eq!(replace(&mut code, 2, 9), Ok(()));
        assert_eq!(code, bytes(&[1, 9, 3]));
        for other in [bytes(&[1, 3]), bytes(&[2, 1, 2])] {
            let mut code = other.clone();
            assert!(replace(&mut code, 2, 9).is_err());
            assert_eq!(code, other);
        }
    }

    #[test]
    fn other_programs_are_left_alone() {
        let other = b"any other program";
        assert!(container(other, &blake3::hash(other)).is_none());
        assert!(!changed("0123456789abcdef"));
    }
}
