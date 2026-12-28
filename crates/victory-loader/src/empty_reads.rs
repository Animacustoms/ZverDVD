//! mac: `VICTORY_EMPTY_READS=1`, `=path` or `=1,path` (off by default; build 1.0.2.1): reads through a null address that end
//! the title, answered where it goes on from them soundly.
//!
//! `1`: two kinds, both only at the places listed here, only reads, and only below 64 KiB, where a process has nothing:
//!
//! - **A script's read** (49 places): the interpreter takes a value through an address its script holds and puts it on the
//!   script's stack. A script that starts while a save or a mission loads can hold the address of something that is not
//!   there. The read gives 0, which goes to the script and nowhere else. Where an element of a list is read the title
//!   compares with the list's length first, and a length of 0 takes its own way for "no such element".
//! - **A search with nothing to look at** (5 places): three functions go through a query's results or an object's model
//!   without a look whether there are any. Each has an end for "nothing found", and that end is taken.
//!
//! `path`: a function of the title's path finding goes through the links of a node and looks up the node's region for each
//! again. Where streaming takes the region away in between, the address it reads the links by is 0 (+0x1456E11, +0x1456E15).
//! It then leaves the links left over and goes on with its second pass, as the title does itself for a node without links:
//! that one compares the lists made so far with each other and reads no region. What it did for the links before stays done,
//! and the rest is not: seen in no log of ours, and what a pedestrian or a car makes of it is not known.
//!
//! All else ends the title as before: writes, a script's copy of a block, its calls, and the reads whose value the engine
//! goes on with. **A script that reads nothing may do something else than it should**: a mission that stands still after
//! such a line is a reason to load the last save, and the crash report says how many reads were answered before it.
//!
//! Nothing of the title's code changes: the crash handler asks [`answer`]. What the instruction at a script's place is, it
//! is decoded from the image; of the build only addresses, lengths and hashes are stored.
//!
//! Lines: at start whether it is in place, and one when a read is answered (the 1st, 2nd, 4th, 8th time and so on) with
//! its place.
//!
//! After larp (797c7e0f, `crates/larp-loader/src/empty_reads.rs`, GPL-3.0-or-later; the addresses first by the Coroq
//! contributors, GPL-3.0-or-later), changed: off by default, no bytes of the build stored, longer stretches compared.
//! `path` after florida-driving-sim 0.10.2 (`crates/fds-loader/src/entity_test.rs`, GPL-3.0-or-later), which leaves the
//! function whole at +0x145724D: the lists of the links done before then kept the second pass's old marks. Its two other guards
//! of this kind, and the two of skuza-oss/vodka's `script_guard.rs`, are of places `1` has: +0x3DE5030 and +0x4AAD563.

use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_EMPTY_READS";

/// Nothing is mapped below.
const NOTHING_BELOW: usize = 0x1_0000;

