//! mac: more guards of the title's own faults (build 1.0.2.1), each in a file of its own and behind a switch of its own,
//! all off by default. This file asks them in turn at start and has what they share.
//!
//! None keeps bytes of the title's: only where its code lies, how long it is and its hash (docs/asset-policy.md). What a
//! hook needs of the bytes is read from the user's image once the hash is right.

/// Code of the title's a guard relies on: where, how long, and its FNV-1a hash.
///
/// It holds none of the title's reads of its thread-local block (`mov r64, gs:[58h]`): the loader has rewritten those when
/// a guard looks (`crate::tls::redirect`), so such a hash fits the file and never the running image. [`same`] sees to it.
pub(crate) type Known = (usize, usize, u64);

/// Whether the image of `size` bytes at `base` holds all of `known`; else where the first other code is.
///
/// # Safety
/// `base` is mapped for `size` bytes.
#[cfg(windows)]
pub(crate) unsafe fn holds(known: &[Known], base: usize, size: usize) -> Result<(), String> {
    for &(at, len, hash) in known {
        // SAFETY: inside the image, checked first.
        let same = at + len <= size && crate::title_guards::fnv1a(unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }) == hash;
        if !same {
            return Err(format!("title+{at:#x} is not the code expected (another build?)"));
        }
    }
    Ok(())
}

/// `N` bytes of the image's code at `at`, copied: a hook writes over them.
///
/// # Safety
/// They are mapped.
#[cfg(windows)]
pub(crate) unsafe fn bytes<const N: usize>(at: usize) -> [u8; N] {
    // SAFETY: the caller's promise.
    unsafe { (at as *const [u8; N]).read_unaligned() }
}

/// Puts those in place whose switch is set, as `value` says: a start-up line for each.
///
/// # Safety
/// `base` is the mapped title image of `size` bytes; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: impl Fn(&str) -> Option<String>, base: usize, size: usize) -> Vec<String> {
    type Place = unsafe fn(Option<&str>, usize, usize) -> Option<String>;
    let guards: [(&str, Place); 10] = [
        (crate::wait_events::SWITCH, crate::wait_events::at_start),
        (crate::title_stops::SWITCH, crate::title_stops::at_start),
        (crate::stale_job::SWITCH, crate::stale_job::at_start),
        (crate::texture_room::SWITCH, crate::texture_room::at_start),
        (crate::batch_wait::SWITCH, crate::batch_wait::at_start),
        (crate::reset_pass::SWITCH, crate::reset_pass::at_start),
        (crate::table_binds::SWITCH, crate::table_binds::at_start),
        (crate::empty_reads::SWITCH, crate::empty_reads::at_start),
        (crate::first_level::SWITCH, crate::first_level::at_start),
        (crate::batch_contexts::SWITCH, crate::batch_contexts::at_start),
    ];
    guards
        .into_iter()
        .filter_map(|(name, place)| {
            let value = value(name);
            // SAFETY: the caller's promises.
            unsafe { place(value.as_deref(), base, size) }.map(|line| format!("{name} {line}"))
        })
        .collect()
}

/// The hashes against an image's code, and that the running image has the same bytes there.
#[cfg(all(test, windows))]
pub(crate) fn same<'a>(known: &[Known], code: &impl Fn(usize, usize) -> &'a [u8]) {
    for &(at, len, hash) in known {
        assert_eq!(crate::title_guards::fnv1a(code(at, len)), hash, "title+{at:#x}");
        // The read is nine bytes long; one that begins in the range counts.
        for (i, read) in code(at, len + 8).windows(9).enumerate() {
            let rewritten = read[0] == 0x65 && matches!(read[1], 0x48 | 0x4C) && read[2] == 0x8B && read[3] & 0xC7 == 4 && read[4..] == [0x25, 0x58, 0, 0, 0];
            assert!(!rewritten, "title+{:#x} is rewritten before the guard looks", at + i);
        }
    }
}

/// Every guard's code against an image's (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
    crate::wait_events::known_in(&code);
    crate::title_stops::known_in(&code);
    crate::stale_job::known_in(&code);
    crate::texture_room::known_in(&code);
    crate::batch_wait::known_in(&code);
    crate::reset_pass::known_in(&code);
    crate::empty_reads::known_in(&code);
    crate::first_level::known_in(&code);
    crate::batch_contexts::known_in(&code);
    crate::view_slots::known_in(&code);
    crate::table_binds::known_in(&code);
}
