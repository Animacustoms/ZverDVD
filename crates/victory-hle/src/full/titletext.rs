//! Words for the rows of the title's settings that the console build has no
//! text for.
//!
//! The rows of the mouse's sensitivity are in it, their labels are not in its
//! text databases. The title's lookup is hooked: a key that no database has
//! and that one of those rows asks for gets an entry with our words. Every
//! other answer is the title's.
//!
//! From larp-macos (7ee22266, `crates/larp-hle/src/titletext.rs`,
//! GPL-3.0-or-later). There the keys are in the code; here they are read from
//! the title's own rows, and the language is the title's text's, not the
//! launcher's.
//!
//! Addresses are offsets in build 1.0.2.1.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::{Image, Part, guarded, on};
use crate::full::memcheck;

/// The text of a key: (&database, key, raw, &found database) -> entry, 0 for
/// none. A database that is none: every one loaded, the newest first.
const TEXT_LOOKUP: usize = 0x0375_80d0;
const TEXT_LOOKUP_CODE: Hashed = Hashed::new(59, "2d93bbda1503121b");
/// How a text object of the title calls it.
const TEXT_LOOKUP_CALLER: usize = 0x00c3_f5f0;
const TEXT_LOOKUP_CALLER_CODE: Hashed = Hashed::new(16, "7e313bdae55e2e60");
/// Every loaded database, as the title's own callers ask for it.
const ANY_DATABASE: u64 = 0xffff_ffff_0000_0000;

/// Where the title makes the first tab of its settings, and in it the key of
/// that tab's name: every language has a text for it.
const KNOWN: usize = 0x023a_5647;
const KNOWN_CODE: Hashed = Hashed::new(32, "2dcbedfdc2b83e95");
const KNOWN_KEY: usize = 0x023a_5657;

/// The method table of an entry with one text, which our entries have, and
/// that of one with several forms of it; the methods that tell them.
const PLAIN: usize = 0x0650_1a20;
const PLAIN_FREE: usize = 0x0375_6740;
const PLAIN_FREE_CODE: Hashed = Hashed::new(47, "64276371668006b5");
const PLAIN_TEXT: usize = 0x0375_6770;
const PLAIN_TEXT_CODE: Hashed = Hashed::new(33, "300f2fc7e2344928");
const FORMS: usize = 0x0650_1a60;
const FORMS_TEXT: usize = 0x0375_65c0;
const FORMS_TEXT_CODE: Hashed = Hashed::new(69, "ab32db20a380b3a9");
/// In an entry its text; in one with several their number and where they are,
/// each beginning with its text.
const ENTRY_TEXT: usize = 0x08;
const ENTRY_FORMS_COUNT: usize = 0x0c;
const ENTRY_FORMS: usize = 0x10;

/// The title's rows of the mouse's sensitivity, one after another: look and
/// aim, each horizontal and vertical. In a row the keys of its label and of
/// the words about it.
const ROWS: usize = 0x06c5_8000;
const ROWS_CODE: Hashed = Hashed::new(ROW_SIZE * WORDS.len(), "33a0e0ddb8efd4f7");
const ROW_SIZE: usize = 0x2c;
const ROW_LABEL: usize = 0x0c;
const ROW_ABOUT: usize = 0x14;

