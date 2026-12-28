//! mac: `VICTORY_INSTANCE_LIST=1` (off by default; build 1.0.2.1): the title's list of a frame's visible objects stops
//! before its end.
//!
//! The list holds 47,500 entries of 32 bytes. Two functions add to it: one an object (+0x25E6310), the other up to 320 of
//! them and a record in a table of 5,500 batches (+0x4F2AAD0). Both move the list's end with `lock xadd` and compare it
//! with nothing, and the end itself lies right behind the last entry: a frame that sees more objects writes an object's
//! address over it, and the sort that follows walks out of the list and ends the title. With the table of batches full the
//! second function goes round for ever. Not seen here so far.
//!
//! With the switch both ask first whether the end or the number of batches has come near the most there can be. Where it
//! has, what was to be added is left out: those objects are not drawn in that frame. The question and the adding are two
//! steps, so room is kept for as many threads as may have asked together ([`THREADS`]): 44,940 entries and 5,492 batches.
//! Two other places move the end: +0xD312DB, which only takes entries out, and +0x547BE9D, which puts back the end kept
//! at +0xD312D1 and then shortens the list: never past what was reached.
//!
//! Neither function gives anything back that a caller reads: behind the first one's two calls `rcx` is loaded anew and a
//! function called that sets `rax`; the second's one caller returns at once, and that one's caller sets `al`. What is left
//! out with an object is its mark for having been seen this frame, which is then rightly not set.
//!
//! Lines: at start whether it is in place, and one when something is left out (the 1st, 2nd, 4th, 8th time and so on).
//!
//! After larp (29618fff, `apps/larp/src/instance_room.rs`, GPL-3.0-or-later), changed: off by default, the code around
//! compared as well. Only offsets, hashes and a few bytes of the build are stored here (docs/asset-policy.md).

/// The switch.
pub const SWITCH: &str = "VICTORY_INSTANCE_LIST";

/// Threads that may add between one's question and its adding.
const THREADS: usize = 8;

/// Where the list and the table of batches are, from the image's start, and how large.
#[derive(Clone, Copy)]
struct List {
    first: usize,
    /// Where the end is kept: right behind the last entry.
    end_at: usize,
    entry: usize,
    /// The most entries one call adds.
    at_once: usize,
    /// Where the number of batches is kept (32 bits), and the most there can be.
    batches_at: usize,
    batches: usize,
}

const LIST: List = List { first: 0x940_BFF0, end_at: 0x957_F170, entry: 32, at_once: 320, batches_at: 0x940_BFE0, batches: 5_500 };

/// The end, for an image at `base`, and the number of batches from which on nothing is added.
fn limits(list: &List, base: usize) -> Option<(usize, usize)> {
    let end = list.end_at.checked_sub(THREADS * list.at_once * list.entry).filter(|&end| end > list.first)?;
    Some((base.checked_add(end)?, list.batches.checked_sub(THREADS).filter(|&n| n > 0)?))
}

#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
pub use hook::at_start;

/// In a build that is neither x86-64 nor the native ARM64 one the routines below, x86-64 code, are not there: asked for,
/// the switch says so and nothing is placed.
///
/// # Safety
/// None is asked: nothing of the image is read or written.
#[cfg(all(windows, not(any(target_arch = "x86_64", target_arch = "arm64ec"))))]
pub unsafe fn at_start(value: Option<&str>, _base: usize, _size: usize) -> Option<String> {
    crate::x86_only(SWITCH, value)
}

// mac: in the native ARM64 build of the program (ARM64EC) the two routines in front of the title's functions are
// x86-64 code as bytes in executable memory (`crate::x86_blob`, written by tools/macos/x86-blobs.py): the title's code
// is x86-64 there too. (Until 27 December 2026 that build placed nothing and said so, with the switch in the profiles.)
#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
mod hook {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

    use super::{LIST, List, SWITCH, limits};
    use crate::detour::{detour, patch};