/// The interpreter's reads through an address of its script: each instruction and what follows it.
const SCRIPT_READS: [Known; 49] = [
    (0x3DE_27EE, 0x10, 0x4201_8438_D568_C221),
    (0x3DE_2963, 0x10, 0xFCEE_99DB_C985_E028),
    (0x3DE_298C, 0x10, 0xBC91_3149_C43C_911C),
    (0x3DE_29D2, 0x10, 0xBFC1_1289_0579_465A),
    (0x3DE_2B48, 0x10, 0xF1AE_38FB_7817_E6C9),
    (0x3DE_2B7B, 0x10, 0x736B_7657_EC07_35F0),
    (0x3DE_2C30, 0x10, 0x7F6F_1BF6_F80C_AD36),
    (0x3DE_2DD7, 0x10, 0x8388_C1D4_D14E_8239),
    (0x3DE_2F54, 0x10, 0x3E22_EADE_8653_FC1D),
    (0x3DE_312E, 0x10, 0xD29B_78DA_9C0A_B2FF),
    (0x3DE_3655, 0x10, 0xFA9B_B970_1CB0_2369),
    (0x3DE_39B5, 0x10, 0x276D_4D09_04CE_90D7),
    (0x3DE_39F1, 0x10, 0x4BEE_9CC7_6DCF_1C78),
    (0x3DE_4412, 0x10, 0x99C0_67B7_57B4_9BF4),
    (0x3DE_45C6, 0x10, 0x6EBD_B714_432C_6FCB),
    (0x3DE_45D8, 0x10, 0xA3C1_B20F_8E53_0B00),
    (0x3DE_460A, 0x10, 0xD7E6_225A_EAA6_09BD),
    (0x3DE_475C, 0x10, 0xB6DD_77E0_7DDF_E0B1),
    (0x3DE_4797, 0x10, 0x4196_D3D0_6B13_E63F),
    (0x3DE_498E, 0x10, 0xAB67_9AFF_8CF3_C874),
    (0x3DE_49A5, 0x10, 0xFC2E_13BF_8C7C_AB41),
    (0x3DE_4AD5, 0x10, 0xBB41_96AD_F93A_6A03),
    (0x3DE_4AE7, 0x10, 0xB842_371A_CF4A_0249),
    (0x3DE_4F10, 0x10, 0x1A35_09EE_053F_1B9D),
    (0x3DE_5030, 0x10, 0x7C56_008B_FCAD_AC02),
    (0x3DE_508D, 0x10, 0xA421_9E5C_504C_EF42),
    (0x3DE_527D, 0x10, 0x3031_16F0_E657_5146),
    (0x3DE_52CB, 0x10, 0x5065_0979_01D2_10B4),
    (0x3DE_531D, 0x10, 0x9EEA_B465_4352_30F4),
    (0x3DE_53EB, 0x10, 0x7C00_AAF2_AAC2_99E5),
    (0x3DE_5401, 0x10, 0x496B_1281_0286_351B),
    (0x3DE_5553, 0x10, 0x3726_6C57_068D_3AE2),
    (0x3DE_5770, 0x10, 0x0516_1BE8_34BA_51B4),
    (0x3DE_591F, 0x10, 0xB3C0_8FB5_8F39_9B4F),
    (0x3DE_61CD, 0x10, 0x266F_5EDD_28EE_064F),
    (0x3DE_62CA, 0x10, 0x53A2_9B51_E3CF_B7F6),
    (0x3DE_64B2, 0x10, 0xDC17_2A6A_3907_AF53),
    (0x3DE_683B, 0x10, 0xC0DF_969E_5CA8_8601),
    (0x3DE_6899, 0x10, 0x982A_C0C0_D5EB_802D),
    (0x3DE_6D94, 0x10, 0x1B4C_C1C4_2F4C_EC60),
    (0x3DE_6DC8, 0x10, 0x5D25_AAD3_A65F_0F13),
    (0x3DE_792B, 0x10, 0x5AF0_1037_20EC_CE40),
    (0x3DE_8A50, 0x10, 0xDB75_918E_712E_23A3),
    (0x3DE_8E27, 0x10, 0x125B_480D_E0AC_8AE8),
    (0x3DE_915C, 0x10, 0x9BF3_F85B_2CEC_F24F),
    (0x3DE_916C, 0x10, 0x1D7C_DEB0_31FD_F036),
    (0x3DE_922E, 0x10, 0xB9A9_9B8F_B3DE_27EE),
    (0x3DE_9530, 0x10, 0x42D8_EFD4_85FE_3521),
    (0x3DE_9724, 0x10, 0x5D34_EAFC_F7C1_5B37),
];

/// A function's read of something that is not there, and its end for that.
struct Search {
    /// From the read on.
    read: Known,
    /// The field it reads, so the address of the read when there is nothing.
    field: usize,
    /// The code of its end, and where in it the thread goes on, in the same frame. It gives back 0, or takes the 0 that
    /// `rax` gets.
    end: Known,
    on: usize,
    /// Where the return address is above `rsp` at the read, and the callers (behind their call) that take "nothing
    /// found". None: all callers do.
    callers: Option<(usize, [usize; 2])>,
}

