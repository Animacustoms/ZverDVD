//! A key of its own for picking somebody or something up.
//!
//! The title has one action for "loot" and "carry", so one key would do both.
//! Where its prompt is for picking up, the prompt listens to the key the
//! player has for `INPUT_PICKUP_CARRIABLE` (R by default) and shows it;
//! everything else of the action stays where the key table has it.
//!
//! What a prompt is for is asked of the title, in no language: each thing the
//! player can do is an object ("option") with a class and a number of its own.
//! An option of one of [`PICK_UP_CLASSES`], whose number the title's own
//! [`CARRIES`] knows as one about things to carry, picks up. The rest of that
//! list (a body into the trunk, out of it) are other classes and stay as they
//! are. The action the prompt listens to is read from the option as well.
//!
//! While such a prompt is on screen, a press of the key is the prompt's alone.
//! A key that went down before the prompt came up stays the title's until it is
//! let go, and one held on after its prompt is gone is no press for the next
//! prompt. "On screen" is the title's own word: it stamps a shown prompt with
//! its frame count ([`Worlds::update`]). Without a stamp that moves, the key
//! does what it always does, so reload can be pressed whatever the prompt is.
//!
//! With a pad in use the pad decides: the title is left as it is.
//!
//! From larp-macos (7ee22266, `crates/larp-hle/src/carryprobe.rs`,
//! GPL-3.0-or-later). There the prompt is known by its label, "Carry" in
//! English and Chinese; here by the title's own option, in any language.
//!
//! Addresses are offsets in build 1.0.2.1.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::{Image, Part, guarded, keyboard_mouse_in_use, on};
use crate::full::keymap;
use crate::full::memcheck;
use crate::full::namehash::joaat;
use crate::full::promptwatch::{self, Built, Watcher};
use crate::full::triggerpressure::{
    ACTION_RECORDS, ACTION_RECORDS_COUNT, ActionRecords, RECORD_HASH, RECORD_SIZE, RECORD_VALUES,
};

/// The action of the key table whose keys pick somebody or something up.
const CARRY_ACTION: u32 = joaat("INPUT_PICKUP_CARRIABLE");

const CURRENT_USER: usize = 0x0ab7_a315;

/// Whether an option can be done: (player's, option, ...). Each option, each
/// frame.
const OPTION_TEST: usize = 0x036d_9460;
const OPTION_TEST_CODE: Hashed = Hashed::new(64, "b955cddbe80f3edd");
/// Does an option: (player's, option, ...). Each option that can be done.
const OPTION_DO: usize = 0x036d_a310;
const OPTION_DO_CODE: Hashed = Hashed::new(64, "17171e29969d6bd7");
/// Reads the input part of a prompt: (part, on).
const PART_UPDATE: usize = 0x0042_d5d0;
const PART_UPDATE_CODE: Hashed = Hashed::new(64, "62f4228348099572");
/// Tells a tap from a hold: (part, ..., mode).
const PART_HOLD: usize = 0x0042_d780;
const PART_HOLD_CODE: Hashed = Hashed::new(64, "91715e8ed15dfe20");
/// How far a prompt's key was held: (prompt, flag).
const WORLD_HOLD: usize = 0x006a_c680;
const WORLD_HOLD_CODE: Hashed = Hashed::new(64, "919dd6c819f409de");
/// The option looked at: (.., .., option, .., flag).
const TARGET: usize = 0x0050_3a40;
const TARGET_CODE: Hashed = Hashed::new(64, "68b7d1c862801026");
/// An action's value now, and the one before it: (values, entry, options).
const VALUE_NOW: usize = 0x04db_8640;
const VALUE_NOW_CODE: Hashed = Hashed::new(32, "5dd765dd39c1ec26");
const VALUE_BEFORE: usize = 0x0501_bd10;
const VALUE_BEFORE_CODE: Hashed = Hashed::new(32, "d63f0b5ab30e4f26");

/// Whether the number of an option is one about things to carry: a list of
/// numbers and nothing else, compared here to its end.
const CARRIES: usize = 0x036e_7620;
const CARRIES_CODE: Hashed = Hashed::new(538, "436491ad8f789b69");

