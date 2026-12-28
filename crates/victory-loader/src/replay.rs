//! mac (`VICTORY_RECORD_THREADS=6..8`, off unless set; the plan's step 2):
//! from the fork of the same base (larp 317dda4c, GPL-3.0-or-later,
//! crates/larp-loader/src/replay.rs), as it is there but for the thunk's
//! name. Nothing here runs unless the installation
//! (`apps/victory/src/record_threads/install.rs`) places it.
//!
//! A title function run again for threads the title was not built for.
//!
//! The title keeps a copy of its render state per recording thread ("slot")
//! and its state setters have two ways through them: on a recording thread
//! (a flag byte in the thread's TLS block is 1) a setter changes that
//! thread's slot, found by an index byte beside the flag; on any other
//! thread it changes every slot, with code written out for the slots the
//! build has. Slots added behind the title's back are reached by the first
//! way and not by the second.
//!
//! So each such function is detoured to a thunk. On a recording thread the
//! thunk is a jump to the function. Elsewhere it first calls the function
//! once for every added slot with the thread's TLS bytes saying "recording
//! thread, that slot", so the function does for the added slot what it is
//! about to do for the title's own, by its own code; then, with the bytes
//! as they were, it calls it as the title did, last, so that what the
//! function leaves in the calling thread's own state is what the title
//! leaves there. Functions the function calls meanwhile see the same bytes
//! and follow. A detoured function entered while another one's call is
//! under way on the thread (flag 0) is not run again by itself: the outer
//! one's added runs went through it, once per slot.
//!
//! Some setters store to the calling thread's slot only and mark every
//! slot dirty. Those are not run again: the thunk sets their dirty bits in
//! the added slots' words after the call.
//!
//! What must hold of a function for this to be the same as a longer loop in
//! it is the caller's to know: that it does nothing else that a repeat with
//! the same arguments would change.
//!
//! The thunk passes on rcx, rdx, r8, r9, r10, xmm0 to xmm3 and eight
//! stack arguments, afresh for each run, and returns the last run's rax and
//! xmm0.

use std::cell::Cell;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use iced_x86::{Decoder, DecoderOptions, FlowControl};
use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::crossings::{self, Kind};
use crate::detour::{DetourError, detour};

/// The most slots that can be added.
pub const MAX_ADDED: usize = 16;

/// Where the thread's TLS array holds the title's block (the index by 8),
/// and the offsets in the block of the flag and the index bytes.
static TLS_SLOT: AtomicUsize = AtomicUsize::new(0);
static FLAG_AT: AtomicUsize = AtomicUsize::new(0);
static INDEX_AT: AtomicUsize = AtomicUsize::new(0);
/// [`replay_bytes`] has been called: the thunk's bytes of the native ARM64 build copy two of those words when they are
/// placed, and are not placed before.
static BYTES_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The index byte of each added slot's thread, and how many there are.
static ADDED: [AtomicU8; MAX_ADDED] = [const { AtomicU8::new(0) }; MAX_ADDED];
static ADDED_COUNT: AtomicUsize = AtomicUsize::new(0);
/// Calls that were run again (diagnostics).
static REPLAYED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Detoured functions under way on this thread with the flag 0, and the
    /// index byte the thread had before its first added run.
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// The number of added slots captured by the outermost `begin`.
    static ADDED_SNAPSHOT: Cell<usize> = const { Cell::new(0) };
    static INDEX_WAS: Cell<u8> = const { Cell::new(0) };
    /// The thread's two bytes are an added slot's now.
    static FAKED: Cell<bool> = const { Cell::new(false) };
}

/// Where the three rows of the slots' dirty words are (a word per slot).
static DIRTY_ROWS: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// A detoured function: what runs it as it was. The thunk reads this at +0.
#[repr(C)]
struct Entry {
    original: AtomicUsize,
    /// Not 0: the function is not run again; these bits are set in the
    /// added slots' dirty words after it instead (off a recording thread it
    /// stores to the first slot only and marks every slot).
    dirty: u32,
}