    /// Code of the title's this relies on: where, how long, and its FNV-1a hash. The first function up to its adding, and
    /// the one that calls it; the second function whole, its call, and its caller's; where the list, its 47,500 and the
    /// batches are named; what takes entries out.
    const KNOWN: [(usize, usize, u64); 7] = [
        (0x25E_6310, 0x41, 0x23EB_F01E_C6FF_C06B),
        (0x25E_6260, 0x80, 0xD526_24C6_D8DB_4096),
        (0x4F2_AAD0, 0x84, 0x1506_3792_F3EB_595F),
        (0x4F2_AA8A, 0x10, 0xBB74_C744_1884_BDC6),
        (0x23E_01A7, 0x09, 0x28F2_F631_2F2D_3B60),
        (0x80_D5CE, 0x6D, 0xD71D_D146_4308_C6AB),
        (0xD3_1119, 0xE7, 0xAF1E_6DA4_AE53_5B05),
    ];
    const ONE: usize = 0x25E_6310;
    /// `push rsi; push rdi; push rbx; mov eax, 20h`.
    pub(super) const ONE_ENTRY: [u8; 8] = [0x56, 0x57, 0x53, 0xB8, 0x20, 0, 0, 0];
    const MANY: usize = 0x4F2_AAD0;
    /// `push rsi; push rdi; push rbx; sub rsp, 20h`.
    pub(super) const MANY_ENTRY: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20];

    /// What the hooks read, written before they are placed.
    static END_AT: AtomicUsize = AtomicUsize::new(0);
    static END_LIMIT: AtomicUsize = AtomicUsize::new(0);
    static BATCHES_AT: AtomicUsize = AtomicUsize::new(0);
    static BATCH_LIMIT: AtomicUsize = AtomicUsize::new(0);
    static ONE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static MANY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    /// Calls left out.
    pub(super) static LEFT_OUT: AtomicU64 = AtomicU64::new(0);

    /// In front of the function that adds one object. Only `rax` and the flags change, which hold nothing at a function's
    /// start.
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    unsafe extern "system" fn one() {
        core::arch::naked_asm!(
            "mov rax, [rip + {end_at}]",
            "mov rax, [rax]",
            "cmp rax, [rip + {end_limit}]",
            "jae {full}",
            "jmp [rip + {original}]",
            end_at = sym END_AT,
            end_limit = sym END_LIMIT,
            full = sym full,
            original = sym ONE_ORIGINAL,
        )
    }

    /// In front of the one that adds a batch, as [`one`].
    #[cfg(target_arch = "x86_64")]
    #[unsafe(naked)]
    unsafe extern "system" fn many() {
        core::arch::naked_asm!(
            "mov rax, [rip + {end_at}]",
            "mov rax, [rax]",
            "cmp rax, [rip + {end_limit}]",
            "jae {full}",
            "mov rax, [rip + {batches_at}]",
            "mov eax, [rax]",
            "cmp rax, [rip + {batch_limit}]",
            "jae {full}",
            "jmp [rip + {original}]",
            end_at = sym END_AT,
            end_limit = sym END_LIMIT,
            batches_at = sym BATCHES_AT,
            batch_limit = sym BATCH_LIMIT,
            full = sym full,
            original = sym MANY_ORIGINAL,
        )
    }

    // mac: [`one`] and [`many`] in the form the native ARM64 build of the program keeps as bytes. The same comparisons
    // with the same words; what differs is how two things are reached that the bytes cannot name. The function as it was
    // is a word the detour writes after the routine is placed, so the routine has that word's address and jumps by what
    // it holds (through `rax`, free at a function's start as before). And where there is no room it goes to [`full`] by
    // a word of its own, for a conditional jump cannot leave the bytes.
    //
    // This is the assembly the bytes of `x86_blob/instance_list.rs` are made from. The x86-64 build has it for its
    // tests alone.
    #[cfg(all(test, target_arch = "x86_64"))]
    std::arch::global_asm!(
        "
    .globl victory_instance_one
    .def victory_instance_one; .scl 2; .type 32; .endef
victory_instance_one:
    mov rax, [rip + {end_at}]
    mov rax, [rax]
    cmp rax, [rip + {end_limit}]
    jae 2f
    mov rax, [rip + {one_original_at}]
    jmp qword ptr [rax]
2:
    jmp qword ptr [rip + {full_at}]
    .globl victory_instance_many
    .def victory_instance_many; .scl 2; .type 32; .endef
victory_instance_many:
    mov rax, [rip + {end_at}]
    mov rax, [rax]
    cmp rax, [rip + {end_limit}]
    jae 3f
    mov rax, [rip + {batches_at}]
    mov eax, [rax]
    cmp rax, [rip + {batch_limit}]
    jae 3f
    mov rax, [rip + {many_original_at}]
    jmp qword ptr [rax]
3:
    jmp qword ptr [rip + {full_at}]
    ",
        end_at = sym END_AT,
        end_limit = sym END_LIMIT,
        one_original_at = sym ONE_ORIGINAL_AT,
        full_at = sym FULL_AT,
        batches_at = sym BATCHES_AT,
        batch_limit = sym BATCH_LIMIT,
        many_original_at = sym MANY_ORIGINAL_AT,
    );

    /// Words the assembly above reads in the x86-64 build's tests, where the bytes have words of their own: where the two
    /// functions as they were are kept, and where [`full`] is.
    #[cfg(all(test, target_arch = "x86_64"))]
    static ONE_ORIGINAL_AT: AtomicUsize = AtomicUsize::new(0);
    #[cfg(all(test, target_arch = "x86_64"))]
    static MANY_ORIGINAL_AT: AtomicUsize = AtomicUsize::new(0);
    #[cfg(all(test, target_arch = "x86_64"))]
    static FULL_AT: AtomicUsize = AtomicUsize::new(0);

    #[cfg(all(test, target_arch = "x86_64"))]
    unsafe extern "C" {
        fn victory_instance_one();
    }

    /// The assembler's routines (the first of the two) and what the bytes' seven words stand for, for the test that
    /// holds the bytes to them.
    #[cfg(all(test, target_arch = "x86_64"))]
    pub(super) fn assemblers() -> (*const u8, [(&'static str, u64); 7]) {
        let names = [
            ("end_at", (&raw const END_AT) as u64),
            ("end_limit", (&raw const END_LIMIT) as u64),
            ("one_original_at", (&raw const ONE_ORIGINAL_AT) as u64),
            ("full_at", (&raw const FULL_AT) as u64),
            ("batches_at", (&raw const BATCHES_AT) as u64),
            ("batch_limit", (&raw const BATCH_LIMIT) as u64),
            ("many_original_at", (&raw const MANY_ORIGINAL_AT) as u64),
        ];
        (victory_instance_one as *const u8, names)
    }

    /// The two routines' addresses, for the list whose words were just written ([`place`]). In the native ARM64 build
    /// (ARM64EC) they are bytes in executable memory (`crate::x86_blob`) that hold those words' values, placed anew for
    /// each call; an error says why they could not be.
    fn routines() -> Result<[usize; 2], String> {
        #[cfg(target_arch = "x86_64")]
        if !as_bytes() {
            return Ok([one as *const () as usize, many as *const () as usize]);
        }
        let words = [
            ("end_at", END_AT.load(Relaxed) as u64),
            ("end_limit", END_LIMIT.load(Relaxed) as u64),
            ("one_original_at", ONE_ORIGINAL.as_ptr() as u64),
            ("full_at", full as *const () as u64),
            ("batches_at", BATCHES_AT.load(Relaxed) as u64),
            ("batch_limit", BATCH_LIMIT.load(Relaxed) as u64),
            ("many_original_at", MANY_ORIGINAL.as_ptr() as u64),
        ];
        let placed = crate::x86_blob::place(&crate::x86_blob::instance_list::GUARDS, &words)?;
        let at = |name: &str| placed.at(name).ok_or_else(|| format!("the x86-64 code has no {name}"));
        Ok([at("victory_instance_one")?, at("victory_instance_many")?])
    }

    // Tests of the x86-64 build: the thread takes the routines as the native ARM64 build has them.
    #[cfg(all(test, target_arch = "x86_64"))]
    thread_local! {
        pub(super) static AS_BYTES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[cfg(target_arch = "x86_64")]
    fn as_bytes() -> bool {
        #[cfg(test)]
        return AS_BYTES.get();
        #[cfg(not(test))]
        false
    }

    /// In place of either where there is no more room: back to its caller.
    extern "system" fn full() {
        let left_out = LEFT_OUT.fetch_add(1, Relaxed) + 1;
        if left_out.is_power_of_two() {
            tracing::warn!(left_out, "{SWITCH}: the title's list of visible objects is full: some are not drawn in this frame (left_out: calls since the start)");
        }
    }

    /// Puts both hooks in place, or neither, for `list` in the image at `base`, whose two functions start at `one_at` and
    /// `many_at`.
    ///
    /// # Safety
    /// `base` is mapped with the list's words in it, the functions are as [`ONE_ENTRY`] and [`MANY_ENTRY`] say, and no
    /// thread runs either yet.
    pub(super) unsafe fn place(list: &List, base: usize, one_at: usize, many_at: usize) -> Result<(), String> {
        let (end, batches) = limits(list, base).ok_or("no room is left in the list")?;
        END_AT.store(base + list.end_at, Relaxed);
        END_LIMIT.store(end, Relaxed);
        BATCHES_AT.store(base + list.batches_at, Relaxed);
        BATCH_LIMIT.store(batches, Relaxed);
        // (After the four words: the native ARM64 build's routines hold what they are now.)
        let [one, many] = routines()?;
        // SAFETY: the caller's promises: whole instructions without an address relative to them, which no branch enters.
        unsafe {
            detour(base + one_at, &ONE_ENTRY, &[], one, &ONE_ORIGINAL).map_err(|e| e.to_string())?;
            let Err(why) = detour(base + many_at, &MANY_ENTRY, &[], many, &MANY_ORIGINAL) else { return Ok(()) };
            // (A copy: the undoing writes over the bytes themselves.)
            let hooked = std::slice::from_raw_parts((base + one_at) as *const u8, ONE_ENTRY.len()).to_vec();
            Err(match patch(base + one_at, &hooked, &ONE_ENTRY) {
                Ok(()) => why.to_string(),
                Err(undo) => format!("{why}; the function that adds one object is guarded all the same ({undo})"),
            })
        }
    }

    /// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        if value.map(str::trim) != Some("1") {
            return None;
        }
        for (at, len, hash) in KNOWN {
            // SAFETY: inside the image, checked first.
            let same = at + len <= size && crate::title_guards::fnv1a(unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }) == hash;
            if !same {
                return Some(format!("not applied: title+{at:#x} is not the code expected (another build?)"));
            }
        }
        if LIST.end_at + 8 > size {
            return Some("not applied: the list is outside the image".into());
        }
        // SAFETY: the code just compared, and the caller's promises.
        Some(match unsafe { place(&LIST, base, ONE, MANY) } {
            Ok(()) => "on: objects past the end of the title's list of 47500 are left out of their frame".into(),
            Err(why) => format!("not applied: {why}"),
        })
    }

    /// The hashes against an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
    #[cfg(test)]
    pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
        for (at, len, hash) in KNOWN {
            assert_eq!(crate::title_guards::fnv1a(code(at, len)), hash, "{at:#x}");
        }
        assert!(code(ONE, 8) == ONE_ENTRY && code(MANY, 7) == MANY_ENTRY);
        // The end the first function moves, and the 47,500 the title writes down beside the list.
        let long = |at: usize| u32::from_le_bytes(code(at, 4).try_into().unwrap()) as usize;
        assert_eq!(ONE + 0x1F + long(ONE + 0x1B), LIST.end_at);
        assert_eq!(long(0x80_D62A + 6), (LIST.end_at - LIST.first) / LIST.entry);
    }
}

