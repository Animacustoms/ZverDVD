//! The global allocator of `victory.exe`, the one Windows binary of ours that
//! installs it (we build no DLL with Rust in it): mimalloc, or the Windows
//! heap when `VICTORY_ALLOC=system` is set as the process starts.
//!
//! Without it every Rust allocation goes through the Windows heap, which
//! under Wine is `RtlAllocateHeap`/`RtlFreeHeap` translated by Rosetta, and
//! a block of about 1 MiB or more is a `VirtualAlloc` and `VirtualFree` of
//! its own, each under Wine's one virtual-memory lock (which every page
//! fault of fault tracking takes too). mimalloc keeps its free blocks per
//! thread and its pages in reservations it reuses. It has to be told that the
//! process started and that a thread ends, which its TLS callbacks do; they
//! are in the program only if its C is compiled with `-fms-extensions`
//! (`.cargo/config.toml`, for each target). [`Kept::arenas`] is 0 without.
//!
//! The choice is made at the first allocation and kept: a block always goes
//! back to the allocator that made it. Each binary that installs [`Alloc`]
//! has a mimalloc of its own, so a block may never be freed by another
//! binary: nothing in VIctory hands a `Box`, `Vec` or `String` across the
//! boundaries between `victory.exe`, our DLLs, the title and Wine (objects
//! go across as COM objects or with a release callback into their owner;
//! system-made strings go back with `LocalFree`, and `CoTaskMemAlloc`
//! memory with `CoTaskMemFree`).
//!
//! mimalloc reads its own `MIMALLOC_*` variables (`MIMALLOC_SHOW_STATS=1`,
//! `MIMALLOC_PURGE_DELAY=<ms>`, `MIMALLOC_ARENA_RESERVE=<size>`, ...).
//!
//! `VICTORY_MEMORY_COUNT=1` (off by default): the bytes and blocks our code
//! holds are counted as it takes and frees them, by the size of the block
//! ([`held`]); [`line`] says them with what mimalloc itself keeps
//! ([`kept`]), [`large_line`] which places in the program made the
//! blocks of 4 MiB or more, and [`tiny_line`] the sizes of those below
//! 1 KiB. Without it an allocation has one test more, of the byte the choice
//! is read from.
//!
//! `VICTORY_OWN_COPY=1` (off by default): the program's `memcpy`, `memmove`,
//! `memset` and `memcmp` are functions of its own, not the C library's
//! (`own`; [`own_copy`] says which).

#[cfg(windows)]
mod large;
// (x86-64 assembly; the native ARM64 build of the program has the same four in ARM64 code, `own_arm`.)
#[cfg(all(windows, target_arch = "x86_64"))]
mod own;
#[cfg(all(windows, target_arch = "arm64ec"))]
mod own_arm;