/// The calling thread's block of the title's static TLS.
fn block() -> usize {
    let array: usize;
    // SAFETY: reads the TEB's pointer to the calling thread's TLS array.
    #[cfg(target_arch = "x86_64")]
    unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    #[cfg(target_arch = "arm64ec")]
    unsafe { std::arch::asm!("ldr {}, [x18, #0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
    // SAFETY: the array has a slot for every TLS index of the process.
    unsafe { ((array + TLS_SLOT.load(Ordering::Relaxed)) as *const usize).read() }
}

/// Called by the thunk with the flag 0, before the function's first run:
/// how many more runs follow it.
extern "C" fn begin(entry: *const Entry) -> u32 {
    // SAFETY: an entry of `replay_install`, never freed.
    if unsafe { (*entry).dirty } != 0 {
        // Not a call under way in the sense of the others: what it calls
        // is run again as if called by itself.
        crossings::count(Kind::Once);
        return 0;
    }
    let depth = DEPTH.get();
    DEPTH.set(depth + 1);
    if depth > 0 {
        crossings::count(Kind::Once);
        return 0;
    }
    let added = snapshot_added_count() as u32;
    crossings::count(if added == 0 { Kind::Once } else { Kind::Again });
    added
}

fn snapshot_added_count() -> usize {
    let count = ADDED_COUNT.load(Ordering::Acquire);
    ADDED_SNAPSHOT.with(|snapshot| snapshot.set(count));
    count
}

fn replay_slot(left: u32) -> Option<usize> {
    ADDED_SNAPSHOT.with(|snapshot| snapshot.get().checked_sub(left as usize))
}

/// Before each added run (`left` of them still to make, this one counted):
/// the thread's bytes say it records for that slot.
extern "C" fn pass(_entry: *const Entry, left: u32) {
    let Some(slot) = replay_slot(left) else {
        return;
    };
    let block = block();
    // SAFETY: the title's TLS block of this thread, which a thread running
    // title code has, at the offsets of the title's two bytes.
    unsafe {
        let index = (block + INDEX_AT.load(Ordering::Relaxed)) as *mut u8;
        if slot == 0 {
            INDEX_WAS.set(index.read());
            FAKED.set(true);
            REPLAYED.fetch_add(1, Ordering::Relaxed);
        }
        index.write(ADDED[slot].load(Ordering::Relaxed));
        ((block + FLAG_AT.load(Ordering::Relaxed)) as *mut u8).write(1);
    }
}

/// After the added runs, before the function runs as the title called it
/// (last, so what it leaves in the calling thread's own state is what the
/// title left there): the thread's two bytes as they were.
extern "C" fn restore(_entry: *const Entry) {
    if !FAKED.replace(false) {
        return;
    }
    let block = block();
    // SAFETY: as in `pass`.
    unsafe {
        ((block + INDEX_AT.load(Ordering::Relaxed)) as *mut u8).write(INDEX_WAS.get());
        ((block + FLAG_AT.load(Ordering::Relaxed)) as *mut u8).write(0);
    }
}

extern "C" fn end(entry: *const Entry) {
    // SAFETY: an entry of `replay_install`, never freed.
    let dirty = unsafe { (*entry).dirty };
    if dirty == 0 {
        let depth = DEPTH.get() - 1;
        DEPTH.set(depth);
        if depth == 0 {
            ADDED_SNAPSHOT.with(|snapshot| snapshot.set(0));
        }
        return;
    }
    for added in &ADDED[..ADDED_COUNT.load(Ordering::Acquire)] {
        let slot = added.load(Ordering::Relaxed) as usize + 1;
        for row in &DIRTY_ROWS {
            // SAFETY: a dirty word of an added slot, in memory the caller
            // of `replay_dirty` keeps for good; its thread clears bits in
            // it meanwhile.
            unsafe { (*((row.load(Ordering::Relaxed) + slot * 4) as *const std::sync::atomic::AtomicU32)).fetch_or(dirty, Ordering::Relaxed) };
        }
    }
}

/// One run of the function at [rbx] with the arguments the thunk saved.
macro_rules! run {
    () => {
        "
        lea rsi, [rbp + 0x30]
        lea rdi, [rsp + 0x20]
        mov ecx, 8
        rep movsq
        mov rcx, [rsp + 0x80]
        mov rdx, [rsp + 0x88]
        mov r8, [rsp + 0x90]
        mov r9, [rsp + 0x98]
        mov r10, [rsp + 0xA0]
        movaps xmm0, [rsp + 0xB0]
        movaps xmm1, [rsp + 0xC0]
        movaps xmm2, [rsp + 0xD0]
        movaps xmm3, [rsp + 0xE0]
        call qword ptr [rbx]
        "
    };
}

// In: r11 = the function's `Entry`; everything else as the function's
// caller left it. rax and r11 carry nothing between functions in the
// title's calling convention.
#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    concat!(
        "
        .globl victory_replay_thunk
        .def victory_replay_thunk; .scl 2; .type 32; .endef
        .seh_proc victory_replay_thunk
    victory_replay_thunk:
        mov rax, gs:[0x58]
        test rax, rax
        jz 5f
        add rax, [rip + {tls_slot}]
        mov rax, [rax]
        test rax, rax
        jz 5f
        add rax, [rip + {flag_at}]
        cmp byte ptr [rax], 0
        jne 5f
        jmp 2f
    5:
        jmp qword ptr [r11]
    2:
        push rbp
        .seh_pushreg rbp
        mov rbp, rsp
        .seh_setframe rbp, 0
        push rbx
        .seh_pushreg rbx
        push rsi
        .seh_pushreg rsi
        push rdi
        .seh_pushreg rdi
        push r12
        .seh_pushreg r12
        sub rsp, 0x100
        .seh_stackalloc 0x100
        .seh_endprologue
        mov [rsp + 0x80], rcx
        mov [rsp + 0x88], rdx
        mov [rsp + 0x90], r8
        mov [rsp + 0x98], r9
        mov [rsp + 0xA0], r10
        movaps [rsp + 0xB0], xmm0
        movaps [rsp + 0xC0], xmm1
        movaps [rsp + 0xD0], xmm2
        movaps [rsp + 0xE0], xmm3
        mov rbx, r11
        mov rcx, rbx
        call {begin}
        mov r12d, eax
    3:
        test r12d, r12d
        jz 4f
        mov rcx, rbx
        mov edx, r12d
        call {pass}
        ",
        run!(),
        "
        dec r12d
        jmp 3b
    4:
        mov rcx, rbx
        call {restore}
        ",
        run!(),
        "
        mov [rsp + 0xA8], rax
        movaps [rsp + 0xF0], xmm0
        mov rcx, rbx
        call {end}
        mov rax, [rsp + 0xA8]
        movaps xmm0, [rsp + 0xF0]
        add rsp, 0x100
        pop r12
        pop rdi
        pop rsi
        pop rbx
        pop rbp
        ret
        .seh_endproc
        "
    ),
    tls_slot = sym TLS_SLOT,
    flag_at = sym FLAG_AT,
    begin = sym begin,
    pass = sym pass,
    restore = sym restore,
    end = sym end,
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    fn victory_replay_thunk();
}

