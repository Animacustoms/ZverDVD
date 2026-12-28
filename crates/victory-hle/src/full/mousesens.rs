//! The title's own settings of the mouse's sensitivity, for the look
//! (`crate::full::mouselook`).
//!
//! The title's settings still have them, saved and loaded with the rest: look
//! and aim, horizontal and vertical, for third and first person, 0 to 20 with
//! 5 as the default. Three things are missing in the console build, and each
//! has a hook here:
//! - Nothing reads them. The camera's listener ([`LISTENER`]) copies the
//!   stick's only; before it runs, the mouse's are read out of the same block,
//!   and the end of their range with the title's own function.
//! - Their rows are hidden. Whether a row shows is asked of [`CONDITION`],
//!   which answers "no" to "keyboard and mouse in use". It gets a true answer,
//!   so the title shows the mouse's rows or the pad's. The rows' words come
//!   from `crate::full::titletext`.
//! - Whether the camera applies the look or the aim pair is only known in its
//!   sensitivity step ([`CAMERA_SENS`]), which is asked in passing
//!   ([`camera_aiming`]).
//!
//! From larp-macos (7ee22266, `crates/larp-hle/src/mousesens.rs`,
//! GPL-3.0-or-later). Its rows for first person belong to a part of its own
//! that is not here, so the title keeps them hidden; in first person the look
//! goes by what the title has saved for it, its default where nobody set it.
//!
//! Addresses are offsets in build 1.0.2.1.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::{Image, Part, guarded, keyboard_mouse_in_use, on};
use crate::full::memcheck;

/// The mouse's settings of one person's structure, in its order.
const KINDS: [Kind; 4] = [
    Kind {
        what: "the setting of the mouse's look, horizontal",
        aim: false,
        vertical: false,
        code: Hashed::new(MEMBER_REST, "a005fc584c99952b"),
    },
    Kind {
        what: "the setting of the mouse's look, vertical",
        aim: false,
        vertical: true,
        code: Hashed::new(MEMBER_REST, "789280598c220cfb"),
    },
    Kind {
        what: "the setting of the mouse's aim, horizontal",
        aim: true,
        vertical: false,
        code: Hashed::new(MEMBER_REST, "1e3d4295d545ba0f"),
    },
    Kind {
        what: "the setting of the mouse's aim, vertical",
        aim: true,
        vertical: true,
        code: Hashed::new(MEMBER_REST, "6d6b5d9022df956b"),
    },
];

struct Kind {
    what: &'static str,
    aim: bool,
    vertical: bool,
    /// The title's record of the setting behind its first word: its name,
    /// that it is a whole number, and its default ([`DEFAULT`]).
    code: Hashed,
}

/// One person's structure of settings.
struct Person {
    /// Where it lies in the block of all settings.
    at: usize,
    /// The global with its description, and its header, which has where each
    /// setting lies in it.
    kind: usize,
    header: usize,
    /// The records of [`KINDS`], one after another, and what the first word of
    /// each points at.
    records: usize,
    items: usize,
}

/// Third person, then first.
const PERSONS: [Person; 2] = [
    Person {
        at: 0x178,
        kind: 0x06c3_3b40,
        header: 0x06c3_3b48,
        records: 0x06c3_3a61,
        items: 0x06c3_3918,
    },
    Person {
        at: 0x1b8,
        kind: 0x06c3_38a0,
        header: 0x06c3_38a8,
        records: 0x06c3_37c1,
        items: 0x06c3_3678,
    },
];
const RECORD_SIZE: usize = 0x2c;
/// A record without its pointer.
const MEMBER_REST: usize = RECORD_SIZE - 8;
/// The first of [`KINDS`] among a structure's settings.
const FIRST_MEMBER: usize = 6;
/// Where the first setting of a structure lies in it, and where a header has
/// that.
const FIRST_SETTING: usize = 0x10;
const HEADER_OFFSETS: usize = 0x12;

