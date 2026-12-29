//! Mac (`emit::Options::quad_mask`, `VICTORY_MODEL_FADE=1`): a pixel program that draws only some pixels of each 2x2
//! quad, those the host names (user data [`USER_QUAD_MASK`]), and discards the others before anything else it does.
//!
//! The title's draws under a mask over a quad of pixels (list method 0x470, `victory_gpu::mask_count`) are its dithered
//! level-of-detail fades: the nearer and the further model drawn under masks that are each other's complement. Metal
//! has no such state, so the programs of those draws have a second translation, this one. The mask is a number and
//! not part of the program: one variant serves them all.
//!
//! Pixel `x + 2y` of a quad is bit `x + 2y` of the mask, by the parity of the pixel's own place. A discarded lane stays
//! on as a helper, as on the console, where a quad runs whole if any of its pixels is covered.

use super::*;
use crate::emit::USER_QUAD_MASK;

/// Whether the pixel at `x`, `y` (`SV_Position`, floats) is left out by `mask`.
fn left_out(s: &mut Shader, b: usize, x: V, y: V, mask: V) -> V {
    let i32t = s.t.i32;
    let one = s.m.i32(1);
    let mut odd = |v: V| {
        let at = s.m.cast(b, Cast::FpToUi, v, i32t);
        s.m.bin(b, Bin::And, at, one)
    };
    let (column, row) = (odd(x), odd(y));
    let row = s.m.bin(b, Bin::Shl, row, one);
    let pixel = s.m.bin(b, Bin::Or, column, row);
    let bit = s.m.bin(b, Bin::LShr, mask, pixel);
    let bit = s.m.bin(b, Bin::And, bit, one);
    let zero = s.m.i32(0);
    s.m.cmp(b, pred::EQ, bit, zero)
}

/// The place of a pixel, as an input at signature row `row`.
fn position(row: u32) -> SigElement {
    SigElement {
        name: "SV_Position".into(),
        index: 0,
        kind: 3,
        comp: 9,
        interp: 4,
        row: Some(row),
        col: 0,
        cols: 4,
        usage: 0,
        half: false,
    }
}

impl Lower<'_> {
    /// Discards the pixels the host's mask leaves out, at the program's start.
    pub(super) fn fade_mask(&mut self) -> Result<(), Why> {
        if !self.x.mac.quad_mask || !self.s.pixel {
            return Ok(());
        }
        let id = match self.s.inputs.iter().position(|e| e.kind == 3) {
            Some(id) => id,
            None => {
                let row = self.s.inputs.iter().filter_map(|e| e.row).map(|r| r + 1).max().unwrap_or(0);
                if row >= 32 {
                    return Err("quad mask: no input row left for the position");
                }
                self.s.inputs.push(position(row));
                self.s.inputs.len() - 1
            }
        };
        let (Val::I32(x), Val::I32(y)) = (self.load_any_input(id, 0), self.load_any_input(id, 1)) else {
            return Err("quad mask: no position");
        };
        // Past the program's own dwords, the dispatch's thread counts and the frame time (`Lower::frame_seconds`).
        let free = self.x.native.layout.iter().map(|rp| u32::from(rp.user_data) + rp.sgprs).max().unwrap_or(0);
        let mask = self.user_at(UserData { index: free + 4, slot: 0, root: RootType::Other(USER_QUAD_MASK), dword: 0 });
        let (b, f32t) = (self.cur, self.s.t.f32);
        let (x, y) = (self.s.m.cast(b, Cast::Bitcast, x, f32t), self.s.m.cast(b, Cast::Bitcast, y, f32t));
        let kill = left_out(&mut self.s, b, x, y, mask);
        self.s.op(b, "discard", Attr::NoUnwind, self.s.t.void, 82, &[kill]);
        self.has_discard = true;
        Ok(())
    }

    /// The depth test and its write must come after that discard, so the program may not ask for them before it runs.
    /// One that also writes memory asks for a reason (a hidden pixel is not to write), and one that discards by itself
    /// writes the depth of the pixels it discards, which it would no longer do: neither has such a variant.
    pub(super) fn fade_mask_depth(&mut self) -> Result<(), Why> {
        if !self.x.mac.quad_mask || self.s.flags & flags::EARLY_DEPTH_STENCIL == 0 {
            return Ok(());
        }
        if self.uav_handle || !self.s.root_uavs.is_empty() || self.s.memory_dirty.is_some() {
            return Err("quad mask: an early depth test in a program that writes memory");
        }
        if self.own_discard {
            return Err("quad mask: an early depth test in a program that discards");
        }
        self.s.flags &= !flags::EARLY_DEPTH_STENCIL;
        Ok(())
    }
}

/// The pixel program of a pipeline that has none (depth and stencil alone) for draws under a mask: it discards and
/// writes nothing. Its user data is one dword, the mask.
pub(crate) fn program() -> Vec<u8> {
    let mut s = Shader::new(true);
    s.inputs.push(SigElement { usage: 0b11, ..position(0) });
    s.user_data = 1;
    let (b, f32t, i32t) = (s.entry, s.t.f32, s.t.i32);
    let undef = s.m.undef(i32t);
    let mut at = |col: u8| {
        let args = [s.m.i32(0), s.m.i32(0), s.m.i8(col), undef];
        s.op(b, "loadInput.f32", Attr::ReadNone, f32t, 4, &args)
    };
    let (x, y) = (at(0), at(1));
    let h = s.user_data_handle();
    let row = s.m.i32(0);
    let r = s.op(b, "cbufferLoadLegacy.i32", Attr::ReadOnly, s.t.cbuf_ret, 59, &[h, row]);
    let mask = s.m.extract(b, r, 0);
    let kill = left_out(&mut s, b, x, y, mask);
    s.op(b, "discard", Attr::NoUnwind, s.t.void, 82, &[kill]);
    s.m.terminate(b, Term::Ret);
    s.finish()
}