/// The method tables of the options that pick up.
const PICK_UP_CLASSES: [usize; 2] = [0x064a_7070, 0x064a_3f10];
/// What makes an option of each, with the table's address in it.
const MAKE_FIRST: usize = 0x036d_e1c0;
const MAKE_FIRST_CODE: Hashed = Hashed::new(47, "7e3dd83649cac5ea");
const MAKE_SECOND: usize = 0x036e_47b0;
const MAKE_SECOND_CODE: Hashed = Hashed::new(48, "c8a68725a50164f9");

/// In an option: its number, its prompt in the world, the action it listens to
/// (`u16` id, `u8` user).
const OPTION_NUMBER: usize = 0x24;
const OPTION_WORLD: usize = 0x1f0;
const OPTION_ACTION: usize = 0x2e8;
/// In a world prompt: its text, the number of that text, its input part (where
/// it has one of its own, and else inside), and the title's frame count at its
/// last frame on screen.
const WORLD_TEXT: usize = 0xb50;
const WORLD_TEXT_NUMBER: usize = 0xb60;
const WORLD_PART_INSIDE: usize = 0xc08;
const WORLD_PART: usize = 0xc40;
const WORLD_STAMP: usize = 0xc78;
/// No object of the title lies below.
const LOWEST_ADDRESS: usize = 0x1_0000;

pub(crate) const PART: Part = Part {
    name: "a key to pick up",
    plan,
    placed,
};

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_OPTION_TEST: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_OPTION_DO: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_PART_UPDATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_PART_HOLD: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_WORLD_HOLD: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_TARGET: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_VALUE_NOW: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_VALUE_BEFORE: AtomicUsize = AtomicUsize::new(0);

/// The action the options that pick up listen to, 0 until the first is seen.
static SHARED: AtomicU32 = AtomicU32::new(0);
/// The number the text of a prompt to pick up has in place of [`SHARED`]: no
/// action of the title's. 0: none was found, and the prompt shows the other
/// key. The resolver of icons is asked for one of the two others instead
/// (`nativeprompts::resolve`).
static STAND_IN: AtomicU32 = AtomicU32::new(0);
/// The keys the player has for [`CARRY_ACTION`].
static KEYS: CarryKeys = CarryKeys::new();
/// [`keymap::generation`] of [`KEYS`]; 0: never read, or to be read again.
static KEYS_FROM: AtomicU64 = AtomicU64::new(0);
/// The prompts to pick up.
static WORLDS: Worlds = Worlds(Mutex::new(Vec::new()));
/// One of [`WORLDS`] is on screen, as of the mapper's last update.
static ON_SCREEN: AtomicBool = AtomicBool::new(false);

static PRESSES_LOGGED: AtomicU32 = AtomicU32::new(0);
const MOST_PRESSES_LOGGED: u32 = 48;

thread_local! {
    /// How many calls of the title's for a prompt to pick up this thread is in.
    static PICKING_UP: Cell<u32> = const { Cell::new(0) };
}