impl Person {
    /// Where the setting `n` of [`KINDS`] lies in the structure.
    const fn within(n: usize) -> usize {
        FIRST_SETTING + 4 * (FIRST_MEMBER + n)
    }
}

/// The default of the settings and the end of their range, until the title's
/// block was read.
const DEFAULT: u32 = 5;
const MAX: u32 = 20;

/// The camera's listener to the settings: (its, the block before, the new).
const LISTENER: usize = 0x0593_6670;
const LISTENER_CODE: Hashed = Hashed::new(19, "7542a49f0531dd14");
/// It takes the third person's structure out of the new block.
const LISTENER_BLOCK: usize = 0x0593_66a1;
const LISTENER_BLOCK_CODE: Hashed = Hashed::new(23, "de548902ad64e071");
/// The two structures' descriptions as it asks for a range.
const LISTENER_THIRD: usize = 0x0593_6715;
const LISTENER_THIRD_CODE: Hashed = Hashed::new(7, "adc8b44498090a63");
const LISTENER_FIRST: usize = 0x0593_6868;
const LISTENER_FIRST_CODE: Hashed = Hashed::new(7, "5e5cf4f845444dd3");
/// Where it is made the listener.
const LISTENER_SET: usize = 0x0597_f990;
const LISTENER_SET_CODE: Hashed = Hashed::new(15, "65dfd69f6d70e2e3");
/// The end of a setting's range: (the structure's description, the structure,
/// the setting) -> -1 for none.
const RANGE_MAX: usize = 0x01c4_77b0;
const RANGE_MAX_CODE: Hashed = Hashed::new(59, "ffcba35d195f185c");

/// Whether a condition of a row holds: (settings, its number, block).
const CONDITION: usize = 0x0224_3190;
const CONDITION_CODE: Hashed = Hashed::new(37, "479cfcadb62a2e50");
/// Its "no", and the table by the condition's number that leads there.
const CONDITION_NO: usize = 0x0224_33b7;
const CONDITION_NO_CODE: Hashed = Hashed::new(14, "13a3704e68ed0dd6");
const CONDITION_TABLE: usize = 0x0674_c4bc;
/// The keyboard and the mouse are in use: the mouse's rows want it so, the
/// pad's do not.
const CONDITION_KEYBOARD: u8 = 5;

/// The camera's sensitivity step: (camera's).
const CAMERA_SENS: usize = 0x009f_10b0;
const CAMERA_SENS_CODE: Hashed = Hashed::new(9, "62119e457c6f7cc4");
/// It goes through the entries of its data.
const CAMERA_LOOP: usize = 0x009f_1176;
const CAMERA_LOOP_CODE: Hashed = Hashed::new(69, "3692326961914246");
/// The table by an entry's kind, and where the two kinds lead: the pair of the
/// look, and that of the aim.
const CAMERA_TABLE: usize = 0x0676_53bc;
const CAMERA_LOOK: usize = 0x009f_125d;
const CAMERA_AIM: usize = 0x009f_139d;
const ENTRY_LOOK: u32 = 0;
const ENTRY_AIM: u32 = 2;
/// In what the step is called with: its data; in that: the entries and how
/// many; in an entry: its kind.
const CAMERA_DATA: usize = 0x48;
const DATA_ENTRIES: usize = 0x18;
const DATA_COUNT: usize = 0x20;
const ENTRY_KIND: usize = 0x08;
/// More entries than any camera has.
const MOST_ENTRIES: usize = 64;

const PAIR_NONE: u32 = 0;
const PAIR_LOOK: u32 = 1;
const PAIR_AIM: u32 = 2;

pub(crate) const PART: Part = Part {
    name: "mouse sensitivity",
    plan,
    placed,
};

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_LISTENER: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CONDITION: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_CAMERA: AtomicUsize = AtomicUsize::new(0);

/// A setting as the title applied it last.
struct Setting {
    value: AtomicU32,
    max: AtomicU32,
}

type Settings = [[Setting; KINDS.len()]; PERSONS.len()];

