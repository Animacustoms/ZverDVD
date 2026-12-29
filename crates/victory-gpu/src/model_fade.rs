//! mac: `VICTORY_MODEL_FADE=1` (off by default, native Metal alone): the title's changes from one model to another drawn as
//! the console draws them.
//!
//! Where a model gives way to its nearer or further form the title draws both, each under a mask over a quad of pixels
//! (list method 0x470; `crate::mask_count` counts them): the two masks are each other's complement, so every pixel is
//! one model's. Without the switch the mask is ignored and both are drawn whole in one place. With it a draw under such
//! a mask runs a second form of its pipeline whose pixel program discards the pixels left out
//! (`victory_shader::emit::Options::quad_mask`); the mask is a number the draw's arguments carry, so a pipeline has one
//! such form, not one a mask. A pipeline without a pixel program gets one that only discards.
//!
//! The form is made at the first draw under a mask, by a thread of its own; until then, and where it is refused, the draw
//! is whole, as without the switch: too much is drawn, never too little. Too little could come of one thing alone: a
//! depth pass that is whole while the colour pass behind it leaves pixels out (the nearer model's depth would stand in
//! pixels only the other model colours). So while the form of a pipeline without colour targets is being made, and for a
//! few frames after, no draw is masked, and if one is refused the switch goes off for the run. Depth passes take their
//! masks up again [`COLOUR_LATER`] frames before the others: masked depth under whole colour leaves no hole.
//!
//! At the first draw of a depth-only pipeline under a mask, a list of that frame's colour may have been recorded before
//! it with its masks, on another thread. The masks of draws into colour are therefore asked again when their list is
//! submitted, when every list submitted before it or with it is recorded: held back by then, they become the full one
//! in the submission's copy of the arguments (`Stream::masked`).
//!
//! What stays: a pass that writes both depth and colour is not waited for: its draws that stay whole are counted apart
//! in the line.
//!
//! A mask that names samples inside a pixel, or no pixel at all, is not one of the title's fades: the draw is whole.

#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

const NAME: &str = "VICTORY_MODEL_FADE";

/// Frames without masks after a depth-only pipeline's form was made: those whose depth pass was recorded before it.
const SETTLE: u64 = 3;
/// Frames more for a draw into colour targets.
const COLOUR_LATER: u64 = 2;

/// Whether the switch is on, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(NAME) && crate::metal::on();
        if on {
            tracing::info!(
                "{NAME}=1: draws under a mask over a quad of pixels write the pixels it names alone (two models that change \
                 places are dithered into each other, as on the console)"
            );
        }
        on
    })
}

/// The pixels of a quad (bit `x + 2y`) that `mask` lets a draw write; 0 where the draw is whole: the full mask, one that
/// leaves out samples of a pixel (16 bits a pixel), and an empty one.
pub(crate) fn quad(mask: u64) -> u8 {
    let mut pixels = 0;
    for k in 0..4 {
        match (mask >> (16 * k)) as u16 {
            u16::MAX => pixels |= 1 << k,
            0 => {}
            _ => return 0,
        }
    }
    if pixels == 0xF { 0 } else { pixels }
}

/// What became of a draw under a mask.
#[derive(Clone, Copy)]
pub(crate) enum Draw {
    /// Its pixels alone.
    Masked = 0,
    /// Whole: its pipeline's form is not made yet.
    Unmade = 1,
    /// Whole: a depth-only pipeline's form is not made yet, or was just now.
    Held = 2,
    /// Whole: its pipeline has no such form.
    Refused = 3,
}

static DRAWS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// Calls that set a mask no fade has.
static UNKNOWN: AtomicU64 = AtomicU64::new(0);
/// Forms made, refused.
static MADE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Draws whole for want of a form that write both depth and colour.
static WHOLE_DEPTH: AtomicU64 = AtomicU64::new(0);
/// Bytes of pixel programs kept for a second translation.
static KEPT: AtomicU64 = AtomicU64::new(0);
/// Masks made the full one at a submission.
static LATE: AtomicU64 = AtomicU64::new(0);

/// What holds the masks back for the sake of depth passes.
struct Hold {
    /// Depth-only pipelines whose form is being made.
    waiting: AtomicU64,
    /// No mask before this frame.
    until: AtomicU64,
    /// One was refused.
    off: AtomicBool,
}

impl Hold {
    const fn new() -> Hold {
        Hold { waiting: AtomicU64::new(0), until: AtomicU64::new(0), off: AtomicBool::new(false) }
    }

    fn asked(&self) {
        self.waiting.fetch_add(1, Relaxed);
    }

    /// (The frames first, so that no draw finds neither.)
    fn made(&self, ok: bool, frame: u64) {
        if !ok {
            self.off.store(true, Relaxed);
        }
        self.until.fetch_max(frame + SETTLE, std::sync::atomic::Ordering::AcqRel);
        self.waiting.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }

    /// Whether a draw is whole in `frame`; `depth`: one into no colour target.
    fn holds(&self, frame: u64, depth: bool) -> bool {
        use std::sync::atomic::Ordering::Acquire;
        if self.off.load(Relaxed) || self.waiting.load(Acquire) != 0 {
            return true;
        }
        let until = self.until.load(Acquire);
        frame < if depth || until == 0 { until } else { until + COLOUR_LATER }
    }
}

static HOLD: Hold = Hold::new();

/// A mask was set that is not the full one: the pixels it names (0: the draws are whole).
pub(crate) fn asked(mask: u64) -> u8 {
    let pixels = quad(mask);
    if pixels == 0 && mask != u64::MAX {
        UNKNOWN.fetch_add(1, Relaxed);
    }
    pixels
}

