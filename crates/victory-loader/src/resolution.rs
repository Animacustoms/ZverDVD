//! The title's output size and render scale (`VICTORY_OUTPUT`,
//! `VICTORY_RENDER_SCALE`, `VICTORY_RENDER_SIZE`, `VICTORY_UPSCALER`,
//! `VICTORY_UI_SIZE`; each off
//! without it): places in the title's code and data changed at load, each
//! compared first (byte for byte, or by the hash of all its bytes) and left alone, said so, if it differs
//! (another build of the title).
//!
//! What the title does (game_scarlett_master.exe 1.0.2.1, image offsets):
//!
//! - **Output size.** Its settings (`settings.xml` in its storage,
//!   `video/resolutionFullscreen`, 3840x2160 as a Series X wrote it; read
//!   into the live settings at +0x204/+0x208, the defaults' 1920x1080 at
//!   +0x5b37a20 overwritten) are applied by +0x22434a0: from +0x224352b it
//!   hands them to +0x2478130, the one writer of the screen size
//!   (+0xa9438cc/+0xa9438d0), and when the height changes calls +0xd8c3a0.
//!   The back buffers (+0x247ad10, by +0x501f4a0 and +0xcc2780) take that
//!   size through the copy +0x5eb24f0 makes (+0x75e6fe0). The display mode
//!   list it matches against is its own (+0x5a38910: 1280x720, 1664x936,
//!   1920x1080, 2560x1440, 3840x2160 at 60 Hz, table +0x615c0c0), not the
//!   DXGI output's, which is why a mode given for the output changes nothing.
//!   Here that block becomes: write the size asked for into the settings
//!   (+0x204/+0x208), then the title's own else-path (screen size set,
//!   +0xd8c3a0 if the height changed). Everything that reads the settings
//!   after it (the device parameters +0x1e0fb30, the render size +0x7b4e10)
//!   sees the same size. The back buffers' pool (64 MB on Series X) is
//!   checked to be used up but for 2 MB (+0x247af25, an `int3`); for another
//!   size that check is jumped over.
//! - **Render scale.** The upscaler the title picks (+0x7e93f0: 6, its own,
//!   except on Series S with a flag, 7, AMD FidelityFX) gives the render
//!   size from the output size (+0x7e92f0 → the upscaler's +0x50 method):
//!   its own (+0x7e9440) multiplies by a scale at +0x90 of it, set to 2/3 at
//!   +0x28f1e78 (so 2560x1440 for 4K, 1280x720 for 1080p);
//!   `VICTORY_RENDER_SCALE` replaces that constant (Series X; run res-4 at
//!   1.0). Right after it (+0x28f1e87) the largest render size (+0x94, what
//!   the render targets are made for) is max(2/3, scale); with the switch
//!   that `vmaxss` becomes a `vmovss`, so it is the scale asked for (by
//!   shortside, halfwave50 issue #1, cell frame 273 to 254 ms at 0.5 on
//!   4K). The render size method (+0x7e9440, vtable +0x6300c40 slot 0x50)
//!   clamps the scale to 0.2..1.0 (`vminss` with the 1.0 at +0x5fc6ed8);
//!   the largest render size method (+0x7e9380, slot 0x58) reads +0x94
//!   unclamped. Both are called once, from +0x1de4105, with the output
//!   size; nothing there caps the render size at the output. A scale above
//!   1.0 (a render size larger than the output, `VICTORY_RENDER_SIZE`)
//!   turns that `vminss` into a `vmovaps` too, so both sizes are the scale
//!   asked for. FidelityFX's (+0x28ef680, Series S) multiplies by 1.0 on Series X,
//!   2/3 on Series S. The fork also changes that one (`VICTORY_FFX_SCALE`),
//!   but it is left out here: at 0.5 on Series S FidelityFX's jitter phase
//!   count came back 0 and the title divided by it (+0x28f03e8).
//!   mac: `VICTORY_FFX_SCALE` is back (off by default), see
//!   [`FFX_SCALE_LOAD`]: the Metal upscaler goes by this path.
//! - **Upscaler.** `VICTORY_UPSCALER=<kind>` makes the picker return
//!   `kind` (pull request #53): 6 the title's own, 7 FidelityFX.
//! - **Interface size.** With `VICTORY_OUTPUT` alone the interface (button
//!   prompts, subtitles, HUD) is laid out for 3840x2160 and drawn into the
//!   smaller output from its top left corner: at 1920x1080 every box is
//!   twice as large and twice as far from the corner (runs 2026-11-27
//!   03:23:57 against 03:28:13). The screen size the output patch sets is
//!   not where the 3840x2160 comes from: by DexNom (`native_1440p.rs`, which
//!   writes 2560x1440 there) the interface surface follows the largest
//!   entry of the title's own display mode list (+0x615c100, 3840x2160 at
//!   60 Hz, read only by the list's builder +0x5a38910), the console's
//!   display. A second size pair next to the screen size (+0xa9438ec, the
//!   interface surfaces of +0x5eb2590 and the settings menu's preview at
//!   +0x58048d4 read it) has no direct writer; DexNom finds it stays at
//!   3840x2160. `VICTORY_UI_SIZE=<w>x<h>` writes that mode entry. Not yet
//!   traced: which reader of the list sizes the interface (a game run
//!   decides).
// Ported from avatarmanz/VIctory-7900XTX (crates/victory-loader/src/resolution.rs,
// commit e151e71 and its follow-up for the back buffer pool check), GPL-3.0-or-later.

use crate::title_code::Code;

/// What became of a site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patched {
    Done,
    /// Its bytes are not the ones expected: left alone.
    Differs,
    Failed(&'static str),
}

/// Sizes the title has a display mode for (its own list, +0x615c0c0).
pub const MODES: [(u32, u32); 5] = [
    (1280, 720),
    (1664, 936),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

/// `VICTORY_OUTPUT=<w>x<h>`: one of [`MODES`]. `None` if unset or not one
/// (said why).
pub fn asked_output() -> Option<(u32, u32)> {
    let spec = std::env::var("VICTORY_OUTPUT").ok()?;
    let size = parse_output(&spec);
    if size.is_none() {
        eprintln!(
            "VIctory: VICTORY_OUTPUT={spec}: expected one of the title's modes: 1920x1080, 2560x1440, 1280x720, 1664x936, 3840x2160"
        );
    }
    size
}

/// `VICTORY_UI_SIZE=<w>x<h>`: one of [`MODES`], the size the title's
/// largest display mode is given ([`DISPLAY_MODE`]). `None` if unset or not
/// one (said why).
pub fn asked_ui_size() -> Option<(u32, u32)> {
    let spec = std::env::var("VICTORY_UI_SIZE").ok()?;
    let size = parse_output(&spec);
    if size.is_none() {
        eprintln!(
            "VIctory: VICTORY_UI_SIZE={spec}: expected one of the title's modes: 1920x1080, 2560x1440, 1280x720, 1664x936, 3840x2160"
        );
    }
    size
}

pub fn parse_output(spec: &str) -> Option<(u32, u32)> {
    let (w, h) = spec.trim().split_once(['x', 'X'])?;
    let size = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    MODES.contains(&size).then_some(size)
}

/// The largest render size a scale may give: the largest one tested
/// (3840x2160, run res-4 at scale 1.0 on a 4K output).
pub const MAX_RENDER: (u32, u32) = (3840, 2160);

/// The output size the title has when `VICTORY_OUTPUT` is not set: its
/// settings' 3840x2160 (as a Series X wrote them).
pub const SETTINGS_OUTPUT: (u32, u32) = (3840, 2160);

/// The render size the title's own upscaler gives for `output` at `scale`
/// (+0x7e9440 without its clamp: the output times the scale in `f32`,
/// truncated).
pub fn render_size(output: (u32, u32), scale: f32) -> (u32, u32) {
    (
        (output.0 as f32 * scale) as u32,
        (output.1 as f32 * scale) as u32,
    )
}

/// The render scale asked for: `VICTORY_RENDER_SIZE=<w>x<h>` (it needs
/// `VICTORY_OUTPUT`, and wins over the scale if both are set) or
/// `VICTORY_RENDER_SCALE=<s>`, with the output size it is for. `None` if
/// neither is set or the one set is refused (said why).
pub fn asked_render_scale(output: Option<(u32, u32)>) -> Option<f32> {
    let size = std::env::var("VICTORY_RENDER_SIZE").ok();
    let scale = std::env::var("VICTORY_RENDER_SCALE").ok();
    match (size, scale) {
        (Some(spec), other) => {
            if other.is_some() {
                eprintln!(
                    "VIctory: VICTORY_RENDER_SIZE and VICTORY_RENDER_SCALE both set: VICTORY_RENDER_SIZE={spec} is used"
                );
            }
            let Some(output) = output else {
                eprintln!(
                    "VIctory: VICTORY_RENDER_SIZE={spec}: needs VICTORY_OUTPUT (the scale is the render size over the output)"
                );
                return None;
            };
            let s = parse_render_size(&spec, output);
            if s.is_none() {
                eprintln!(
                    "VIctory: VICTORY_RENDER_SIZE={spec}: expected <w>x<h> of the output's shape ({}x{}) at 0.5 to 2.0 of it, at most {}x{}",
                    output.0, output.1, MAX_RENDER.0, MAX_RENDER.1
                );
            }
            s
        }
        (None, Some(spec)) => {
            let output = output.unwrap_or(SETTINGS_OUTPUT);
            let s = parse_render_scale(&spec).filter(|&s| fits(output, s));
            if s.is_none() {
                eprintln!(
                    "VIctory: VICTORY_RENDER_SCALE={spec}: expected 0.5 to 2.0, a render size of at most {}x{} for the output {}x{}",
                    MAX_RENDER.0, MAX_RENDER.1, output.0, output.1
                );
            }
            s
        }
        (None, None) => None,
    }
}

/// A render size no larger than [`MAX_RENDER`].
fn fits(output: (u32, u32), scale: f32) -> bool {
    let (w, h) = render_size(output, scale);
    w <= MAX_RENDER.0 && h <= MAX_RENDER.1
}

/// 0.5 to 2.0 (0.5: half the output's width and height; above 1.0 a
/// render size larger than the output). The title's own clamp is 0.2 to
/// 1.0; above 1.0 [`OWN_SCALE_CLAMP`] is lifted with it.
pub fn parse_render_scale(spec: &str) -> Option<f32> {
    spec.trim()
        .parse::<f32>()
        .ok()
        .filter(|s| (0.5..=2.0).contains(s))
}

/// `<w>x<h>` for `output`: the scale whose [`render_size`] is exactly that
/// (the title has one scale for both sides, so the size must have the
/// output's shape), 0.5 to 2.0, within [`MAX_RENDER`].
pub fn parse_render_size(spec: &str, output: (u32, u32)) -> Option<f32> {
    let (w, h) = spec.trim().split_once(['x', 'X'])?;
    let size: (u32, u32) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    let first = size.0 as f32 / output.0 as f32;
    // Truncation can land one short; the next float up then reaches it.
    [first, first.next_up()]
        .into_iter()
        .find(|&s| render_size(output, s) == size)
        .filter(|&s| (0.5..=2.0).contains(&s) && fits(output, s))
}

/// `VICTORY_UPSCALER=<kind>`: 6 (the title's own) or 7 (FidelityFX).
pub fn asked_upscaler() -> Option<u32> {
    let spec = std::env::var("VICTORY_UPSCALER").ok()?;
    let kind = spec
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|k| matches!(k, 6 | 7));
    if kind.is_none() {
        eprintln!(
            "VIctory: VICTORY_UPSCALER={spec}: expected 6 (the title's own) or 7 (FidelityFX)"
        );
    }
    kind
}

