//! Where the title turns a prompt's text into icon numbers: the numbers of the
//! keys' pictures in place of the pad's.
//!
//! The title's interface calls the resolver through a pointer. Ours runs the
//! title's own first and then changes nothing but the numbers in its answer,
//! and only where the mode has a key for every action the text names
//! ([`keys::input_icons`]).
//!
//! From larp-macos (7ee22266, `crates/larp-game/src/prompts/hook.rs`,
//! GPL-3.0-or-later). Unlike there, a name of a group is looked up as one
//! whatever it starts with, as the title itself does.

use std::ffi::{CString, c_char};
use std::mem::offset_of;

use victory_loader::hook_set::{Hashed, HookSet};

use super::base;
use crate::full::carryprobe;
use crate::full::core::{Image, guarded, plays};
use crate::full::memcheck;
use crate::prompts::keys::{self, MAX_ICONS};

/// The interface's pointer to [`RESOLVE`].
const RESOLVER: usize = 0x062f_3370;
/// The icons of a text: (service, text, its length, out [`Icons`], style, mode)
/// -> how many.
const RESOLVE: usize = 0x01d8_7150;
const RESOLVE_CODE: Hashed = Hashed::new(64, "68d411aa002e1156");
/// The hash of a name: (text ending in NUL, its length).
const NAME_HASH: usize = 0x01ac_58b0;
const NAME_HASH_CODE: Hashed = Hashed::new(64, "7149ab1b965c9ace");
/// The group of actions of a hash, null for none: ([`GROUPS`], hash).
const FIND_GROUP: usize = 0x041c_c760;
const FIND_GROUP_CODE: Hashed = Hashed::new(64, "2732070131455449");
const GROUPS: usize = 0x0ab7_7b90;

/// The most of a text that is read: far more than the title's have.
const MOST_TEXT: usize = 512;

/// The resolver's answer.
#[repr(C)]
struct Icons {
    numbers: [u32; MAX_ICONS],
    count: u32,
    /// The prompt's kind, its mapping and flags.
    rest: [u32; 5],
}
const COUNT: usize = offset_of!(Icons, count);
const _: () = assert!(COUNT == 0x18 && size_of::<Icons>() == 0x30);

/// A group: a word of its own, the hashes of its actions and how many.
type Group = [u32; 8];
const GROUP_COUNT: usize = 7;

type Resolve = unsafe extern "system" fn(usize, *const u8, usize, *mut Icons, i32, u8) -> i32;
type NameHash = unsafe extern "system" fn(*const c_char, usize) -> u32;
type FindGroup = unsafe extern "system" fn(usize, u32) -> usize;

pub(super) fn plan(image: &Image, set: &mut HookSet) {
    set.expect("the icons of a text", RESOLVE, RESOLVE_CODE);
    set.expect("the hash of a name", NAME_HASH, NAME_HASH_CODE);
    set.expect("the group of a hash", FIND_GROUP, FIND_GROUP_CODE);
    set.within("the groups of actions", GROUPS, size_of::<usize>());
    set.patch(
        "the pointer to the icons of a text",
        RESOLVER,
        &(image.base + RESOLVE).to_le_bytes(),
        &(resolve_hook as *const () as usize).to_le_bytes(),
    );
}

/// The pointer as the loader leaves it.
#[cfg(test)]
pub(super) fn put_slot(title: &crate::full::testtitle::Title) {
    title.put(RESOLVER, title.base + RESOLVE);
}

/// The actions of a group.
fn members(group: &Group) -> Option<Vec<u32>> {
    let count = usize::try_from(group[GROUP_COUNT]).ok()?;
    (1..GROUP_COUNT)
        .contains(&count)
        .then(|| group[1..=count].to_vec())
}

/// The actions one name of a text stands for: those of the group of that
/// name, or the action itself.
///
/// # Safety
/// The image is at `base`, and this is a call of the resolver.
unsafe fn named(base: usize, name: &[u8]) -> Option<Vec<u32>> {
    let text = CString::new(name).ok()?;
    // SAFETY: the title's functions, whose code was compared before the hook
    // went in; its resolver has just called both with the same arguments. A
    // group is copied at once, as the title does.
    let (hash, group) = unsafe {
        let hash = std::mem::transmute::<usize, NameHash>(base + NAME_HASH)(
            text.as_ptr(),
            text.as_bytes().len(),
        );
        let at = std::mem::transmute::<usize, FindGroup>(base + FIND_GROUP)(base + GROUPS, hash);
        (hash, (at != 0).then(|| memcheck::read::<Group>(at)))
    };
    match group {
        Some(group) => members(&group?),
        None => name.starts_with(b"INPUT").then(|| vec![hash]),
    }
}

/// Whether the title's answer (`answered`, with `count` icons in its list) is
/// one ours can take the place of. An action with keys and no pad button gets
/// no icon of the title's: its list is empty then.
fn fits(answered: i32, count: u32) -> bool {
    if answered > 0 {
        (1..=MAX_ICONS as u32).contains(&count)
    } else {
        count == 0
    }
}