fn plan(_: &Image, set: &mut HookSet) -> Result<(), String> {
    let six = || Hashed::new(6, "3d55bbeaa91b99fa");
    let getter = || Hashed::new(6, "f66cd1c11b5a3cd7");
    for (what, at, code, displaced, hook, original) in [
        (
            "the test of an option",
            OPTION_TEST,
            OPTION_TEST_CODE,
            six(),
            option_test_hook as *const () as usize,
            &ORIGINAL_OPTION_TEST,
        ),
        (
            "the doing of an option",
            OPTION_DO,
            OPTION_DO_CODE,
            Hashed::new(6, "cb9ca5f504cb8916"),
            option_do_hook as *const () as usize,
            &ORIGINAL_OPTION_DO,
        ),
        (
            "the input part of a prompt",
            PART_UPDATE,
            PART_UPDATE_CODE,
            Hashed::new(5, "5fd475451c47f0c5"),
            part_update_hook as *const () as usize,
            &ORIGINAL_PART_UPDATE,
        ),
        (
            "the tap or hold of a prompt",
            PART_HOLD,
            PART_HOLD_CODE,
            six(),
            part_hold_hook as *const () as usize,
            &ORIGINAL_PART_HOLD,
        ),
        (
            "the hold of a prompt of the world",
            WORLD_HOLD,
            WORLD_HOLD_CODE,
            six(),
            world_hold_hook as *const () as usize,
            &ORIGINAL_WORLD_HOLD,
        ),
        (
            "the option looked at",
            TARGET,
            TARGET_CODE,
            six(),
            target_hook as *const () as usize,
            &ORIGINAL_TARGET,
        ),
        (
            "the value of an action",
            VALUE_NOW,
            VALUE_NOW_CODE,
            getter(),
            value_now_hook as *const () as usize,
            &ORIGINAL_VALUE_NOW,
        ),
        (
            "the value before of an action",
            VALUE_BEFORE,
            VALUE_BEFORE_CODE,
            getter(),
            value_before_hook as *const () as usize,
            &ORIGINAL_VALUE_BEFORE,
        ),
    ] {
        set.expect(what, at, code);
        set.detour(what, at, displaced, &[], hook, original);
    }
    set.expect("the numbers about carrying", CARRIES, CARRIES_CODE);
    set.expect("an option to pick up", MAKE_FIRST, MAKE_FIRST_CODE);
    set.expect("another option to pick up", MAKE_SECOND, MAKE_SECOND_CODE);
    set.within(
        "action records",
        ACTION_RECORDS_COUNT,
        ACTION_RECORDS + 8 - ACTION_RECORDS_COUNT,
    );
    set.within("current user", CURRENT_USER, 1);
    Ok(())
}

fn placed(image: &Image) {
    BASE.store(image.base, Ordering::Release);
    let watcher = Watcher {
        wants: |action| action != 0 && action == SHARED.load(Ordering::Relaxed),
        seen: |_| {},
        shown_instead,
    };
    if !promptwatch::watch(watcher) {
        tracing::warn!("a key to pick up: no room for its prompt, which keeps the other key's");
    }
}

/// The mode is on, and picking up has a key of its own.
fn active() -> bool {
    on() && KEYS.any()
}

// The prompt's text and icon.

/// A number for [`STAND_IN`] beside `shared`, which no action of the title's
/// has; 0 where that cannot be said.
fn free_number(base: usize, shared: u32) -> u32 {
    let Some(records) = ActionRecords::now(base) else {
        return 0;
    };
    (1..=8)
        .map(|n| shared ^ n)
        .find(|&number| number != 0 && records.find(number) == Some(None))
        .unwrap_or(0)
}

fn shown_instead(built: &Built) -> Option<u32> {
    let stand_in = STAND_IN.load(Ordering::Acquire);
    if stand_in == 0 || !active() {
        return None;
    }
    let picking_up = PICKING_UP.with(Cell::get) > 0;
    let is = if built.world != 0 {
        picking_up || WORLDS.picks_up(built.world)
    } else if built.text.trim().is_empty() {
        picking_up
    } else {
        // The text is built again without its prompt: it is one of ours when it
        // says what one of ours says.
        WORLDS.say(built.text.trim())
    };
    is.then_some(stand_in)
}

/// A name of an action as the title writes one without a name, and a NUL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Name([u8; NAME + 1]);
const NAME: usize = 18;

impl Name {
    fn of(action: u32) -> Self {
        const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
        let mut name = *b"INPUTHC_0x00000000\0";
        for (at, digit) in name[NAME - 8..NAME].iter_mut().enumerate() {
            *digit = DIGITS[(action >> (28 - 4 * at) & 0xf) as usize];
        }
        Self(name)
    }

    /// Without the NUL, which is there behind it.
    pub(crate) fn text(&self) -> &[u8] {
        &self.0[..NAME]
    }
}