const SEARCHES: [Search; 5] = [
    // Whether an object fits a query, for each hit of an explosion or a shot: its model is not in. "Does not fit".
    Search { read: (0x4AA_D563, 0x20, 0x01FE_58CE_4D26_A21F), field: 8, end: (0x4AA_D5E9, 0x15, 0x8A61_714A_B8C6_6B6F), on: 0x4AA_D5E9, callers: None },
    // The same of a part of an object whose archetype is gone.
    Search { read: (0x4BE_BB60, 0x10, 0xD526_8882_6437_DD9F), field: 0x650, end: (0x4BE_BBB1, 0xD, 0x874A_5405_1E7E_2B41), on: 0x4BE_BBB1, callers: None },
    // The best of the ground hits under a point, where their array was given back. The end answers "the first", which only
    // these two callers read next, each at one of the two reads below. (The end is known to its `ret`: it says how far
    // above the return address is.)
    Search { read: (0x33A_DB05, 0x16, 0xA296_BEDB_5875_F0AE), field: 0x30, end: (0x33A_DEE9, 0x72, 0xE16A_6400_0790_ED19), on: 0x33A_DEE9, callers: Some((0x178, [0x33A_E34D, 0x33A_E997])) },
    // The ground under a point from those hits: "no ground".
    Search { read: (0x33A_E9A0, 0x27, 0x622C_8A32_AEE0_5127), field: 8, end: (0x33A_E9D9, 0xC, 0x509E_DADE_4B6A_6648), on: 0x33A_E9D9, callers: None },
    // The same in the function around it, which then empties the query.
    Search { read: (0x33A_E356, 0x27, 0x622C_8A32_AEE0_5127), field: 8, end: (0x33A_E304, 0x9, 0xE4C8_61E2_CF55_D2F1), on: 0x33A_E309, callers: None },
];

/// The path finding's: the look-up of the node's region with both reads behind it; the title's own way to the second pass
/// for a node without links; and that pass with the function's end behind it. Of the registers the pass takes only `rdi`,
/// which is at both reads what it was before the first link.
const PATH: [Known; 3] =
    [(0x145_6DF9, 0x34, 0x70F5_B07A_E5D4_746B), (0x145_6DB0, 0xC, 0x9C97_3954_21D0_23D1), (PATH_ON, 0x158, 0x8A47_9A50_A16B_1610)];
/// `mov rax, [rax + 10h]`, the region's links, and `mov eax, [rax + rcx + 4]`, one of them.
const PATH_READS: [usize; 2] = [0x145_6E11, 0x145_6E15];
/// The second pass.
const PATH_ON: usize = 0x145_715D;

/// Whether a read of `address` at `at` is one of the two with nothing there, `rax` and `rcx` being what it was made of.
fn no_region(at: usize, address: usize, rax: u64, rcx: u64) -> bool {
    let of_nothing = [0x10, (rcx as usize).wrapping_add(4)];
    rax == 0 && PATH_READS.iter().zip(of_nothing).any(|read| read == (&at, address))
}

/// What the switch's `value` asks for: the scripts and searches, and the path finding's. None: a word it does not know.
fn asked(value: &str) -> Option<[bool; 2]> {
    let mut asked = [false; 2];
    for word in value.split(',').map(str::trim) {
        match word {
            "1" => asked[0] = true,
            "path" => asked[1] = true,
            "" | "0" => {}
            _ => return None,
        }
    }
    Some(asked)
}

/// What the thread goes on with behind a script's read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gives {
    /// 0 in the register of this number.
    Zero(u8),
    /// The flags of comparing the low half of the register of this number with 0.
    ComparedWithZero(u8),
}