/// The thunk's address. In the native ARM64 build (ARM64EC) it is the same assembly as bytes in executable memory
/// (`crate::x86_blob`), placed at the first call with the two words [`replay_bytes`] has set by then; `None` if that
/// could not be done, and said.
fn thunk() -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    if !as_bytes() {
        return Some(victory_replay_thunk as *const () as usize);
    }
    let place = || {
        if !BYTES_SAID.load(Ordering::Relaxed) {
            tracing::error!("the thunk that runs a setter again for the added threads: asked for before the thread's bytes were said (replay_bytes)");
            return None;
        }
        let words = [
            ("tls_slot", TLS_SLOT.load(Ordering::Relaxed) as u64),
            ("flag_at", FLAG_AT.load(Ordering::Relaxed) as u64),
            ("begin", begin as *const () as u64),
            ("pass", pass as *const () as u64),
            ("restore", restore as *const () as u64),
            ("end", end as *const () as u64),
        ];
        crate::x86_blob::place(&crate::x86_blob::replay::REPLAY, &words)
            .inspect_err(|why| tracing::error!("the thunk that runs a setter again for the added threads: {why}"))
            .ok()
            .and_then(|placed| placed.at("victory_replay_thunk"))
    };
    // (A test sets its own two words, so each of its installations has bytes of its own.)
    #[cfg(test)]
    return place();
    #[cfg(not(test))]
    {
        static PLACED: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
        *PLACED.get_or_init(place)
    }
}

/// [`replay_bytes`], and whether the thunk is there. In the native ARM64 build its bytes have to be placed, with those
/// two words in them, and the log says why they could not be: for an installation to ask before it changes anything.
pub fn ready(tls_index: u32, flag_at: usize, index_at: usize) -> bool {
    replay_bytes(tls_index, flag_at, index_at);
    thunk().is_some()
}