/// The name of the action `to` when the one in `text` is [`STAND_IN`]'s.
fn named_instead(text: &[u8], to: u32) -> Option<Name> {
    let stand_in = STAND_IN.load(Ordering::Acquire);
    let digits = text.strip_prefix(b"INPUTHC_")?;
    let digits = digits.strip_prefix(b"0x").unwrap_or(digits);
    if digits.len() != 8 || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let digits = std::str::from_utf8(digits).ok()?;
    let is = stand_in != 0 && u32::from_str_radix(digits, 16) == Ok(stand_in);
    is.then(|| Name::of(to))
}

/// The text of a prompt to pick up as the title is to be asked for its icons:
/// the pad's button stays the title's. `None` for any other text.
///
/// Also with the mode off: a text built before that has the number still.
pub(crate) fn text_for_the_title(text: &[u8]) -> Option<Name> {
    named_instead(text, SHARED.load(Ordering::Relaxed))
}

/// The same text for the key table: the action whose keys pick up.
pub(crate) fn text_for_the_keys(text: &[u8]) -> Option<Name> {
    named_instead(text, CARRY_ACTION)
}

// The keys.

const NO_KEY: u32 = u32::MAX;
/// How far the bits of the keys whose prompt is gone are from their own, in one
/// value so that a release and an update never see half of it.
const OVER: u32 = 4;

/// The keys that pick up, and which of them are down. Read on any thread.
struct CarryKeys {
    keys: [AtomicU32; 2],
    /// Went down as the prompt's and held since, a bit for each of `keys`: the
    /// mapper was not told, and is not told of the release. The same bits
    /// shifted by [`OVER`]: held on after that prompt was gone, so no longer a
    /// press for the next one.
    taken: AtomicU8,
    /// Went down as the prompt's since the mapper's last update: a tap that
    /// was over before the next one is still a press.
    tapped: AtomicBool,
    /// Any of them down for a prompt at the mapper's last update, and at the
    /// one before.
    now: AtomicBool,
    before: AtomicBool,
}

impl CarryKeys {
    const fn new() -> Self {
        Self {
            keys: [const { AtomicU32::new(NO_KEY) }; 2],
            taken: AtomicU8::new(0),
            tapped: AtomicBool::new(false),
            now: AtomicBool::new(false),
            before: AtomicBool::new(false),
        }
    }

    fn set(&self, keys: [Option<u32>; 2]) {
        let mut changed = false;
        for (slot, key) in self.keys.iter().zip(keys) {
            let key = key.unwrap_or(NO_KEY);
            changed |= slot.swap(key, Ordering::AcqRel) != key;
        }
        if changed {
            self.release();
        }
    }

    fn any(&self) -> bool {
        self.keys
            .iter()
            .any(|key| key.load(Ordering::Relaxed) != NO_KEY)
    }

    /// `key` goes down or up. `true`: the prompt's, so the mapper must not get
    /// it. A press is the prompt's while one is `on_screen`; its release then
    /// is too, whatever has become of the prompt, and no other release is.
    fn event(&self, key: u32, pressed: bool, on_screen: bool) -> bool {
        let slots = self
            .keys
            .iter()
            .enumerate()
            .filter(|(_, k)| key != NO_KEY && k.load(Ordering::Acquire) == key);
        let bits = slots.fold(0u8, |bits, (slot, _)| bits | 1 << slot);
        if bits == 0 {
            return false;
        }
        if !pressed {
            let kept = !(bits | bits << OVER);
            return self.taken.fetch_and(kept, Ordering::AcqRel) & bits != 0;
        }
        // (One sent again while it is held is no new press.)
        if on_screen && self.taken.fetch_or(bits, Ordering::AcqRel) & bits != bits {
            self.tapped.store(true, Ordering::Release);
        }
        self.taken.load(Ordering::Acquire) & bits != 0
    }

    /// Once per update of the mapper, as the title's own actions change. The
    /// prompt reads only what it took: a key the mapper has down is another
    /// action's. With no prompt `on_screen` a key still held is over for the
    /// prompts, until it is let go and pressed again.
    fn update(&self, on_screen: bool) {
        let tapped = self.tapped.swap(false, Ordering::AcqRel);
        let down = if on_screen {
            let taken = self.taken.load(Ordering::Acquire);
            tapped || taken & 0xf & !(taken >> OVER) != 0
        } else {
            let over = |taken: u8| Some(taken | (taken & 0xf) << OVER);
            let _ = self
                .taken
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, over);
            false
        };
        self.before
            .store(self.now.swap(down, Ordering::AcqRel), Ordering::Release);
    }

    fn release(&self) {
        self.taken.store(0, Ordering::Release);
        self.tapped.store(false, Ordering::Release);
        self.now.store(false, Ordering::Release);
        self.before.store(false, Ordering::Release);
    }
}