/// `both`: the draw writes depth and colour.
pub(crate) fn drew(what: Draw, both: bool) {
    DRAWS[what as usize].fetch_add(1, Relaxed);
    if both && matches!(what, Draw::Unmade | Draw::Refused) {
        WHOLE_DEPTH.fetch_add(1, Relaxed);
    }
}

/// `masks` of a list were made the full one at its submission.
pub(crate) fn made_whole(masks: usize) {
    LATE.fetch_add(masks as u64, Relaxed);
}

/// A pixel program of `bytes` is kept for its second translation.
pub(crate) fn kept(bytes: usize) {
    KEPT.fetch_add(bytes as u64, Relaxed);
}

/// Whether draws are whole for now for the sake of depth passes; `depth`: of one into no colour target.
pub(crate) fn held(depth: bool) -> bool {
    HOLD.holds(crate::frame::current(), depth)
}

/// The form of a pipeline without colour targets is about to be made.
pub(crate) fn depth_asked() {
    HOLD.asked();
}

/// A form was made, or refused with `why`; `depth`: of a pipeline without colour targets ([`depth_asked`]).
pub(crate) fn made(shaders: &dyn std::fmt::Debug, why: Option<&str>, depth: bool, ms: u64) {
    MADE[usize::from(why.is_some())].fetch_add(1, Relaxed);
    match why {
        None => tracing::info!(?shaders, depth, ms, "{NAME}: a pipeline's form for draws under a mask made"),
        Some(why) => tracing::warn!(?shaders, depth, ms, why, "{NAME}: a pipeline has no form for draws under a mask; they are drawn whole"),
    }
    if depth {
        if why.is_some() {
            tracing::warn!("{NAME}: a depth pass cannot be masked: every draw is whole from here on, as without the switch");
        }
        HOLD.made(why.is_none(), crate::frame::current());
    }
}

/// The frame line's: what became of the draws under a mask since the last, a frame.
pub(crate) fn line(frames: f64) -> Option<String> {
    if !on() {
        return None;
    }
    let frames = frames.max(1.0);
    let [masked, unmade, held, refused] = [0, 1, 2, 3].map(|k: usize| DRAWS[k].swap(0, Relaxed) as f64 / frames);
    let both = WHOLE_DEPTH.swap(0, Relaxed) as f64 / frames;
    Some(format!(
        "model fade ({NAME}=1): draws under a mask of a quad's pixels {masked:.1} a frame, and drawn whole: {unmade:.1} with their pipeline's form \
         not made yet, {held:.1} for the sake of a depth pass, {refused:.1} without such a form ({both:.1} of the first and the last write depth and colour); forms made {} so far, refused {}; masks made whole at a \
         submission {} so far, not of a fade {}; pixel programs kept {:.1} MiB{}",
        MADE[0].load(Relaxed),
        MADE[1].load(Relaxed),
        LATE.load(Relaxed),
        UNKNOWN.load(Relaxed),
        KEPT.load(Relaxed) as f64 / (1u64 << 20) as f64,
        if HOLD.off.load(Relaxed) { "; OFF: a depth pass has no such form" } else { "" },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ten masks the title sets (28 December's warm-up run, `VICTORY_MASK_COUNT`): five pairs, and of each every
    /// pixel is one draw's.
    #[test]
    fn the_titles_masks_come_in_pairs_that_share_no_pixel_and_leave_none() {
        let masks = [
            0xffff_0000_0000_ffffu64, 0x0000_ffff_ffff_0000, 0xffff_0000_0000_0000, 0x0000_ffff_ffff_ffff, 0x0000_ffff_0000_0000,
            0xffff_0000_ffff_ffff, 0x0000_0000_ffff_0000, 0xffff_ffff_0000_ffff, 0x0000_0000_0000_ffff, 0xffff_ffff_ffff_0000,
        ];
        for pair in masks.chunks(2) {
            let [a, b] = [quad(pair[0]), quad(pair[1])];
            assert_eq!((a & b, a | b), (0, 0xF), "{:#018x} and {:#018x}", pair[0], pair[1]);
        }
        // Pixel i is bits 16 i to 16 i + 15.
        assert_eq!(quad(0xffff_0000_0000_ffff), 0b1001);
    }

    #[test]
    fn any_other_mask_leaves_the_draw_whole() {
        for mask in [u64::MAX, 0, 1, 0xffff_ffff_ffff_fffe, 0x00ff_ffff_0000_ffff, 0x5555_5555_5555_5555] {
            assert_eq!(quad(mask), 0, "{mask:#018x}");
        }
    }

    #[test]
    fn no_draw_is_masked_until_a_depth_passs_form_has_settled() {
        let hold = Hold::new();
        assert!(!hold.holds(0, true) && !hold.holds(0, false));
        hold.asked();
        hold.asked();
        assert!(hold.holds(10, true) && hold.holds(10, false));
        hold.made(true, 12);
        assert!(hold.holds(100, true), "the other one is still being made");
        hold.made(true, 14);
        let depth = 14 + SETTLE;
        assert!(hold.holds(depth - 1, true) && !hold.holds(depth, true));
        // In no frame is colour masked over depth that may be whole.
        assert!(hold.holds(depth + COLOUR_LATER - 1, false) && !hold.holds(depth + COLOUR_LATER, false));
        hold.asked();
        hold.made(false, 20);
        assert!(hold.holds(1000, true) && hold.holds(1000, false), "refused: off for the run");
    }
}