/// Our words for a row, its label and what it does, in English and Russian.
struct Words {
    label: [&'static str; 2],
    about: [&'static str; 2],
}

const WORDS: [Words; 4] = [
    Words {
        label: [
            "Mouse look sensitivity (horizontal)\0",
            "Чувствительность мыши при обзоре (по горизонтали)\0",
        ],
        about: [
            "How fast the mouse turns the camera left and right.\0",
            "Как быстро мышь поворачивает камеру влево и вправо.\0",
        ],
    },
    Words {
        label: [
            "Mouse look sensitivity (vertical)\0",
            "Чувствительность мыши при обзоре (по вертикали)\0",
        ],
        about: [
            "How fast the mouse turns the camera up and down.\0",
            "Как быстро мышь поворачивает камеру вверх и вниз.\0",
        ],
    },
    Words {
        label: [
            "Mouse aim sensitivity (horizontal)\0",
            "Чувствительность мыши при прицеливании (по горизонтали)\0",
        ],
        about: [
            "How fast the mouse moves your aim left and right.\0",
            "Как быстро мышь перемещает прицел влево и вправо.\0",
        ],
    },
    Words {
        label: [
            "Mouse aim sensitivity (vertical)\0",
            "Чувствительность мыши при прицеливании (по вертикали)\0",
        ],
        about: [
            "How fast the mouse moves your aim up and down.\0",
            "Как быстро мышь перемещает прицел вверх и вниз.\0",
        ],
    },
];

/// The keys of the title's rows, with our words for each.
struct Keys {
    image: Image,
    /// A key every language has a text for.
    known: u32,
    rows: Vec<(u32, [&'static str; 2])>,
}

static KEYS: OnceLock<Keys> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// The entries made, by their words' address. The title keeps pointers to
/// them, so they live as long as it does: at most two for each key.
static ENTRIES: Mutex<Vec<&'static Entry>> = Mutex::new(Vec::new());

type LookupFn = unsafe extern "system" fn(*mut u64, u32, u32, usize) -> usize;

/// A text entry of the title's class [`PLAIN`], as large as those are.
#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
struct Entry {
    vtable: usize,
    text: usize,
}

pub(crate) const PART: Part = Part {
    name: "words of the settings",
    plan,
    placed,
};

fn plan(_: &Image, set: &mut HookSet) -> Result<(), String> {
    set.expect("the text of a key", TEXT_LOOKUP, TEXT_LOOKUP_CODE);
    set.expect(
        "a text's call for it",
        TEXT_LOOKUP_CALLER,
        TEXT_LOOKUP_CALLER_CODE,
    );
    set.expect("the first tab of the settings", KNOWN, KNOWN_CODE);
    set.expect("the mouse's rows of the settings", ROWS, ROWS_CODE);
    set.expect("the end of a text entry", PLAIN_FREE, PLAIN_FREE_CODE);
    set.expect("the text of an entry", PLAIN_TEXT, PLAIN_TEXT_CODE);
    set.expect("the text of an entry of forms", FORMS_TEXT, FORMS_TEXT_CODE);
    set.within("a text entry's methods", PLAIN, 0x10);
    set.within("the methods of an entry of forms", FORMS, 0x10);
    set.detour(
        "the text of a key",
        TEXT_LOOKUP,
        Hashed::new(6, "3d55bbeaa91b99fa"),
        &[],
        lookup_hook as *const () as usize,
        &ORIGINAL,
    );
    Ok(())
}

fn placed(image: &Image) {
    match keys_of(image) {
        Some(keys) => drop(KEYS.set(keys)),
        None => {
            tracing::warn!("settings: the mouse's rows could not be read, they stay without words")
        }
    }
}

/// What the title's image has, whose places [`plan`] compared.
fn keys_of(image: &Image) -> Option<Keys> {
    // SAFETY: the title's image, through guarded copies.
    let read = |at| unsafe { memcheck::read::<u32>(image.base + at) };
    // SAFETY: as above.
    let method = |at| unsafe { memcheck::read::<usize>(image.base + at) };
    let methods = [
        (PLAIN, PLAIN_FREE),
        (PLAIN + 8, PLAIN_TEXT),
        (FORMS + 8, FORMS_TEXT),
    ];
    if methods
        .iter()
        .any(|&(at, code)| method(at) != Some(image.base + code))
    {
        return None;
    }
    let mut rows = Vec::with_capacity(2 * WORDS.len());
    for (n, words) in WORDS.iter().enumerate() {
        let row = ROWS + n * ROW_SIZE;
        rows.push((read(row + ROW_LABEL)?, words.label));
        rows.push((read(row + ROW_ABOUT)?, words.about));
    }
    Some(Keys {
        image: *image,
        known: read(KNOWN_KEY)?,
        rows,
    })
}

/// The text is written in Cyrillic letters: UTF-8 has them behind these two.
fn is_russian(text: &[u8]) -> bool {
    text.iter().any(|byte| matches!(byte, 0xd0 | 0xd1))
}

/// The first two bytes of the text of the title's entry at `entry`, whichever
/// of the two classes it is of. `None` where it is of neither.
fn start_of(base: usize, entry: usize) -> Option<[u8; 2]> {
    // SAFETY: the entry the title just gave and its text, through guarded
    // copies; the first letter is enough, and a text is never that short.
    unsafe {
        let text = match memcheck::read::<usize>(entry)?.checked_sub(base)? {
            PLAIN => memcheck::read::<usize>(entry + ENTRY_TEXT)?,
            FORMS if memcheck::read::<u32>(entry + ENTRY_FORMS_COUNT)? > 0 => {
                memcheck::read::<usize>(memcheck::read::<usize>(entry + ENTRY_FORMS)?)?
            }
            _ => return None,
        };
        memcheck::read(text)
    }
}

/// Our entry for `words`, in the language of `known`, the title's entry for a
/// key it has. `None` where that is no entry.
fn entry_for(keys: &Keys, words: [&'static str; 2], known: usize) -> Option<&'static Entry> {
    let start = start_of(keys.image.base, known)?;
    let vtable = keys.image.base + PLAIN;
    let text = words[usize::from(is_russian(&start))].as_ptr() as usize;
    let mut entries = ENTRIES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = entries.iter().find(|entry| entry.text == text) {
        return Some(entry);
    }
    let entry: &'static Entry = Box::leak(Box::new(Entry { vtable, text }));
    entries.push(entry);
    Some(entry)
}

/// In place of [`TEXT_LOOKUP`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn lookup_hook(
    database: *mut u64,
    key: u32,
    raw: u32,
    found: usize,
) -> usize {
    // SAFETY: the detour stored the title's function of this signature before
    // the hook could be reached.
    let original =
        unsafe { std::mem::transmute::<usize, LookupFn>(ORIGINAL.load(Ordering::Acquire)) };
    // SAFETY: the title's own arguments.
    let entry = unsafe { original(database, key, raw, found) };
    if entry != 0 || !on() {
        return entry;
    }
    let Some(keys) = KEYS.get() else {
        return entry;
    };
    let Some(&(_, words)) = keys.rows.iter().find(|(k, _)| *k == key) else {
        return entry;
    };
    let mut any = ANY_DATABASE;
    // SAFETY: the title's function with the arguments of its own callers,
    // inside its own lookup, whose lock its nested calls may take again; none
    // of ours is held.
    let known = unsafe { original(&raw mut any, keys.known, 0, 0) };
    let mut ours = None;
    guarded(|| ours = entry_for(keys, words, known));
    if ours.is_none() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!("settings: a text of the title's is not what was expected, the mouse's rows stay without words (said once)");
        });
    }
    ours.map_or(0, |entry| std::ptr::from_ref(entry) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::full::testtitle::{Title, test_lock};

    fn keys(title: &Title) -> Keys {
        for n in 0..WORDS.len() {
            let row = ROWS + n * ROW_SIZE;
            title.put(row + ROW_LABEL, 100 + n as u32);
            title.put(row + ROW_ABOUT, 200 + n as u32);
        }
        title.put(KNOWN_KEY, 7u32);
        for (at, code) in [
            (PLAIN, PLAIN_FREE),
            (PLAIN + 8, PLAIN_TEXT),
            (FORMS + 8, FORMS_TEXT),
        ] {
            title.put(at, title.base + code);
        }
        let image = Image {
            base: title.base,
            size: Title::SIZE,
        };
        keys_of(&image).expect("the rows")
    }

    #[test]
    fn every_row_of_the_title_has_words() {
        let title = Title::new();
        let nothing = Image {
            base: title.base,
            size: Title::SIZE,
        };
        assert!(keys_of(&nothing).is_none(), "nothing there to read");
        let keys = keys(&title);
        assert_eq!(keys.known, 7);
        let asked: Vec<u32> = keys.rows.iter().map(|row| row.0).collect();
        assert_eq!(asked, [100, 200, 101, 201, 102, 202, 103, 203]);
        for (_, [english, russian]) in keys.rows {
            for text in [english, russian] {
                assert_eq!(text.find('\0'), Some(text.len() - 1), "{text}");
            }
            assert!(!is_russian(english.as_bytes()) && is_russian(russian.as_bytes()));
        }
        title.put(PLAIN + 8, title.base + FORMS_TEXT);
        assert!(keys_of(&keys.image).is_none(), "another class of entries");
    }

    /// Whichever class the title's own entry is of tells the language; ours
    /// are of the one that has a text and nothing behind it.
    #[test]
    fn our_entries_are_of_the_class_with_one_text() {
        let _lock = test_lock();
        let title = Title::new();
        let keys = keys(&title);
        let text = "Экран\0".as_ptr() as usize;
        let form = [text, 0, 0, 0];
        let plain = [title.base + PLAIN, text];
        let forms = [title.base + FORMS, 1 << 32, form.as_ptr() as usize, 0];
        let none = [title.base + FORMS, 0, form.as_ptr() as usize, 0];
        let other = [title.base + 0x1000, text];
        std::hint::black_box((&form, &plain, &forms, &none, &other));
        let words = WORDS[2].about;
        for known in [&plain[..], &forms] {
            let entry = entry_for(&keys, words, known.as_ptr() as usize).expect("an entry");
            assert_eq!(entry.vtable, title.base + PLAIN);
            assert_eq!(entry.text, words[1].as_ptr() as usize);
            // For the next test's title.
            ENTRIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        for known in [&none[..], &other] {
            assert_eq!(entry_for(&keys, words, known.as_ptr() as usize), None);
        }
    }

    /// The key every language has, and the title's answers for it.
    static TITLES: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn titles(database: *mut u64, key: u32, _: u32, _: usize) -> usize {
        match key {
            // SAFETY: the hook's own word.
            7 if unsafe { *database } == ANY_DATABASE => TITLES.load(Ordering::Relaxed),
            50 => 0x5050,
            _ => 0,
        }
    }

    #[test]
    fn only_a_row_without_words_gets_ours() {
        let _lock = test_lock();
        let title = Title::new();
        let _ = KEYS.set(keys(&title));
        let class = title.base + PLAIN;
        let entry = |text: &'static str| Entry {
            vtable: class,
            text: text.as_ptr() as usize,
        };
        let (english, russian) = (entry("Display\0"), entry("Экран\0"));
        let odd = Entry {
            vtable: 8,
            ..entry("Display\0")
        };
        let known = |entry: &Entry| {
            TITLES.store(std::ptr::from_ref(entry) as usize, Ordering::Relaxed);
        };
        let was = ORIGINAL.swap(titles as *const () as usize, Ordering::AcqRel);
        let ask = |key| {
            let mut database = 3u64;
            // SAFETY: the title's stand-in, which takes any numbers.
            unsafe { lookup_hook(&raw mut database, key, 0, 0) }
        };
        let words = |at: usize| {
            // SAFETY: an entry of ours, which is never freed.
            let entry = unsafe { &*(at as *const Entry) };
            assert_eq!(entry.vtable, class);
            entry.text
        };
        known(&english);
        assert_eq!(ask(101), 0, "the mode is off");

        let on = crate::full::on_in_this_test();
        assert_eq!(ask(50), 0x5050, "the title has a text");
        assert_eq!(ask(51), 0, "no row of the mouse's");
        let look = ask(101);
        assert_eq!(words(look), WORDS[1].label[0].as_ptr() as usize);
        assert_eq!(ask(101), look, "made once");
        assert_eq!(words(ask(203)), WORDS[3].about[0].as_ptr() as usize);
        known(&russian);
        assert_eq!(words(ask(101)), WORDS[1].label[1].as_ptr() as usize);
        known(&odd);
        assert_eq!(ask(101), 0, "no entry as the title's are");
        TITLES.store(0, Ordering::Relaxed);
        assert_eq!(ask(101), 0, "the title has no text yet");
        drop(on);
        ORIGINAL.store(was, Ordering::Release);
    }
}
