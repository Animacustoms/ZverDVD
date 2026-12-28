//! The title's own input contexts, read from its memory while it loads them
//! (build 1.0.2.1). None of it is in this repository or written to a file.
//!
//! The title parses its control data and hands the list of contexts to
//! [`LOAD`], once for each file of it, under its own lock. The parser's
//! description of the structure, in the title's data, says where each field
//! is. [`watch`] copies the fields the rules need ([`Context`]) before the
//! title's code runs; every read is guarded and bounded, and what does not
//! look like a list turns the whole mode off with the reason
//! ([`crate::full::give_up`]).

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::{Image, Part};
use crate::full::memcheck;

/// Takes a file's contexts in: `(ecx = count, rdx = the contexts)`.
const LOAD: usize = 0x0160_bca0;
/// `push rbp; push r15; push r14; push r12`: whole instructions that can move.
const LOAD_PROLOGUE: Hashed = Hashed::new(7, "7e05e8301a0c86fd");
const LOAD_CODE: Hashed = Hashed::new(22, "8dc71e55f9b3bad1");
/// The size of a context and its place in the list, in [`LOAD`]:
/// `imul r15, rax, 0xb0`.
const LOAD_SIZE: usize = 0x0160_bd16;
const LOAD_SIZE_CODE: Hashed = Hashed::new(7, "5a2a96536f1de8bb");

/// One context, as the parser leaves it.
const CONTEXT_SIZE: usize = 0xb0;
const NAME: usize = 0x00;
const GROUP: usize = 0x0c;
const ACTIONS: usize = 0x20;
const ALLOWED: usize = 0x30;
const DISALLOWED: usize = 0x40;
const CHILDREN: usize = 0xa0;
/// An array's count and items, after its capacity.
const COUNT: usize = 4;
const ITEMS: usize = 8;

/// No list of the title comes near these.
const MOST_CONTEXTS: u32 = 4096;
const MOST_HASHES: u32 = 2048;

/// An input context of the title; names are hashes there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Context {
    pub hash: u32,
    /// The game group, 0 for none.
    pub group: u32,
    pub actions: Vec<u32>,
    /// Let through from below.
    pub allowed: Vec<u32>,
    pub disallowed: Vec<u32>,
    /// Contexts that are on with it.
    pub children: Vec<u32>,
}

static ORIGINAL_LOAD: AtomicUsize = AtomicUsize::new(0);
/// Every context so far; a later file's word on one replaces the earlier.
static ALL: Mutex<Vec<Context>> = Mutex::new(Vec::new());
/// The files taken in.
static FILES: AtomicU32 = AtomicU32::new(0);

/// How many lists the title has handed over.
pub(crate) fn files() -> u32 {
    FILES.load(Ordering::Acquire)
}

/// The array of hashes at `at`.
fn hashes(at: usize) -> Option<Vec<u32>> {
    // SAFETY: guarded reads of a list the title passed to [`LOAD`], on the
    // thread that reads it next; it is written by nobody meanwhile.
    unsafe {
        let count = memcheck::read::<u32>(at.checked_add(COUNT)?)?;
        if count == 0 {
            return Some(Vec::new());
        }
        let items = memcheck::read::<usize>(at.checked_add(ITEMS)?)?;
        if count > MOST_HASHES || items == 0 {
            return None;
        }
        (0..count as usize)
            .map(|i| memcheck::read::<u32>(items.checked_add(i * 4)?))
            .collect()
    }
}

fn context(at: usize) -> Option<Context> {
    // SAFETY: as in [`hashes`].
    let (hash, group) = unsafe {
        (
            memcheck::read::<u32>(at.checked_add(NAME)?)?,
            memcheck::read::<u32>(at.checked_add(GROUP)?)?,
        )
    };
    (hash != 0).then_some(())?;
    Some(Context {
        hash,
        group,
        actions: hashes(at + ACTIONS)?,
        allowed: hashes(at + ALLOWED)?,
        disallowed: hashes(at + DISALLOWED)?,
        children: hashes(at + CHILDREN)?,
    })
}

/// The `count` contexts at `items`; an error where they are not a list as
/// build 1.0.2.1 has it.
fn read(count: u32, items: usize) -> Result<Vec<Context>, String> {
    if count > MOST_CONTEXTS || (count != 0 && items == 0) {
        return Err(format!("a list of {count} input contexts"));
    }
    (0..count as usize)
        .map(|i| {
            items
                .checked_add(i * CONTEXT_SIZE)
                .and_then(context)
                .ok_or_else(|| format!("input context {i} of {count} cannot be read"))
        })
        .collect()
}

/// `new` into `all`, by their hashes.
fn merge(all: &mut Vec<Context>, new: Vec<Context>) {
    for context in new {
        match all.iter_mut().find(|c| c.hash == context.hash) {
            Some(old) => *old = context,
            None => all.push(context),
        }
    }
}

type LoadFn = unsafe extern "C" fn(u32, usize) -> u64;