/// A place to change: its offset in the image and the bytes there
/// (compared first; the replacement is at most as long).
pub struct Site {
    pub at: usize,
    pub what: &'static str,
    pub bytes: &'static [u8],
}

/// A place to change that is longer than an instruction or two: the title's
/// code there is known by its hash.
pub struct Block {
    pub what: &'static str,
    pub code: Code,
}

/// A place to change, of either kind.
pub trait Place {
    fn at(&self) -> usize;
    fn what(&self) -> &'static str;
    /// How many bytes are compared; the replacement is at most as long.
    fn len(&self) -> usize;
    /// Whether these `len` bytes are the title's.
    fn is(&self, found: &[u8]) -> bool;
}

impl Place for Site {
    fn at(&self) -> usize {
        self.at
    }
    fn what(&self) -> &'static str {
        self.what
    }
    fn len(&self) -> usize {
        self.bytes.len()
    }
    fn is(&self, found: &[u8]) -> bool {
        found == self.bytes
    }
}

impl Place for Block {
    fn at(&self) -> usize {
        self.code.at
    }
    fn what(&self) -> &'static str {
        self.what
    }
    fn len(&self) -> usize {
        self.code.len
    }
    fn is(&self, found: &[u8]) -> bool {
        self.code.is(found)
    }
}

/// The screen size setter, its screen height, and what +0x22434a0 calls when
/// the height changed.
pub const SET_SCREEN_SIZE: usize = 0x2478130;
pub const SCREEN_HEIGHT: usize = 0xa9438d0;
pub const HEIGHT_CHANGED: usize = 0xd8c3a0;

/// +0x22434a0 from +0x224352b to +0x2243568: the settings' size handed to
/// the screen size, and what is to be done when the height changed.
pub const OUTPUT: Block = Block {
    what: "settings' output size applied",
    code: Code { at: 0x224352b, len: 61, hash: "f25c4444265c7e41" },
};

/// +0x247ad10, after the back buffers are made in their pool (64 MB on
/// Series X, 82 MB on Series S, from +0x247ad45): `int3` unless less than
/// 2 MB of the pool is left over. Sized for 3840x2160; at 1920x1080 49 MB
/// are left (run res-1 stopped here). With another output size the check
/// becomes a jump over the `int3`; the pool stays as large.
pub const POOL_CHECK: Site = Site {
    at: 0x247af25,
    what: "back buffer pool's left-over check",
    bytes: &[0x48, 0x3d, 0xff, 0xff, 0x1f, 0x00, 0x76, 0x01, 0xcc], // cmp rax, 1FFFFFh ; jbe +1 ; int3
};

/// What goes at [`POOL_CHECK`]: `jmp +1` in place of `jbe +1`.
pub fn pool_check_code() -> Vec<u8> {
    let mut c = POOL_CHECK.bytes[..8].to_vec();
    c[6] = 0xeb;
    c
}

/// The title's own upscaler, its method +0x28f1e70: `mov dword [rcx+90h],
/// 2/3` (the scale +0x7e9440 renders at).
pub const OWN_SCALE: Site = Site {
    at: 0x28f1e78,
    what: "the title's own upscaler's render scale",
    bytes: &[0xc7, 0x81, 0x90, 0x00, 0x00, 0x00, 0xab, 0xaa, 0x2a, 0x3f],
};

/// Right after [`OWN_SCALE`] in the same method: `vmaxss xmm0, xmm0,
/// [rsi+90h]`, the largest render size (+0x94, what the render targets are
/// made for) as max(2/3, the scale). By shortside (halfwave50 issue #1);
/// these bytes are the instruction's encoding as they gave it, not checked
/// against the title here (the load-time compare does that).
pub const OWN_SCALE_MAX: Site = Site {
    at: 0x28f1e87,
    what: "the title's own upscaler's largest render size",
    bytes: &[0xc5, 0xfa, 0x5f, 0x86, 0x90, 0x00, 0x00, 0x00], // vmaxss xmm0, xmm0, [rsi+90h]
};

/// What goes at [`OWN_SCALE_MAX`]: `vmovss xmm0, [rsi+90h]`, the scale
/// alone (the same operands, the opcode 0x10 for 0x5f).
pub fn own_scale_max_code() -> Vec<u8> {
    let mut c = OWN_SCALE_MAX.bytes.to_vec();
    c[2] = 0x10;
    c
}

/// The title's own upscaler's render size method, +0x7e9440: `vminss
/// xmm1, xmm1, xmm0`, the scale clamped to at most 1.0 (xmm1 holds the 1.0
/// of +0x5fc6ed8, a constant other code reads too, so the instruction is
/// changed, not the constant).
pub const OWN_SCALE_CLAMP: Site = Site {
    at: 0x7e9459,
    what: "the title's own upscaler's render scale clamp to 1.0",
    bytes: &[0xc5, 0xf2, 0x5d, 0xc8], // vminss xmm1, xmm1, xmm0
};

/// What goes at [`OWN_SCALE_CLAMP`]: `vmovaps xmm1, xmm0`, the scale
/// unclamped (its lower clamp, 0.2, stays).
pub fn own_scale_clamp_code() -> Vec<u8> {
    vec![0xc5, 0xf8, 0x28, 0xc8]
}

/// The upscaler's `divl 0x10c(%rdi)` (a round-robin distributor's divisor),
/// +0x28f03e8. When the resolution patch shrinks the output the divisor can
/// be zero, which traps (0xc0000094); the patch redirects it to a trampoline
/// that clamps the divisor to 1.
pub const DIV_ZERO: Site = Site {
    at: 0x28f03e8,
    what: "the upscaler's divide by the bucket count",
    bytes: &[0xf7, 0xb7, 0x0c, 0x01, 0x00, 0x00],
};

/// Padding at the end of `.text` that holds the divide-clamp trampoline.
pub const DIV_TRAMP: Site = Site {
    at: 0x5f40966,
    what: "padding for the divide-clamp trampoline",
    bytes: &[0xcc; 16],
};