/// The keys that pick up, for the key table's keys of [`CARRY_ACTION`] and of
/// the action the prompt listens to. None when they share one: that key
/// already picks up as the title has it, and to take it from the mapper would
/// take its other prompts away.
fn own_keys(carry: [Option<u32>; 2], shared: [Option<u32>; 2]) -> [Option<u32>; 2] {
    if carry
        .iter()
        .flatten()
        .any(|key| shared.contains(&Some(*key)))
    {
        [None; 2]
    } else {
        carry
    }
}

/// [`own_keys`] with these bindings, for prompts that listen to `shared` (0:
/// not known yet).
fn keys_of(bindings: &[keymap::Binding], shared: u32) -> [Option<u32>; 2] {
    let of = |action| {
        bindings
            .iter()
            .find(|b| b.action_hash == action)
            .map_or([None; 2], |b| b.keys)
    };
    own_keys(of(CARRY_ACTION), of(shared))
}

/// Once per update of the mapper, before it.
pub(crate) fn tick() {
    if !on() {
        return;
    }
    let generation = keymap::generation();
    if KEYS_FROM.swap(generation, Ordering::AcqRel) != generation {
        let shared = SHARED.load(Ordering::Acquire);
        KEYS.set(keys_of(&keymap::in_mapper().bindings, shared));
    }
    let on_screen = WORLDS.update();
    KEYS.update(on_screen);
    ON_SCREEN.store(on_screen, Ordering::Release);
}

/// For every key's press or release. `true`: it is the prompt's and must not
/// reach the title's mapper.
pub(crate) fn takes_key(key: u32, pressed: bool) -> bool {
    let taken = KEYS.event(key, pressed, active() && ON_SCREEN.load(Ordering::Acquire));
    if taken && pressed && PRESSES_LOGGED.fetch_add(1, Ordering::Relaxed) < MOST_PRESSES_LOGGED {
        tracing::info!(
            key,
            frame = crate::full::frame(),
            "a key to pick up: the press is the prompt's"
        );
    }
    taken
}

/// Lets go of the keys, so that one held as the focus went cannot stick.
pub(crate) fn on_focus_lost() {
    KEYS.release();
}

// The prompts.

fn read<T: memcheck::Plain>(at: usize) -> Option<T> {
    // SAFETY: memory of the title's, which no Rust value owns, through a
    // guarded copy: one that is gone fails the read.
    unsafe { memcheck::read(at) }
}

/// The action of an id and its user, `None` for another user's or no action.
fn action_of(base: usize, id: u16, user: u8) -> Option<u32> {
    if id == 0 || user == 0 || user != read::<u8>(base + CURRENT_USER)? {
        return None;
    }
    let records = ActionRecords::now(base).filter(|records| usize::from(id) < records.count)?;
    read(records.at + usize::from(id) * RECORD_SIZE + RECORD_HASH).filter(|&hash| hash != 0)
}

/// Whether `values` is what the title keeps of the state of `action`.
fn are_values_of(base: usize, values: usize, action: u32) -> bool {
    let Some(records) = ActionRecords::now(base) else {
        return false;
    };
    let Some(offset) = values.checked_sub(records.at + RECORD_VALUES) else {
        return false;
    };
    (1..records.count).contains(&(offset / RECORD_SIZE))
        && offset % RECORD_SIZE == 0
        && read::<u32>(values - RECORD_VALUES + RECORD_HASH) == Some(action)
}

/// The number of the option when its class picks up.
fn number_of_a_pick_up(base: usize, option: usize) -> Option<u32> {
    let class = read::<usize>(option)?.checked_sub(base)?;
    PICK_UP_CLASSES
        .contains(&class)
        .then(|| read(option + OPTION_NUMBER))?
}

