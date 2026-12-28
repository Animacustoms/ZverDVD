//! mac: `VICTORY_FRAME_ALLOC=1` (off by default; from WinMac #540 by its third part, `apps/winmac/src/spin_fixes.rs`,
//! GPL-3.0-or-later; the first two parts are `VICTORY_HOT_CODE`'s `lock` and `jobs`): the title's frame allocator without
//! its divisions.
//!
//! The function at +0x31E30, `(size, from the top, class, alignment, heap) -> address`, works out the least common multiple
//! of the class's alignment and the caller's, and rounds by it, with several 64-bit `div`s an allocation; then it moves the
//! heap's word of state by a locked exchange, and begins again at once if another thread was first. Ours does it without a
//! `div` where the alignments are powers of two, with one for the class of 0x30, moves the same word by the same exchange,
//! and pauses before it begins again. What it does not cover, or what does not fit, goes to the title's own function, which
//! is as it was.
//!
//! WinMac's author measured about 1 ns less a call on one thread and nothing on several (M2 Pro, outside the game). Not
//! measured here, and no gain in frames is claimed there either.
//!
//! None of the title's code is stored here (docs/asset-policy.md): the function is known by the hashes of its parts, all of it
//! but two reads of the thread's block, which the loader has rewritten by then (`crate::tls::redirect`); and the test runs it, from the user's own image, against ours.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// The switch.
pub const SWITCH: &str = "VICTORY_FRAME_ALLOC";

/// The function (build 1.0.2.1), to its `ret`: where, how long.
const FUNCTION: (usize, usize) = (0x3_1E30, 0x2AC);
/// Its code around the two reads `mov r64, gs:[58h]`, of nine bytes each: where, how long, the hash.
const PARTS: [(usize, usize, u64); 3] =
    [(0x3_1E30, 0xFD, 0xF412_C1BC_992E_7721), (0x3_1F36, 0xCF, 0x3DBC_C6DF_CB6F_F129), (0x3_200E, 0xCE, 0x9DC8_AB7D_689D_F7C5)];
/// Its first instructions, eight `push`es and the `sub rsp`: whole, none relative, and nothing leads back into them.
const ENTRY: usize = 16;
/// The tables it reads: a class's alignment (u64), then a heap's bias (u32), base (u64), buffer (the first u64 of 0x18
/// bytes) and word of state (u64).
const TABLES: [usize; 5] = [0x620_85C0, 0x77A_E2A0, 0x77A_E310, 0x77A_E1D0, 0x77A_E340];

/// [`TABLES`] in the image, set before the first call can come.
static TABLES_AT: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];
/// The title's function, as it was.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Calls that went to it.
static LEFT: AtomicU64 = AtomicU64::new(0);

/// The least common multiple of a class's alignment and the caller's, for the pairs the title makes; `None`: the title's
/// function works it out.
fn common_alignment(class: u64, caller: u64) -> Option<u64> {
    const MOST: u64 = 1 << 24;
    if !caller.is_power_of_two() || caller > MOST {
        return None;
    }
    match class {
        0x30 => Some(caller.max(16) * 3),
        _ if class.is_power_of_two() && class <= MOST => Some(class.max(caller)),
        _ => None,
    }
}

fn remainder(x: u64, align: u64) -> u64 {
    if align.is_power_of_two() { x & (align - 1) } else { x % align }
}

/// Takes `size` bytes by a heap's word of state (low half: the end of what is taken from the bottom; high half: the start of
/// what is taken from the top), so that `delta` and the offset together are a multiple of `align`: the offset. `None`, and
/// nothing is written, where it does not fit or a number leaves the positive `i32`s, which the title compares.
fn take(state: &AtomicU64, size: u32, from_top: bool, delta: u64, align: u64) -> Option<u32> {
    const MOST: u64 = i32::MAX as u64;
    let mut seen = state.load(Ordering::Relaxed);
    loop {
        let (bottom, top) = (seen & 0xFFFF_FFFF, seen >> 32);
        if top > MOST || bottom > top {
            return None;
        }
        let (at, next) = if from_top {
            // (The title rounds the start down to 128 bytes first.)
            let below = top.checked_sub(size.into())? & !0x7F;
            let at = below.checked_sub(remainder(delta.wrapping_add(below), align))?;
            if at < bottom {
                return None;
            }
            (at, at << 32 | bottom)
        } else {
            let over = remainder(delta.wrapping_add(bottom), align);
            let at = if over == 0 { bottom } else { bottom + (align - over) };
            let end = at + u64::from(size);
            if end > top {
                return None;
            }
            (at, top << 32 | end)
        };
        match state.compare_exchange_weak(seen, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return Some(at as u32),
            Err(now) => {
                std::hint::spin_loop();
                seen = now;
            }
        }
    }
}