/// In place of [`LOAD`].
unsafe extern "C" fn load_hook(count: u32, items: usize) -> u64 {
    whole(|| take(count, items));
    // Acquire: pairs with the store the detour made before the hook was in.
    let original = ORIGINAL_LOAD.load(Ordering::Acquire);
    // SAFETY: the copy of the title's function the detour kept, with the
    // arguments the title gave.
    unsafe { std::mem::transmute::<usize, LoadFn>(original)(count, items) }
}

/// A panic must not cross into the title; it ends the mode.
fn whole(read: impl FnOnce() + std::panic::UnwindSafe) {
    if std::panic::catch_unwind(read).is_err() {
        crate::full::give_up("reading the input contexts failed");
    }
}

fn take(count: u32, items: usize) {
    match read(count, items) {
        Ok(new) => {
            let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
            merge(&mut all, new);
            crate::full::inputrules::set(&all);
            drop(all);
            FILES.fetch_add(1, Ordering::AcqRel);
            if crate::full::check::on() {
                crate::full::check::loaded();
            } else {
                crate::full::keymap::contexts_changed();
            }
        }
        Err(why) => crate::full::give_up(&format!("{why}: not as in build 1.0.2.1")),
    }
}

/// The contexts of the title for the rules.
pub(crate) const PART: Part = Part {
    name: "title contexts",
    plan,
    placed: |_| {},
};

pub(crate) fn plan(_: &Image, set: &mut HookSet) -> Result<(), String> {
    set.expect("the loading of input contexts", LOAD, LOAD_CODE);
    set.expect("the size of an input context", LOAD_SIZE, LOAD_SIZE_CODE);
    set.detour(
        "the loading of input contexts",
        LOAD,
        LOAD_PROLOGUE,
        &[],
        load_hook as *const () as usize,
        &ORIGINAL_LOAD,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list in the title's layout, made up.
    struct Made {
        bytes: Vec<u64>,
        _arrays: Vec<Box<[u32]>>,
    }

    fn made(contexts: &[Context]) -> Made {
        let mut bytes = vec![0u64; contexts.len() * CONTEXT_SIZE / 8];
        let mut arrays = Vec::new();
        for (i, c) in contexts.iter().enumerate() {
            let at = i * CONTEXT_SIZE / 8;
            bytes[at + NAME / 8] = u64::from(c.hash);
            bytes[at + GROUP / 8] = u64::from(c.group) << 32;
            for (field, list) in [
                (ACTIONS, &c.actions),
                (ALLOWED, &c.allowed),
                (DISALLOWED, &c.disallowed),
                (CHILDREN, &c.children),
            ] {
                let list: Box<[u32]> = list.as_slice().into();
                bytes[at + field / 8] = (list.len() as u64) << 32 | 0x77;
                bytes[at + field / 8 + 1] = if list.is_empty() {
                    0
                } else {
                    list.as_ptr() as u64
                };
                arrays.push(list);
            }
        }
        Made {
            bytes,
            _arrays: arrays,
        }
    }

    fn two() -> [Context; 2] {
        [
            Context {
                hash: 0x11,
                group: 0x22,
                actions: vec![1, 2, 3],
                allowed: vec![4],
                disallowed: vec![2],
                children: vec![0x33],
            },
            Context {
                hash: 0x33,
                ..Context::default()
            },
        ]
    }

    #[test]
    fn a_list_is_read_as_the_parser_leaves_it() {
        let list = made(&two());
        assert_eq!(read(2, list.bytes.as_ptr() as usize), Ok(two().to_vec()));
        assert_eq!(read(0, 0), Ok(Vec::new()));
    }

    #[test]
    fn what_is_no_list_is_refused_and_nothing_crashes() {
        let mut list = made(&two());
        let at = |l: &Made| l.bytes.as_ptr() as usize;
        assert!(read(MOST_CONTEXTS + 1, at(&list)).is_err());
        assert!(read(1, 0).is_err());
        assert!(read(1, 0x10).is_err(), "a page that is not there");
        assert!(read(1, usize::MAX - 8).is_err());
        let actions = ACTIONS / 8;
        let whole = list.bytes[actions];
        list.bytes[actions] = u64::from(MOST_HASHES + 1) << 32;
        assert!(read(1, at(&list)).is_err(), "too many actions");
        list.bytes[actions] = whole;
        list.bytes[actions + 1] = 0x10;
        assert!(read(1, at(&list)).is_err(), "actions that are not there");
        let mut nameless = made(&two());
        nameless.bytes[0] = 0;
        assert!(read(1, at(&nameless)).is_err());
    }

    #[test]
    fn contexts_that_cannot_be_read_end_the_mode() {
        let why = crate::full::ended_by(|| take(1, 0x10));
        assert!(why.ends_with("not as in build 1.0.2.1"), "{why}");
        let why = crate::full::ended_by(|| whole(|| panic!("on purpose")));
        assert_eq!(why, "reading the input contexts failed");
    }

    #[test]
    fn a_later_file_has_the_last_word_on_a_context() {
        let mut all = two().to_vec();
        let newer = Context {
            hash: 0x11,
            actions: vec![9],
            ..Context::default()
        };
        let other = Context {
            hash: 0x44,
            ..Context::default()
        };
        merge(&mut all, vec![newer.clone(), other.clone()]);
        assert_eq!(all, [newer, two()[1].clone(), other]);
    }
}