const fn defaults() -> Settings {
    [const {
        [const {
            Setting {
                value: AtomicU32::new(DEFAULT),
                max: AtomicU32::new(MAX),
            }
        }; KINDS.len()]
    }; PERSONS.len()]
}

static SETTINGS: Settings = defaults();

/// The pair the camera stepped last applies, and the frame of it.
static CAMERA_PAIR: AtomicU32 = AtomicU32::new(PAIR_NONE);
static CAMERA_FRAME: AtomicU64 = AtomicU64::new(0);

/// The bytes of an entry of the jump table at `table` that leads to `to`: the
/// distance from the table.
fn table_entry(table: usize, to: usize) -> [u8; 4] {
    (to as i32 - table as i32).to_le_bytes()
}

fn plan(image: &Image, set: &mut HookSet) -> Result<(), String> {
    for (what, at, code) in [
        ("the camera's settings", LISTENER, LISTENER_CODE),
        (
            "the block of the camera's settings",
            LISTENER_BLOCK,
            LISTENER_BLOCK_CODE,
        ),
        (
            "the camera's settings of third person",
            LISTENER_THIRD,
            LISTENER_THIRD_CODE,
        ),
        (
            "the camera's settings of first person",
            LISTENER_FIRST,
            LISTENER_FIRST_CODE,
        ),
        (
            "the making of the camera's listener",
            LISTENER_SET,
            LISTENER_SET_CODE,
        ),
        ("the range of a setting", RANGE_MAX, RANGE_MAX_CODE),
        ("the conditions of the settings", CONDITION, CONDITION_CODE),
        ("the conditions' no", CONDITION_NO, CONDITION_NO_CODE),
        (
            "the camera's sensitivity step",
            CAMERA_SENS,
            CAMERA_SENS_CODE,
        ),
        ("the step's entries", CAMERA_LOOP, CAMERA_LOOP_CODE),
    ] {
        set.expect(what, at, code);
    }
    for person in &PERSONS {
        set.within("the description of the settings", person.kind, 8);
        for (n, kind) in KINDS.iter().enumerate() {
            let record = person.records + n * RECORD_SIZE;
            let item = image.base.wrapping_add(person.items + 8 * n);
            set.expect(kind.what, record, &item.to_le_bytes()[..]);
            set.expect(kind.what, record + 8, kind.code);
            let place = Person::within(n) as u32;
            set.expect(
                kind.what,
                person.header + HEADER_OFFSETS + 4 * (FIRST_MEMBER + n),
                &place.to_le_bytes()[..],
            );
        }
    }
    // The title counts its conditions from 1.
    set.expect(
        "the table of the conditions",
        CONDITION_TABLE + 4 * (usize::from(CONDITION_KEYBOARD) - 1),
        &table_entry(CONDITION_TABLE, CONDITION_NO)[..],
    );
    for (kind, to) in [(ENTRY_LOOK, CAMERA_LOOK), (ENTRY_AIM, CAMERA_AIM)] {
        set.expect(
            "the table of the step",
            CAMERA_TABLE + 4 * kind as usize,
            &table_entry(CAMERA_TABLE, to)[..],
        );
    }
    set.detour(
        "the camera's settings",
        LISTENER,
        Hashed::new(6, "3d55bbeaa91b99fa"),
        &[],
        listener_hook as *const () as usize,
        &ORIGINAL_LISTENER,
    );
    set.detour(
        "the conditions of the settings",
        CONDITION,
        Hashed::new(7, "b23568da02fd5d3d"),
        &[],
        condition_hook as *const () as usize,
        &ORIGINAL_CONDITION,
    );
    set.detour(
        "the camera's sensitivity step",
        CAMERA_SENS,
        Hashed::new(6, "63b37a95c5b17c7e"),
        &[],
        camera_sens_hook as *const () as usize,
        &ORIGINAL_CAMERA,
    );
    Ok(())
}

