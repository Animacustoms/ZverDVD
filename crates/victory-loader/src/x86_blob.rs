//! mac: routines of ours in x86-64 code that the native ARM64 build of the program (ARM64EC) keeps as bytes.
//!
//! The title stays x86-64 code in that build, and some of what it is made to call has to be x86-64 code too: a routine
//! that keeps every register as the title left it, that returns to an address of its own choosing, or that is entered in
//! the middle of an instruction's work. The x86-64 build has those in assembly (`global_asm!`). This build cannot, so
//! `tools/macos/x86-blobs.py` assembles the same text and writes the bytes down (the files beside this one, and
//! `apps/victory/src/record_threads/x86_blob.rs`), and [`place`] puts them in executable memory: memory outside the
//! image's map of native code is x86-64 code to the translator, whoever jumps there. (That much is the WinMac port's way
//! for its smaller stubs, ab50fd9 and f788711, GPL-3.0-or-later; the code here is ours.)
//!
//! The bytes are one piece that asks for no address: what they call of the program's, and the words of the program's
//! they read, are words after the code (`victory_slot_<name>`), filled in here. A function of the program's called so
//! is native code, and the system takes the call over the border by that function's entry thunk.
//!
//! In the x86-64 build nothing uses this but the tests, which run the same bytes in place of the assembly.

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

pub(crate) mod after;
pub(crate) mod batch_wait;
pub(crate) mod first_level;
pub(crate) mod instance_list;
#[cfg(test)]
pub(crate) mod kept_registers;
pub(crate) mod replay;
pub(crate) mod silent_lock;
pub(crate) mod stale_job;

/// What `tools/macos/x86-blobs.py` writes of one `global_asm!`.
pub struct Blob {
    /// The code, and after it the words it reads (each 8 bytes, 0 here).
    pub code: &'static [u8],
    /// Its global labels and where they are in `code`: `victory_blob_start`, `victory_blob_end` (the end of the
    /// instructions), a `victory_slot_<name>` for each word, and the routines' own names.
    pub labels: &'static [(&'static str, usize)],
    /// The unwinding data (`UNWIND_INFO`) of the one procedure the code is, from its start to its end; empty where the
    /// assembly has none.
    pub unwind: &'static [u8],
}

/// A [`Blob`] in executable memory.
pub struct Placed {
    base: usize,
    blob: &'static Blob,
}

impl Placed {
    /// The address of the routine `label`.
    pub fn at(&self, label: &str) -> Option<usize> {
        self.blob.labels.iter().find(|(name, _)| *name == label).map(|(_, at)| self.base + at)
    }
}

/// `RUNTIME_FUNCTION` of x86-64 code.
#[repr(C)]
struct RuntimeFunction {
    begin: u32,
    end: u32,
    unwind: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn RtlAddFunctionTable(table: *const RuntimeFunction, count: u32, base: u64) -> u8;
}

const SLOT: &str = "victory_slot_";

/// Puts `blob` in memory of its own, with each of its words filled in from `words` (the name without `victory_slot_`,
/// and the value), and tells the system of its unwinding data. Placed, the memory is never given back. An error says
/// what was missing; the memory is given back then, and nobody has had its address.
pub fn place(blob: &'static Blob, words: &[(&str, u64)]) -> Result<Placed, String> {
    let label = |name: &str| blob.labels.iter().find(|(label, _)| *label == name).map(|(_, at)| *at);
    let asked: Vec<&str> = blob.labels.iter().filter_map(|(name, _)| name.strip_prefix(SLOT)).collect();
    if asked.len() != words.len() || asked.iter().any(|name| words.iter().filter(|(given, _)| given == name).count() != 1) {
        return Err(format!("x86-64 code asks for the words {asked:?}, given {:?}", words.iter().map(|w| w.0).collect::<Vec<_>>()));
    }
    let (Some(start), Some(end)) = (label("victory_blob_start"), label("victory_blob_end")) else {
        return Err("x86-64 code without its start and end".into());
    };
    let code = blob.code.len();
    if start != 0 || end > code || code % 8 != 0 || blob.labels.iter().any(|(name, at)| name.starts_with(SLOT) && (*at < end || at + 8 > code)) {
        return Err("x86-64 code whose words are not after it".into());
    }
    let size = code + blob.unwind.len();
    // SAFETY: a fresh allocation of ours, written within its size and then made executable; the table handed to the
    // system is leaked, and names offsets inside the allocation.
    unsafe {
        let base = VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
        if base == 0 {
            return Err("no memory for x86-64 code".into());
        }
        std::ptr::copy_nonoverlapping(blob.code.as_ptr(), base as *mut u8, code);
        for (name, value) in words {
            let at = label(&format!("{SLOT}{name}")).expect("checked above");
            ((base + at) as *mut u64).write_unaligned(*value);
        }
        std::ptr::copy_nonoverlapping(blob.unwind.as_ptr(), (base + code) as *mut u8, blob.unwind.len());
        let mut was = 0u32;
        if VirtualProtect(base as *const _, size, PAGE_EXECUTE_READ, &mut was) == 0 {
            VirtualFree(base as *mut _, 0, MEM_RELEASE);
            return Err("x86-64 code could not be made executable".into());
        }
        FlushInstructionCache(GetCurrentProcess(), base as *const _, size);
        if !blob.unwind.is_empty() {
            let table = Box::leak(Box::new(RuntimeFunction { begin: 0, end: end as u32, unwind: code as u32 }));
            if RtlAddFunctionTable(table, 1, base as u64) == 0 {
                VirtualFree(base as *mut _, 0, MEM_RELEASE);
                return Err("the system did not take the unwinding data of x86-64 code".into());
            }
        }
        Ok(Placed { base, blob })
    }
}

