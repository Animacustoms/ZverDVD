//! A stand-in for the title's image: an address range of its size with only
//! what a test puts in it, and memory of the test's for what that points to.
//! Never given back, so that no other test finds the same addresses.

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect,
};

pub(super) struct Title {
    pub(super) base: usize,
}

impl Title {
    const SIZE: usize = super::screens::LAST_RVA;

    pub(super) fn new() -> Self {
        // SAFETY: a fresh reservation.
        let base =
            unsafe { VirtualAlloc(std::ptr::null(), Self::SIZE, MEM_RESERVE, PAGE_READWRITE) }
                as usize;
        assert_ne!(base, 0);
        Self { base }
    }

    /// Writes `value` at `rva`.
    pub(super) fn put<T: Copy>(&mut self, rva: usize, value: T) {
        assert!(rva + size_of::<T>() <= Self::SIZE);
        let at = self.base + rva;
        // SAFETY: inside the reservation; pages there already keep their bytes.
        unsafe {
            assert!(
                !VirtualAlloc(at as *const _, size_of::<T>(), MEM_COMMIT, PAGE_READWRITE).is_null()
            )
        };
        self.write(at as u64, value);
    }

    /// Has the title's function at `rva` be `function` (`jmp [rip+0]` and its
    /// address). Its page can be run from then on.
    pub(super) fn code(&mut self, rva: usize, function: usize) {
        self.put(rva, [0xffu8, 0x25, 0, 0, 0, 0]);
        self.put(rva + 6, function as u64);
        let mut was = 0;
        // SAFETY: pages of this reservation, just committed.
        let done = unsafe {
            VirtualProtect(
                (self.base + rva) as *const _,
                14,
                PAGE_EXECUTE_READWRITE,
                &mut was,
            )
        };
        assert_ne!(done, 0);
    }

    /// `len` zero bytes elsewhere, 16-byte aligned.
    pub(super) fn heap(&mut self, len: usize) -> u64 {
        Vec::leak(vec![0u128; len.div_ceil(16)]).as_mut_ptr() as u64
    }

    /// Writes `value` at an address [`Title::heap`] gave.
    pub(super) fn write<T: Copy>(&mut self, at: u64, value: T) {
        // SAFETY: memory of `put` or `heap`, written by this thread only.
        unsafe { (at as *mut T).write_unaligned(value) };
    }
}