/// The upscaler picker, +0x7e93f0, to its first `ret`.
pub const PICKER: Block = Block {
    what: "upscaler picker",
    code: Code { at: 0x7e93f0, len: 62, hash: "d83fdff002c321de" },
};

/// The last entry of the title's display mode list (+0x615c0c0, five of
/// 16 bytes: width, height, refresh rate as a fraction), 3840x2160 at 60/1.
/// Data, not code; only the list's builder +0x5a38910 reads it.
pub const DISPLAY_MODE: Block = Block {
    what: "the title's largest display mode (its interface size)",
    code: Code { at: 0x615c100, len: 16, hash: "abfb5438d8153b6a" },
};

/// What goes at [`DISPLAY_MODE`] for `width` x `height` (at 60/1, as
/// it is).
pub fn display_mode_code(width: u32, height: u32) -> Vec<u8> {
    let mut c = Vec::with_capacity(DISPLAY_MODE.code.len);
    c.extend(width.to_le_bytes());
    c.extend(height.to_le_bytes());
    c.extend(60u32.to_le_bytes());
    c.extend(1u32.to_le_bytes());
    c
}

/// `rel32` from the end of an instruction at image offset `next` to `to`.
fn rel(to: usize, next: usize) -> [u8; 4] {
    ((to as i64 - next as i64) as i32).to_le_bytes()
}

/// What goes at [`OUTPUT`] for `width` x `height` (the same length).
pub fn output_code(width: u32, height: u32) -> Vec<u8> {
    let (at, end) = (OUTPUT.code.at, OUTPUT.code.len);
    let mut c = Vec::with_capacity(end);
    c.push(0xb8); // mov eax, width
    c.extend(width.to_le_bytes());
    c.extend([0x89, 0x86, 0x04, 0x02, 0x00, 0x00]); // mov [rsi+204h], eax
    c.push(0xbf); // mov edi, height
    c.extend(height.to_le_bytes());
    c.extend([0x89, 0xbe, 0x08, 0x02, 0x00, 0x00]); // mov [rsi+208h], edi
    c.extend([0x8b, 0x2d]); // mov ebp, [screen height]
    c.extend(rel(SCREEN_HEIGHT, at + c.len() + 4));
    c.extend([0x89, 0xc1, 0x89, 0xfa]); // mov ecx, eax ; mov edx, edi
    c.push(0xe8); // call the setter
    c.extend(rel(SET_SCREEN_SIZE, at + c.len() + 4));
    c.extend([0x39, 0xfd, 0x74, (end - (c.len() + 4)) as u8]); // cmp ebp, edi ; je end
    c.extend([0xb1, 0x01, 0xe8]); // mov cl, 1 ; call
    c.extend(rel(HEIGHT_CHANGED, at + c.len() + 4));
    c.extend([0xeb, (end - (c.len() + 2)) as u8]); // jmp end
    c.resize(end, 0xcc);
    c
}

/// What goes at [`OWN_SCALE`] for `scale`.
pub fn own_scale_code(scale: f32) -> Vec<u8> {
    let mut c = OWN_SCALE.bytes[..6].to_vec();
    c.extend(scale.to_le_bytes());
    c
}

/// The trampoline written at [`DIV_TRAMP`]: divides `edx:eax` by the
/// divisor in `[rdi+0x10c]`, clamped to 1 when it is zero (the quotient in
/// `eax` is discarded by the caller; only the remainder in `edx` matters).
pub fn div_trampoline_code() -> Vec<u8> {
    vec![
        0x8b, 0x8f, 0x0c, 0x01, 0x00, 0x00, // mov ecx, [rdi+0x10c]
        0x85, 0xc9, // test ecx, ecx
        0x75, 0x02, // jnz +2
        0xb1, 0x01, // mov cl, 1
        0xf7, 0xf1, // div ecx
        0xc3, // ret
    ]
}

/// What goes at [`DIV_ZERO`]: a 5-byte `call` to the trampoline and a NOP.
pub fn div_call_code() -> Vec<u8> {
    let mut c = vec![0xe8];
    c.extend(rel(DIV_TRAMP.at, DIV_ZERO.at + 5));
    c.push(0x90);
    c
}

/// `mov eax, kind ; ret`.
pub fn picker_code(kind: u32) -> Vec<u8> {
    let mut c = vec![0xb8];
    c.extend(kind.to_le_bytes());
    c.push(0xc3);
    c
}

/// mac: FidelityFX's render size method (+0x28ef680, slot 0x50 of its
/// vtable at +0x6300b50): `vmovss xmm0, [+0x615d95c]`, the 2/3 it multiplies
/// the output by when +0x75140 returns true (the 1.0 of +0x5fc6ed8
/// otherwise). With `VICTORY_METAL_UPSCALER=metalfx` the title takes this
/// path: its context says `max_render=1280x720` for a 1920x1080 output
/// (runs n2 14.12), and `VICTORY_RENDER_SCALE` does not reach it. The 2/3
/// at +0x615d95c is read by many other places, so the load is pointed at a
/// scale of its own ([`FFX_SCALE_VALUE`]) instead of changing it.
pub const FFX_SCALE_LOAD: Site = Site {
    at: 0x28ef6b2,
    what: "FidelityFX's render scale load",
    bytes: &[0xc5, 0xfa, 0x10, 0x05, 0xa2, 0xe2, 0x86, 0x03], // vmovss xmm0, [rip+0x386e2a2]
};

/// mac: the `.text` padding after the divide-clamp trampoline
/// ([`DIV_TRAMP`]), where the scale [`FFX_SCALE_LOAD`] reads goes.
pub const FFX_SCALE_VALUE: Site = Site {
    at: 0x5f40980,
    what: "FidelityFX's render scale",
    bytes: &[0xcc; 4],
};

/// What goes at [`FFX_SCALE_LOAD`]: the same `vmovss`, reading
/// [`FFX_SCALE_VALUE`].
pub fn ffx_scale_load_code() -> Vec<u8> {
    let mut c = FFX_SCALE_LOAD.bytes[..4].to_vec();
    c.extend(rel(
        FFX_SCALE_VALUE.at,
        FFX_SCALE_LOAD.at + FFX_SCALE_LOAD.bytes.len(),
    ));
    c
}

/// mac: the other half of the same choice, 10 bytes before
/// [`FFX_SCALE_LOAD`]: `vmovss xmm0, [+0x5fc6ed8]`, the 1.0 a Series X
/// multiplies the output by, so that it renders at the output's whole size
/// and `VICTORY_FFX_SCALE` did not reach it. The bytes are those of WinMac's
/// `ffx_scale` site (1e076848, `crates/winmac-loader/src/upscaler.rs`,
/// GPL-3.0-or-later: 22 bytes from +0x28ef6a4, the test, both loads and the
/// jump between them); its second load is [`FFX_SCALE_LOAD`].
pub const FFX_SCALE_LOAD_X: Site = Site {
    at: 0x28ef6a8,
    what: "FidelityFX's render scale load on Series X",
    bytes: &[0xc5, 0xfa, 0x10, 0x05, 0x28, 0x78, 0x6d, 0x03], // vmovss xmm0, [rip+0x36d7828]
};

/// What goes at [`FFX_SCALE_LOAD_X`]: as [`ffx_scale_load_code`].
pub fn ffx_scale_load_x_code() -> Vec<u8> {
    let mut c = FFX_SCALE_LOAD_X.bytes[..4].to_vec();
    c.extend(rel(FFX_SCALE_VALUE.at, FFX_SCALE_LOAD_X.at + FFX_SCALE_LOAD_X.bytes.len()));
    c
}

/// mac: the output size the title's memory for render targets has to be
/// looked after for ([`for_4k`]).
pub const OUTPUT_4K: (u32, u32) = (3840, 2160);

/// mac: the largest FidelityFX render size for [`OUTPUT_4K`]: what the
/// title's Series X memory is sized for (WinMac's `MAX_SERIES_X_FFX_RENDER`).
pub const MOST_RENDER_4K: (u32, u32) = (2560, 1440);

/// mac: whether the places a 3840x2160 output needs are written: with
/// `VICTORY_OUTPUT=3840x2160`, unless `VICTORY_OUTPUT_4K=0`. Without them the
/// title stops at its start with an `int3` at +0x2219650, on either console
/// (issue #20): its heap for render targets is full. A Series X rendered the
/// whole 3840x2160 ([`FFX_SCALE_LOAD_X`]) in a heap made for 2/3 of it; a
/// Series S has a heap made for a 1920x1080 output. With them a Series X
/// renders at most [`MOST_RENDER_4K`] in the memory it has, and a Series S as
/// much in the memory a Series X has.
pub fn for_4k(output: Option<(u32, u32)>, switch: Option<&str>) -> bool {
    output == Some(OUTPUT_4K) && switch.is_none_or(|v| v.trim() != "0")
}