// Tests of the x86-64 build: the thread takes the thunk as the native ARM64 build has it.
#[cfg(all(test, target_arch = "x86_64"))]
thread_local! {
    pub(crate) static AS_BYTES: Cell<bool> = const { Cell::new(false) };
}

#[cfg(target_arch = "x86_64")]
fn as_bytes() -> bool {
    #[cfg(test)]
    return AS_BYTES.get();
    #[cfg(not(test))]
    false
}

/// The first whole instructions of the function at `target`, five bytes or
/// more, with the offsets of the 32-bit fields that are relative to the
/// instruction's end (RIP-relative operands, direct calls): what a detour
/// displaces. `None` if they hold a branch, or if code of the function up
/// to `end` branches into them.
///
/// # Safety
/// `[target, end)` is mapped code that starts at an instruction.
unsafe fn displaced(target: usize, end: usize) -> Option<(Vec<u8>, Vec<usize>)> {
    let code_len = end.checked_sub(target)?;
    if target == 0 || code_len < 5 {
        return None;
    }
    // SAFETY: by contract, `[target, end)` is mapped code.
    let code = unsafe { std::slice::from_raw_parts(target as *const u8, code_len) };
    displaced_in(code, target as u64)
}

fn displaced_in(code: &[u8], target: u64) -> Option<(Vec<u8>, Vec<usize>)> {
    if code.len() < 5 {
        return None;
    }
    let mut decoder = Decoder::with_ip(64, code, target, DecoderOptions::NONE);
    let mut len = 0;
    let mut relative = Vec::new();
    while len < 5 {
        if !decoder.can_decode() {
            return None;
        }
        let ins = decoder.decode();
        if ins.is_invalid() {
            return None;
        }
        let offsets = decoder.get_constant_offsets(&ins);
        match ins.flow_control() {
            FlowControl::Next => {
                if ins.is_ip_rel_memory_operand() {
                    if offsets.displacement_size() != 4 {
                        return None;
                    }
                    relative.push(len + offsets.displacement_offset());
                }
            }
            // `call rel32`: its field is aimed like a RIP-relative one.
            FlowControl::Call if ins.len() == 5 && code[len] == 0xE8 => relative.push(len + 1),
            _ => return None,
        }
        len += ins.len();
    }
    let displaced_end = target.checked_add(len as u64)?;
    while decoder.can_decode() {
        let ins = decoder.decode();
        if ins.is_invalid() {
            break;
        }
        if matches!(ins.flow_control(), FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch) {
            let to = ins.near_branch_target();
            if to >= target && to < displaced_end {
                return None;
            }
        }
    }
    Some((code[..len].to_vec(), relative))
}

/// [`detour`] with the displaced instructions found by decoding the function
/// `[target, end)`: refused if its first five bytes hold a branch or are
/// branched into.
///
/// # Safety
/// As [`detour`]; `[target, end)` is a whole function of mapped code.
pub unsafe fn detour_found(target: usize, end: usize, hook: usize, original: &AtomicUsize) -> Result<(), DetourError> {
    // SAFETY: by contract.
    unsafe {
        match displaced(target, end) {
            Some((bytes, relative)) => detour(target, &bytes, &relative, hook, original),
            None => Err(DetourError::OtherCode(target)),
        }
    }
}

/// Says which TLS bytes the thunk and its helpers read: the title's TLS
/// index, and the offsets of the flag and the index bytes in its block.
pub fn replay_bytes(tls_index: u32, flag_at: usize, index_at: usize) {
    BYTES_SAID.store(true, Ordering::Relaxed);
    TLS_SLOT.store(tls_index as usize * 8, Ordering::Relaxed);
    FLAG_AT.store(flag_at, Ordering::Relaxed);
    INDEX_AT.store(index_at, Ordering::Relaxed);
}

/// The index bytes of the added slots' threads: from now on a detoured
/// function called off the recording threads runs once more for each.
pub fn replay_for(index_bytes: &[u8]) {
    let count = index_bytes.len().min(MAX_ADDED);
    for (slot, &byte) in ADDED.iter().zip(&index_bytes[..count]) {
        slot.store(byte, Ordering::Relaxed);
    }
    ADDED_COUNT.store(count, Ordering::Release);
}

/// Says where the three rows of the slots' dirty words are.
pub fn replay_dirty(rows: [usize; 3]) {
    for (to, row) in DIRTY_ROWS.iter().zip(rows) {
        to.store(row, Ordering::Relaxed);
    }
}