#[cfg(windows)]
mod imp {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::ffi::c_void;
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU64};

    use mimalloc::MiMalloc;
    use windows_sys::Win32::System::Environment::GetEnvironmentVariableW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;

    use super::large;

    /// mimalloc, or the Windows heap with `VICTORY_ALLOC=system`.
    pub struct Alloc;

    /// The bits of [`CHOICE`]; 0: not decided yet.
    const DECIDED: u8 = 1;
    const SYSTEM: u8 = 2;
    const COUNTED: u8 = 4;

    static CHOICE: AtomicU8 = AtomicU8::new(0);

    /// Where blocks come from and whether they are counted. Decided once;
    /// threads that race to decide read the same environment and decide alike.
    #[inline(always)]
    fn choice() -> u8 {
        match CHOICE.load(Relaxed) {
            0 => decide(),
            c => c,
        }
    }

    #[cold]
    #[inline(never)]
    fn decide() -> u8 {
        let system = asked(&wide(b"VICTORY_ALLOC\0"), b"system");
        let counted = asked(&wide(b"VICTORY_MEMORY_COUNT\0"), b"1");
        let c = DECIDED | if system { SYSTEM } else { 0 } | if counted { COUNTED } else { 0 };
        CHOICE.store(c, Relaxed);
        c
    }

    pub(super) const fn wide<const N: usize>(s: &[u8; N]) -> [u16; N] {
        let mut w = [0u16; N];
        let mut i = 0;
        while i < N {
            w[i] = s[i] as u16;
            i += 1;
        }
        w
    }

    /// Whether the variable `name` (NUL-terminated) is `want`, any case, read
    /// without allocating.
    pub(super) fn asked(name: &[u16], want: &[u8]) -> bool {
        let mut value = [0u16; 16];
        // SAFETY: a NUL-terminated name and a buffer of `value.len()` units.
        let n = unsafe {
            GetEnvironmentVariableW(name.as_ptr(), value.as_mut_ptr(), value.len() as u32)
        } as usize;
        n == want.len()
            && value[..n]
                .iter()
                .zip(want)
                .all(|(&c, want)| c < 0x80 && (c as u8).eq_ignore_ascii_case(want))
    }

    /// Which allocator blocks come from: "mimalloc" or "system" (deciding
    /// now if nothing was allocated yet).
    pub fn name() -> &'static str {
        if choice() & SYSTEM == 0 { "mimalloc" } else { "system" }
    }

    /// The counts of the threads whose number falls on it, on cache lines of
    /// its own (128 bytes on Apple's cores). A block freed by another thread
    /// than made it is taken off that one's cell, so a cell may be below
    /// zero: only the sum means something. The cells are not the threads':
    /// nothing goes when a thread ends, and no thread-local value is needed.
    #[repr(align(128))]
    struct Cell {
        /// By [`size_class`].
        bytes: [AtomicI64; CLASSES],
        blocks: [AtomicI64; CLASSES],
        made: AtomicU64,
    }

    const CELLS: usize = 256;
    static COUNTS: [Cell; CELLS] = [const {
        Cell {
            bytes: [const { AtomicI64::new(0) }; CLASSES],
            blocks: [const { AtomicI64::new(0) }; CLASSES],
            made: AtomicU64::new(0),
        }
    }; CELLS];
    const _: () = assert!(size_of::<Cell>() == 128);

    /// Blocks are counted apart by the bytes asked for: below 1 KiB, below
    /// 64 KiB, below 1 MiB, below 4 MiB, and from there on.
    const CLASSES: usize = 5;

    #[inline]
    fn size_class(size: usize) -> usize {
        usize::from(size >= 1 << 10)
            + usize::from(size >= 64 << 10)
            + usize::from(size >= 1 << 20)
            + usize::from(size >= large::AT_LEAST)
    }

    /// The blocks below 1 KiB once more, by the bytes asked for in steps of
    /// 32: 1 to 32, 33 to 64, and so on to 1023. By thread as [`COUNTS`].
    #[repr(align(128))]
    struct Tiny {
        bytes: [AtomicI64; TINY],
        blocks: [AtomicI64; TINY],
    }

    const TINY: usize = 32;
    const TINY_STEP: usize = 32;
    static TINIES: [Tiny; CELLS] = [const {
        Tiny { bytes: [const { AtomicI64::new(0) }; TINY], blocks: [const { AtomicI64::new(0) }; TINY] }
    }; CELLS];

    /// `blocks` more (or fewer) of `size` bytes, if that is below 1 KiB.
    #[inline]
    fn count_tiny(cell: usize, size: usize, blocks: i64) {
        if size_class(size) == 0 {
            let step = size.saturating_sub(1) / TINY_STEP;
            TINIES[cell].bytes[step].fetch_add(blocks * size as i64, Relaxed);
            TINIES[cell].blocks[step].fetch_add(blocks, Relaxed);
        }
    }

    /// This thread's place in [`COUNTS`] and [`TINIES`].
    #[inline]
    fn cell() -> usize {
        // SAFETY: no premise.
        let thread = unsafe { GetCurrentThreadId() };
        // (Windows' thread numbers go by fours.)
        thread as usize / 4 % CELLS
    }

    #[inline(never)]
    fn count_made(at: usize, size: usize) {
        let (cell, class) = (cell(), size_class(size));
        let c = &COUNTS[cell];
        c.bytes[class].fetch_add(size as i64, Relaxed);
        c.blocks[class].fetch_add(1, Relaxed);
        c.made.fetch_add(1, Relaxed);
        count_tiny(cell, size, 1);
        if size >= large::AT_LEAST {
            large::made(at, size);
        }
    }

    /// The block at `at` is about to be freed.
    #[inline(never)]
    fn count_freed(at: usize, size: usize) {
        let (cell, class) = (cell(), size_class(size));
        let c = &COUNTS[cell];
        c.bytes[class].fetch_sub(size as i64, Relaxed);
        c.blocks[class].fetch_sub(1, Relaxed);
        count_tiny(cell, size, -1);
        if size >= large::AT_LEAST {
            large::gone(at);
        }
    }

    #[inline(never)]
    fn count_resized(at: usize, from: usize, to: usize) {
        let (cell, was, is) = (cell(), size_class(from), size_class(to));
        let c = &COUNTS[cell];
        count_tiny(cell, from, -1);
        count_tiny(cell, to, 1);
        if was == is {
            c.bytes[is].fetch_add(to as i64 - from as i64, Relaxed);
        } else {
            c.bytes[was].fetch_sub(from as i64, Relaxed);
            c.blocks[was].fetch_sub(1, Relaxed);
            c.bytes[is].fetch_add(to as i64, Relaxed);
            c.blocks[is].fetch_add(1, Relaxed);
        }
        if to >= large::AT_LEAST {
            large::made(at, to);
        }
    }

    /// What our code holds, by the sizes it asked for.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Held {
        pub bytes: i64,
        pub blocks: i64,
        /// Blocks made since the start.
        pub made: u64,
        /// The bytes and the blocks of each size: below 1 KiB, below 64 KiB,
        /// below 1 MiB, below 4 MiB, and from there on.
        pub by_size: [(i64, i64); CLASSES],
    }

    /// The places that made the blocks of 4 MiB or more, by the bytes they
    /// hold, in words; none without `VICTORY_MEMORY_COUNT=1`.
    pub fn large_line() -> Option<String> {
        (choice() & COUNTED != 0).then(large::line)
    }

    /// The blocks below 1 KiB by the bytes asked for, (bytes, blocks) for
    /// each 32 bytes more; none without `VICTORY_MEMORY_COUNT=1`.
    pub fn tiny() -> Option<[(i64, i64); TINY]> {
        (choice() & COUNTED != 0).then(|| {
            std::array::from_fn(|step| {
                TINIES.iter().fold((0, 0), |(bytes, blocks), t| (bytes + t.bytes[step].load(Relaxed), blocks + t.blocks[step].load(Relaxed)))
            })
        })
    }

    /// [`tiny`] in words, each step by the most bytes in it.
    pub fn tiny_line() -> Option<String> {
        use std::fmt::Write;
        tiny().map(|steps| {
            let mut line = "MiB in blocks of up to".to_owned();
            for (step, (bytes, blocks)) in steps.into_iter().enumerate().filter(|(_, sum)| *sum != (0, 0)) {
                let _ = write!(line, " {}: {:.2} in {blocks},", (step + 1) * TINY_STEP, bytes as f64 / 1048576.0);
            }
            line.truncate(line.trim_end_matches(',').len());
            line
        })
    }

    /// The counts' sum; none without `VICTORY_MEMORY_COUNT=1`. Threads go on
    /// meanwhile: it is as exact as what they do during the sum is small.
    pub fn held() -> Option<Held> {
        (choice() & COUNTED != 0).then(|| {
            let mut h = Held { bytes: 0, blocks: 0, made: 0, by_size: [(0, 0); CLASSES] };
            for c in &COUNTS {
                for (class, sum) in h.by_size.iter_mut().enumerate() {
                    sum.0 += c.bytes[class].load(Relaxed);
                    sum.1 += c.blocks[class].load(Relaxed);
                }
                h.made += c.made.load(Relaxed);
            }
            (h.bytes, h.blocks) = h.by_size.iter().fold((0, 0), |(bytes, blocks), s| (bytes + s.0, blocks + s.1));
            h
        })
    }

    /// mimalloc's `mi_subproc_id_t`: one pointer.
    #[repr(C)]
    struct Subproc(*mut c_void);

    /// `mi_stats_t` of mimalloc 3.3 (its `mimalloc-stats.h`, version 5) in
    /// words of 8 bytes: the size and the version, 15 counts of three words
    /// (all, peak, now) and 21 of one, 4 and 4 more kept free, and the
    /// counts by size, 74, 74 and 6. mimalloc copies nothing unless the size
    /// and the version given are its own.
    const STATS_WORDS: usize = 2 + 15 * 3 + 21 + 4 * 3 + 4 + (74 + 74 + 6) * 3;
    const STATS_VERSION: u64 = 5;
    /// The second and the third count, `reserved` and `committed`: now.
    const RESERVED_NOW: usize = 2 + 3 + 2;
    const COMMITTED_NOW: usize = 2 + 2 * 3 + 2;
    /// Counts of one word: after the first three counts `reset` and
    /// `purged`; after six counts more `mmap_calls`, `commit_calls`,
    /// `reset_calls`, `purge_calls`, `arena_count`, four of blocks and of
    /// what was taken back, and `arena_purges`.
    const PURGED: usize = 2 + 3 * 3 + 1;
    const PURGE_CALLS: usize = 2 + 3 * 3 + 2 + 6 * 3 + 3;
    const ARENAS: usize = PURGE_CALLS + 1;
    const ARENA_PURGES: usize = ARENAS + 5;

    unsafe extern "C" {
        fn mi_subproc_current() -> Subproc;
        fn mi_subproc_stats_get_exclusive(id: Subproc, stats: *mut u64) -> bool;
    }

    /// What mimalloc keeps, whoever holds its blocks: bytes it asked the
    /// system to commit and did not give back, and the address space it
    /// reserved. And how it gave back, since the start: a round goes over
    /// all that lies free in an arena, on the thread that frees a page when
    /// one is due (at most one a second and arena), with a call to the
    /// system for each stretch.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Kept {
        pub committed: i64,
        pub reserved: i64,
        /// 0: mimalloc does not know that the process started, nor sees threads end.
        pub arenas: u64,
        pub purged: u64,
        pub purge_calls: u64,
        pub purge_rounds: u64,
    }

    /// mimalloc's own figures: a copy of its counts, no walk of its heaps.
    /// None with the Windows heap, or if its structure is not the one above.
    pub fn kept() -> Option<Kept> {
        if choice() & SYSTEM != 0 {
            return None;
        }
        let mut stats = [0u64; STATS_WORDS];
        stats[0] = size_of_val(&stats) as u64;
        stats[1] = STATS_VERSION;
        // SAFETY: mimalloc writes the structure only if its size is the one
        // in the first word, which is this buffer's.
        let ok = unsafe { mi_subproc_stats_get_exclusive(mi_subproc_current(), stats.as_mut_ptr()) };
        ok.then(|| Kept {
            committed: stats[COMMITTED_NOW] as i64,
            reserved: stats[RESERVED_NOW] as i64,
            arenas: stats[ARENAS],
            purged: stats[PURGED],
            purge_calls: stats[PURGE_CALLS],
            purge_rounds: stats[ARENA_PURGES],
        })
    }

    /// [`held`] and [`kept`] in words, for a line of the log.
    pub fn line() -> String {
        let mib = |b: i64| b as f64 / 1048576.0;
        let held = match held() {
            Some(h) => {
                let [tiny, small, middle, big, large] = h.by_size.map(|(bytes, blocks)| format!("{:.1} in {blocks}", mib(bytes)));
                format!(
                    "our code holds {:.1} MiB in {} blocks ({} made so far), by size: below 1 KiB {tiny}, below 64 KiB {small}, \
                     below 1 MiB {middle}, below 4 MiB {big}, 4 MiB or more {large}",
                    mib(h.bytes), h.blocks, h.made
                )
            }
            None => "our code's blocks are not counted".to_owned(),
        };
        let kept = match kept() {
            Some(k) => format!(
                "mimalloc keeps {:.1} MiB committed of {:.0} reserved, in {} arenas; it gave back {:.1} MiB so far, in {} calls and {} rounds",
                mib(k.committed), mib(k.reserved), k.arenas, mib(k.purged as i64), k.purge_calls, k.purge_rounds
            ),
            None if name() == "system" => "the Windows heap is used, which says nothing".to_owned(),
            None => "mimalloc does not say what it keeps (another version of its counts)".to_owned(),
        };
        format!("{held}; {kept}")
    }

    // SAFETY: every call goes unchanged to one of two allocators, the same
    // one for the life of the process, so each block is freed and resized by
    // the allocator that made it. The counting allocates nothing.
    unsafe impl GlobalAlloc for Alloc {
        #[inline]
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let c = choice();
            // SAFETY: the caller's layout, passed on.
            let p = unsafe {
                if c & SYSTEM == 0 {
                    MiMalloc.alloc(layout)
                } else {
                    System.alloc(layout)
                }
            };
            if c & COUNTED != 0 && !p.is_null() {
                count_made(p as usize, layout.size());
            }
            p
        }

        #[inline]
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let c = choice();
            // SAFETY: as above.
            let p = unsafe {
                if c & SYSTEM == 0 {
                    MiMalloc.alloc_zeroed(layout)
                } else {
                    System.alloc_zeroed(layout)
                }
            };
            if c & COUNTED != 0 && !p.is_null() {
                count_made(p as usize, layout.size());
            }
            p
        }

        #[inline]
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            let c = choice();
            if c & COUNTED != 0 {
                count_freed(ptr as usize, layout.size());
            }
            // SAFETY: a block of this allocator, which made it with the
            // same choice.
            unsafe {
                if c & SYSTEM == 0 {
                    MiMalloc.dealloc(ptr, layout)
                } else {
                    System.dealloc(ptr, layout)
                }
            }
        }

        #[inline]
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let c = choice();
            let counted = c & COUNTED != 0;
            let large = if counted && layout.size() >= large::AT_LEAST { large::gone(ptr as usize) } else { None };
            // SAFETY: as above.
            let p = unsafe {
                if c & SYSTEM == 0 {
                    MiMalloc.realloc(ptr, layout, new_size)
                } else {
                    System.realloc(ptr, layout, new_size)
                }
            };
            if counted {
                if !p.is_null() {
                    count_resized(p as usize, layout.size(), new_size);
                } else if let Some(block) = large {
                    // (Refused, the block is as it was.)
                    large::put(block);
                }
            }
            p
        }
    }
}