/// The records' pointers as the loader leaves them.
#[cfg(test)]
pub(super) fn put_pointers(title: &crate::full::testtitle::Title) {
    for person in &PERSONS {
        for n in 0..KINDS.len() {
            let item = title.base + person.items + 8 * n;
            title.put(person.records + n * RECORD_SIZE, item);
        }
    }
}

fn placed(image: &Image) {
    BASE.store(image.base, Ordering::Release);
}

/// `value` of `max` as the title has it for the stick.
fn share(value: u32, max: u32) -> f32 {
    (value as f32 / max.max(1) as f32).clamp(0.0, 1.0)
}

fn shares(settings: &Settings, aiming: bool, first_person: bool) -> [f32; 2] {
    [false, true].map(|vertical| {
        KINDS
            .iter()
            .zip(&settings[usize::from(first_person)])
            .find(|(kind, _)| kind.aim == aiming && kind.vertical == vertical)
            .map_or(share(DEFAULT, MAX), |(_, setting)| {
                share(
                    setting.value.load(Ordering::Relaxed),
                    setting.max.load(Ordering::Relaxed),
                )
            })
    })
}

/// How far each slider is, 0 to 1: horizontal, then vertical.
pub(crate) fn sensitivity(aiming: bool, first_person: bool) -> [f32; 2] {
    shares(&SETTINGS, aiming, first_person)
}

/// Whether the camera of this frame or the last applies the aim pair, as for
/// the stick; `None` when no camera was stepped lately.
pub(crate) fn camera_aiming() -> Option<bool> {
    aiming_at(
        CAMERA_FRAME.load(Ordering::Relaxed),
        CAMERA_PAIR.load(Ordering::Relaxed),
        crate::full::frame(),
    )
}

/// [`camera_aiming`] in the frame `now`, for a camera of the frame `at` (0:
/// there was none) with `pair`.
fn aiming_at(at: u64, pair: u32, now: u64) -> Option<bool> {
    (at != 0 && now <= at + 1).then_some(pair == PAIR_AIM)
}

/// What the title has in its block, `None` for a value it never writes there:
/// the setting then stays as it was.
fn checked(value: u32, max: Option<u32>) -> Option<(u32, u32)> {
    let max = max.filter(|max| (1..=1000).contains(max)).unwrap_or(MAX);
    (value <= max).then_some((value, max))
}

fn read<T: memcheck::Plain>(at: usize) -> Option<T> {
    // SAFETY: memory of the title's, which no Rust value owns, through a
    // guarded copy.
    unsafe { memcheck::read(at) }
}

type RangeMax = unsafe extern "system" fn(usize, usize, usize) -> i32;

/// Takes the mouse's settings out of the block the title applies; whether one
/// of them is another now.
fn read_block(base: usize, block: usize, settings: &Settings) -> bool {
    let mut changed = false;
    for (person, settings) in PERSONS.iter().zip(settings) {
        let structure = block + person.at;
        let kind = read::<usize>(base + person.kind).filter(|&kind| kind != 0);
        for (n, setting) in settings.iter().enumerate() {
            let at = structure + Person::within(n);
            let Some(value) = read::<u32>(at) else {
                continue;
            };
            let max = kind.and_then(|kind| {
                // SAFETY: the title's function, whose code was compared before
                // the hooks went in, with the arguments its own listener gives
                // it for the stick's settings of the same structure.
                let max = unsafe {
                    std::mem::transmute::<usize, RangeMax>(base + RANGE_MAX)(kind, structure, at)
                };
                u32::try_from(max).ok()
            });
            if let Some((value, max)) = checked(value, max) {
                changed |= setting.value.swap(value, Ordering::Relaxed) != value;
                setting.max.store(max, Ordering::Relaxed);
            }
        }
    }
    changed
}

type Listener = unsafe extern "system" fn(usize, usize, usize) -> u64;
type Condition = unsafe extern "system" fn(usize, u32, usize) -> u64;
type CameraSens = unsafe extern "system" fn(usize) -> u64;

