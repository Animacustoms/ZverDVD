//! The title's memory read and written without a fault, for the parts: the
//! watched copy of `crate::mouse::memory` for more kinds of values, by the
//! names larp-macos has for them (`crates/larp-hle/src/memcheck.rs`,
//! GPL-3.0-or-later).

use std::mem::MaybeUninit;

use crate::mouse::memory;

/// Plain data any bits are a value of, with no padding.
///
/// # Safety
/// That is so.
pub(crate) unsafe trait Plain: Copy {}
// SAFETY: numbers.
unsafe impl Plain for u8 {}
// SAFETY: as above.
unsafe impl Plain for u16 {}
// SAFETY: as above.
unsafe impl Plain for u32 {}
// SAFETY: as above.
unsafe impl Plain for i32 {}
// SAFETY: as above.
unsafe impl Plain for u64 {}
// SAFETY: as above.
unsafe impl Plain for usize {}
// SAFETY: as above.
unsafe impl Plain for f32 {}
// SAFETY: as above.
unsafe impl Plain for f64 {}
// SAFETY: a row of such values has no padding.
unsafe impl<T: Plain, const N: usize> Plain for [T; N] {}

/// The value at `at`; `None` where it cannot be read whole.
///
/// # Safety
/// `at` is not memory that Rust code of this process writes at the same time.
pub(crate) unsafe fn read<T: Plain>(at: usize) -> Option<T> {
    let mut value = MaybeUninit::<T>::zeroed();
    // SAFETY: the value's own bytes, zero until they are read; the caller's
    // promise for the rest. Any bytes are a value (`Plain`).
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(value.as_mut_ptr().cast::<u8>(), size_of::<T>());
        memory::read_bytes(at as u64, bytes).then(|| value.assume_init())
    }
}

/// Fills `to` from `at`; `false` (and `to` in any state) where that cannot be
/// read whole.
///
/// # Safety
/// As [`read`].
pub(crate) unsafe fn read_bytes(at: usize, to: &mut [u8]) -> bool {
    // SAFETY: the caller's promise.
    unsafe { memory::read_bytes(at as u64, to) }
}

/// Writes `value` at `at`; `false` where that cannot be written.
///
/// # Safety
/// `at` is a place of the title's for such a value, not memory of ours, and
/// the title does not use it at the same time.
pub(crate) unsafe fn write<T: Plain>(at: usize, value: T) -> bool {
    // SAFETY: the value's own bytes, all of them set (`Plain`); the caller's
    // promise for the rest.
    unsafe {
        let bytes = std::slice::from_raw_parts((&raw const value).cast::<u8>(), size_of::<T>());
        memory::write_bytes(at as u64, bytes)
    }
}