#[cfg(windows)]
pub use imp::{Alloc, Held, Kept, held, kept, large_line, line, name, tiny, tiny_line};
#[cfg(all(windows, target_arch = "x86_64"))]
pub use own::on as own_copy;
#[cfg(all(windows, target_arch = "x86_64"))]
#[doc(hidden)]
pub use own::assemblers as own_assemblers;
#[cfg(all(windows, target_arch = "arm64ec"))]
pub use own_arm::on as own_copy;
/// `VICTORY_OWN_COPY` in a build that is neither: there are no such functions, so the switch does nothing there.
#[cfg(all(windows, not(any(target_arch = "x86_64", target_arch = "arm64ec"))))]
pub fn own_copy() -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests {
    use std::alloc::{GlobalAlloc, Layout};
    use std::time::{Duration, Instant};

    use super::{Alloc, held, kept, large_line, line, name, tiny, tiny_line};

    #[global_allocator]
    static TEST_ALLOC: Alloc = Alloc;

    const MIB: i64 = 1 << 20;

    /// Test `name` of this file, by itself in a process of its own with
    /// `VICTORY_MEMORY_COUNT` set to `count` (the choice is made once, at a
    /// process's first allocation): what it printed.
    fn alone(name: &str, count: &str) -> String {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&format!("tests::{name}"), "--exact", "--ignored", "--nocapture", "--test-threads=1"])
            .env("VICTORY_MEMORY_COUNT", count)
            .env_remove("VICTORY_ALLOC")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
        assert!(text.contains("1 passed"), "{text}");
        text
    }

    #[test]
    fn blocks_are_counted_only_when_asked() {
        alone("counts_come_back_to_what_they_were", "1");
        alone("large_blocks_are_known_by_size_and_place", "1");
        alone("small_blocks_are_known_by_size", "1");
        assert!(alone("says_whether_it_counts", "1").contains("our code holds "));
        assert!(alone("says_whether_it_counts", "0").contains("not counted"));
        assert!(alone("says_whether_it_counts", "").contains("not counted"));
    }

    #[test]
    #[ignore = "run by blocks_are_counted_only_when_asked, in a process of its own"]
    fn says_whether_it_counts() {
        println!("{}", line());
        assert_eq!(held().is_some(), line().contains("our code holds"));
        assert_eq!(held().is_some(), large_line().is_some());
        assert_eq!(held().is_some(), tiny_line().is_some());
    }

    /// A block below 1 KiB is in the step of its size, moves with it as it is
    /// resized, and leaves it when freed, also by another thread.
    #[test]
    #[ignore = "run by blocks_are_counted_only_when_asked, in a process of its own"]
    fn small_blocks_are_known_by_size() {
        const N: i64 = 5_000;
        // (The test's own runner may take or free a little meanwhile.)
        let near = |a: i64, b: i64, by: i64| (a - b).abs() <= by;
        for (step, size) in [(0, 1usize), (0, 32), (1, 33), (6, 210), (31, 993), (31, 1_023)] {
            let before = tiny().unwrap();
            let mut blocks: Vec<Vec<u8>> = (0..N).map(|_| Vec::with_capacity(size)).collect();
            let with = tiny().unwrap();
            assert!(near(with[step].1 - before[step].1, N, 64), "{size}: {before:?} {with:?}");
            assert!(near(with[step].0 - before[step].0, N * size as i64, 64 << 10), "{size}: {before:?} {with:?}");
            // Grown to 500 bytes (step 15), then out of these sizes.
            blocks.iter_mut().for_each(|b| b.reserve_exact(500));
            let grown = tiny().unwrap();
            if size < 500 {
                assert!(near(grown[step].1, before[step].1, 64), "{size}: {before:?} {grown:?}");
                assert!(near(grown[15].1 - before[15].1, N, 64), "{size}: {before:?} {grown:?}");
            }
            blocks.iter_mut().for_each(|b| b.reserve_exact(1 << 10));
            let left = tiny().unwrap();
            assert!((0..left.len()).all(|s| near(left[s].1, before[s].1, 64)), "{size}: {before:?} {left:?}");
            std::thread::spawn(move || drop(blocks)).join().unwrap();
        }
        let held = held().unwrap().by_size[0];
        let sum = tiny().unwrap().iter().fold((0, 0), |a, s| (a.0 + s.0, a.1 + s.1));
        assert!(near(sum.0, held.0, 64 << 10) && near(sum.1, held.1, 64), "{sum:?} {held:?}");
        let _one = vec![1u8; 210];
        assert!(tiny_line().unwrap().starts_with("MiB in blocks of up to ") && tiny_line().unwrap().contains(" 224: "), "{:?}", tiny_line());
        println!("{}", tiny_line().unwrap());
    }

    /// A block is in the class of its size and moves with it; one of 4 MiB
    /// or more is in the table of places while it is held, once, also when a
    /// resize moved it or was refused.
    #[test]
    #[ignore = "run by blocks_are_counted_only_when_asked, in a process of its own"]
    fn large_blocks_are_known_by_size_and_place() {
        // (The large class alone: the runner makes no such block.)
        let large = || held().unwrap().by_size[4];
        let said = || large_line().unwrap();
        assert_eq!(large(), (0, 0));
        for (class, size) in [(0, 1_023), (1, 1 << 10), (1, 65_535), (2, 64 << 10), (3, 1 << 20), (3, (4 << 20) - 1), (4, 4 << 20)] {
            let before = held().unwrap().by_size[class];
            let blocks: Vec<Vec<u8>> = (0..200).map(|_| Vec::with_capacity(size)).collect();
            let with = held().unwrap().by_size[class];
            assert!((with.1 - before.1 - 200).abs() < 32, "{size}: {before:?} {with:?}");
            assert!(with.0 - before.0 >= 200 * size as i64 - (32 << 10), "{size}: {before:?} {with:?}");
            drop(blocks);
        }
        assert_eq!(large(), (0, 0));
        assert!(said().starts_with("0.0 MiB in 0 blocks"), "{}", said());
        let layout = |mib: usize| Layout::from_size_align(mib << 20, 16).unwrap();
        // SAFETY: non-zero layouts; the blocks are ours until freed.
        unsafe {
            // Grown into the class, within it, refused, and out of it again.
            let p = Alloc.alloc(layout(3));
            let p = Alloc.realloc(p, layout(3), 5 << 20);
            assert_eq!(large(), (5 * MIB, 1));
            let p = Alloc.realloc(p, layout(5), 40 << 20);
            assert!(Alloc.realloc(p, layout(40), 1 << 60).is_null());
            assert_eq!(large(), (40 * MIB, 1));
            assert!(said().starts_with("40.0 MiB in 1 blocks of 4 MiB or more, made at 1 places; 40.0 MiB in 1"), "{}", said());
            let p = Alloc.realloc(p, layout(40), 2 << 20);
            assert_eq!(large(), (0, 0));
            assert!(said().starts_with("0.0 MiB in 0 blocks"), "{}", said());
            Alloc.dealloc(p, layout(2));
        }
        // One place, several threads; freed here.
        let blocks: Vec<Vec<u8>> = std::thread::scope(|s| {
            let running: Vec<_> = (0..3).map(|_| s.spawn(|| vec![1u8; 6 << 20])).collect();
            running.into_iter().map(|t| t.join().unwrap()).collect()
        });
        // (The native ARM64 build of the program names no place, `large.rs` says why: its line ends at the "at".)
        let at = if cfg!(target_arch = "x86_64") { " at " } else { " at" };
        assert!(said().contains(&format!("; 18.0 MiB in 3 (largest 6.0, by 3 threads){at}")), "{}", said());
        println!("{}", said());
        drop(blocks);
        // More than the table holds: said, and those it held go.
        let blocks: Vec<Vec<u8>> = (0..600).map(|_| Vec::with_capacity(4 << 20)).collect();
        assert_eq!(large(), (2_400 * MIB, 600));
        assert!(said().contains("(88 blocks since the start had no room in the table)"), "{}", said());
        drop(blocks);
        assert_eq!(large(), (0, 0));
        assert!(said().starts_with("0.0 MiB in 0 blocks"), "{}", said());
    }

    #[test]
    #[ignore = "run by blocks_are_counted_only_when_asked, in a process of its own"]
    fn counts_come_back_to_what_they_were() {
        // (The test's own runner may take or free a little meanwhile.)
        let near = |a: i64, b: i64| (a - b).abs() < 64 << 10;
        let before = held().expect("counted");
        let layout = Layout::from_size_align(3 << 20, 16).unwrap();
        // SAFETY: non-zero layouts; the blocks are ours until freed.
        unsafe {
            let p = Alloc.alloc(layout);
            let z = Alloc.alloc_zeroed(layout);
            let two = held().unwrap();
            assert!(near(two.bytes - before.bytes, 6 * MIB), "{before:?} {two:?}");
            assert!(two.made >= before.made + 2);
            let q = Alloc.realloc(p, layout, 8 << 20);
            assert!(near(held().unwrap().bytes - before.bytes, 11 * MIB));
            // A size no allocator has: refused, nothing changes.
            let huge = Layout::from_size_align(1 << 60, 16).unwrap();
            assert!(Alloc.alloc(huge).is_null());
            assert!(Alloc.realloc(z, layout, 1 << 60).is_null());
            assert!(near(held().unwrap().bytes - before.bytes, 11 * MIB));
            Alloc.dealloc(z, layout);
            // Freed by another thread, which ends: its cell goes below zero, the sum is right.
            let q = q as usize;
            std::thread::spawn(move || Alloc.dealloc(q as *mut u8, Layout::from_size_align(8 << 20, 16).unwrap()))
                .join()
                .unwrap();
        }
        let after = held().unwrap();
        assert!(near(after.bytes, before.bytes), "{before:?} {after:?}");
        assert!((after.blocks - before.blocks).abs() < 64, "{before:?} {after:?}");
        // Made by threads that end, freed here.
        let blocks: Vec<Vec<Vec<u8>>> = (0..16)
            .map(|_| std::thread::spawn(|| (0..1_000).map(|_| vec![1u8; 1_024]).collect()).join().unwrap())
            .collect();
        let with = held().unwrap();
        assert!(with.bytes - after.bytes >= 16_000 * 1_024, "{after:?} {with:?}");
        assert!(with.blocks - after.blocks >= 16_000);
        drop(blocks);
        let end = held().unwrap();
        assert!(near(end.bytes, before.bytes) && (end.blocks - before.blocks).abs() < 64, "{before:?} {end:?}");
    }

    /// In a process of its own: a test beside it that held much and freed it
    /// leaves mimalloc committed memory to give out, and its bytes stand
    /// still (seen: 283 MiB before and after).
    #[test]
    fn mimalloc_says_what_it_keeps() {
        if name() == "system" {
            assert_eq!(kept(), None);
            return;
        }
        alone("mimallocs_bytes_go_up_with_what_is_held", "");
    }

    /// mimalloc takes the structure as described here, and its committed
    /// bytes go up with what is held (the experiment below has the figures).
    #[test]
    #[ignore = "run by mimalloc_says_what_it_keeps, in a process of its own"]
    fn mimallocs_bytes_go_up_with_what_is_held() {
        let before = kept().expect("mimalloc's counts are of the version and size known here");
        assert!(before.committed > 0 && before.reserved >= before.committed, "{before:?}");
        let blocks: Vec<Vec<u8>> = (0..64).map(|_| vec![1u8; MIB as usize]).collect();
        let with = kept().unwrap();
        assert!(with.committed - before.committed >= 32 * MIB, "{before:?} {with:?}");
        drop(blocks);
    }

    /// What threads took and gave back, or handed to others who freed it,
    /// is there for the threads after them. (The native ARM64 build without
    /// `-fms-extensions` for mimalloc kept some 4 MiB for each that ended:
    /// this test is to fail there.)
    #[test]
    fn threads_that_ended_leave_little_kept() {
        if name() == "system" {
            return;
        }
        println!("{}", alone("ended_threads_pages_are_used_again", ""));
    }

    #[test]
    #[ignore = "run by threads_that_ended_leave_little_kept, in a process of its own"]
    fn ended_threads_pages_are_used_again() {
        // A page of each size mimalloc has: 64 KiB (three of them), 512 KiB, 4 MiB.
        const SIZES: [usize; 5] = [48, 1_000, 8_000, 40_000, 300_000];
        const THREADS: i64 = 64;
        // One thread's life; `hand`: half its blocks are freed here, after its end.
        let life = |hand: bool| {
            let handed = std::thread::spawn(move || {
                let mut blocks: Vec<Vec<u8>> = SIZES.iter().flat_map(|&size| (0..4).map(move |_| vec![1u8; size])).collect();
                let mut i = 0;
                blocks.retain(|_| {
                    i += 1;
                    hand && i % 2 == 0
                });
                blocks
            })
            .join()
            .unwrap();
            assert_eq!(handed.len(), if hand { 2 * SIZES.len() } else { 0 });
            assert!(handed.iter().all(|b| b.iter().all(|&x| x == 1)));
        };
        let now = || kept().expect("mimalloc's counts");
        for hand in [false, true] {
            // (The first ones take what the later ones are to find.)
            (0..8).for_each(|_| life(hand));
            let before = now();
            (0..THREADS).for_each(|_| life(hand));
            let after = now();
            let grown = after.committed - before.committed;
            println!("blocks handed on {hand}: {THREADS} threads, committed {:+.1} MiB: {before:?}, {after:?}", grown as f64 / MIB as f64);
            assert!(grown < THREADS * MIB / 2, "handed on {hand}: {:.1} MiB more after {THREADS} threads", grown as f64 / MIB as f64);
        }
        assert!(now().arenas > 0, "mimalloc was not told that the process started: {:?}", now());
    }

    /// `cargo test --release -p victory-alloc what_mimalloc_keeps -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "a measurement: run by name"]
    fn what_mimalloc_keeps_as_blocks_come_and_go() {
        let start = Instant::now();
        let say = |what: &str| {
            let k = kept().expect("mimalloc's counts");
            println!("{:5.1} s {what}: committed {:.1} MiB, reserved {:.0} MiB; {}", start.elapsed().as_secs_f64(), k.committed as f64 / MIB as f64, k.reserved as f64 / MIB as f64, line());
        };
        say("at the start");
        let small = |mib: usize| -> Vec<Vec<u8>> { (0..mib * 1_024).map(|i| vec![i as u8 | 1; 1_024]).collect() };
        let first = small(64);
        say("64 MiB in blocks of 1 KiB held");
        let second = small(512);
        say("and 512 MiB more");
        let large: Vec<Vec<u8>> = (0..64).map(|_| vec![1u8; 4 << 20]).collect();
        say("and 256 MiB in blocks of 4 MiB");
        drop((first, second, large));
        say("all freed");
        for _ in 0..5 {
            std::thread::sleep(Duration::from_secs(4));
            drop(std::hint::black_box(small(1)));
            say("4 s later, after a few new blocks");
        }
    }

    /// The price of one block made and freed, by one thread and by eight.
    /// `cargo test --release -p victory-alloc what_counting_costs -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "a measurement: run by name"]
    fn what_counting_costs() {
        for threads in [1, 8] {
            for size in [64, 4_096, 3 << 20, 4 << 20] {
                let pairs = if size < 1 << 20 { 2_000_000 } else { 2_000 };
                let mut samples: Vec<f64> = (0..15)
                    .map(|_| {
                        let start = std::sync::Barrier::new(threads);
                        let slowest = std::thread::scope(|s| {
                            let running: Vec<_> = (0..threads)
                                .map(|_| {
                                    s.spawn(|| {
                                        let layout = Layout::from_size_align(size, 16).unwrap();
                                        start.wait();
                                        let began = Instant::now();
                                        for _ in 0..pairs {
                                            // SAFETY: a non-zero layout; freed at once.
                                            unsafe { Alloc.dealloc(std::hint::black_box(Alloc.alloc(layout)), layout) };
                                        }
                                        began.elapsed()
                                    })
                                })
                                .collect();
                            running.into_iter().map(|t| t.join().unwrap()).max().unwrap()
                        });
                        slowest.as_nanos() as f64 / f64::from(pairs)
                    })
                    .collect();
                samples.sort_by(f64::total_cmp);
                println!(
                    "counted {}: {threads} threads, {size} bytes: least {:.1} median {:.1} ns a block made and freed",
                    held().is_some(), samples[0], samples[samples.len() / 2]
                );
            }
        }
    }

    /// What a thread pays to fill a buffer made for it, zeroed, against one it
    /// kept: the price of not keeping large ones.
    /// `cargo test --release -p victory-alloc what_a_buffer_not_kept_costs -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "a measurement: run by name"]
    fn what_a_buffer_not_kept_costs() {
        for mib in [4usize, 16, 32, 64] {
            let size = mib << 20;
            let from = vec![3u8; size];
            let median = |mut f: Box<dyn FnMut() + '_>| {
                let mut ms: Vec<f64> = (0..21)
                    .map(|_| {
                        let began = Instant::now();
                        f();
                        began.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                ms.sort_by(f64::total_cmp);
                ms[ms.len() / 2]
            };
            let mut kept = vec![0u8; size];
            let filled = median(Box::new(|| {
                kept.copy_from_slice(&from);
                std::hint::black_box(&kept);
            }));
            let made = median(Box::new(|| {
                let mut new = vec![0u8; size];
                new.copy_from_slice(&from);
                std::hint::black_box(&new);
            }));
            println!("{mib} MiB: filled {filled:.2} ms in a buffer kept, {made:.2} ms in one made for it and freed");
        }
    }

    #[test]
    fn mimalloc_unless_the_heap_is_asked_for() {
        let asked = std::env::var("VICTORY_ALLOC").is_ok_and(|v| v.eq_ignore_ascii_case("system"));
        assert_eq!(name(), if asked { "system" } else { "mimalloc" });
    }

    #[test]
    fn blocks_of_every_size_and_alignment_keep_their_bytes() {
        for shift in 0..27 {
            for align in [1, 8, 16, 64, 4096, 1 << 16] {
                let size = (1usize << shift) + shift;
                let layout = Layout::from_size_align(size, align).unwrap();
                // SAFETY: a non-zero layout; the block is ours until freed.
                unsafe {
                    let p = Alloc.alloc_zeroed(layout);
                    assert!(
                        !p.is_null() && (p as usize).is_multiple_of(align),
                        "{size} {align}"
                    );
                    assert!(std::slice::from_raw_parts(p, size).iter().all(|&b| b == 0));
                    p.write_bytes(0xa5, size);
                    let q = Alloc.realloc(p, layout, 2 * size);
                    assert!(!q.is_null() && (q as usize).is_multiple_of(align));
                    assert!(
                        std::slice::from_raw_parts(q, size)
                            .iter()
                            .all(|&b| b == 0xa5)
                    );
                    Alloc.dealloc(q, Layout::from_size_align(2 * size, align).unwrap());
                }
            }
        }
    }

    #[test]
    fn blocks_go_back_from_other_threads_and_after_their_thread_ended() {
        // Made on threads that then end, freed here; made here, freed there.
        let made: Vec<Vec<Box<[u8]>>> = (0..8)
            .map(|t| {
                std::thread::spawn(move || {
                    (0..2_000)
                        .map(|i| vec![t as u8; 1 + (i * 37) % 70_000].into_boxed_slice())
                        .collect()
                })
                .join()
                .unwrap()
            })
            .collect();
        for (t, blocks) in made.iter().enumerate() {
            assert!(blocks.iter().all(|b| b.iter().all(|&x| x == t as u8)));
        }
        drop(made);
        let here: Vec<Vec<u64>> = (0..4_000).map(|i| vec![i; 1 + i as usize % 500]).collect();
        std::thread::scope(|s| {
            for chunk in here.chunks(1_000) {
                let chunk = chunk.to_vec();
                s.spawn(move || drop(chunk));
            }
        });
        drop(here);
    }
}