/// mac: FidelityFX's render scale at a 3840x2160 output: the one asked for,
/// else the title's 2/3, at most the one for [`MOST_RENDER_4K`].
pub fn ffx_scale_4k(asked: Option<f32>) -> f32 {
    let most = MOST_RENDER_4K.0 as f32 / OUTPUT_4K.0 as f32;
    asked.map_or(most, |s| s.min(most))
}

/// mac: a row of the title's heap sizes by console (+0x6186250, 0x50 bytes
/// each, Series S first): the third size, eight bytes, is its heap for render
/// targets. WinMac (1e076848, `crates/winmac-ultrawide/src/patches.rs`) gives
/// the place and the sizes in MB, not the bytes, so what is there is held
/// against a range no other number would be in by chance.
pub struct HeapSize {
    pub at: usize,
    pub what: &'static str,
    /// The least and the most it may be, in units of 1,000,000 bytes.
    pub mb: (u64, u64),
}

impl HeapSize {
    /// The size in `found`, if it is one this row may have.
    pub fn read(&self, found: &[u8]) -> Option<u64> {
        let size = u64::from_le_bytes(found.try_into().ok()?);
        (size % 0x1_0000 == 0 && (self.mb.0 * 1_000_000..=self.mb.1 * 1_000_000).contains(&size)).then_some(size)
    }
}

impl Place for HeapSize {
    fn at(&self) -> usize {
        self.at
    }
    fn what(&self) -> &'static str {
        self.what
    }
    fn len(&self) -> usize {
        8
    }
    fn is(&self, found: &[u8]) -> bool {
        self.read(found).is_some()
    }
}

/// mac: "1277 MB" by WinMac, of either kind of MB.
pub const TARGET_HEAP_S: HeapSize =
    HeapSize { at: 0x6186268, what: "Series S's heap for render targets", mb: (1_276, 1_341) };
/// mac: "2199 MB" by WinMac, of either kind of MB.
pub const TARGET_HEAP_X: HeapSize =
    HeapSize { at: 0x61862b8, what: "Series X's heap for render targets", mb: (2_198, 2_308) };

/// mac: Series S's pages for the render targets that share memory: `mov eax,
/// 1290h` (297 MiB, the allocation of 4752 pages in our logs). A Series X
/// has 2C60h (710 MiB), which by WinMac fits the array the title keeps them
/// in; `VICTORY_METAL_ALIAS_LAZY` knows the pool by either number.
pub const TARGET_PAGES_S: Site = Site {
    at: 0x1d488ac,
    what: "Series S's pages for render targets",
    bytes: &[0xb8, 0x90, 0x12, 0x00, 0x00],
};

/// What goes at [`TARGET_PAGES_S`]: `mov eax, 2C60h`.
pub fn target_pages_code() -> Vec<u8> {
    vec![0xb8, 0x60, 0x2c, 0x00, 0x00]
}

/// mac: the back buffers' pool by console: `mov eax, 5200000h` (Series S, 82
/// MiB: two of the output and two of the interface's 3840x2160), `mov ecx,
/// 4000000h` (Series X, 64 MiB: two 3840x2160).
pub const BACK_BUFFER_POOLS: Site = Site {
    at: 0x247ad45,
    what: "the back buffers' pools",
    bytes: &[0xb8, 0x00, 0x00, 0x20, 0x05, 0xb9, 0x00, 0x00, 0x00, 0x04],
};

/// What goes at [`BACK_BUFFER_POOLS`]: Series S's as large as the output's
/// two and the interface's two take at 3840x2160, by WinMac's rule (12 bytes a
/// pixel for the padding, 2 MiB over, whole 64 KiB); Series X's as it is.
pub fn back_buffer_pools_code() -> Vec<u8> {
    let pixels = 2 * OUTPUT_4K.0 * OUTPUT_4K.1;
    let pool = (pixels * 12 + 0x20_0000).next_multiple_of(0x1_0000);
    let mut c = vec![0xb8];
    c.extend(pool.to_le_bytes());
    c.extend(&BACK_BUFFER_POOLS.bytes[5..]);
    c
}

/// mac: what a Series S needs for a 3840x2160 output, written together: the
/// heap for render targets at `series_x` bytes (a Series X's, read from the
/// image), its pages for them, the back buffers' pool and the check that
/// little of that is left over.
pub fn series_s_4k(series_x: u64) -> Vec<(&'static dyn Place, Vec<u8>)> {
    vec![
        (&TARGET_HEAP_S, series_x.to_le_bytes().to_vec()),
        (&TARGET_PAGES_S, target_pages_code()),
        (&BACK_BUFFER_POOLS, back_buffer_pools_code()),
        (&POOL_CHECK, pool_check_code()),
    ]
}

/// mac: `VICTORY_FFX_SCALE=<s>`, FidelityFX's render scale in place of its
/// 2/3, 0.5 to 1.0 (off by default). The fork's switch of the same name was
/// left out of the port for Series S at 0.5 (a jitter phase count of 0, the
/// title dividing by it at +0x28f03e8); here that divisor is clamped
/// ([`DIV_ZERO`]) and, with the Metal upscaler, the phase count is answered
/// by `victory_hle::modules::fidelityfx` (8 times the area ratio, at least 8;
/// its "first jitter phase count asked" line).
///
/// `VICTORY_FFX_SCALE=<w>x<h>`: the render size itself, for the output
/// asked (`VICTORY_OUTPUT`, else the settings' size), as
/// `VICTORY_RENDER_SIZE` gives the title's own upscaler its size (and as
/// WinMac's `WINMAC_RENDER_SIZE`): the scale is found that the title's
/// multiply and truncation in `f32` turn into exactly that size. Typed as a
/// number it is easy to miss by one: for 1280x720 of a 1664x936 output,
/// 0.7692 and 0.76923 give 1279x719.
pub fn asked_ffx_scale(output: Option<(u32, u32)>) -> Option<f32> {
    let spec = std::env::var("VICTORY_FFX_SCALE").ok()?;
    let output = output.unwrap_or(SETTINGS_OUTPUT);
    let s = parse_ffx_scale(&spec, output);
    if s.is_none() {
        eprintln!(
            "VIctory: VICTORY_FFX_SCALE={spec}: expected 0.5 to 1.0, or <w>x<h> of the output's shape ({}x{}) at 0.5 to 1.0 of it",
            output.0, output.1
        );
    }
    s
}

/// 0.5 to 1.0, or `<w>x<h>` for `output`: the scale whose [`render_size`]
/// is exactly that ([`parse_render_size`]), within the same bounds.
pub fn parse_ffx_scale(spec: &str, output: (u32, u32)) -> Option<f32> {
    let spec = spec.trim();
    let s = if spec.contains(['x', 'X']) { parse_render_size(spec, output) } else { spec.parse::<f32>().ok() };
    s.filter(|s| (0.5..=1.0).contains(s))
}

/// Compares `site`'s bytes in the image of `size` bytes at `base`.
///
/// # Safety
/// The image is mapped.
pub unsafe fn matches(base: usize, size: usize, site: &dyn Place) -> Patched {
    if site.at().checked_add(site.len()).is_none_or(|end| end > size) {
        return Patched::Failed("outside the image");
    }
    // SAFETY: inside the mapped image (checked above).
    let there = unsafe { std::slice::from_raw_parts((base + site.at()) as *const u8, site.len()) };
    if site.is(there) {
        Patched::Done
    } else {
        Patched::Differs
    }
}

/// Writes `code` over `site` if its bytes are the expected ones.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
#[cfg(windows)]
pub unsafe fn write(base: usize, size: usize, site: &dyn Place, code: &[u8]) -> Patched {
    // SAFETY: the caller's promise.
    unsafe { write_together(base, size, &[(site, code)]) }
}

/// Writes each code over its site, all of them or none: every site's bytes
/// are compared and every range made writable before any is copied, so a
/// mismatch or a refusal at one site leaves the others as they were too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
#[cfg(windows)]
pub unsafe fn write_together(base: usize, size: usize, parts: &[(&dyn Place, &[u8])]) -> Patched {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    for &(site, code) in parts {
        if code.len() > site.len() {
            return Patched::Failed("replacement longer than the bytes compared");
        }
        // SAFETY: the caller's promise.
        let found = unsafe { matches(base, size, site) };
        if found != Patched::Done {
            return found;
        }
    }
    // (address, length, protection before)
    let mut opened: Vec<(usize, usize, u32)> = Vec::with_capacity(parts.len());
    // SAFETY: inside the image (checked); made writable for this and put
    // back, the last opened first (two sites may share a page); nothing
    // runs it yet.
    unsafe {
        for (site, code) in parts {
            let at = base + site.at();
            let mut old = 0;
            if VirtualProtect(at as *const _, code.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                for &(at, len, old) in opened.iter().rev() {
                    let mut was = 0;
                    VirtualProtect(at as *const _, len, old, &mut was);
                }
                return Patched::Failed("Windows would not make it writable");
            }
            opened.push((at, code.len(), old));
        }
        for (site, code) in parts {
            std::ptr::copy_nonoverlapping(code.as_ptr(), (base + site.at()) as *mut u8, code.len());
        }
        for &(at, len, old) in opened.iter().rev() {
            let mut was = 0;
            VirtualProtect(at as *const _, len, old, &mut was);
            FlushInstructionCache(GetCurrentProcess(), at as *const _, len);
        }
    }
    Patched::Done
}