type Allocate = unsafe extern "system" fn(u64, u64, u64, u64, u64) -> u64;

/// In place of the title's function, which reads `size`, `class` and `heap` as 32 bits and `from_top` as 8.
#[cfg_attr(not(windows), allow(dead_code))]
unsafe extern "system" fn allocate(size: u64, from_top: u64, class: u64, align: u64, heap: u64) -> u64 {
    let [classes, biases, bases, buffers, states] = TABLES_AT.each_ref().map(|t| t.load(Ordering::Relaxed));
    let heap_at = heap as u32 as usize;
    // SAFETY: the title's own tables, set before this could be called, read at the class and the heap it names, as its
    // function reads them.
    let (class_align, delta, base, state) = unsafe {
        let base = ((bases + heap_at * 8) as *const u64).read();
        let bias = ((biases + heap_at * 4) as *const u32).read();
        let buffer = ((buffers + heap_at * 0x18) as *const u64).read();
        (
            ((classes + class as u32 as usize * 8) as *const u64).read(),
            u64::from(bias).wrapping_add(base).wrapping_sub(buffer),
            base,
            AtomicU64::from_ptr((states + heap_at * 8) as *mut u64),
        )
    };
    let taken = common_alignment(class_align, align).and_then(|align| take(state, size as u32, from_top as u8 != 0, delta, align));
    if let Some(offset) = taken {
        return base.wrapping_add(offset.into());
    }
    let left = LEFT.fetch_add(1, Ordering::Relaxed) + 1;
    if left.is_power_of_two() {
        tracing::info!(left, size = size as u32, class = class as u32, align, "{SWITCH}: an allocation went to the title's own function (left: since the start)");
    }
    // SAFETY: stored before this could be called and never changed: the function as it was, with its own arguments.
    unsafe {
        let title: Allocate = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
        title(size, from_top, class, align, heap)
    }
}

/// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without the
/// switch.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
    if value.map(str::trim) != Some("1") {
        return None;
    }
    // SAFETY: the caller's promise.
    Some(match unsafe { place(base, size) } {
        Ok(()) => "on: the frame allocator works its alignments out without divisions; \"went to the title's own function\" says what it does not cover".into(),
        Err(why) => format!("not applied: {why}"),
    })
}

/// Whether `code` (where, how long) is the function's, whatever stands in place of its two reads.
#[cfg_attr(not(windows), allow(dead_code))]
fn known<'a>(code: impl Fn(usize, usize) -> &'a [u8]) -> bool {
    PARTS.iter().all(|&(at, len, hash)| crate::title_guards::fnv1a(code(at, len)) == hash)
}

