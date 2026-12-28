//! mac: `VICTORY_SHADOW_BY_DRAWING=1` (off by default; from larp 15f42661, `apps/larp/src/shadow_drawing.rs`,
//! GPL-3.0-or-later): the title makes its shadow maps smaller by drawing.
//!
//! The title has two ways to write the smaller copies of its shadow maps: from a compute program, which needs a depth
//! texture with unordered access, and by drawing. Metal has no such depth texture, so the first way costs a second colour
//! texture for each (its twin) and copies between the two. One byte of the title's picks the way. Two edits of its code
//! belong together:
//!
//! - the one store of that byte stores 0, the drawing way ([`WAY`]);
//! - the shadow map's view names the whole texture for every kind but one, which keeps the range it had ([`RANGE`]).
//!
//! One without the other draws into the wrong part of a shadow map, so both are placed or neither; if only one can be, the
//! title is not started. In larp it is off too, "until compared in the game".
//!
//! Differs from larp's: none of the title's code is stored here (docs/asset-policy.md), only offsets and hashes, and what
//! stays of its bytes is read from the image. That no jump leads into the replaced bytes was looked up once for this build
//! and is a test's (`known_in`), not looked for at each start.

/// The switch.
pub const SWITCH: &str = "VICTORY_SHADOW_BY_DRAWING";

/// `mov [rip+x], bpl`, 7 bytes: the store of the byte that picks the way.
const WAY: (usize, usize, u64) = (0xCB_FE81, 7, 0x4639_48E3_00B1_6D34);
/// The view's range: three instructions that choose its second number (13 bytes), whose comparison's flags still stand
/// behind them, then three stores of 16 bits at `[r15+0x12]`: 0, that number (`cx`) and 0x1000.
const RANGE: (usize, usize, u64) = (0x106_534F, 32, 0xB787_1721_67B1_43F9);
/// How much of [`RANGE`] stays: the choice. The rest, the stores, goes.
const CHOICE: usize = 13;

/// The store of 0 for the store `was` of a register: as long, so that its displacement reaches the same byte.
fn drawing(was: &[u8]) -> Option<[u8; 7]> {
    let displacement = was.strip_prefix(&[0x40, 0x88, 0x2D])?;
    let mut now = [0xC6, 0x05, 0, 0, 0, 0, 0];
    now[2..6].copy_from_slice(displacement.get(..4)?);
    Some(now)
}

/// What came of the two edits.
#[derive(Debug, PartialEq)]
enum Placed {
    Both,
    /// The first failed; nothing was changed.
    Neither(String),
    /// The second failed and the first is undone.
    Undone(String),
    /// The second failed and so did undoing the first.
    Half(String),
}

/// Both edits or neither.
fn both(
    first: impl FnOnce() -> Result<(), String>,
    second: impl FnOnce() -> Result<(), String>,
    undo_first: impl FnOnce() -> Result<(), String>,
) -> Placed {
    if let Err(why) = first() {
        return Placed::Neither(why);
    }
    let Err(why) = second() else { return Placed::Both };
    match undo_first() {
        Ok(()) => Placed::Undone(why),
        Err(undo) => Placed::Half(format!("{why}; undoing the first edit: {undo}")),
    }
}