/// In place of [`LISTENER`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn listener_hook(target: usize, old: usize, new: usize) -> u64 {
    let base = BASE.load(Ordering::Acquire);
    if on() && base != 0 && new != 0 {
        guarded(|| {
            if read_block(base, new, &SETTINGS) {
                let [look, aim] =
                    [false, true].map(|aim| sensitivity(aim, false).map(|s| (s * 100.0).round()));
                tracing::info!(
                    ?look,
                    ?aim,
                    "mouse sensitivity: the title's settings, percent of the slider (horizontal, vertical)"
                );
            }
        });
    }
    let original = ORIGINAL_LISTENER.load(Ordering::Acquire);
    // SAFETY: the detour stored the title's function of this signature before
    // the hook could be reached; its own arguments.
    unsafe { std::mem::transmute::<usize, Listener>(original)(target, old, new) }
}

/// In place of [`CONDITION`]; the number is the low byte.
///
/// # Safety
/// The title's call.
unsafe extern "system" fn condition_hook(settings: usize, number: u32, block: usize) -> u64 {
    if on() && number as u8 == CONDITION_KEYBOARD {
        return u64::from(keyboard_mouse_in_use());
    }
    let original = ORIGINAL_CONDITION.load(Ordering::Acquire);
    // SAFETY: as in `listener_hook`.
    unsafe { std::mem::transmute::<usize, Condition>(original)(settings, number, block) }
}

/// The pair that entries of these kinds apply: the last one counts.
fn pair_of(kinds: impl Iterator<Item = u32>) -> u32 {
    kinds.fold(PAIR_NONE, |pair, kind| match kind {
        ENTRY_LOOK => PAIR_LOOK,
        ENTRY_AIM => PAIR_AIM,
        _ => pair,
    })
}

/// The pair the camera's step at `camera` is about to apply.
fn camera_pair(camera: usize) -> Option<u32> {
    let there = |at: &usize| *at != 0;
    let data = read::<usize>(camera + CAMERA_DATA).filter(there)?;
    let count = usize::from(read::<u16>(data + DATA_COUNT)?).min(MOST_ENTRIES);
    let entries = read::<usize>(data + DATA_ENTRIES).filter(there)?;
    Some(pair_of((0..count).filter_map(|n| {
        let entry = read::<usize>(entries + 8 * n).filter(there)?;
        read(entry + ENTRY_KIND)
    })))
}