/// Whether `blob`'s instructions are those of `compiled`, the routine the x86-64 build's assembler made of the same
/// text: one for one the same instruction with the same registers, numbers and memory operands, every jump to the same
/// instruction, every address of a place in the routine itself to the same instruction. They may differ only where the
/// bytes cannot know an address: a call of a function of the program's (direct there, by a word here), and a word of
/// the program's read by its place (here a word after the code); and then each word after the code stands for the
/// function or word of the program's that `names` gives for it (the word's name without `victory_slot_`, and the
/// address the assembler's instruction is to name), every word is named and every word used. `Ok` with the number of
/// instructions, or where the first difference is.
///
/// # Safety
/// `compiled` is the start of that routine in this program's own code.
#[cfg(target_arch = "x86_64")]
pub unsafe fn same_as_compiled(blob: &Blob, compiled: *const u8, names: &[(&str, u64)]) -> Result<usize, String> {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind};
    let label = |name: &str| blob.labels.iter().find(|(label, _)| *label == name).map(|(_, at)| *at);
    let end = label("victory_blob_end").ok_or("no end")?;
    let words: Vec<u64> = blob.labels.iter().filter(|(name, _)| name.starts_with(SLOT)).map(|(_, at)| *at as u64).collect();
    // SAFETY: the routine is no shorter than the bytes by more than a byte for each call of ours, and stands in the
    // program's code, which goes on past it.
    let theirs = unsafe { std::slice::from_raw_parts(compiled, end) };
    let there = compiled as u64;
    let (mut a, mut b) = (Decoder::with_ip(64, theirs, there, DecoderOptions::NONE), Decoder::with_ip(64, &blob.code[..end], 0, DecoderOptions::NONE));
    let (mut starts, mut jumps, mut n) = (Vec::new(), Vec::new(), 0usize);
    // Each use of a word: the word, and what the assembler's instruction names there.
    let mut named: Vec<(u64, u64)> = Vec::new();
    while (b.ip() as usize) < end {
        let at = (a.ip() - there, b.ip());
        starts.push(at);
        let (x, y) = (a.decode(), b.decode());
        let nth = n;
        let differ = |what: &str| Err(format!("instruction {nth}, at +{:#x} of the bytes and +{:#x} of the assembler's: {what}", at.1, at.0));
        if x.is_invalid() || y.is_invalid() {
            return differ("not an instruction");
        }
        let by_word = |i: &iced_x86::Instruction| i.is_ip_rel_memory_operand() && words.contains(&i.ip_rel_memory_address());
        n += 1;
        // (A call by a word where the assembler's is a direct call. Where the assembly itself calls by a word of the
        // program's, the two are one instruction, held to each other below.)
        if y.mnemonic() == Mnemonic::Call && by_word(&y) && !(x.mnemonic() == Mnemonic::Call && x.op_kind(0) == OpKind::Memory) {
            if x.mnemonic() != Mnemonic::Call || x.op_kind(0) != OpKind::NearBranch64 {
                return differ("a call by a word, where the assembler's is no direct call");
            }
            named.push((y.ip_rel_memory_address(), x.near_branch_target()));
            continue;
        }
        if x.code() != y.code()
            || x.op_count() != y.op_count()
            || x.has_rep_prefix() != y.has_rep_prefix()
            || x.has_repne_prefix() != y.has_repne_prefix()
            || x.has_lock_prefix() != y.has_lock_prefix()
            || x.segment_prefix() != y.segment_prefix()
        {
            return differ("another instruction");
        }
        for i in 0..x.op_count() {
            if x.op_kind(i) != y.op_kind(i) {
                return differ("another kind of operand");
            }
            let same = match x.op_kind(i) {
                OpKind::Register => x.op_register(i) == y.op_register(i),
                OpKind::NearBranch64 => {
                    jumps.push((x.near_branch_target().wrapping_sub(there), y.near_branch_target()));
                    true
                }
                OpKind::Memory if by_word(&y) => {
                    named.push((y.ip_rel_memory_address(), x.ip_rel_memory_address()));
                    x.is_ip_rel_memory_operand()
                }
                // (A place in the routine itself, as `lea r11, [rip + 2f]`: the same instruction in both, as a jump's.)
                OpKind::Memory if y.is_ip_rel_memory_operand() => {
                    jumps.push((x.ip_rel_memory_address().wrapping_sub(there), y.ip_rel_memory_address()));
                    x.is_ip_rel_memory_operand()
                }
                OpKind::Memory => {
                    !x.is_ip_rel_memory_operand()
                        && (x.memory_base(), x.memory_index(), x.memory_index_scale(), x.memory_displacement64())
                            == (y.memory_base(), y.memory_index(), y.memory_index_scale(), y.memory_displacement64())
                }
                OpKind::Immediate8
                | OpKind::Immediate8_2nd
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64 => x.immediate(i) == y.immediate(i),
                // (What a string instruction names by itself: the instruction is the same one.)
                _ => true,
            };
            if !same {
                return differ("another operand");
            }
        }
    }
    if let Some((x, y)) = jumps.iter().find(|jump| !starts.contains(jump)) {
        return Err(format!("a jump to +{y:#x} of the bytes is to +{x:#x} of the assembler's, which is not the same instruction"));
    }
    // Each word is the one thing of the program's it is named for, wherever it is used; and each is used.
    for (name, word) in blob.labels.iter().filter_map(|(name, at)| name.strip_prefix(SLOT).map(|name| (name, *at as u64))) {
        let Some((_, is)) = names.iter().find(|(given, _)| *given == name) else {
            return Err(format!("the word {name} is not among the names given"));
        };
        let mut uses = named.iter().filter(|(used, _)| *used == word).peekable();
        if uses.peek().is_none() {
            return Err(format!("the word {name} is used by no instruction"));
        }
        if let Some((_, other)) = uses.find(|(_, theirs)| theirs != is) {
            return Err(format!("the word {name} stands where the assembler's instruction names {other:#x}, not {is:#x}"));
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each blob is whole: start, end, words after the code, as [`place`] asks.
    #[test]
    fn the_blobs_are_whole() {
        for blob in [&after::AFTER, &replay::REPLAY] {
            let at = |name: &str| blob.labels.iter().find(|(label, _)| *label == name).map(|(_, at)| *at);
            assert_eq!(at("victory_blob_start"), Some(0));
            let end = at("victory_blob_end").expect("an end");
            assert!(end <= blob.code.len() && blob.code.len() % 8 == 0);
            let words: Vec<_> = blob.labels.iter().filter(|(name, _)| name.starts_with(SLOT)).collect();
            assert!(!words.is_empty());
            for (name, at) in words {
                assert!(*at >= end && blob.code[*at..*at + 8] == [0; 8], "{name}");
            }
        }
        assert!(after::AFTER.unwind.is_empty() && !replay::REPLAY.unwind.is_empty());
    }

    /// A word that is missing, or one too many, places nothing.
    #[test]
    fn a_wrong_list_of_words_is_refused() {
        assert!(place(&after::AFTER, &[("enter", 1)]).is_err());
        assert!(place(&after::AFTER, &[("enter", 1), ("leave", 2), ("more", 3)]).is_err());
        assert!(place(&after::AFTER, &[("enter", 1), ("enter", 2)]).is_err());
    }

    /// Placed, the words hold what was given and the labels are addresses inside.
    #[test]
    fn placed_words_and_labels() {
        let placed = place(&after::AFTER, &[("leave", 0x1122_3344_5566_7788), ("enter", 0x0102_0304_0506_0708)]).expect("placed");
        let thunk = placed.at("victory_after_thunk").expect("the thunk");
        assert_eq!(thunk, placed.base);
        // SAFETY: the allocation just made, readable.
        unsafe {
            assert_eq!((placed.at("victory_slot_enter").unwrap() as *const u64).read_unaligned(), 0x0102_0304_0506_0708);
            assert_eq!((placed.at("victory_slot_leave").unwrap() as *const u64).read_unaligned(), 0x1122_3344_5566_7788);
            assert_eq!(std::slice::from_raw_parts(thunk as *const u8, 4), &after::AFTER.code[..4]);
        }
        assert!(placed.at("no such").is_none());
    }
}