/// The number of an option that picks up and listens to [`SHARED`]. The first
/// one that picks up says which action that is.
fn pick_up(base: usize, option: usize) -> Option<u32> {
    let number = number_of_a_pick_up(base, option)?;
    // SAFETY: the title's function of one number, which it only compares; its
    // code was compared to its end before the hooks went in.
    let carries = unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(u32) -> u8>(base + CARRIES)(number)
    };
    if carries == 0 {
        return None;
    }
    let [a, b, user] = read::<[u8; 3]>(option + OPTION_ACTION)?;
    let action = action_of(base, u16::from_le_bytes([a, b]), user)?;
    // One that listens to the key's own action has the key already.
    if action == CARRY_ACTION {
        return None;
    }
    match SHARED.compare_exchange(0, action, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            // The keys were read without knowing whom they are shared with.
            KEYS_FROM.store(0, Ordering::Release);
            let stand_in = free_number(base, action);
            STAND_IN.store(stand_in, Ordering::Release);
            if stand_in == 0 {
                tracing::warn!(
                    "a key to pick up: no number free for its prompt, which shows the other key"
                );
            }
            tracing::info!(
                number = format_args!("{number:#010x}"),
                action = format_args!("{action:#010x}"),
                "a key to pick up: the title offered the first thing to carry"
            );
            Some(number)
        }
        Err(shared) => (shared == action).then_some(number),
    }
}

/// Updates in a row the stamp may stand still before the prompt is off the
/// screen.
const STILL_GONE: u32 = 3;
/// Updates off the screen after which a prompt is forgotten: its address may
/// be another's.
const STILL_FORGOTTEN: u32 = 64;
/// More prompts to pick up than the title offers at once.
const MOST_WORLDS: usize = 16;

/// A world prompt to pick up, with the option it is of.
#[derive(Clone, Copy, Debug)]
struct World {
    at: usize,
    option: usize,
    /// The option's class and number.
    class: usize,
    number: u32,
    /// The number of its text when the option was last looked at.
    text: u32,
    /// Its input part.
    part: usize,
    stamp: Option<u32>,
    /// Updates since the stamp moved.
    still: u32,
}

impl World {
    /// The prompt of `option` now; `None` where it has none. Not on screen
    /// before its stamp has moved.
    fn of(option: usize, number: u32) -> Option<Self> {
        let at = read::<usize>(option + OPTION_WORLD).filter(|&at| at >= LOWEST_ADDRESS)?;
        let own = read::<usize>(at + WORLD_PART)?;
        Some(Self {
            at,
            option,
            class: read(option)?,
            number,
            text: read(at + WORLD_TEXT_NUMBER)?,
            part: if own >= LOWEST_ADDRESS {
                own
            } else {
                at + WORLD_PART_INSIDE
            },
            stamp: None,
            still: STILL_GONE,
        })
    }

    /// The prompt is still that option's, and says what it said: the title uses
    /// both again for others.
    fn holds(&self) -> bool {
        read(self.option) == Some(self.class)
            && read(self.option + OPTION_NUMBER) == Some(self.number)
            && read(self.option + OPTION_WORLD) == Some(self.at)
            && read(self.at + WORLD_TEXT_NUMBER) == Some(self.text)
    }

    fn observe(&mut self, stamp: u32) {
        let moved = self.stamp.replace(stamp).is_some_and(|last| last != stamp);
        self.still = if moved {
            0
        } else {
            self.still.saturating_add(1)
        };
    }

    fn on_screen(&self) -> bool {
        self.still < STILL_GONE
    }
}

/// The prompts to pick up the title worked on lately. The lock is never held in
/// a call of the title's.
struct Worlds(Mutex<Vec<World>>);