/// A script's read: its place, its length, what it gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScriptRead {
    at: usize,
    len: usize,
    gives: Gives,
}

/// The read that `code` begins with, at `at`: a load into a whole register, or a 32-bit compare of one with memory. None:
/// anything else.
fn script_read(at: usize, code: &[u8]) -> Option<ScriptRead> {
    let i = Decoder::new(64, code, DecoderOptions::NONE).decode();
    let register = i.op0_register();
    // (A write to a register's low half clears its upper one; one to 8 or 16 bits would not.)
    let whole = register.is_gpr32() || register.is_gpr64();
    if i.op_count() != 2 || i.op1_kind() != OpKind::Memory || !whole || i.segment_prefix() != Register::None {
        return None;
    }
    let number = register.full_register().number() as u8;
    let gives = match i.mnemonic() {
        Mnemonic::Mov | Mnemonic::Movzx | Mnemonic::Movsx => Gives::Zero(number),
        Mnemonic::Cmp if register.is_gpr32() => Gives::ComparedWithZero(number),
        _ => return None,
    };
    Some(ScriptRead { at, len: i.len(), gives })
}

/// `cmp a, 0`: no carry, no overflow, no borrow from the low four bits; parity, zero and sign are `a`'s own.
fn compared_with_zero(a: u32) -> u32 {
    u32::from((a as u8).count_ones().is_multiple_of(2)) << 2 | u32::from(a == 0) << 6 | (a >> 31) << 7
}

#[cfg(windows)]
pub use handler::at_start;
#[cfg(windows)]
pub(crate) use handler::{answer, note};