#[cfg(target_arch = "x86_64")]
#[cfg(all(test, windows))]
pub(crate) use hook::known_in;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_is_left_for_threads_that_asked_together() {
        assert_eq!(LIST.first + 47_500 * LIST.entry, LIST.end_at);
        // The batches' records, of 16 bytes, end where their number is kept.
        assert_eq!(0x93F_6820 + LIST.batches * 16, LIST.batches_at);
        let base = 0x1_4000_0000;
        let (end, batches) = limits(&LIST, base).unwrap();
        assert_eq!(((end - base - LIST.first) / LIST.entry, batches), (44_940, 5_492));
        assert!(limits(&List { first: LIST.end_at, ..LIST }, base).is_none());
        assert!(limits(&List { batches: THREADS, ..LIST }, base).is_none());
    }

    /// The bytes the native ARM64 build has for the two routines are what the assembler made of the assembly they are
    /// written from.
    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn the_bytes_are_the_assemblers_routines() {
        let (routines, names) = hook::assemblers();
        let blob = &crate::x86_blob::instance_list::GUARDS;
        // SAFETY: the first routine's start; the second follows it.
        assert_eq!(unsafe { crate::x86_blob::same_as_compiled(blob, routines, &names) }, Ok(18));
        // A word taken for another's is seen.
        let mut swapped = names;
        (swapped[0].1, swapped[1].1) = (names[1].1, names[0].1);
        // SAFETY: as above.
        assert!(unsafe { crate::x86_blob::same_as_compiled(blob, routines, &swapped) }.is_err());
    }

    /// Under Wine: two functions that begin as the title's and add as they do, comparing nothing. With the routines as
    /// they are in this build (in the native ARM64 one, their bytes); in the x86-64 build also with the bytes the native
    /// ARM64 build has.
    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
    #[test]
    fn nothing_is_added_past_the_limit_and_all_is_as_it_was_below_it() {
        nothing_past_the_limit();
        #[cfg(target_arch = "x86_64")]
        {
            hook::AS_BYTES.set(true);
            nothing_past_the_limit();
            hook::AS_BYTES.set(false);
        }
    }

    #[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
    fn nothing_past_the_limit() {
        use std::sync::atomic::Ordering::Relaxed;
        use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        const SIZE: usize = 0x10_0000;
        // 4,000 entries, of which 8 times 320 are kept free: 1,440; and 20 batches: 12.
        let list = List { first: 0x1000, end_at: 0x1000 + 4_000 * 32, batches_at: 0x8_0000, batches: 20, ..LIST };
        let (one_at, many_at) = (0x100, 0x200);
        // SAFETY: memory of this test's own (left to the process), whole functions written into it and called on this
        // thread alone; what they add stays inside it.
        unsafe {
            let base = VirtualAlloc(std::ptr::null(), SIZE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(base, 0);
            let end = (base + list.end_at) as *mut usize;
            let batches = (base + list.batches_at) as *mut u32;
            let seen = (base + 0x9_0000) as *mut usize;
            // mov rax, seen; mov [rax], rcx.
            let store = |code: &mut Vec<u8>| {
                code.extend([0x48, 0xB8]);
                code.extend((seen as usize).to_le_bytes());
                code.extend([0x48, 0x89, 0x08]);
            };
            // The entry; mov rdx, end; lock xadd [rdx], rax; the store; pop rbx; pop rdi; pop rsi; ret.
            let mut code = hook::ONE_ENTRY.to_vec();
            code.extend([0x48, 0xBA]);
            code.extend((end as usize).to_le_bytes());
            code.extend([0xF0, 0x48, 0x0F, 0xC1, 0x02]);
            store(&mut code);
            code.extend([0x5B, 0x5F, 0x5E, 0xC3]);
            std::ptr::copy_nonoverlapping(code.as_ptr(), (base + one_at) as *mut u8, code.len());
            // The entry; mov rax, rdx; shl rax, 5; mov r8, end; lock xadd [r8], rax; mov r8, batches; lock inc dword [r8];
            // the store; add rsp, 20h; pop rbx; pop rdi; pop rsi; ret.
            let mut code = hook::MANY_ENTRY.to_vec();
            code.extend([0x48, 0x89, 0xD0, 0x48, 0xC1, 0xE0, 0x05, 0x49, 0xB8]);
            code.extend((end as usize).to_le_bytes());
            code.extend([0xF0, 0x49, 0x0F, 0xC1, 0x00, 0x49, 0xB8]);
            code.extend((batches as usize).to_le_bytes());
            code.extend([0xF0, 0x41, 0xFF, 0x00]);
            store(&mut code);
            code.extend([0x48, 0x83, 0xC4, 0x20, 0x5B, 0x5F, 0x5E, 0xC3]);
            std::ptr::copy_nonoverlapping(code.as_ptr(), (base + many_at) as *mut u8, code.len());
            end.write_volatile(base + list.first);

            // The second function not as expected: the first is as it was again.
            let first = std::slice::from_raw_parts((base + one_at) as *const u8, 8).to_vec();
            assert!(hook::place(&list, base, one_at, many_at + 1).is_err());
            assert_eq!(std::slice::from_raw_parts((base + one_at) as *const u8, 8), first);

            hook::place(&list, base, one_at, many_at).expect("placed");
            FlushInstructionCache(GetCurrentProcess(), base as *const _, SIZE);
            let one: unsafe extern "system" fn(usize) = std::mem::transmute(base + one_at);
            let many: unsafe extern "system" fn(usize, usize) = std::mem::transmute(base + many_at);
            let entries = || (end.read_volatile() - base - list.first) / 32;
            let (count, last) = (|| batches.read_volatile(), || seen.read_volatile());
            // (Calls left out before this: the test's body runs twice in the x86-64 build.)
            let left_out_before = hook::LEFT_OUT.load(Relaxed);

            one(41);
            assert_eq!(last(), 41);
            many(42, 320);
            assert_eq!((last(), entries(), count()), (42, 321, 1));
            for _ in 0..5_000 {
                one(43);
            }
            assert_eq!((entries(), hook::LEFT_OUT.load(Relaxed) - left_out_before), (1_440, 5_000 - (1_440 - 321)));
            one(44);
            many(45, 320);
            assert_eq!((last(), entries(), count()), (43, 1_440, 1), "something was added past the limit");
            // The next frame begins anew; now the batches run out first.
            end.write_volatile(base + list.first);
            for _ in 0..50 {
                many(46, 1);
            }
            assert_eq!((entries(), count()), (11, 12));
            one(47);
            assert_eq!((last(), entries()), (47, 12), "one object needs no batch");
        }
    }
}