impl Worlds {
    fn lock(&self) -> MutexGuard<'_, Vec<World>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The prompt as its option has it now.
    fn note(&self, world: World) {
        let mut worlds = self.lock();
        if let Some(known) = worlds.iter_mut().find(|w| w.at == world.at) {
            let (stamp, still) = (known.stamp, known.still);
            *known = World {
                stamp,
                still,
                ..world
            };
            return;
        }
        if worlds.len() >= MOST_WORLDS
            && let Some(oldest) = (0..worlds.len()).max_by_key(|&i| worlds[i].still)
        {
            worlds.swap_remove(oldest);
        }
        worlds.push(world);
    }

    /// The world prompt at `at` is one to pick up.
    fn picks_up(&self, at: usize) -> bool {
        self.lock().iter().any(|w| w.at == at && w.holds())
    }

    /// The prompt whose input part is `part` is one to pick up.
    fn has_part(&self, part: usize) -> bool {
        self.lock().iter().any(|w| w.part == part && w.holds())
    }

    /// One of them has this text.
    fn say(&self, text: &str) -> bool {
        self.lock().iter().any(|w| {
            // SAFETY: the text of the title's prompt, through guarded copies.
            w.holds() && unsafe { promptwatch::text(w.at + WORLD_TEXT) }.trim() == text
        })
    }

    /// Once per update of the mapper: whether one of them is on screen.
    fn update(&self) -> bool {
        let mut worlds = self.lock();
        worlds.retain_mut(|world| {
            let Some(stamp) = read(world.at + WORLD_STAMP) else {
                return false;
            };
            world.observe(stamp);
            world.still < STILL_FORGOTTEN
        });
        worlds.iter().any(|w| w.on_screen() && w.holds())
    }
}

/// While the title works on a prompt, until the guard drops.
pub(crate) struct CarryGuard {
    picking_up: bool,
}

impl Drop for CarryGuard {
    fn drop(&mut self) {
        if self.picking_up {
            PICKING_UP.with(|n| n.set(n.get().saturating_sub(1)));
        }
    }
}

fn scope(picking_up: bool) -> CarryGuard {
    if picking_up {
        PICKING_UP.with(|n| n.set(n.get().saturating_add(1)));
    }
    CarryGuard { picking_up }
}

/// While the title fills the prompt of the world at `world`.
pub(crate) fn world_scope(world: usize) -> CarryGuard {
    let mut picks_up = false;
    if active() {
        guarded(|| picks_up = WORLDS.picks_up(world));
    }
    scope(picks_up)
}

/// Runs `title`, a call of the title's about `option`. The option's prompt is
/// noted before, and after once more: the title may have made it in the call,
/// or given it another text.
fn about<R>(option: usize, title: impl FnOnce() -> R) -> R {
    let base = BASE.load(Ordering::Acquire);
    let mut number = None;
    if active() && base != 0 && option >= LOWEST_ADDRESS {
        guarded(|| {
            number = pick_up(base, option);
            note(option, number);
        });
    }
    let guard = scope(number.is_some());
    let given = title();
    drop(guard);
    if number.is_some() {
        guarded(|| {
            if number_of_a_pick_up(base, option) == number {
                note(option, number);
            }
        });
    }
    given
}

fn note(option: usize, number: Option<u32>) {
    if let Some(world) = number.and_then(|number| World::of(option, number)) {
        WORLDS.note(world);
    }
}

type Option3 = unsafe extern "system" fn(usize, usize, usize) -> u32;
type PartUpdate = unsafe extern "system" fn(usize, u8) -> u64;
type PartHold = unsafe extern "system" fn(usize, usize, u32) -> u32;
type WorldHold = unsafe extern "system" fn(usize, u8) -> u64;
type Target = unsafe extern "system" fn(usize, usize, usize, usize, u8) -> u64;
type Value = unsafe extern "system" fn(usize, u32, u32) -> f32;

/// In place of [`OPTION_TEST`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn option_test_hook(a: usize, option: usize, c: usize) -> u32 {
    let original = ORIGINAL_OPTION_TEST.load(Ordering::Acquire);
    // SAFETY: the detour stored the copy before the hook could run; the title's
    // own arguments.
    about(option, || unsafe {
        std::mem::transmute::<usize, Option3>(original)(a, option, c)
    })
}