#[cfg(windows)]
mod handler {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use windows_sys::Win32::Foundation::{EXCEPTION_ACCESS_VIOLATION, GetLastError, SetLastError};
    use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD};

    use super::{
        Gives, NOTHING_BELOW, PATH, PATH_ON, PATH_READS, SCRIPT_READS, SEARCHES, SWITCH, ScriptRead, asked, compared_with_zero, no_region,
        script_read,
    };
    use crate::crash::{CMP_FLAGS, gpr};
    use crate::more_guards::holds;

    /// The mapped image, its script reads in the order of their places (none: only the path finding's are answered), and
    /// whether the path finding's are.
    pub(super) struct Image {
        pub(super) base: usize,
        pub(super) script: Vec<ScriptRead>,
        pub(super) path: bool,
    }

    /// None without the switch, or with other code.
    pub(super) static IMAGE: OnceLock<Image> = OnceLock::new();
    pub(super) static ANSWERED: AtomicU64 = AtomicU64::new(0);

    /// Has the reads answered in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None`
    /// without the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        let value = value?;
        let Some([scripts, path]) = asked(value) else {
            return Some(format!("not applied: {value:?} is not 1, path or both"));
        };
        if !(scripts || path) {
            return None;
        }
        // SAFETY: the caller's promise.
        Some(match unsafe { Image::of(base, size, scripts, path) } {
            Ok(image) => {
                let _ = IMAGE.set(image);
                let mut on = Vec::new();
                if scripts {
                    on.push(format!("{} reads of scripts and {} of searches", SCRIPT_READS.len(), SEARCHES.len()));
                }
                if path {
                    on.push(format!("{} of the path finding", PATH_READS.len()));
                }
                format!("on: {} are answered where nothing is there", on.join(" and "))
            }
            Err(why) => format!("not applied: {why}"),
        })
    }

    /// Whether the exception being dispatched on this thread was one of the reads: `context` then goes on behind it.
    pub(crate) fn answer(record: &EXCEPTION_RECORD, context: &mut CONTEXT) -> bool {
        let Some(at) = IMAGE.get().and_then(|image| image.answer(record, context)) else { return false };
        let times = ANSWERED.fetch_add(1, Relaxed) + 1;
        if times.is_power_of_two() {
            say(at, times);
        }
        true
    }

    #[cold]
    fn say(at: usize, times: u64) {
        // The title goes on behind this: its last error stays what it was.
        // SAFETY: this thread's own value.
        let error = unsafe { GetLastError() };
        let what = if PATH_READS.contains(&at) {
            "a path node's region is gone and its other links are left out"
        } else if SEARCHES.iter().any(|s| s.read.0 == at) {
            "a search had nothing to look at and finds nothing"
        } else {
            "a script's read gives 0"
        };
        tracing::warn!(times, "{SWITCH}: nothing is there at title+{at:#x}, which ends the title otherwise: {what} (times: since the start, of all places)");
        // SAFETY: as above.
        unsafe { SetLastError(error) };
    }

    /// A line for a crash report if anything was answered before: what ends the run may come from there.
    pub(crate) fn note() -> Option<String> {
        let times = ANSWERED.load(Relaxed);
        (times != 0).then(|| format!("  before this, {times} read(s) through a null address were answered ({SWITCH})\n"))
    }

    impl Image {
        /// # Safety
        /// As [`at_start`].
        unsafe fn of(base: usize, size: usize, scripts: bool, path: bool) -> Result<Self, String> {
            if path {
                // SAFETY: the caller's promise.
                unsafe { holds(&PATH, base, size) }?;
            }
            if !scripts {
                return Ok(Self { base, script: Vec::new(), path });
            }
            // SAFETY: the caller's promise.
            unsafe {
                holds(&SCRIPT_READS, base, size)?;
                for search in &SEARCHES {
                    holds(&[search.read, search.end], base, size)?;
                }
            }
            let mut script = Vec::with_capacity(SCRIPT_READS.len());
            for (at, len, _) in SCRIPT_READS {
                // SAFETY: inside the image, as `holds` found.
                let code = unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) };
                script.push(script_read(at, code).ok_or_else(|| format!("title+{at:#x} is no read"))?);
            }
            script.sort_unstable_by_key(|r| r.at);
            Ok(Self { base, script, path })
        }

        /// The place of the read that was answered.
        pub(super) fn answer(&self, record: &EXCEPTION_RECORD, context: &mut CONTEXT) -> Option<usize> {
            let [kind, address] = [record.ExceptionInformation[0], record.ExceptionInformation[1]];
            let a_read = record.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
                && record.NumberParameters >= 2
                && kind == 0
                && record.ExceptionAddress as u64 == context.Rip;
            if !a_read {
                return None;
            }
            let at = (context.Rip as usize).checked_sub(self.base)?;
            // (The address of a link far down the list is above 64 KiB; that it was made of 0 is seen by `rax`.)
            if self.path && no_region(at, address, context.Rax, context.Rcx) {
                context.Rip = (self.base + PATH_ON) as u64;
                return Some(at);
            }
            if address >= NOTHING_BELOW || self.script.is_empty() {
                return None;
            }
            if let Ok(n) = self.script.binary_search_by_key(&at, |r| r.at) {
                let read = self.script[n];
                match read.gives {
                    Gives::Zero(n) => *gpr(context, n) = 0,
                    Gives::ComparedWithZero(n) => {
                        let flags = compared_with_zero(*gpr(context, n) as u32);
                        context.EFlags = context.EFlags & !CMP_FLAGS | flags;
                    }
                }
                context.Rip += read.len as u64;
                return Some(at);
            }
            let search = SEARCHES.iter().find(|s| s.read.0 == at && s.field == address)?;
            if let Some((above, callers)) = search.callers {
                // SAFETY: the return address of the title's function that stands at this read, whose frame is known.
                let back = unsafe { ((context.Rsp as usize + above) as *const usize).read_unaligned() };
                if !callers.contains(&back.checked_sub(self.base)?) {
                    return None;
                }
            }
            context.Rax = 0;
            context.Rip = (self.base + search.on) as u64;
            Some(at)
        }
    }
}