/// The start-up line, or why the title must not start.
fn line(placed: Placed) -> Result<String, String> {
    match placed {
        Placed::Both => Ok("on: the title makes its shadow maps smaller by drawing, not from a compute program".into()),
        Placed::Neither(why) => Ok(format!("not applied: {why}")),
        Placed::Undone(why) => Ok(format!("not applied, the first of two edits is undone: {why}")),
        Placed::Half(why) => Err(format!("{SWITCH}: only one of two edits is in, so the game is not started; start again without the switch: {why}")),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod hook {
    use super::*;
    use crate::detour::{patch, reach};
    use crate::title_guards::fnv1a;

    /// In place of the stores, called: the six bytes from `r15 + 0x12` say "the whole texture", but for the one kind, which
    /// the comparison before them found: for it 0, `cx` and 0x1000, as they would without the edit. Written our own way, for
    /// the title's code is not repeated here (docs/asset-policy.md). No register and no flag is changed.
    #[unsafe(naked)]
    unsafe extern "system" fn range() {
        core::arch::naked_asm!(
            "je 2f",
            "mov dword ptr [r15 + 0x14], -1",
            "mov word ptr [r15 + 0x12], -1",
            "ret",
            // (The upper two bytes with two that `cx` then takes.)
            "2:",
            "mov dword ptr [r15 + 0x14], 0x10000000",
            "mov word ptr [r15 + 0x14], cx",
            "mov word ptr [r15 + 0x12], 0",
            "ret",
        )
    }

    /// The bytes at `at` if their hash is the one known.
    ///
    /// # Safety
    /// Mapped memory.
    unsafe fn known(at: usize, (rva, len, hash): (usize, usize, u64)) -> Result<Vec<u8>, String> {
        // SAFETY: the caller's promise.
        let found = unsafe { std::slice::from_raw_parts(at as *const u8, len) };
        (fnv1a(found) == hash).then(|| found.to_vec()).ok_or_else(|| format!("title+{rva:#x} is not the code expected (another build?)"))
    }

    /// Compares all of both places, then places both edits.
    ///
    /// # Safety
    /// `way` and `range_at` are mapped code of the length of [`WAY`] and [`RANGE`] that no thread runs.
    pub(super) unsafe fn place(way: usize, range_at: usize) -> Placed {
        // SAFETY: the caller's promise.
        let (way_was, range_was) = match unsafe { (known(way, WAY), known(range_at, RANGE)) } {
            (Ok(way), Ok(range)) => (way, range),
            (Err(why), _) | (_, Err(why)) => return Placed::Neither(why),
        };
        let stores = range_at + CHOICE;
        let Some(way_now) = drawing(&way_was) else { return Placed::Neither("no store of a byte there".into()) };
        let call = match reach(stores, range as *const () as usize) {
            Ok(to) => to,
            Err(why) => return Placed::Neither(why.to_string()),
        };
        // `call`, and one-byte `nop`s to the end of the stores.
        let mut stores_now = vec![0x90; RANGE.1 - CHOICE];
        stores_now[0] = 0xE8;
        stores_now[1..5].copy_from_slice(&call.to_le_bytes());
        // SAFETY: the code just compared; whole instructions for whole instructions of the same length.
        let put = |at, was: &[u8], now: &[u8]| unsafe { patch(at, was, now) }.map_err(|e| e.to_string());
        both(
            || put(way, &way_was, &way_now),
            || put(stores, &range_was[CHOICE..], &stores_now),
            || put(way, &way_now, &way_was),
        )
    }

    /// Places both edits in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch. An error if only one of the two is in: the title must not run then.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Result<Option<String>, String> {
        if value.map(str::trim) != Some("1") {
            return Ok(None);
        }
        if [WAY, RANGE].iter().any(|(at, len, _)| at + len > size) {
            return Ok(Some("not applied: the image is too small (another build?)".into()));
        }
        // SAFETY: inside the image, and the caller's promises.
        line(unsafe { place(base + WAY.0, base + RANGE.0) }).map(Some)
    }

    /// The places in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards: the hashes, and that nothing
    /// about the stores jumps into them.
    #[cfg(test)]
    pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
        use iced_x86::{Decoder, DecoderOptions, FlowControl, OpKind};
        for (at, len, hash) in [WAY, RANGE] {
            assert_eq!(fnv1a(code(at, len)), hash, "{at:#x}");
        }
        assert!(drawing(code(WAY.0, WAY.1)).is_some());
        // (Starts of instructions known before the stores and well after them. A jump through a table is not seen.)
        const AROUND: std::ops::Range<usize> = 0x106_4B45..0x106_5707;
        let (stores, end) = (RANGE.0 + CHOICE, RANGE.0 + RANGE.1);
        let (mut starts, mut ends) = (false, false);
        for i in &mut Decoder::with_ip(64, code(AROUND.start, AROUND.len()), AROUND.start as u64, DecoderOptions::NONE) {
            starts |= i.ip() == stores as u64;
            ends |= i.ip() == end as u64;
            let direct = matches!(i.flow_control(), FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch | FlowControl::Call)
                && i.op_count() > 0
                && i.op0_kind() == OpKind::NearBranch64;
            assert!(!(direct && (stores + 1..end).contains(&(i.near_branch64() as usize))), "{:#x} jumps into the stores", i.ip());
        }
        assert!(starts && ends);
    }

    #[cfg(test)]
    pub(super) fn stand_in() -> usize {
        range as *const () as usize
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use hook::at_start;
/// In a build that is not x86-64 (the native ARM64 one) the routine, x86-64 assembly, is not there: asked for, the switch
/// says so and nothing is placed.
///
/// # Safety
/// None is asked: nothing of the image is read or written.
#[cfg(all(windows, not(target_arch = "x86_64")))]
pub unsafe fn at_start(value: Option<&str>, _base: usize, _size: usize) -> Result<Option<String>, String> {
    Ok(crate::x86_only(SWITCH, value))
}
#[cfg(target_arch = "x86_64")]
#[cfg(all(test, windows))]
pub(crate) use hook::known_in;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree};

    #[cfg(target_arch = "x86_64")]
    /// The view after the stand-in ran for a kind that is the one (`same`) or not, and the zero flag and `cx` after it: the
    /// function around it is ours, `push r15; mov r15, rcx; mov ecx, r8d; cmp edx, 3; call [r9]; sete [r15+20h];
    /// mov [r15+24h], cx; pop r15; ret`.
    #[test]
    fn every_kind_but_one_names_the_whole_texture_and_nothing_else_changes() {
        let body: [u8; 31] = [
            0x41, 0x57, 0x49, 0x89, 0xCF, 0x44, 0x89, 0xC1, 0x83, 0xFA, 0x03, 0x41, 0xFF, 0x11, 0x41, 0x0F, 0x94, 0x47, 0x20, 0x66, 0x41, 0x89,
            0x4F, 0x24, 0x41, 0x5F, 0xC3, 0xCC, 0xCC, 0xCC, 0xCC,
        ];
        #[repr(C, align(8))]
        struct View([u8; 0x30]);
        // SAFETY: a page of this test's own with one whole function in it, which writes inside `view` alone.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
            assert!(!page.is_null());
            std::ptr::copy_nonoverlapping(body.as_ptr(), page.cast(), body.len());
            let f: unsafe extern "system" fn(*mut View, u32, u32, *const usize) = std::mem::transmute(page);
            // What the title's stores and the edit's together leave, whatever the number and whatever was there.
            let cases = (0..=u16::MAX).flat_map(|second| [(3, second, [0, second, 0x1000]), (1, second, [0xFFFF; 3]), (4, second, [0xFFFF; 3])]);
            for (kind, second, want) in cases {
                let mut view = View([0x55; 0x30]);
                f(&mut view, kind, second.into(), &hook::stand_in());
                let b = view.0;
                let word = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
                assert_eq!([word(0x12), word(0x14), word(0x16)], want, "kind {kind}, {second:#x}");
                assert_eq!((b[0x20], word(0x24)), (u8::from(kind == 3), second), "kind {kind}, {second:#x}: the flag and cx");
                assert!(b[..0x12].iter().chain(&b[0x18..0x20]).all(|&x| x == 0x55), "kind {kind}, {second:#x}: only the range is written");
            }
            assert_ne!(VirtualFree(page, 0, MEM_RELEASE), 0);
        }
    }

    #[test]
    fn the_new_store_reaches_the_same_byte() {
        let now = drawing(&[0x40, 0x88, 0x2D, 1, 2, 3, 4]).expect("a store");
        assert_eq!(now, [0xC6, 0x05, 1, 2, 3, 4, 0]);
        assert_eq!(drawing(&[0x40, 0x88, 0x3D, 1, 2, 3, 4]), None);
        assert_eq!(drawing(&[0x40, 0x88, 0x2D, 1]), None);
    }

    #[test]
    fn both_edits_are_in_or_neither_or_the_title_does_not_start() {
        let done = std::cell::RefCell::new(Vec::new());
        let step = |name: &'static str, good: bool| {
            let done = &done;
            move || {
                done.borrow_mut().push(name);
                good.then_some(()).ok_or_else(|| name.to_owned())
            }
        };
        let run = |a, b, c| {
            done.borrow_mut().clear();
            let placed = both(step("first", a), step("second", b), step("undo", c));
            (line(placed), done.borrow().join(" "))
        };
        assert!(matches!(run(true, true, true), (Ok(l), d) if l.starts_with("on:") && d == "first second"));
        assert!(matches!(run(false, true, true), (Ok(l), d) if l == "not applied: first" && d == "first"));
        assert!(matches!(run(true, false, true), (Ok(l), d) if l.ends_with("undone: second") && d == "first second undo"));
        assert!(matches!(run(true, false, false), (Err(l), _) if l.contains("not started") && l.ends_with("second; undoing the first edit: undo")));
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn it_is_off_without_the_switch_and_another_build_keeps_its_bytes() {
        let other = vec![0u8; 0x100];
        // SAFETY: nothing past its end is read: the size is checked first.
        let start = |value| unsafe { at_start(value, other.as_ptr() as usize, other.len()) };
        assert_eq!([None, Some("0"), Some("")].map(start), [Ok(None), Ok(None), Ok(None)]);
        assert!(matches!(start(Some(" 1 ")), Ok(Some(l)) if l.starts_with("not applied")));
        // SAFETY: memory of this test's, as long as both places; other bytes are not written to.
        let placed = unsafe { hook::place(other.as_ptr() as usize, other.as_ptr() as usize + 0x40) };
        assert!(matches!(placed, Placed::Neither(why) if why.contains("title+0xcbfe81")));
        assert!(other.iter().all(|&b| b == 0));
    }
}