/// In place of [`CAMERA_SENS`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn camera_sens_hook(camera: usize) -> u64 {
    if on() {
        guarded(|| {
            if let Some(pair) = camera_pair(camera).filter(|&pair| pair != PAIR_NONE) {
                CAMERA_PAIR.store(pair, Ordering::Relaxed);
                CAMERA_FRAME.store(crate::full::frame(), Ordering::Relaxed);
            }
        });
    }
    let original = ORIGINAL_CAMERA.load(Ordering::Acquire);
    // SAFETY: as in `listener_hook`.
    unsafe { std::mem::transmute::<usize, CameraSens>(original)(camera) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::full::testtitle::{Title, allocations, test_lock};

    #[test]
    fn the_sliders_are_shares_of_their_range() {
        assert_eq!(share(5, 20), 0.25);
        assert_eq!(share(20, 20), 1.0);
        assert_eq!(share(0, 20), 0.0);
        assert_eq!(share(30, 20), 1.0);
        assert_eq!(share(3, 0), 1.0, "no range is no division by zero");
    }

    #[test]
    fn a_value_out_of_range_is_not_taken() {
        assert_eq!(checked(7, Some(20)), Some((7, 20)));
        assert_eq!(checked(7, Some(5)), None);
        assert_eq!(
            checked(7, None),
            Some((7, MAX)),
            "without a range the known one"
        );
        assert_eq!(checked(7, Some(0)), Some((7, MAX)));
        assert_eq!(checked(u32::MAX, Some(u32::MAX)), None);
    }

    #[test]
    fn a_table_entry_is_the_way_from_the_table() {
        assert_eq!(i32::from_le_bytes(table_entry(0x100, 0x80)), -0x80);
        assert_eq!(i32::from_le_bytes(table_entry(0x80, 0x100)), 0x80);
    }

    /// The end of the range of the test's settings: its structure's own.
    unsafe extern "system" fn range(kind: usize, structure: usize, at: usize) -> i32 {
        assert!(at > structure && at < structure + 0x40);
        match kind {
            1 => 20,
            2 => 40,
            _ => -1,
        }
    }

    fn title(kinds: [usize; 2]) -> Title {
        let title = Title::new();
        title.put_function(RANGE_MAX, range as *const () as usize);
        for (person, kind) in PERSONS.iter().zip(kinds) {
            title.put(person.kind, kind);
        }
        title
    }

    /// Every setting of the block is found by one question.
    #[test]
    fn every_setting_of_the_block_has_its_place() {
        let title = title([1, 2]);
        let settings = defaults();
        assert_eq!(shares(&settings, false, false), [0.25; 2]);
        let mut block = [u32::MAX; 0x210 / 4];
        // Where the title has them: third person, then first.
        block[0x1a0 / 4..][..4].copy_from_slice(&[1, 2, 3, 4]);
        block[0x1e0 / 4..][..4].copy_from_slice(&[10, 20, 30, 40]);
        let at = block.as_ptr() as usize;
        assert!(read_block(title.base, at, &settings));
        assert_eq!(shares(&settings, false, false), [0.05, 0.1]);
        assert_eq!(shares(&settings, true, false), [0.15, 0.2]);
        assert_eq!(shares(&settings, false, true), [0.25, 0.5]);
        assert_eq!(shares(&settings, true, true), [0.75, 1.0]);
        assert!(!read_block(title.base, at, &settings), "nothing new");
    }

    #[test]
    fn a_block_that_cannot_be_read_changes_nothing() {
        let title = title([0, 0]);
        let settings = defaults();
        assert!(!read_block(title.base, 0x10, &settings));
        assert_eq!(shares(&settings, true, true), [0.25; 2]);
        let mut block = [u32::MAX; 0x210 / 4];
        assert!(!read_block(title.base, block.as_ptr() as usize, &settings));
        block[0x1a0 / 4] = 10;
        std::hint::black_box(&block);
        assert!(read_block(title.base, block.as_ptr() as usize, &settings));
        assert_eq!(
            shares(&settings, false, false),
            [0.5, 0.25],
            "the known range"
        );
    }

    #[test]
    fn the_last_pair_of_the_camera_counts() {
        // An entry the title left out, then the look, the aim and another.
        let kinds = [ENTRY_LOOK, ENTRY_AIM, 9].map(|kind| [0u32, 0, kind, 0]);
        let mut entries = [0usize; 4];
        for (entry, kind) in entries[1..].iter_mut().zip(&kinds) {
            *entry = kind.as_ptr() as usize;
        }
        let pair = |count: usize| {
            let mut data = [0usize; 8];
            data[DATA_ENTRIES / 8] = entries.as_ptr() as usize;
            data[DATA_COUNT / 8] = count;
            let mut camera = [0usize; 16];
            camera[CAMERA_DATA / 8] = data.as_ptr() as usize;
            std::hint::black_box((&kinds, &entries, &data));
            camera_pair(std::hint::black_box(&camera).as_ptr() as usize)
        };
        assert_eq!(pair(1), Some(PAIR_NONE));
        assert_eq!(pair(2), Some(PAIR_LOOK));
        assert_eq!(pair(3), Some(PAIR_AIM));
        assert_eq!(pair(4), Some(PAIR_AIM));
        assert_eq!(camera_pair([0usize; 16].as_ptr() as usize), None);
        assert_eq!(camera_pair(0x10), None);
    }

    /// The hooks with the title's functions behind them, on and off.
    #[test]
    fn the_title_answers_but_for_the_keyboard_in_use() {
        unsafe extern "system" fn titles(settings: usize, number: u32, block: usize) -> u64 {
            (settings + block) as u64 + u64::from(number)
        }
        unsafe extern "system" fn steps(camera: usize) -> u64 {
            camera as u64 + 1
        }
        let _lock = test_lock();
        let was = [
            (&ORIGINAL_CONDITION, titles as *const () as usize),
            (&ORIGINAL_CAMERA, steps as *const () as usize),
        ]
        .map(|(original, ours)| (original, original.swap(ours, Ordering::AcqRel)));
        // SAFETY: the test's functions, which take any numbers.
        let ask = |number: u8| unsafe { condition_hook(1000, 0x100 | u32::from(number), 500) };
        let titles = |number: u8| 1756 + u64::from(number);
        let numbers = [CONDITION_KEYBOARD, 0, 4, 0x1d];
        for number in numbers {
            assert_eq!(ask(number), titles(number), "the mode is off");
        }
        let on = crate::full::on_in_this_test();
        assert_eq!(ask(CONDITION_KEYBOARD), u64::from(keyboard_mouse_in_use()));
        for number in &numbers[1..] {
            assert_eq!(ask(*number), titles(*number));
        }
        // SAFETY: a camera of the test's, with no data.
        let camera = [0usize; 16];
        let step = || unsafe {
            let at = camera.as_ptr() as usize;
            assert_eq!(camera_sens_hook(at), at as u64 + 1);
        };
        step();
        assert_eq!(allocations(|| (0..100).for_each(|_| step())), 0);
        drop(on);
        for (original, was) in was {
            original.store(was, Ordering::Release);
        }
    }

    /// The title's listener still hears what it was called with, on and off;
    /// with the mode on the mouse's settings are taken out of the new block.
    #[test]
    fn the_title_hears_of_its_settings_and_so_do_we() {
        unsafe extern "system" fn titles(target: usize, old: usize, new: usize) -> u64 {
            assert_eq!((target, old), (1000, 500));
            new as u64 + 1
        }
        let _lock = test_lock();
        let title = title([1, 1]);
        let base = BASE.swap(title.base, Ordering::AcqRel);
        let was = ORIGINAL_LISTENER.swap(titles as *const () as usize, Ordering::AcqRel);
        let look = || sensitivity(false, false);
        let before = look();
        let mut block = [5u32; 0x210 / 4];
        block[0x1a0 / 4..][..2].copy_from_slice(&[20, 0]);
        let block = std::hint::black_box(&block).as_ptr() as usize;
        // SAFETY: the test's listener, and its block or none.
        let apply = |new| unsafe { listener_hook(1000, 500, new) };
        assert_eq!(apply(block), block as u64 + 1);
        assert_eq!(look(), before, "the mode is off");
        let on = crate::full::on_in_this_test();
        assert_eq!(apply(0), 1);
        assert_eq!(look(), before, "no block");
        assert_eq!(apply(block), block as u64 + 1);
        assert_eq!(look(), [1.0, 0.0]);
        drop(on);
        for (kept, first) in SETTINGS.iter().flatten().zip(defaults().iter().flatten()) {
            kept.value
                .store(first.value.load(Ordering::Relaxed), Ordering::Relaxed);
            kept.max
                .store(first.max.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        ORIGINAL_LISTENER.store(was, Ordering::Release);
        BASE.store(base, Ordering::Release);
    }

    #[test]
    fn the_pair_of_a_camera_holds_for_its_frame_and_the_next() {
        assert_eq!(aiming_at(0, PAIR_AIM, 0), None, "no camera yet");
        for frame in [100, 101] {
            assert_eq!(aiming_at(100, PAIR_AIM, frame), Some(true));
            assert_eq!(aiming_at(100, PAIR_LOOK, frame), Some(false));
        }
        assert_eq!(aiming_at(100, PAIR_AIM, 102), None, "no camera lately");
    }
}