/// # Safety
/// As [`at_start`].
#[cfg(windows)]
unsafe fn place(base: usize, size: usize) -> Result<(), String> {
    let (at, len) = FUNCTION;
    let known = TABLES.iter().chain([&(at + len)]).all(|end| end + 0x100 <= size)
        // SAFETY: inside the image, just checked.
        && known(|at, len| unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) });
    if !known {
        return Err(format!("title+{at:#x} is not the code expected (another build?)"));
    }
    for (to, table) in TABLES_AT.iter().zip(TABLES) {
        to.store(base + table, Ordering::Relaxed);
    }
    // SAFETY: the function just compared, whose first instructions are as `ENTRY` says; `allocate` has its signature.
    unsafe {
        let entry = std::slice::from_raw_parts((base + at) as *const u8, ENTRY).to_vec();
        crate::detour::detour(base + at, &entry, &[], allocate as *const () as usize, &ORIGINAL)
    }
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_alignment_is_the_least_common_multiple() {
        fn gcd(a: u64, b: u64) -> u64 {
            if b == 0 { a } else { gcd(b, a % b) }
        }
        for class in [0x10u64, 0x20, 0x30, 0x40, 0x80] {
            for caller in (0..=24).map(|n| 1u64 << n) {
                assert_eq!(common_alignment(class, caller), Some(class * caller / gcd(class, caller)), "{class:#x} {caller:#x}");
            }
            for caller in [0, 3, 0x30, 1 << 25, u64::MAX] {
                assert_eq!(common_alignment(class, caller), None, "{class:#x} {caller:#x}");
            }
        }
        assert_eq!((common_alignment(0, 16), common_alignment(0x18, 16)), (None, None));
    }

    #[test]
    fn what_does_not_fit_is_left_and_nothing_is_written() {
        let state = AtomicU64::new(0x1000 << 32);
        assert_eq!(take(&state, 0x1000, false, 0, 0x10), Some(0), "the last byte is used");
        assert_eq!(take(&state, 1, false, 0, 0x10), None);
        assert_eq!(state.load(Ordering::Relaxed), 0x1000 << 32 | 0x1000);
        for seen in [0x8000_0000u64 << 32, 0x10 << 32 | 0x20, u64::MAX] {
            let state = AtomicU64::new(seen);
            for size in [1, 0x10, 0x8000_0000, u32::MAX] {
                assert_eq!((take(&state, size, false, 0, 0x10), take(&state, size, true, 0, 0x10)), (None, None), "{seen:#x} {size:#x}");
            }
            assert_eq!(state.into_inner(), seen);
        }
    }

    /// Four threads, two from each end: no two blocks overlap.
    #[test]
    fn threads_never_share_a_block() {
        let state = AtomicU64::new(0x10_0000 << 32);
        let mut all: Vec<u32> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..4)
                .map(|n| {
                    let state = &state;
                    s.spawn(move || (0..1000).filter_map(|_| take(state, 0x30, n % 2 == 1, 0, 0x10)).collect::<Vec<_>>())
                })
                .collect();
            threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        all.sort_unstable();
        assert_eq!(all.len(), 4000);
        assert!(all.windows(2).all(|two| two[0] + 0x30 <= two[1]));
    }

    #[cfg(windows)]
    #[test]
    fn it_is_off_without_the_switch_and_refuses_another_build() {
        let other = vec![0u8; 0x100];
        // SAFETY: nothing past its end is read: the size is checked first.
        let start = |value| unsafe { at_start(value, other.as_ptr() as usize, other.len()) };
        assert_eq!([None, Some("0"), Some("")].map(start), [None, None, None]);
        assert!(start(Some(" 1 ")).is_some_and(|line| line.starts_with("not applied: title+0x31e30")));
    }

    /// The function in the user's image (`VICTORY_TEST_TITLE_IMAGE`) is known as the running image has it, its reads of the
    /// thread's block rewritten by the loader, and not with any other byte changed.
    #[cfg(windows)]
    #[test]
    fn the_function_is_known_with_its_thread_reads_rewritten() {
        use crate::hot_code::title_tests::{Copy, file};
        let Some(file) = file() else { return };
        let image = Copy::new(&file);
        let (at, len) = FUNCTION;
        image.page_in(at, len);
        // SAFETY: just paged in, in a copy of this test's own.
        let mut code = unsafe { std::slice::from_raw_parts((image.base + at) as *const u8, len) }.to_vec();
        let is_known = |code: &[u8]| {
            let code: &'static [u8] = code.to_vec().leak();
            known(|from, n| &code[from - at..][..n])
        };
        assert!(is_known(&code));
        let reads: Vec<usize> = code
            .windows(9)
            .enumerate()
            .filter(|(_, c)| c[0] == 0x65 && matches!(c[1], 0x48 | 0x4C) && c[2] == 0x8B && c[3] & 0xC7 == 4 && c[4..] == [0x25, 0x58, 0, 0, 0])
            .map(|(i, _)| i)
            .collect();
        assert_eq!(reads.len(), 2);
        for &i in &reads {
            code[i..i + 9].fill(0xCC);
        }
        assert!(is_known(&code), "the loader's rewriting of the reads makes it unknown");
        let rewritten = |i: usize| reads.iter().any(|&r| (r..r + 9).contains(&i));
        for i in (0..len).filter(|&i| !rewritten(i)) {
            code[i] ^= 1;
            assert!(!is_known(&code), "another byte at {i:#x} is not seen");
            code[i] ^= 1;
        }
    }

    /// The title's own function, from the user's image (`VICTORY_TEST_TITLE_IMAGE`), and ours in its place, asked the same:
    /// the same address and the same word of state each time, whichever of the two ours leaves to the title's.
    #[cfg(windows)]
    #[test]
    fn an_allocation_lands_where_the_titles_does() {
        use crate::hot_code::title_tests::{Copy, file};
        let Some(file) = file() else { return };
        // What it calls, all of them without calls of their own: two that round, and one that swaps two numbers.
        const CALLED: [usize; 3] = [0x1F_4510, 0x55B_0890, 0x55B_0C00];
        const HEAP: usize = 1;
        let images = [Copy::new(&file), Copy::new(&file)];
        for image in &images {
            image.page_in(FUNCTION.0, FUNCTION.1);
            CALLED.iter().for_each(|&at| image.page_in(at, 0x40));
            TABLES.iter().for_each(|&at| image.page_in(at, 0x100));
        }
        // The title's classes are in its image; the start-up of the heaps is not run, so their numbers are ours.
        let base = |i: usize| images[i].base;
        // SAFETY: tables of two copies of the image, paged in above and used by this thread alone.
        let put = |table: usize, step: usize, value: u64, wide: bool| unsafe {
            for i in 0..2 {
                let at = base(i) + TABLES[table] + step * HEAP;
                if wide { (at as *mut u64).write(value) } else { (at as *mut u32).write(value as u32) }
            }
        };
        // SAFETY: as above.
        let state = |i: usize| unsafe { ((base(i) + TABLES[4] + 8 * HEAP) as *const u64).read() };
        // SAFETY: nothing runs in the second copy yet, whose size holds all the places.
        unsafe { place(base(1), usize::MAX) }.expect("placed");
        // SAFETY: the function's entry in each copy, the second's now ours.
        let [title, ours] = [0, 1].map(|i| unsafe { std::mem::transmute::<usize, Allocate>(base(i) + FUNCTION.0) });

        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        // SAFETY: as above.
        let classes: Vec<u64> = (0..11).map(|c| unsafe { ((base(0) + TABLES[0] + 8 * c) as *const u64).read() }).collect();
        assert!(classes.contains(&0x30) && classes.iter().all(|&a| common_alignment(a, 16).is_some()), "{classes:x?}");
        let (left, mut from_the_top) = (LEFT.load(Ordering::Relaxed), 0);
        const TIMES: usize = 200_000;
        for n in 0..TIMES {
            // Room is left always: where it does not fit the title stops, or grows something that is not here.
            let (bottom, top) = (next() & 0xF_FFFF, 0x0200_0000 + (next() & 0xF_FFFF));
            put(4, 8, top << 32 | bottom, true);
            put(1, 4, next() & 0xFFF0, false);
            put(2, 8, 0x7FF0_0000_0000 + (next() & 0xFFFF_FFF0), true);
            put(3, 0x18, 0x7FF0_0000_0000 + (next() & 0xFFFF_FFF0), true);
            let (size, top, class) = (next() & 0xF_FFFF, next() & 1, next() % classes.len() as u64);
            // Now and then an alignment that ours does not cover.
            let align = if n % 64 == 0 { 0x30 } else { 1 << (next() % 13) };
            from_the_top += top;
            let ask = |f: Allocate| {
                // SAFETY: the title's function with a class and a heap of its tables, and room for what is asked.
                unsafe { f(size, top, class, align, HEAP as u64) }
            };
            let (theirs, mine) = (ask(title), ask(ours));
            assert_eq!((theirs, state(0)), (mine, state(1)), "{size:#x} from the top {top}, class {class}, align {align:#x}, bottom {bottom:#x}");
        }
        assert_eq!(LEFT.load(Ordering::Relaxed) - left, TIMES.div_ceil(64) as u64, "the rest is ours");
        assert!(from_the_top > 50_000);
    }
}