/// Sites written together, each with its replacement.
#[cfg(windows)]
type Group = Vec<(&'static dyn Place, Vec<u8>)>;

/// Applies what the switches ask for; a line each in the log and on
/// standard output.
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and no thread runs its
/// code yet.
///
/// `series_s`: the console the title is told it runs on is a Series S.
#[cfg(windows)]
pub unsafe fn apply_asked(base: usize, size: usize, series_s: bool) {
    // Sites that only make sense together go in one group, written all or
    // none: a smaller output with the pool check left in stops the title,
    // and the check gone without a smaller output is pointless.
    let mut asked: Vec<(Group, String)> = Vec::new();
    let output = asked_output();
    if let Some((w, h)) = output {
        let mut group: Group = vec![(&OUTPUT, output_code(w, h))];
        if (w, h) != (3840, 2160) {
            group.push((&POOL_CHECK, pool_check_code()));
        }
        asked.push((group, format!("{w}x{h}")));
    }
    if let Some((w, h)) = asked_ui_size() {
        asked.push((
            vec![(&DISPLAY_MODE, display_mode_code(w, h))],
            format!("{w}x{h}"),
        ));
    }
    let scale = asked_render_scale(output);
    {
        // One line on what the render scale is.
        let out = output.unwrap_or(SETTINGS_OUTPUT);
        let assumed = if output.is_none() {
            " (the settings' size assumed)"
        } else {
            ""
        };
        let line = match scale {
            Some(s) => {
                let (w, h) = render_size(out, s);
                format!(
                    "resolution: render scale {s} asked: {w}x{h} render and largest render size for the {}x{} output{assumed} (written if the title's bytes match, lines below)",
                    out.0, out.1
                )
            }
            None => {
                let (w, h) = render_size(out, 2.0 / 3.0);
                format!(
                    "resolution: render scale the title's own 2/3: {w}x{h} render for the {}x{} output{assumed}",
                    out.0, out.1
                )
            }
        };
        tracing::info!("{line}");
        println!("{line}");
    }
    if let Some(s) = scale {
        // The scale and the largest render size follow it together; above
        // 1.0 the render size method's clamp goes with them.
        let mut group: Group = vec![
            (&OWN_SCALE, own_scale_code(s)),
            (&OWN_SCALE_MAX, own_scale_max_code()),
        ];
        if s > 1.0 {
            group.push((&OWN_SCALE_CLAMP, own_scale_clamp_code()));
        }
        asked.push((group, format!("{s}")));
    }
    if let Some(kind) = asked_upscaler() {
        asked.push((
            vec![(&PICKER, picker_code(kind))],
            format!("returns {kind}"),
        ));
    }
    // mac: a 3840x2160 output ([`for_4k`]).
    let four_k = for_4k(output, std::env::var("VICTORY_OUTPUT_4K").ok().as_deref());
    // mac: a Series S's heap for render targets is also too small for a render above 1280x720 at a smaller output (the
    // same `int3`; 1600x900 and 1920x1080 for 1920x1080 stopped so): the same places are written for one.
    let large = std::env::var("VICTORY_OUTPUT_4K").ok().is_none_or(|v| v.trim() != "0")
        && asked_ffx_scale(output).is_some_and(|s| {
            let (w, h) = render_size(output.unwrap_or(SETTINGS_OUTPUT), s);
            w * h > 1280 * 720
        });
    if (four_k || large) && series_s {
        // SAFETY: the caller's promise; read only where the row lies in the image.
        let series_x = unsafe {
            (matches(base, size, &TARGET_HEAP_X) == Patched::Done)
                .then(|| std::slice::from_raw_parts((base + TARGET_HEAP_X.at) as *const u8, TARGET_HEAP_X.len()))
                .and_then(|b| TARGET_HEAP_X.read(b))
        };
        match series_x {
            // (A smaller output keeps its back buffers' pool, and wrote its check above.)
            Some(bytes) => asked.push((series_s_4k(bytes).into_iter().take(if four_k { 4 } else { 2 }).collect(), format!("for a {}, the heap {} MiB", if four_k { "3840x2160 output" } else { "render above 1280x720" }, bytes >> 20))),
            None => {
                let line = "resolution: Series X's heap size is not where it is expected (another build?): nothing is written for a 3840x2160 output on Series S, and the title may stop at its start";
                tracing::warn!("{line}");
                println!("{line}");
            }
        }
    }
    let asked_scale = asked_ffx_scale(output);
    let scale = if four_k && (asked_scale.is_some() || !series_s) {
        let s = ffx_scale_4k(asked_scale);
        if asked_scale.is_some_and(|a| a > s) {
            let line = format!(
                "resolution: at a 3840x2160 output the title's memory is enough for a render of {}x{} at most: that is taken",
                MOST_RENDER_4K.0, MOST_RENDER_4K.1
            );
            tracing::warn!("{line}");
            println!("{line}");
        }
        Some(s)
    } else {
        asked_scale
    };
    // mac: whether a Series X takes the scale too.
    let on_x = four_k || std::env::var("VICTORY_FFX_SCALE_X").is_ok_and(|v| v.trim() == "1");
    if scale.is_some() && !series_s && !on_x {
        let line = "resolution: VICTORY_FFX_SCALE does not reach a Series X: it renders at the output's size (VICTORY_FFX_SCALE_X=1 makes it)";
        tracing::warn!("{line}");
        println!("{line}");
    }
    if let Some(s) = scale {
        let out = output.unwrap_or(SETTINGS_OUTPUT);
        let (w, h) = render_size(out, s);
        let line = format!(
            "resolution: FidelityFX render scale {s} asked: {w}x{h} render for the {}x{} output when the title takes FidelityFX's path (written if the title's bytes match, lines below)",
            out.0, out.1
        );
        tracing::info!("{line}");
        println!("{line}");
        // The value first, then the load that reads it.
        let mut group: Group = vec![
            (&FFX_SCALE_VALUE, s.to_le_bytes().to_vec()),
            (&FFX_SCALE_LOAD, ffx_scale_load_code()),
        ];
        if on_x && !series_s {
            group.push((&FFX_SCALE_LOAD_X, ffx_scale_load_x_code()));
        }
        asked.push((group, format!("{s}")));
    }
    // The divide-clamp: always on, so a small output that zeroes the
    // distributor's divisor does not trap with 0xc0000094.
    asked.push((
        vec![
            (&DIV_TRAMP, div_trampoline_code()),
            (&DIV_ZERO, div_call_code()),
        ],
        "div-by-zero clamp".into(),
    ));
    for (group, value) in asked {
        let parts: Vec<(&dyn Place, &[u8])> = group.iter().map(|(s, c)| (*s, c.as_slice())).collect();
        // SAFETY: the caller's promise.
        let done = unsafe { write_together(base, size, &parts) };
        for (site, _) in &parts {
            let (offset, what) = (format!("{:#x}", site.at()), site.what());
            match done {
                Patched::Done => {
                    tracing::info!(site = %offset, what, value, "resolution: patched")
                }
                Patched::Differs => {
                    tracing::warn!(site = %offset, what, "resolution: not patched, the title's bytes at one of the sites written together are not the ones expected (another build?)")
                }
                Patched::Failed(why) => {
                    tracing::warn!(site = %offset, what, why, "resolution: not patched")
                }
            }
            println!("resolution: {what} ({value}) at title+{offset}: {done:?}");
        }
    }
}

/// The three blocks in an image (`VICTORY_TEST_TITLE_IMAGE`): those and no other, and the calls, loads and jumps of
/// the first are the ones [`output_code`] keeps. For the test of all guards ([`crate::title_guards`]).
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
    let picker = code(PICKER.code.at, PICKER.code.len);
    PICKER.code.is_only(picker);
    assert_eq!(picker[PICKER.code.len - 1], 0xc3, "it ends with a return");

    DISPLAY_MODE.code.is_only(code(DISPLAY_MODE.code.at, DISPLAY_MODE.code.len));

    // What a 3840x2160 output needs.
    let places: [&dyn Place; 6] =
        [&FFX_SCALE_LOAD_X, &FFX_SCALE_LOAD, &TARGET_HEAP_S, &TARGET_HEAP_X, &TARGET_PAGES_S, &BACK_BUFFER_POOLS];
    for p in places {
        assert!(p.is(code(p.at(), p.len())), "{} at title+{:#x}", p.what(), p.at());
    }

    let b = code(OUTPUT.code.at, OUTPUT.code.len);
    OUTPUT.code.is_only(b);
    let target = |op_end: usize| {
        (OUTPUT.code.at + op_end) as i64 + i64::from(i32::from_le_bytes(b[op_end - 4..op_end].try_into().unwrap()))
    };
    assert_eq!(target(27), SET_SCREEN_SIZE as i64);
    assert_eq!(target(50), SET_SCREEN_SIZE as i64);
    assert_eq!(target(61), HEIGHT_CHANGED as i64);
    assert_eq!(target(41), SCREEN_HEIGHT as i64);
    assert_eq!(target(6), (SCREEN_HEIGHT - 4) as i64, "the width before it");
    // The first jump to the else path at 29; the two others both land at the end.
    assert_eq!((b[14], 16 + b[15] as usize), (0x75, 29));
    assert_eq!((b[27], 29 + b[28] as usize), (0xeb, 61));
    assert_eq!((b[52], 54 + b[53] as usize), (0x74, 61));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block known by its hash is written over its own bytes only: with any one of them another nothing is written, not
    /// there and not at the site that goes with it.
    #[cfg(windows)]
    #[test]
    fn a_block_with_other_bytes_is_left_alone() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, VirtualAlloc, VirtualFree};
        const LEN: usize = 61;
        let ours: Vec<u8> = (0..LEN as u8).map(|b| b.wrapping_mul(7)).collect();
        let hash: &'static str = Box::leak(blake3::hash(&ours).to_hex()[..16].to_owned().into_boxed_str());
        let block = Block { what: "test", code: Code { at: 0x100, len: LEN, hash } };
        let site = Site { at: 0x200, what: "with it", bytes: &[1, 2, 3, 4] };
        let new = [0xcc; LEN];
        // SAFETY: fresh memory of our own, let go at the end.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, 0x40) as *mut u8;
            assert!(!place.is_null());
            let base = place as usize;
            let all = || std::slice::from_raw_parts(place, 0x1000).to_vec();
            place.add(0x200).copy_from_nonoverlapping([1u8, 2, 3, 4].as_ptr(), 4);
            let write = || write_together(base, 0x1000, &[(&site, &[9; 4]), (&block, &new)]);
            assert_eq!(write(), Patched::Differs, "nothing of it there");
            for i in 0..LEN {
                place.add(0x100).copy_from_nonoverlapping(ours.as_ptr(), LEN);
                *place.add(0x100 + i) ^= 0x80;
                let before = all();
                assert_eq!(write(), Patched::Differs, "byte {i}");
                assert!(all() == before, "byte {i}: written all the same");
            }
            place.add(0x100).copy_from_nonoverlapping(ours.as_ptr(), LEN);
            assert_eq!(matches(base, 0x100 + LEN - 1, &block), Patched::Failed("outside the image"));
            assert_eq!(write_together(base, 0x1000, &[(&block, &[0; LEN + 1])]), Patched::Failed("replacement longer than the bytes compared"));
            assert_eq!(write(), Patched::Done);
            assert_eq!((&all()[0x100..0x100 + LEN], &all()[0x200..0x204]), (&new[..], &[9u8; 4][..]));
            assert_eq!(write(), Patched::Differs, "once written it is not the title's any more");
            VirtualFree(place.cast(), 0, MEM_RELEASE);
        }
    }

    #[test]
    fn switches_parse() {
        assert_eq!(parse_output("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_output(" 2560X1440 "), Some((2560, 1440)));
        assert_eq!(parse_output("1600x900"), None);
        assert_eq!(parse_output("1080p"), None);
        assert_eq!(parse_render_scale("0.67"), Some(0.67));
        assert_eq!(parse_render_scale("0.5"), Some(0.5));
        assert_eq!(parse_render_scale("1"), Some(1.0));
        assert_eq!(parse_render_scale("0.4"), None);
        assert_eq!(parse_render_scale("1.5"), Some(1.5));
        assert_eq!(parse_render_scale("2.5"), None);
    }

    /// `VICTORY_RENDER_SIZE`: 2560x1440 for the 1920x1080 output (the
    /// notmytempo comparison), exactly as the title truncates it; sizes of
    /// another shape, outside 0.5 to 2.0 or past the largest tested one
    /// are refused.
    #[test]
    fn render_sizes_parse() {
        let s = parse_render_size("2560x1440", (1920, 1080)).unwrap();
        assert!(s > 1.0);
        assert_eq!(render_size((1920, 1080), s), (2560, 1440));
        let own = parse_render_size("2560x1440", (3840, 2160)).unwrap();
        assert_eq!(own, 2.0 / 3.0, "the title's own 2/3 at 4K");
        assert_eq!(render_size((3840, 2160), own), (2560, 1440));
        assert_eq!(render_size((1920, 1080), 2.0 / 3.0), (1280, 720));
        assert_eq!(parse_render_size("2560x1080", (1920, 1080)), None);
        assert_eq!(parse_render_size("800x450", (1920, 1080)), None);
        assert_eq!(parse_render_size("3840x2160", (1280, 720)), None);
        assert_eq!(parse_render_size("2560", (1920, 1080)), None);
        // Every one of the title's sizes for every output it can reach.
        for out in MODES {
            for want in MODES {
                let ratio = want.0 as f32 / out.0 as f32;
                let got = parse_render_size(&format!("{}x{}", want.0, want.1), out);
                if (0.5..=2.0).contains(&ratio) && want.0 <= MAX_RENDER.0 {
                    let s = got.unwrap_or_else(|| panic!("{want:?} for {out:?}"));
                    assert_eq!(render_size(out, s), want, "{want:?} for {out:?}");
                } else {
                    assert_eq!(got, None, "{want:?} for {out:?}");
                }
            }
        }
        // Other ratios (the later upscale tests): 1.5 and 1.25 at 1080p.
        let s = parse_render_size("2880x1620", (1920, 1080)).unwrap();
        assert_eq!(render_size((1920, 1080), s), (2880, 1620));
        let s = parse_render_size("2400x1350", (1920, 1080)).unwrap();
        assert_eq!(render_size((1920, 1080), s), (2400, 1350));
        // A scale above what fits at 4K output.
        assert!(!fits((3840, 2160), 1.5));
        assert!(fits((1920, 1080), 2.0));
    }

    #[test]
    fn the_clamp_code() {
        let c = own_scale_clamp_code();
        assert_eq!(c.len(), OWN_SCALE_CLAMP.bytes.len());
        // The same register operands (ModRM 0xc8: xmm1, xmm0), vminss
        // (F3 0F 5D, VEX vvvv xmm1) to vmovaps (0F 28, no vvvv).
        assert_eq!(OWN_SCALE_CLAMP.bytes[3], c[3]);
        assert_eq!((OWN_SCALE_CLAMP.bytes[2], c[2]), (0x5d, 0x28));
    }

    #[test]
    fn the_output_code_keeps_the_titles_else_path() {
        let c = output_code(1920, 1080);
        assert_eq!(c.len(), OUTPUT.code.len);
        assert_eq!(c[0], 0xb8);
        assert_eq!(c[1..5], 1920u32.to_le_bytes());
        assert_eq!(c[5..11], [0x89, 0x86, 0x04, 0x02, 0x00, 0x00]);
        assert_eq!(c[12..16], 1080u32.to_le_bytes());
        assert_eq!(c[16..22], [0x89, 0xbe, 0x08, 0x02, 0x00, 0x00]);
        let target = |op_end: usize| {
            (OUTPUT.code.at + op_end) as i64
                + i64::from(i32::from_le_bytes(
                    c[op_end - 4..op_end].try_into().unwrap(),
                ))
        };
        assert_eq!(c[22..24], [0x8b, 0x2d]);
        assert_eq!(target(28), SCREEN_HEIGHT as i64);
        assert_eq!(c[32], 0xe8);
        assert_eq!(target(37), SET_SCREEN_SIZE as i64);
        assert_eq!(c[37..40], [0x39, 0xfd, 0x74]);
        assert_eq!(41 + c[40] as usize, 61, "je lands at the end");
        assert_eq!(c[43], 0xe8);
        assert_eq!(target(48), HEIGHT_CHANGED as i64);
        assert_eq!(c[48], 0xeb);
        assert_eq!(50 + c[49] as usize, 61, "jmp lands at the end");
        assert!(c[50..].iter().all(|&x| x == 0xcc));
    }

    /// The display mode entry known by its hash is the last of the title's
    /// five modes, the 3840x2160 one at 60/1, as made here from those
    /// numbers; the replacement keeps its refresh rate.
    #[test]
    fn the_display_mode_code() {
        let b = display_mode_code(MODES[4].0, MODES[4].1);
        DISPLAY_MODE.code.is_only(&b);
        let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        assert_eq!((word(0), word(4)), MODES[4]);
        assert_eq!((word(8), word(12)), (60, 1));
        let c = display_mode_code(1920, 1080);
        assert_eq!(c.len(), b.len());
        assert_eq!(c[..4], 1920u32.to_le_bytes());
        assert_eq!(c[4..8], 1080u32.to_le_bytes());
        assert_eq!(c[8..], b[8..]);
    }

    #[test]
    fn the_scale_codes() {
        let own = own_scale_code(0.5);
        assert_eq!(own[..6], OWN_SCALE.bytes[..6]);
        assert_eq!(own[6..], 0.5f32.to_le_bytes());
        assert_eq!(OWN_SCALE.bytes[6..], (2.0f32 / 3.0).to_le_bytes());
        // vmaxss to vmovss: only the opcode byte changes, the same length;
        // the site starts after the scale's (no overlap).
        let max = own_scale_max_code();
        assert_eq!(max, [0xc5, 0xfa, 0x10, 0x86, 0x90, 0x00, 0x00, 0x00]);
        assert_eq!(max.len(), OWN_SCALE_MAX.bytes.len());
        assert_eq!(OWN_SCALE_MAX.bytes[2], 0x5f);
        assert_eq!(max[3..], OWN_SCALE_MAX.bytes[3..]);
        assert!(OWN_SCALE_MAX.at >= OWN_SCALE.at + OWN_SCALE.bytes.len());
        assert_eq!(picker_code(7), [0xb8, 7, 0, 0, 0, 0xc3]);
        assert_eq!(
            pool_check_code(),
            [0x48, 0x3d, 0xff, 0xff, 0x1f, 0x00, 0xeb, 0x01]
        );
    }

    /// `VICTORY_FFX_SCALE=<w>x<h>`: 1280x720 for the 1664x936 output comes
    /// out exactly, as the title multiplies and truncates; the same typed
    /// as a number to four or five places does not; a size of another
    /// shape, above the output or under half of it is refused.
    #[test]
    fn the_ffx_scale_from_a_render_size_is_exact() {
        let out = (1664, 936);
        let s = parse_ffx_scale("1280x720", out).expect("a scale");
        assert_eq!(render_size(out, s), (1280, 720));
        assert!((0.5..=1.0).contains(&s));
        for near in ["0.7692", "0.76923"] {
            assert_eq!(render_size(out, parse_ffx_scale(near, out).unwrap()), (1279, 719), "{near}");
        }
        assert_eq!(render_size(out, parse_ffx_scale("0.7693", out).unwrap()), (1280, 720));
        // The title's own 2/3 of 1080p, as a size. (Its 1109x624 of this output is no one scale's from the width:
        // 1109/1664 of 936 is 623; that size is had by leaving the switch out.)
        assert_eq!(render_size((1920, 1080), parse_ffx_scale("1280x720", (1920, 1080)).unwrap()), (1280, 720));
        assert_eq!(parse_ffx_scale("1109x624", out), None);
        assert_eq!(render_size(out, parse_ffx_scale(" 1664X936 ", out).unwrap()), out);
        assert_eq!(parse_ffx_scale("1280x700", out), None, "another shape");
        assert_eq!(parse_ffx_scale("1920x1080", out), None, "above the output");
        assert_eq!(parse_ffx_scale("640x360", out), None, "under half");
        assert_eq!(parse_ffx_scale("1280x", out), None);
    }

    /// A 3840x2160 output: what is asked for it, the sizes, and that each code fits its place and says what it is
    /// meant to.
    #[test]
    fn a_4k_output_has_the_memory_it_needs() {
        assert!(for_4k(Some((3840, 2160)), None) && for_4k(Some((3840, 2160)), Some("1")));
        assert!(!for_4k(Some((3840, 2160)), Some(" 0 ")));
        assert!(!for_4k(Some((2560, 1440)), None) && !for_4k(None, None));

        let render = |asked| render_size(OUTPUT_4K, ffx_scale_4k(asked));
        assert_eq!(render(None), (2560, 1440));
        assert_eq!(render(parse_ffx_scale("1920x1080", OUTPUT_4K)), (1920, 1080));
        assert_eq!(render(parse_ffx_scale("2560x1440", OUTPUT_4K)), (2560, 1440));
        assert_eq!(render(Some(1.0)), MOST_RENDER_4K, "no more than the memory is for");

        // Series X's load reads the 1.0, the next instruction but one is the load of 2/3; ours reads our value.
        let (at, len) = (FFX_SCALE_LOAD_X.at, FFX_SCALE_LOAD_X.bytes.len());
        let reads = |c: &[u8]| (at + len) as i64 + i64::from(i32::from_le_bytes(c[4..8].try_into().unwrap()));
        assert_eq!(reads(FFX_SCALE_LOAD_X.bytes), 0x5fc6ed8);
        assert_eq!(at + len + 2, FFX_SCALE_LOAD.at, "a jump of two bytes between them");
        let c = ffx_scale_load_x_code();
        assert_eq!((c.len(), &c[..4], reads(&c)), (len, &FFX_SCALE_LOAD_X.bytes[..4], FFX_SCALE_VALUE.at as i64));

        // The heaps' rows: 0x50 bytes apart, the third of eight-byte sizes after the first eight.
        assert_eq!((TARGET_HEAP_S.at, TARGET_HEAP_X.at), (0x6186250 + 8 + 2 * 8, 0x6186250 + 0x50 + 8 + 2 * 8));
        for (row, own, other) in [(&TARGET_HEAP_S, 1277u64, 2199u64), (&TARGET_HEAP_X, 2199, 1277)] {
            assert_eq!(row.read(&(own << 20).to_le_bytes()), Some(own << 20));
            assert_eq!(row.read(&(other << 20).to_le_bytes()), None);
            assert_eq!(row.read(&((own << 20) + 1).to_le_bytes()), None);
            assert!(!row.is(&[0; 8]) && !row.is(&[0xff; 8]));
        }

        let codes = series_s_4k(2199 << 20);
        for (place, code) in &codes {
            assert!(code.len() <= place.len(), "{}", place.what());
        }
        assert_eq!(codes[0].1, (2199u64 << 20).to_le_bytes());
        assert_eq!(target_pages_code(), [0xb8, 0x60, 0x2c, 0, 0]);
        let c = back_buffer_pools_code();
        assert_eq!((c.len(), c[0], &c[5..]), (10, 0xb8, &BACK_BUFFER_POOLS.bytes[5..]));
        // Two outputs and two interface planes of 3840x2160, in tiles of 128 x 128 pixels and 64 KiB.
        let pool = u32::from_le_bytes(c[1..5].try_into().unwrap());
        assert!(pool >= 4 * 30 * 17 * 0x1_0000 && pool % 0x1_0000 == 0, "{pool:#x}");
    }

    #[test]
    fn the_ffx_scale_codes() {
        let len = FFX_SCALE_LOAD.bytes.len();
        let disp = |c: &[u8]| i32::from_le_bytes(c[4..8].try_into().unwrap()) as i64;
        // The title's load reads its 2/3 at +0x615d95c.
        assert_eq!(
            FFX_SCALE_LOAD.at as i64 + len as i64 + disp(FFX_SCALE_LOAD.bytes),
            0x615d95c
        );
        // Ours: the same instruction, the same length, reading our value.
        let c = ffx_scale_load_code();
        assert_eq!(c.len(), len);
        assert_eq!(c[..4], FFX_SCALE_LOAD.bytes[..4]);
        assert_eq!(
            FFX_SCALE_LOAD.at as i64 + len as i64 + disp(&c),
            FFX_SCALE_VALUE.at as i64
        );
        // The value sits after the trampoline, aligned, inside the padding
        // (`.text` ends at +0x5f40966, its raw size at +0x5f40a00).
        assert!(FFX_SCALE_VALUE.at >= DIV_TRAMP.at + div_trampoline_code().len());
        assert_eq!(FFX_SCALE_VALUE.at % 4, 0);
        assert!(FFX_SCALE_VALUE.at + 4 <= 0x5f40a00);
        let out = (1920, 1080);
        assert_eq!(parse_ffx_scale("0.58", out), Some(0.58));
        assert_eq!(parse_ffx_scale(" 1 ", out), Some(1.0));
        assert_eq!(parse_ffx_scale("0.4", out), None);
        assert_eq!(parse_ffx_scale("1.2", out), None);
        assert_eq!(render_size((1920, 1080), 0.58), (1113, 626));
        // What zverdvd_eco sets for either output (tools/macos/profile-zverdvd_eco.txt, forjavi-play.sh): under the
        // title's own 2/3, and both sides multiples of 8.
        for (out, share, size) in [((1920, 1080), "0.533334", (1024, 576)), ((1280, 720), "0.5", (640, 360))] {
            assert_eq!(render_size(out, parse_ffx_scale(share, out).unwrap()), size);
            assert_eq!((size.0 % 8, size.1 % 8), (0, 0));
            let own = render_size(out, 2.0 / 3.0);
            assert!(size.0 < own.0 && size.1 < own.1, "{size:?} against the title's {own:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_site_is_written_only_over_its_bytes() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, VirtualAlloc, VirtualFree,
        };
        // SAFETY: fresh memory of our own, read-only to code as the image's is.
        unsafe {
            let place =
                VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, 0x40) as *mut u8;
            assert!(!place.is_null());
            let site = Site {
                at: 0x100,
                what: "test",
                bytes: OWN_SCALE.bytes,
            };
            std::ptr::copy_nonoverlapping(site.bytes.as_ptr(), place.add(0x100), site.bytes.len());
            let mut old = 0;
            windows_sys::Win32::System::Memory::VirtualProtect(
                place.cast(),
                0x1000,
                PAGE_EXECUTE_READ,
                &mut old,
            );
            assert_eq!(
                write(place as usize, 0x1000, &site, &own_scale_code(0.5)),
                Patched::Done
            );
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x106), 4),
                0.5f32.to_le_bytes()
            );
            // Already changed: its bytes differ now, nothing is written again.
            assert_eq!(
                write(place as usize, 0x1000, &site, &own_scale_code(0.75)),
                Patched::Differs
            );
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x106), 4),
                0.5f32.to_le_bytes()
            );
            let far = Site {
                at: 0xffa,
                what: "test",
                bytes: OWN_SCALE.bytes,
            };
            assert!(matches!(
                write(place as usize, 0x1000, &far, &own_scale_code(0.5)),
                Patched::Failed(_)
            ));
            // Written together: the second site's bytes differ, so the
            // first one is left as it was too.
            let first = Site {
                at: 0x200,
                what: "test",
                bytes: OWN_SCALE.bytes,
            };
            let second = Site {
                at: 0x300,
                what: "test",
                bytes: POOL_CHECK.bytes,
            };
            let mut old = 0;
            windows_sys::Win32::System::Memory::VirtualProtect(
                place.cast(),
                0x1000,
                0x40,
                &mut old,
            );
            std::ptr::copy_nonoverlapping(
                first.bytes.as_ptr(),
                place.add(0x200),
                first.bytes.len(),
            );
            std::ptr::write_bytes(place.add(0x300), 0x90, second.bytes.len());
            windows_sys::Win32::System::Memory::VirtualProtect(
                place.cast(),
                0x1000,
                PAGE_EXECUTE_READ,
                &mut old,
            );
            let scale = own_scale_code(0.5);
            let check = pool_check_code();
            assert_eq!(
                write_together(
                    place as usize,
                    0x1000,
                    &[(&first, &scale), (&second, &check)]
                ),
                Patched::Differs
            );
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x200), first.bytes.len()),
                first.bytes
            );
            // With both as expected, both are written.
            windows_sys::Win32::System::Memory::VirtualProtect(
                place.cast(),
                0x1000,
                0x40,
                &mut old,
            );
            std::ptr::copy_nonoverlapping(
                second.bytes.as_ptr(),
                place.add(0x300),
                second.bytes.len(),
            );
            windows_sys::Win32::System::Memory::VirtualProtect(
                place.cast(),
                0x1000,
                PAGE_EXECUTE_READ,
                &mut old,
            );
            assert_eq!(
                write_together(
                    place as usize,
                    0x1000,
                    &[(&first, &scale), (&second, &check)]
                ),
                Patched::Done
            );
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x200), scale.len()),
                scale.as_slice()
            );
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x300), check.len()),
                check.as_slice()
            );
            // The render scale's two sites, as close as in the title (one
            // page): both written.
            let gap = OWN_SCALE_MAX.at - OWN_SCALE.at;
            let scale_at = Site {
                at: 0x400,
                what: "test",
                bytes: OWN_SCALE.bytes,
            };
            let max_at = Site {
                at: 0x400 + gap,
                what: "test",
                bytes: OWN_SCALE_MAX.bytes,
            };
            windows_sys::Win32::System::Memory::VirtualProtect(
                place.cast(),
                0x1000,
                0x40,
                &mut old,
            );
            std::ptr::copy_nonoverlapping(
                OWN_SCALE.bytes.as_ptr(),
                place.add(scale_at.at),
                OWN_SCALE.bytes.len(),
            );
            std::ptr::copy_nonoverlapping(
                OWN_SCALE_MAX.bytes.as_ptr(),
                place.add(max_at.at),
                OWN_SCALE_MAX.bytes.len(),
            );
            windows_sys::Win32::System::Memory::VirtualProtect(
                place.cast(),
                0x1000,
                PAGE_EXECUTE_READ,
                &mut old,
            );
            let max = own_scale_max_code();
            assert_eq!(
                write_together(
                    place as usize,
                    0x1000,
                    &[(&scale_at, &scale), (&max_at, &max)]
                ),
                Patched::Done
            );
            assert_eq!(
                std::slice::from_raw_parts(place.add(scale_at.at), scale.len()),
                scale.as_slice()
            );
            assert_eq!(
                std::slice::from_raw_parts(place.add(max_at.at), max.len()),
                max.as_slice()
            );
            VirtualFree(place.cast(), 0, MEM_RELEASE);
        }
    }

    /// Windows refuses to make the second site writable (a read-only view
    /// of a section): `write_together` reports it, and both sites keep
    /// their bytes and protection. evan-kolberg's way of making the refusal
    /// happen under Wine (#278).
    #[cfg(windows)]
    #[test]
    fn a_refused_site_leaves_the_group_as_it_was() {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Memory::{
            CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEM_COMMIT, MEM_RELEASE,
            MEM_RESERVE, MEMORY_BASIC_INFORMATION, MapViewOfFile, PAGE_READONLY, PAGE_READWRITE,
            UnmapViewOfFile, VirtualAlloc, VirtualFree, VirtualProtect, VirtualQuery,
        };
        let protection = |at: usize| {
            // SAFETY: plain data.
            let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: a valid out pointer of the given size.
            let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) };
            assert_ne!(n, 0);
            info.Protect
        };
        // SAFETY: memory of our own, released at the end.
        unsafe {
            // The first site: a private page, read-only as the image's code.
            let first = VirtualAlloc(
                std::ptr::null(),
                0x1000,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            ) as *mut u8;
            assert!(!first.is_null());
            std::ptr::copy_nonoverlapping(OWN_SCALE.bytes.as_ptr(), first, OWN_SCALE.bytes.len());
            let mut old = 0;
            assert_ne!(
                VirtualProtect(first.cast(), 0x1000, PAGE_READONLY, &mut old),
                0
            );
            // The second: a section seeded through a writable view, then seen
            // through a read-only one, which cannot be made writable.
            let section = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                0x1000,
                std::ptr::null(),
            );
            assert!(!section.is_null());
            let writer = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, 0x1000);
            assert!(!writer.Value.is_null());
            std::ptr::copy_nonoverlapping(
                POOL_CHECK.bytes.as_ptr(),
                writer.Value.cast::<u8>(),
                POOL_CHECK.bytes.len(),
            );
            UnmapViewOfFile(writer);
            let reader = MapViewOfFile(section, FILE_MAP_READ, 0, 0, 0x1000);
            let second = reader.Value as *mut u8;
            assert!(!second.is_null());

            // One "image" from the lower of the two to past the higher.
            let base = (first as usize).min(second as usize);
            let size = (first as usize).max(second as usize) + 0x1000 - base;
            let a = Site {
                at: first as usize - base,
                what: "test",
                bytes: OWN_SCALE.bytes,
            };
            let b = Site {
                at: second as usize - base,
                what: "test",
                bytes: POOL_CHECK.bytes,
            };
            let (scale, check) = (own_scale_code(0.5), pool_check_code());
            assert!(matches!(
                write_together(base, size, &[(&a, &scale), (&b, &check)]),
                Patched::Failed(_)
            ));
            assert_eq!(
                std::slice::from_raw_parts(first, OWN_SCALE.bytes.len()),
                OWN_SCALE.bytes
            );
            assert_eq!(
                std::slice::from_raw_parts(second, POOL_CHECK.bytes.len()),
                POOL_CHECK.bytes
            );
            assert_eq!(protection(first as usize), PAGE_READONLY);
            assert_eq!(protection(second as usize), PAGE_READONLY);

            UnmapViewOfFile(reader);
            CloseHandle(section);
            VirtualFree(first.cast(), 0, MEM_RELEASE);
        }
    }
}