/// In place of [`OPTION_DO`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn option_do_hook(a: usize, option: usize, c: usize) -> u32 {
    let original = ORIGINAL_OPTION_DO.load(Ordering::Acquire);
    // SAFETY: as in `option_test_hook`.
    about(option, || unsafe {
        std::mem::transmute::<usize, Option3>(original)(a, option, c)
    })
}

/// In place of [`TARGET`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn target_hook(a: usize, b: usize, option: usize, d: usize, flag: u8) -> u64 {
    let original = ORIGINAL_TARGET.load(Ordering::Acquire);
    // SAFETY: as in `option_test_hook`.
    about(option, || unsafe {
        std::mem::transmute::<usize, Target>(original)(a, b, option, d, flag)
    })
}

/// While the title reads the input part at `part`.
fn part_scope(part: usize) -> CarryGuard {
    let mut picks_up = false;
    if active() {
        guarded(|| picks_up = WORLDS.has_part(part));
    }
    scope(picks_up)
}

/// In place of [`PART_UPDATE`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn part_update_hook(part: usize, on: u8) -> u64 {
    let _scope = part_scope(part);
    let original = ORIGINAL_PART_UPDATE.load(Ordering::Acquire);
    // SAFETY: as in `option_test_hook`.
    unsafe { std::mem::transmute::<usize, PartUpdate>(original)(part, on) }
}

/// In place of [`PART_HOLD`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn part_hold_hook(part: usize, b: usize, mode: u32) -> u32 {
    let _scope = part_scope(part);
    let original = ORIGINAL_PART_HOLD.load(Ordering::Acquire);
    // SAFETY: as in `option_test_hook`.
    unsafe { std::mem::transmute::<usize, PartHold>(original)(part, b, mode) }
}

/// In place of [`WORLD_HOLD`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn world_hold_hook(world: usize, flag: u8) -> u64 {
    let _scope = world_scope(world);
    let original = ORIGINAL_WORLD_HOLD.load(Ordering::Acquire);
    // SAFETY: as in `option_test_hook`.
    unsafe { std::mem::transmute::<usize, WorldHold>(original)(world, flag) }
}

/// What a prompt to pick up reads in place of the title's value; `None`: the
/// title's. The title reads every action through here, so what is no such
/// prompt's is told by one thread-local.
fn value(values: usize, down: &AtomicBool, keys_in_use: fn() -> bool) -> Option<f32> {
    if PICKING_UP.with(Cell::get) == 0 || !active() || !keys_in_use() {
        return None;
    }
    let shared = SHARED.load(Ordering::Acquire);
    let mut ours = false;
    guarded(|| ours = are_values_of(BASE.load(Ordering::Acquire), values, shared));
    ours.then(|| f32::from(u8::from(down.load(Ordering::Acquire))))
}

/// In place of [`VALUE_NOW`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn value_now_hook(values: usize, entry: u32, options: u32) -> f32 {
    let original = ORIGINAL_VALUE_NOW.load(Ordering::Acquire);
    // SAFETY: as in `option_test_hook`.
    let titles = unsafe { std::mem::transmute::<usize, Value>(original)(values, entry, options) };
    value(values, &KEYS.now, keyboard_mouse_in_use).unwrap_or(titles)
}

/// In place of [`VALUE_BEFORE`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn value_before_hook(values: usize, entry: u32, options: u32) -> f32 {
    let original = ORIGINAL_VALUE_BEFORE.load(Ordering::Acquire);
    // SAFETY: as in `option_test_hook`.
    let titles = unsafe { std::mem::transmute::<usize, Value>(original)(values, entry, options) };
    value(values, &KEYS.before, keyboard_mouse_in_use).unwrap_or(titles)
}

/// `key` picks up, with or without its prompt on screen; none and off again
/// with `None`. For the tests of `crate::full::core`, under their lock.
#[cfg(test)]
pub(super) fn put_key(key: Option<u32>, on_screen: bool) {
    if KEYS.keys[0].load(Ordering::Relaxed) != key.unwrap_or(NO_KEY) {
        KEYS.set([key, None]);
    }
    ON_SCREEN.store(on_screen, Ordering::Release);
}

#[cfg(test)]
mod tests;