/// Puts the keys' icons into the title's answer; how many, `None` where the
/// answer stays the title's.
///
/// # Safety
/// `text` is null or `len` readable bytes, `out` null or the list the title's
/// resolver has just answered `answered` with.
unsafe fn put_keys(
    text: *const u8,
    len: usize,
    out: *mut Icons,
    style: i32,
    answered: i32,
    named: impl FnMut(&[u8]) -> Option<Vec<u32>>,
) -> Option<i32> {
    if text.is_null() || out.is_null() || len > MOST_TEXT {
        return None;
    }
    // SAFETY: the caller's promise.
    let count = unsafe { (&raw const (*out).count).read_unaligned() };
    if !fits(answered, count) {
        return None;
    }
    // SAFETY: the caller's promise.
    let text = unsafe { std::slice::from_raw_parts(text, len) };
    let instead = carryprobe::text_for_the_keys(text);
    let text = instead.as_ref().map_or(text, |name| name.text());
    let icons = keys::input_icons(text, style, named)?;
    let count = icons.len().min(MAX_ICONS);
    // SAFETY: the title's list has room for `MAX_ICONS`. The kind, the mapping
    // and the flags stay the title's.
    unsafe {
        let numbers = (&raw mut (*out).numbers).cast::<u32>();
        for (at, icon) in icons.into_iter().take(count).enumerate() {
            numbers.add(at).write_unaligned(icon);
        }
        (&raw mut (*out).count).write_unaligned(count as u32);
    }
    Some(count as i32)
}

/// In place of [`RESOLVE`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn resolve_hook(
    this: usize,
    text: *const u8,
    len: usize,
    out: *mut Icons,
    style: i32,
    mode: u8,
) -> i32 {
    let base = base();
    let mut instead = None;
    if !text.is_null() && len <= MOST_TEXT {
        // SAFETY: the caller's text, `len` bytes.
        let text = unsafe { std::slice::from_raw_parts(text, len) };
        guarded(|| instead = carryprobe::text_for_the_title(text));
    }
    let (titles, titles_len) = instead.as_ref().map_or((text, len), |name| {
        (name.text().as_ptr(), name.text().len())
    });
    // SAFETY: the title's function with its own arguments, or a text of ours
    // that ends in NUL as its own do and lives on; the base was set before a
    // thread of the title ran.
    let answered = unsafe {
        std::mem::transmute::<usize, Resolve>(base + RESOLVE)(
            this, titles, titles_len, out, style, mode,
        )
    };
    let mut ours = None;
    if plays() {
        // SAFETY: the caller's text and list, both alive for this call.
        guarded(|| unsafe {
            ours = put_keys(text, len, out, style, answered, |name| named(base, name));
        });
    }
    ours.unwrap_or(answered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_has_the_actions_it_counts() {
        let group = |count| [7, 11, 12, 13, 14, 15, 16, count];
        assert_eq!(members(&group(1)), Some(vec![11]));
        assert_eq!(members(&group(6)), Some(vec![11, 12, 13, 14, 15, 16]));
        for impossible in [0, 7, u32::MAX] {
            assert_eq!(members(&group(impossible)), None, "{impossible}");
        }
    }

    #[test]
    fn only_a_list_of_icons_is_changed() {
        assert!(fits(1, 1) && fits(3, 6));
        assert!(fits(0, 0), "keys, but no pad button");
        for (answered, count) in [(1, 0), (1, 7), (0, 1), (-1, 3)] {
            assert!(!fits(answered, count), "{answered} {count}");
        }
    }

    /// The mode is off: the title's own answer, untouched, and nothing of the
    /// title's looked up beside it.
    #[test]
    fn with_the_mode_off_the_answer_is_the_titles() {
        unsafe extern "system" fn titles(
            this: usize,
            _: *const u8,
            len: usize,
            out: *mut Icons,
            style: i32,
            mode: u8,
        ) -> i32 {
            // SAFETY: the test's list.
            unsafe { (&raw mut (*out).count).write(2) };
            this as i32 + len as i32 + style + i32::from(mode)
        }
        let title = crate::full::testtitle::Title::new();
        title.put_function(RESOLVE, titles as *const () as usize);
        let _lock = crate::full::testtitle::test_lock();
        let was = super::super::BASE.swap(title.base, std::sync::atomic::Ordering::AcqRel);
        let mut out = Icons {
            numbers: [26; MAX_ICONS],
            count: 0,
            rest: [9; 5],
        };
        // SAFETY: a text of three bytes and a list of the title's size.
        let answered = unsafe { resolve_hook(1000, b"ABC".as_ptr(), 3, &raw mut out, 20, 100) };
        super::super::BASE.store(was, std::sync::atomic::Ordering::Release);
        assert_eq!(answered, 1123);
        assert_eq!((out.numbers, out.count, out.rest), ([26; 6], 2, [9; 5]));
    }

    /// Without the pictures in the icon movie there is no answer of ours, and
    /// the list is not touched.
    #[test]
    fn a_text_that_cannot_be_read_changes_nothing() {
        let mut out = Icons {
            numbers: [26; MAX_ICONS],
            count: 1,
            rest: [9; 5],
        };
        let list = &raw mut out;
        // SAFETY: null, or texts and a list of the test's.
        unsafe {
            assert_eq!(put_keys(std::ptr::null(), 3, list, 0, 1, |_| None), None);
            let long = vec![b'A'; MOST_TEXT + 1];
            assert_eq!(
                put_keys(long.as_ptr(), long.len(), list, 0, 1, |_| None),
                None
            );
            let text = b"INPUT_JUMP";
            let null = std::ptr::null_mut();
            assert_eq!(
                put_keys(text.as_ptr(), text.len(), null, 0, 1, |_| None),
                None
            );
        }
        assert_eq!((out.numbers, out.count), ([26; 6], 1));
    }
}