/// Calls run again since the process started.
pub fn replayed() -> usize {
    REPLAYED.load(Ordering::Relaxed)
}

/// Detours each function of `functions` (its start, its end, and the dirty
/// bits it sets in the added slots instead of running again, or 0) to the
/// replay thunk. Returns the ones that could not be detoured, with why.
/// [`replay_bytes`] is called first.
///
/// # Safety
/// Each range is a whole function of mapped title code; no title code runs
/// yet.
pub unsafe fn replay_install(functions: &[(usize, usize, u32)]) -> Vec<(usize, DetourError)> {
    // One stub per function: `mov r11, entry; mov rax, thunk; jmp rax`.
    const STUB: usize = 24;
    let Some(thunk) = thunk() else {
        return functions.iter().map(|&(target, ..)| (target, DetourError::NoRoom(target))).collect();
    };
    let entries: &'static [Entry] = Vec::leak(functions.iter().map(|&(.., dirty)| Entry { original: AtomicUsize::new(0), dirty }).collect());
    let bytes = (functions.len() * STUB).max(1);
    // SAFETY: a fresh allocation of ours.
    let stubs = unsafe { VirtualAlloc(std::ptr::null(), bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
    let mut failed = Vec::new();
    if stubs == 0 {
        return functions.iter().map(|&(target, ..)| (target, DetourError::NoRoom(target))).collect();
    }
    for (i, entry) in entries.iter().enumerate() {
        let mut code = [0xCCu8; STUB];
        code[..2].copy_from_slice(&[0x49, 0xBB]);
        code[2..10].copy_from_slice(&(entry as *const Entry as u64).to_le_bytes());
        code[10..12].copy_from_slice(&[0x48, 0xB8]);
        code[12..20].copy_from_slice(&(thunk as u64).to_le_bytes());
        code[20..22].copy_from_slice(&[0xFF, 0xE0]);
        // SAFETY: inside the allocation above, still writable.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), (stubs + i * STUB) as *mut u8, STUB) };
    }
    let mut old = 0u32;
    // SAFETY: the allocation above.
    unsafe {
        if VirtualProtect(stubs as *const _, bytes, PAGE_EXECUTE_READ, &mut old) == 0 {
            // The stubs are the hooks handed out below: an executable page
            // they must be, or the first call through them faults.
            return functions
                .iter()
                .map(|&(target, ..)| (target, DetourError::Protect(stubs)))
                .collect();
        }
        FlushInstructionCache(GetCurrentProcess(), stubs as *const _, bytes);
    }
    for (i, &(target, end, _)) in functions.iter().enumerate() {
        // SAFETY: a whole function of mapped code, by contract; the detour
        // displaces whole instructions with no branch among them and none
        // into them, found by decoding.
        let placed = unsafe {
            match displaced(target, end) {
                Some((bytes, relative)) => detour(target, &bytes, &relative, stubs + i * STUB, &entries[i].original),
                None => Err(DetourError::OtherCode(target)),
            }
        };
        if let Err(e) = placed {
            failed.push((target, e));
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests that set what every thread's thunk and its helpers read take turns.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    unsafe extern "C" {
        /// This program's own index in a thread's array of TLS blocks.
        static _tls_index: u32;
    }

    thread_local! {
        /// A thread's two bytes, as the title has them in its TLS block: the flag, then the index.
        static TWO: Cell<[u8; 2]> = const { Cell::new([0, 7]) };
    }

    /// A function detoured to the thunk, called off a recording thread, runs once for each added slot with that slot's
    /// index byte in the thread's and the flag set, then once as it was called; the caller gets that last run's answer
    /// and finds its two bytes as they were. On a recording thread (the flag set) it runs once.
    fn runs_again() {
        let two = TWO.with(|two| two.as_ptr() as usize);
        // SAFETY: a number the C runtime keeps for this program.
        let tls = unsafe { _tls_index };
        replay_bytes(tls, 0, 0);
        let block = block();
        assert!((block..block + (1 << 20)).contains(&two), "the thread's two bytes are not in its TLS block");
        replay_bytes(tls, two - block, two - block + 1);
        replay_for(&[21, 22]);
        // `mov rax, [rcx]; shl rax, 8; or al, [r8]; mov [rcx], rax; ret`: each run notes the byte at r8 in the word at
        // rcx, after those of the runs before.
        let code = [0x48u8, 0x8B, 0x01, 0x48, 0xC1, 0xE0, 0x08, 0x41, 0x0A, 0x00, 0x48, 0x89, 0x01, 0xC3];
        // SAFETY: a page of ours with that function, made executable and detoured as `replay_install` asks, then
        // called as the function it is; what it reads and writes is this test's.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(page, 0);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            let mut was = 0u32;
            assert_ne!(VirtualProtect(page as *const _, 0x1000, PAGE_EXECUTE_READ, &mut was), 0);
            let failed = replay_install(&[(page, page + code.len(), 0)]);
            assert!(failed.is_empty(), "{failed:?}");
            let setter = std::mem::transmute::<usize, extern "C" fn(*mut u64, u64, *const u8) -> u64>(page);
            let index = (two + 1) as *const u8;
            let mut seen = 0u64;
            TWO.set([0, 7]);
            assert_eq!(setter(&mut seen, 0, index), 0x15_16_07, "the last run's answer");
            assert_eq!(seen, 0x15_16_07, "a run for each added slot, then the thread's own");
            assert_eq!(TWO.get(), [0, 7], "the thread's bytes after it");
            TWO.set([1, 9]);
            seen = 0;
            assert_eq!(setter(&mut seen, 0, index), 9, "a recording thread's own run");
            assert_eq!((seen, TWO.get()), (9, [1, 9]));
            TWO.set([0, 7]);
        }
        replay_for(&[]);
    }

    /// The system unwinds through the thunk: from the first instruction after its prologue, with the stack as the
    /// prologue leaves it, it gives back the caller's registers, its stack and the address the thunk returns to.
    fn unwinds(thunk: usize) {
        use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, RtlLookupFunctionEntry, RtlVirtualUnwind};
        // (The prologue: the way round for a recording thread, `push rbp; mov rbp, rsp`, four more pushes and
        // `sub rsp, 100h`; 3Eh bytes in the bytes and in the assembler's alike.)
        let pc = (thunk + 0x3E) as u64;
        // 100h bytes of the thunk's own, then r12, rdi, rsi, rbx, rbp and the return address.
        let mut stack = [0u64; 0x28];
        stack[0x20..0x26].copy_from_slice(&[0x12, 0xD1, 0x51, 0xB0, 0xB9, 0xAAAA_0000]);
        let base = stack.as_mut_ptr() as u64;
        // SAFETY: the system's own unwinder, on a context and a stack of this test's; nothing is run.
        unsafe {
            let mut image = 0u64;
            let entry = RtlLookupFunctionEntry(pc, &mut image, std::ptr::null_mut());
            assert!(!entry.is_null(), "the system knows no unwinding data for the thunk");
            let mut context: CONTEXT = std::mem::zeroed();
            (context.Rip, context.Rsp, context.Rbp) = (pc, base, base + 0x120);
            let (mut data, mut frame) = (std::ptr::null_mut(), 0u64);
            RtlVirtualUnwind(0, image, pc, entry, &mut context, &mut data, &mut frame, std::ptr::null_mut());
            assert_eq!((context.Rip, context.Rsp), (0xAAAA_0000, base + 0x130));
            assert_eq!((context.R12, context.Rdi, context.Rsi, context.Rbx, context.Rbp), (0x12, 0xD1, 0x51, 0xB0, 0xB9));
        }
    }

    /// The thunk as it is in this build (in the native ARM64 one, the bytes: x86-64 code that calls our native
    /// functions); in the x86-64 build also those bytes, beside the assembler's thunk.
    #[test]
    fn a_setter_runs_again_for_each_added_thread_and_the_thunk_unwinds() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        runs_again();
        unwinds(thunk().expect("the thunk"));
        #[cfg(target_arch = "x86_64")]
        {
            AS_BYTES.set(true);
            runs_again();
            unwinds(thunk().expect("the bytes"));
            AS_BYTES.set(false);
        }
    }

    /// The bytes the native ARM64 build has for the thunk are the thunk the assembler made here.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn the_bytes_are_the_assemblers_thunk() {
        let names = [
            ("tls_slot", (&raw const TLS_SLOT) as u64),
            ("flag_at", (&raw const FLAG_AT) as u64),
            ("begin", begin as *const () as u64),
            ("pass", pass as *const () as u64),
            ("restore", restore as *const () as u64),
            ("end", end as *const () as u64),
        ];
        let blob = &crate::x86_blob::replay::REPLAY;
        // SAFETY: the thunk's start.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(blob, victory_replay_thunk as *const u8, &names) }, Ok(82));
        // A word taken for another's is seen: the two offsets, and two of the helpers.
        for (one, other) in [(0, 1), (2, 4)] {
            let mut swapped = names;
            (swapped[one].1, swapped[other].1) = (names[other].1, names[one].1);
            // SAFETY: as above.
            assert!(unsafe { crate::x86_blob::same_as_compiled(blob, victory_replay_thunk as *const u8, &swapped) }.is_err());
        }
    }

    #[test]
    fn replay_passes_use_the_count_captured_by_begin() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let previous_count = ADDED_COUNT.swap(2, Ordering::Relaxed);
        let previous_snapshot = ADDED_SNAPSHOT.with(|snapshot| snapshot.replace(0));

        let captured = snapshot_added_count();
        ADDED_COUNT.store(4, Ordering::Relaxed);
        let slots = [
            replay_slot(2),
            replay_slot(1),
            replay_slot(0),
            replay_slot(3),
        ];

        ADDED_SNAPSHOT.with(|snapshot| snapshot.set(previous_snapshot));
        ADDED_COUNT.store(previous_count, Ordering::Relaxed);

        assert_eq!(captured, 2);
        assert_eq!(slots, [Some(0), Some(1), Some(2), None]);
    }

    #[test]
    fn displaced_rejects_inverted_null_and_too_short_ranges() {
        // SAFETY: invalid/short ranges return `None` before creating any slice.
        unsafe {
            assert_eq!(displaced(0, 16), None);
            assert_eq!(displaced(0x1000, 0x0ff0), None);
            assert_eq!(displaced(0x1000, 0x1004), None);
        }
        assert_eq!(displaced_in(&[0x90; 4], 0x1000), None);
    }

    #[test]
    fn displaced_rejects_internal_branches_into_entry_and_interior_only() {
        let target = 0x1_4000_1000u64;
        // Prologue: `sub rsp, 0x28` (4 B) + `test rcx, rcx` (3 B) -> 7 displaced bytes.
        let prologue = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x85, 0xC9];

        // Conditional branch back to `target` itself (`jne -9`).
        let mut cond_to_entry = prologue.to_vec();
        cond_to_entry.extend_from_slice(&[0x75, 0xF7, 0xC3]);
        assert_eq!(displaced_in(&cond_to_entry, target), None);

        // Unconditional loop back to `target` (`jmp -9`).
        let mut jmp_to_entry = prologue.to_vec();
        jmp_to_entry.extend_from_slice(&[0xEB, 0xF7, 0xC3]);
        assert_eq!(displaced_in(&jmp_to_entry, target), None);

        // Conditional branch into displaced interior `target + 4` (`jne -5`).
        let mut cond_to_interior = prologue.to_vec();
        cond_to_interior.extend_from_slice(&[0x75, 0xFB, 0xC3]);
        assert_eq!(displaced_in(&cond_to_interior, target), None);

        // Branch right after the displaced prefix (`target + 7`) is safe to detour.
        let mut branch_after_prefix = prologue.to_vec();
        branch_after_prefix.extend_from_slice(&[0x90, 0x75, 0xFD, 0xC3]);
        assert_eq!(displaced_in(&branch_after_prefix, target), Some((prologue.to_vec(), Vec::new())));
    }

    #[test]
    fn displaced_tracks_rip_relative_and_direct_call_offsets_and_guards_overflow() {
        let target = 0x1_4000_2000u64;

        // `mov rax, [rip + 0x10]; ret` -> 7 bytes, disp32 at offset 3.
        let rip_rel = [0x48, 0x8B, 0x05, 0x10, 0x00, 0x00, 0x00, 0xC3];
        assert_eq!(displaced_in(&rip_rel, target), Some((rip_rel[..7].to_vec(), vec![3])));

        // `call rel32; ret` -> 5 bytes, rel32 at offset 1.
        let direct_call = [0xE8, 0x20, 0x00, 0x00, 0x00, 0xC3];
        assert_eq!(displaced_in(&direct_call, target), Some((direct_call[..5].to_vec(), vec![1])));

        // `target + len` overflowing u64 must be refused rather than wrapping.
        assert_eq!(displaced_in(&rip_rel, u64::MAX - 4), None);
    }
}