/// All places in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    crate::more_guards::same(&SCRIPT_READS, code);
    for (at, len, _) in SCRIPT_READS {
        let read = script_read(at, code(at, len)).unwrap_or_else(|| panic!("title+{at:#x} is no read"));
        // Behind a compare comes `jae`, the way for "no such element".
        if matches!(read.gives, Gives::ComparedWithZero(_)) {
            let next = Decoder::new(64, &code(at, len)[read.len..], DecoderOptions::NONE).decode();
            assert_eq!(next.mnemonic(), Mnemonic::Jae, "{at:#x}");
        }
    }
    crate::more_guards::same(&PATH, code);
    // A node without links goes where the reads are answered to.
    let without_links = Decoder::with_ip(64, code(0x145_6DB6, 6), 0x145_6DB6, DecoderOptions::NONE).decode();
    assert_eq!((without_links.mnemonic(), without_links.near_branch64()), (Mnemonic::Je, PATH_ON as u64));
    for (at, displacement) in PATH_READS.into_iter().zip([0x10, 4]) {
        let i = Decoder::new(64, code(at, 8), DecoderOptions::NONE).decode();
        let read = (i.mnemonic(), i.op0_register().full_register(), i.memory_base(), i.memory_displacement64());
        assert_eq!(read, (Mnemonic::Mov, Register::RAX, Register::RAX, displacement), "{at:#x}");
    }
    for search in &SEARCHES {
        crate::more_guards::same(&[search.read, search.end], code);
        let i = Decoder::new(64, code(search.read.0, 16), DecoderOptions::NONE).decode();
        assert!((0..i.op_count()).any(|n| i.op_kind(n) == OpKind::Memory), "{:#x}", search.read.0);
        assert!((search.end.0..search.end.0 + search.end.1).contains(&search.on), "{:#x}", search.on);
        // The two callers call the function the read is in, right before where they go on.
        for back in search.callers.iter().flat_map(|(_, callers)| callers) {
            assert!(crate::callhook::is_call_to(code(back - 5, 5), back - 5, 0x33A_D9B0), "{back:#x}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encodings written here, not the title's: what is read and what is given.
    #[test]
    fn a_read_is_taken_for_what_it_gives() {
        let read = |code: &[u8]| script_read(0, code).map(|r| (r.len, r.gives));
        assert_eq!(read(&[0x44, 0x8B, 0x0E]), Some((3, Gives::Zero(9))), "mov r9d, [rsi]");
        assert_eq!(read(&[0x48, 0x0F, 0xBE, 0x1F]), Some((4, Gives::Zero(3))), "movsx rbx, byte ptr [rdi]");
        assert_eq!(read(&[0x3B, 0x77, 0x08]), Some((3, Gives::ComparedWithZero(6))), "cmp esi, [rdi+8]");
        for (what, code) in [
            ("mov [rsi], ecx", &[0x89, 0x0E][..]),
            ("mov cx, [rsi]", &[0x66, 0x8B, 0x0E]),
            ("mov cl, [rsi]", &[0x8A, 0x0E]),
            ("cmp [rsi], ecx", &[0x39, 0x0E]),
            ("add ecx, [rsi]", &[0x03, 0x0E]),
            ("mov ecx, esi", &[0x8B, 0xCE]),
            ("mov ecx, gs:[rsi]", &[0x65, 0x8B, 0x0E]),
        ] {
            assert_eq!(read(code), None, "{what}");
        }
    }

    #[test]
    fn the_flags_are_those_of_a_compare_with_zero() {
        assert_eq!([0, 1, 3, 0x8000_0000, 0x100].map(compared_with_zero), [0x44, 0, 4, 0x84, 4]);
    }

    #[test]
    fn the_switch_is_a_list_of_two_words() {
        assert_eq!(["1", "path", " path , 1", "0", ""].map(asked), [[true, false], [false, true], [true, true], [false; 2], [false; 2]].map(Some));
        assert_eq!(["2", "1,paths", "on"].map(asked), [None; 3]);
    }

    #[test]
    fn a_link_is_looked_for_by_nothing_only_where_rax_is_0() {
        let [table, link] = PATH_READS;
        assert!(no_region(table, 0x10, 0, 0xD100) && no_region(link, 0xD104, 0, 0xD100) && no_region(link, 0x2_0004, 0, 0x2_0000));
        for (what, at, address, rax) in [
            ("a stale region", table, 0x10, 0x1000),
            ("another field", table, 0x18, 0),
            ("the table's address at the link's read", link, 0x10, 0),
            ("another place", PATH_ON, 0x10, 0),
        ] {
            assert!(!no_region(at, address, rax, 0xD100), "{what}");
        }
    }

    #[cfg(windows)]
    mod in_the_handler {
        use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
        use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD};

        use super::super::handler::{ANSWERED, IMAGE, Image, answer, note};
        use super::*;
        use crate::crash::gpr;

        const BASE: usize = 0x1_4000_0000;
        const READ: usize = 0x3DE_5030;
        const COMPARE: usize = 0x3DE_52CB;

        fn image() -> Image {
            let script = vec![
                ScriptRead { at: READ, len: 2, gives: Gives::Zero(2) },
                ScriptRead { at: COMPARE, len: 3, gives: Gives::ComparedWithZero(1) },
            ];
            Image { base: BASE, script, path: true }
        }

        /// A read of `address` at `at`, all registers `!0`, over `stack`.
        fn fault(address: usize, at: usize, stack: &[usize]) -> (EXCEPTION_RECORD, CONTEXT) {
            // SAFETY: integers, pointers and arrays of integers.
            let (mut record, mut context): (EXCEPTION_RECORD, CONTEXT) = unsafe { std::mem::zeroed() };
            record.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
            record.ExceptionAddress = (BASE + at) as *mut _;
            record.NumberParameters = 2;
            record.ExceptionInformation[1] = address;
            for n in 0..16 {
                *gpr(&mut context, n) = !0;
            }
            context.Rsp = stack.as_ptr() as u64;
            context.Rip = (BASE + at) as u64;
            context.EFlags = 0x8D5 | 0x202;
            (record, context)
        }

        #[test]
        fn a_scripts_read_gives_zero_and_goes_on_behind_itself() {
            let (record, mut c) = fault(0x2C, READ, &[]);
            assert_eq!(image().answer(&record, &mut c), Some(READ));
            assert_eq!((c.Rip, c.Rdx, c.Rcx, c.EFlags), ((BASE + READ + 2) as u64, 0, !0, 0x8D5 | 0x202));
            // !0 against a length of 0: not below, so the title's `jae` is taken; the other flags stay.
            let (record, mut c) = fault(8, COMPARE, &[]);
            assert_eq!(image().answer(&record, &mut c), Some(COMPARE));
            assert_eq!((c.Rip, c.Rcx, c.EFlags), ((BASE + COMPARE + 3) as u64, !0, 0x84 | 0x202));
        }

        #[test]
        fn only_reads_of_nothing_at_the_places_count() {
            type Change = fn(&mut EXCEPTION_RECORD, &mut CONTEXT);
            let changes: [(&str, bool, Change); 7] = [
                ("the last address with nothing", true, |r, _| r.ExceptionInformation[1] = 0xFFFF),
                ("an address that was good once", false, |r, _| r.ExceptionInformation[1] = 0x1_0000),
                ("a write", false, |r, _| r.ExceptionInformation[0] = 1),
                ("another exception", false, |r, _| r.ExceptionCode += 1),
                ("no details", false, |r, _| r.NumberParameters = 0),
                ("reported elsewhere", false, |r, _| r.ExceptionAddress = (BASE + READ + 2) as *mut _),
                ("a place that is not listed", false, |r, c| {
                    r.ExceptionAddress = (BASE + READ + 2) as *mut _;
                    c.Rip += 2;
                }),
            ];
            for (what, answered, change) in changes {
                let (mut record, mut c) = fault(0, READ, &[]);
                change(&mut record, &mut c);
                let was = c.Rip;
                assert_eq!(image().answer(&record, &mut c).is_some(), answered, "{what}");
                assert_eq!((c.Rip != was, c.Rdx == 0), (answered, answered), "{what}");
            }
        }

        #[test]
        fn a_search_goes_to_its_end_for_nothing_found() {
            let mut stack = [0x5555; 64];
            stack[0x178 / 8] = BASE + 0x33A_E34D;
            for search in &SEARCHES {
                let at = search.read.0;
                let (record, mut c) = fault(search.field, at, &stack);
                assert_eq!(image().answer(&record, &mut c), Some(at), "{at:#x}");
                assert_eq!((c.Rip, c.Rax, c.Rcx), ((BASE + search.on) as u64, 0, !0), "{at:#x}");
                let (record, mut c) = fault(search.field + 8, at, &stack);
                assert_eq!(image().answer(&record, &mut c), None, "{at:#x}: another field is no sign of nothing");
            }
            // A caller that would go on with "the first" hit.
            stack[0x178 / 8] = BASE + 0x33A_0000;
            let (record, mut c) = fault(0x30, 0x33A_DB05, &stack);
            assert_eq!(image().answer(&record, &mut c), None);
        }

        #[test]
        fn a_path_without_its_region_goes_on_with_the_second_pass() {
            for (at, address) in PATH_READS.into_iter().zip([0x10, 0x2_0004]) {
                let gone = || {
                    let (record, mut c) = fault(address, at, &[]);
                    (c.Rax, c.Rcx) = (0, 0x2_0000);
                    (record, c)
                };
                let (record, mut c) = gone();
                assert_eq!(image().answer(&record, &mut c), Some(at), "{at:#x}");
                assert_eq!((c.Rip, c.Rbx), ((BASE + PATH_ON) as u64, !0), "{at:#x}");
                let (record, mut c) = gone();
                assert_eq!(Image { path: false, ..image() }.answer(&record, &mut c), None, "{at:#x}: not asked for");
                let (record, mut c) = fault(address, at, &[]);
                assert_eq!(image().answer(&record, &mut c), None, "{at:#x}: an address made of something else");
            }
        }

        /// Under Wine, the whole way: a function that reads through its argument, run with the crash handler there. Without
        /// the answer the test's process ends.
        #[test]
        fn a_function_goes_on_behind_its_read_of_nothing() {
            use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
            // mov eax, 7; mov eax, [rcx]; add eax, 2; ret.
            const CODE: [u8; 11] = [0xB8, 7, 0, 0, 0, 0x8B, 0x01, 0x83, 0xC0, 2, 0xC3];
            // SAFETY: memory of the test's own (left to the process), a whole function written into it.
            let function = unsafe {
                let page = VirtualAlloc(std::ptr::null(), CODE.len(), MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
                assert!(!page.is_null());
                page.copy_from_nonoverlapping(CODE.as_ptr(), CODE.len());
                page
            };
            let read = script_read(5, &CODE[5..]).unwrap();
            assert!(IMAGE.set(Image { base: function as usize, script: vec![read], path: false }).is_ok());
            crate::report_crashes();
            assert_eq!(note(), None);
            // SAFETY: the function above.
            let run = unsafe { std::mem::transmute::<*mut u8, extern "system" fn(*const u32) -> u32>(function) };
            assert_eq!((run(&40), run(std::ptr::null()), run(0x2C as *const u32)), (42, 2, 2));
            assert_eq!(ANSWERED.load(std::sync::atomic::Ordering::Relaxed), 2);
            assert!(note().is_some_and(|line| line.contains(" 2 read(s)")));
            let (record, mut c) = fault(0, READ, &[]);
            assert!(!answer(&record, &mut c), "another image's");
        }
    }
}
