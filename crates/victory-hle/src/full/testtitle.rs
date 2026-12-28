//! For the tests of the hooks that run every frame: how many heap
//! allocations this thread makes, and a title image with only the fields and
//! functions a test puts in it.
//!
//! From larp-macos (`crates/larp-hle/src/testtitle.rs`, GPL-3.0-or-later).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::{Mutex, MutexGuard};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc,
};

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

/// The allocator of this crate's own test program; no shipped build has it.
struct Counting;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn count() {
    // A thread that ends may still allocate: that one is nobody's.
    let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
}

// SAFETY: every call goes to `System` unchanged; the counter is a
// const-initialized integer of the thread and never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's contract, passed on.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller's contract, passed on.
        unsafe { System.realloc(at, layout, size) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(at, layout) }
    }
}

/// The allocations and reallocations of this thread while `f` runs.
pub(crate) fn allocations(f: impl FnOnce()) -> usize {
    let before = ALLOCATIONS.get();
    f();
    ALLOCATIONS.get() - before
}

/// Held by the tests that count allocations, and by those that change what
/// the counted code keeps from one frame to the next.
pub(crate) fn test_lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// An address range as large as the title's image, zero where a test put
/// something near and not there at all elsewhere. Never given back, so that
/// no other test gets its addresses.
pub(crate) struct Title {
    pub base: usize,
}

impl Title {
    pub(crate) const SIZE: usize = 0x0ac0_0000;

    pub(crate) fn new() -> Self {
        // SAFETY: a fresh reservation.
        let base = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                Self::SIZE,
                MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        } as usize;
        assert_ne!(base, 0);
        Self { base }
    }

    /// Writes `value` at `rva`.
    pub(crate) fn put<T: Copy>(&self, rva: usize, value: T) {
        assert!(rva + size_of::<T>() <= Self::SIZE);
        let at = self.base + rva;
        // SAFETY: inside the reservation of `new`; pages already there stay
        // as they are.
        unsafe {
            assert!(
                !VirtualAlloc(
                    at as *const _,
                    size_of::<T>(),
                    MEM_COMMIT,
                    PAGE_EXECUTE_READWRITE
                )
                .is_null()
            );
            (at as *mut T).write_unaligned(value);
        }
    }

    /// Puts whole pages of the title's image `file` where they belong.
    pub(crate) fn put_pages(&self, file: &[u8], pages: &[std::ops::Range<usize>]) {
        const PAGE: usize = 0x1000;
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let table = pe + 24 + (word(pe + 20) & 0xffff);
        let sections: Vec<usize> = (0..word(pe + 6) & 0xffff).map(|i| table + 40 * i).collect();
        for rva in pages.iter().cloned().flatten().map(|page| page * PAGE) {
            // A page of zeros at a section's end is not in the file.
            let there = sections
                .iter()
                .find(|&&s| (word(s + 12)..word(s + 12) + word(s + 16)).contains(&rva));
            let mut page = [0; PAGE];
            if let Some(&section) = there {
                let at = rva - word(section + 12) + word(section + 20);
                page.copy_from_slice(&file[at..at + PAGE]);
            }
            self.put::<[u8; PAGE]>(rva, page);
        }
    }

    /// Puts a jump to `function` at `rva`.
    pub(crate) fn put_function(&self, rva: usize, function: usize) {
        // `mov rax, function; jmp rax`.
        let mut code = [0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xe0];
        code[2..10].copy_from_slice(&function.to_le_bytes());
        self.put(rva, code);
    }
}
