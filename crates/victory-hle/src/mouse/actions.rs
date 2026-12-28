//! `VICTORY_MOUSE_ACTIONS=1` (beside `VICTORY_MOUSE=direct`, off by
//! default): actions the console's pad has no button of its own for, on keys
//! and the mouse.
//!
//! Unlike the rest of the mouse this changes the title's memory: the
//! mappings of these actions get one more source each, in a copy from the
//! title's own allocator, and two mappings are made that the console's build
//! lacks. Nothing is written to its settings or saves. All of it happens
//! under the lock of the title's controls, on the thread that updates them,
//! at that update's entry. From vodka-macos
//! (`crates/larp-hle/src/native_actions.rs`, GPL-3.0-or-later).
//!
//! The poll thread leaves which actions are wanted ([`want`]) and learns
//! which are bound ([`bound`]): a key keeps its button of the pad until its
//! action is.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, fence};
use std::sync::{Mutex, PoisonError};

use victory_loader::callhook::{Regs, hook_entry};

use super::memory::{follow, pointer, read};
use super::screens::{
    self, CONTROL, CONTROL_HASH, GROUP, PLAYER, SOURCE, SOURCES, every_mapping, joaat,
};
use super::{Place, bytes};

pub(super) const SWITCH: &str = "VICTORY_MOUSE_ACTIONS";

/// The controls' update, once a frame.
const UPDATE: Place = Place {
    name: "the controls' update",
    rva: 0x223_2ff0,
    len: 6,
    hash: "0d9f3dda4361bf70",
};
/// `(device kind)`: the controls hear a device (0 the keyboard).
const SUBSCRIBE: Place = Place {
    name: "the controls hear a device",
    rva: 0x41c_9310,
    len: 8,
    hash: "dbf3ae94a025ba2f",
};
/// `(lock)`, both.
const LOCK: Place = Place {
    name: "a lock taken",
    rva: 0x4b40,
    len: 16,
    hash: "7e4fd5fb5c1a0154",
};
const UNLOCK: Place = Place {
    name: "a lock given back",
    rva: 0x4d9_dab0,
    len: 12,
    hash: "1e47e9c1f3894ac3",
};
/// `(alignment, size) -> memory`.
const ALLOCATE: Place = Place {
    name: "the title's allocator",
    rva: 0x4d9_c140,
    len: 12,
    hash: "73d19369881216aa",
};
/// `(sources, out, source)`: the source's record, made if there is none.
const FIND: Place = Place {
    name: "a source's record",
    rva: 0x509_1ff0,
    len: 16,
    hash: "065a3a5c6325ae3e",
};
/// `(record, list, mapping)`.
const APPEND: Place = Place {
    name: "a mapping listed",
    rva: 0x1d_69d0,
    len: 16,
    hash: "8fc3153eacfddbc0",
};
/// `(owner, sources, id) -> mapping`.
const MAKE: Place = Place {
    name: "a mapping made",
    rva: 0x140_5630,
    len: 16,
    hash: "8576726ca1dc85eb",
};
/// `(mapping, on)`.
const ACTIVE: Place = Place {
    name: "a mapping switched",
    rva: 0x1d_6990,
    len: 12,
    hash: "9d8e35814bde7228",
};
/// `(device, last, source, flags, value)`.
const SET: Place = Place {
    name: "a key's value",
    rva: 0xa7_5a50,
    len: 16,
    hash: "ceee231f00a41a1c",
};

/// The controls' lock, the eight devices they hear (a byte each, `0x30`
/// apart, 0 the keyboard and 1 to 0x1f a pad), the keyboard's device.
const CONTROLS_LOCK: usize = 0x0ab7_7b98;
const DEVICES: usize = 0x0ab7_a0c0 + 0x28;
const KEYBOARD: usize = 0x09ab_1bc0;

/// The kinds of mapping: plain, in steps, with a threshold.
const PLAIN: usize = 0x065b_4c80;
const STEPS: usize = 0x065b_4e00;
const THRESHOLD: usize = 0x065b_4f20;
/// The pad's sources, and its sticks' among them.
const PAD: std::ops::RangeInclusive<u32> = 0x3000..=0x3013;
const STICKS: std::ops::RangeInclusive<u32> = 0x3010..=0x3013;
const ALONE: u32 = 0xf000;

/// The actions, as bits of [`want`] and [`bound`].
pub(crate) const NEXT_WEAPON: u32 = 1;
pub(crate) const PREVIOUS_WEAPON: u32 = 1 << 1;
pub(crate) const NEXT_ITEM: u32 = 1 << 2;
pub(crate) const PREVIOUS_ITEM: u32 = 1 << 3;
pub(crate) const HEADLIGHTS: u32 = 1 << 4;
pub(crate) const THROW: u32 = 1 << 5;
pub(crate) const SHOULDER: u32 = 1 << 6;
pub(crate) const DIVE: u32 = 1 << 7;
pub(crate) const VEHICLE_AIM: u32 = 1 << 8;
const ACTIONS: u32 = 9;

/// The controls that get one more source.
const ADDED: [(u32, u32); 10] = [
    (joaat("INPUT_HUD_QUICK_SELECT_NEXT_ITEM"), NEXT_ITEM),
    (joaat("INPUT_HUD_QUICK_SELECT_PREV_ITEM"), PREVIOUS_ITEM),
    (joaat("INPUT_VEH_HEADLIGHT_NEXT"), HEADLIGHTS),
    (joaat("INPUT_QUICK_THROW_AIM"), THROW),
    (joaat("INPUT_DETONATE"), THROW),
    (joaat("INPUT_SCOPED_DETONATE"), THROW),
    (joaat("INPUT_SWITCH_SHOULDER"), SHOULDER),
    (joaat("INPUT_DIVE"), DIVE),
    (joaat("INPUT_VEH_CAR_AIM"), VEHICLE_AIM),
    (joaat("INPUT_VEH_BOAT_AIM"), VEHICLE_AIM),
];
/// The controls the console's build has no mapping for: made, and on
/// whenever the jump is.
const MADE: [(u32, u32); 2] = [
    (joaat("INPUT_NEXT_WEAPON"), NEXT_WEAPON),
    (joaat("INPUT_PREV_WEAPON"), PREVIOUS_WEAPON),
];
const JUMP: u32 = joaat("INPUT_JUMP");

/// Two sources of our own for an action, of numbers the title has for keys
/// and leaves free: one for a plain mapping, one that goes beside a pad's
/// button in the others.
fn key_source(action: u32) -> u32 {
    0x1020 + action.trailing_zeros()
}
fn second_source(action: u32) -> u32 {
    0x2200 + action.trailing_zeros()
}

/// Whether `source` is one of ours.
pub(crate) fn is_source(source: u32) -> bool {
    let last = 1 << (ACTIONS - 1);
    (key_source(1)..=key_source(last)).contains(&source)
        || (second_source(1)..=second_source(last)).contains(&source)
}

static ON: AtomicBool = AtomicBool::new(false);
/// `VICTORY_MOUSE=full` had these controls before: where it gave one of
/// [`MADE`] a mapping, ours goes beside its keys.
static AFTER_FULL: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicU32 = AtomicU32::new(0);
/// Bound by a source alone, and by one beside a pad's button.
static BOUND: AtomicU32 = AtomicU32::new(0);
static BOUND_BESIDE: AtomicU32 = AtomicU32::new(0);

/// The actions the player holds now.
pub(crate) fn want(actions: u32) {
    WANTED.store(actions, Ordering::Release);
}

/// The actions the title takes from us.
pub(crate) fn bound() -> u32 {
    if ON.load(Ordering::Acquire) {
        BOUND.load(Ordering::Acquire) | BOUND_BESIDE.load(Ordering::Acquire)
    } else {
        0
    }
}

#[derive(Default)]
struct Engine {
    frame: u64,
    /// The keyboard is heard.
    heard: bool,
    /// The controls' table and count, and by index the action of a control.
    table: (u64, usize),
    actions: Vec<u32>,
    jump: Option<u16>,
    /// Our sources have records.
    recorded: bool,
    /// Mappings that have our source, with the set of sources they had then.
    done: HashMap<u64, u64>,
    /// The controls of [`MADE`], by their place there.
    lacking: [Option<u16>; MADE.len()],
    /// The mappings made, and how many ever were.
    made: Vec<Made>,
    makes: u32,
    /// What the title last got, by source; none where that is not known.
    sent: HashMap<u32, f32>,
    /// The actions the log has told of.
    told: u32,
    /// [`AFTER_FULL`].
    after_full: bool,
}

/// A mapping this module made: nothing of the title's own frees it, but the
/// layout it was made for is the title's to let go (`+8`, its owner), and the
/// title calls through that owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Made {
    action: u32,
    mapping: u64,
    control: u16,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

/// How many updates apart the mappings are gone through.
const EVERY: u64 = 30;
/// Mappings made at most: one that was not ours any more is made again.
const MAKES: u32 = 8;

unsafe extern "C" fn update(_regs: *mut Regs) {
    let Some(base) = screens::base().filter(|_| ON.load(Ordering::Acquire)) else {
        return;
    };
    let mut engine = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
    let engine = engine.get_or_insert_default();
    engine.after_full = AFTER_FULL.load(Ordering::Acquire);
    // SAFETY: the controls' own thread, before its update; every function's
    // bytes are known.
    unsafe {
        let title = Title { base };
        if engine.hear(&title) {
            title.lock();
            engine.bind(&title);
            title.unlock();
        }
        engine.send(&title, WANTED.load(Ordering::Acquire));
    }
}

/// The title's functions for its controls.
struct Title {
    base: usize,
}

/// # Safety (of every function here)
/// On the controls' thread of build 1.0.2.1 at `base`; those that take or
/// change a mapping, under [`Title::lock`].
#[allow(clippy::missing_safety_doc)]
impl Title {
    unsafe fn lock(&self) {
        // SAFETY: the caller's promise, here and below.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(usize)>(self.base + LOCK.rva)(
                self.base + CONTROLS_LOCK,
            )
        }
    }

    unsafe fn unlock(&self) {
        // SAFETY: as above.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(usize)>(self.base + UNLOCK.rva)(
                self.base + CONTROLS_LOCK,
            )
        }
    }

    unsafe fn hear_keyboard(&self) {
        // SAFETY: as above.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(u8)>(self.base + SUBSCRIBE.rva)(0)
        }
    }

    /// Memory of the title's, 0 where it has none.
    unsafe fn allocate(&self, size: usize) -> u64 {
        // SAFETY: as above.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(usize, usize) -> u64>(
                self.base + ALLOCATE.rva,
            )(8, size)
        }
    }

    /// The two lists of mappings of `source`, whose record is made if there
    /// is none.
    unsafe fn lists(&self, source: u32) -> Option<u64> {
        let mut out = [0u64; 8];
        // SAFETY: as above; the function writes less than `out`.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(usize, *mut u64, *const u32) -> usize>(
                self.base + FIND.rva,
            )(self.base + SOURCES, out.as_mut_ptr(), &source);
            let groups = Some(out[0]).filter(|&g| pointer(g))?;
            let index = out[1] >> 32;
            let record = groups + (index >> 4) * GROUP + 0x10 + (index & 15) * SOURCE;
            (read::<u32>(record) == Some(source)).then_some(record + 8)
        }
    }

    /// Whether a list has `mapping`; one that cannot be read does, so that
    /// nothing is added to it.
    unsafe fn lists_it(&self, list: u64, mapping: u64) -> bool {
        // SAFETY: as above.
        unsafe {
            match read::<u32>(list + 4) {
                Some(0) => false,
                Some(count) if count <= 4096 => follow(list + 8).is_none_or(|first| {
                    (0..u64::from(count)).any(|i| read::<u64>(first + i * 8) == Some(mapping))
                }),
                _ => true,
            }
        }
    }

    unsafe fn append(&self, lists: u64, list: u64, mapping: u64) {
        // SAFETY: as above.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(u64, u64, u64)>(
                self.base + APPEND.rva,
            )(lists, list, mapping)
        }
    }

    /// Lists an active mapping under `source` wherever it is listed under
    /// one of the pad's `sources`.
    unsafe fn list_beside(&self, mapping: u64, sources: &[Source], source: u32) {
        // SAFETY: as above.
        unsafe {
            let Some(ours) = self.lists(source) else {
                return;
            };
            for from in sources.iter().map(|s| s.0).filter(|s| PAD.contains(s)) {
                let Some(theirs) = self.lists(from) else {
                    continue;
                };
                for list in [0, 0x10] {
                    if self.lists_it(theirs + list, mapping) && !self.lists_it(ours + list, mapping)
                    {
                        self.append(ours, ours + list, mapping);
                    }
                }
            }
        }
    }

    /// A set of sources in memory of the title's.
    unsafe fn set_of(&self, sources: &[Source]) -> Option<u64> {
        // SAFETY: as above; fresh memory of that size.
        unsafe {
            let set = Some(self.allocate(0x10 + sources.len() * 12)).filter(|&s| pointer(s))?;
            let count = sources.len() as u32;
            (set as *mut [u32; 2]).write_unaligned([count, count]);
            ((set + 8) as *mut u64).write_unaligned(set + 0x10);
            for (i, &(a, b, c)) in sources.iter().enumerate() {
                ((set + 0x10 + i as u64 * 12) as *mut [u32; 3]).write_unaligned([a, b, c]);
            }
            Some(set)
        }
    }
}

/// A source of a mapping: which, a second one to be held with it, how.
type Source = (u32, u32, u32);

/// The sources with one more for `action`, and whether it is one of its own
/// (else it goes beside the pad's buttons); `None` where there is none to
/// add. Only a plain mapping can have more sources than it was made with.
fn added(sources: &[Source], action: u32, plain: bool) -> Option<(Vec<Source>, bool)> {
    let button = |s: &Source| s.0 >= *PAD.start() && !STICKS.contains(&s.0);
    let mut to = sources.to_vec();
    if plain {
        let how = sources.iter().find(|s| button(s)).map_or(0, |s| s.2);
        to.push((key_source(action), ALONE, how));
        return Some((to, true));
    }
    let mut any = false;
    for source in to.iter_mut().filter(|s| button(s) && s.1 == ALONE) {
        source.1 = second_source(action);
        any = true;
    }
    any.then_some((to, false))
}

/// # Safety (of every function here)
/// As [`Title`]'s; the lock held where one says so.
#[allow(clippy::missing_safety_doc)]
impl Engine {
    /// Has the controls hear the keyboard beside the pad; whether they do.
    unsafe fn hear(&mut self, title: &Title) -> bool {
        let devices: [u8; 8] = std::array::from_fn(|i| {
            // SAFETY: data of the image.
            unsafe { ((title.base + DEVICES + i * 0x30) as *const u8).read_volatile() }
        });
        let pad = devices.iter().any(|d| (1..0x20).contains(d));
        let heard = pad && devices.contains(&0);
        if heard != self.heard {
            // What went on meanwhile the title did not hear: every key is
            // told anew, one let go since as well.
            self.heard = heard;
            self.frame = 0;
            self.sent.clear();
        }
        if !heard {
            // The keys are the pad's buttons again.
            BOUND.store(0, Ordering::Release);
            BOUND_BESIDE.store(0, Ordering::Release);
        }
        if pad && !heard {
            // SAFETY: the caller's promise.
            unsafe { title.hear_keyboard() };
        }
        heard
    }

    /// Gives the actions' mappings our sources. Under the lock.
    unsafe fn bind(&mut self, title: &Title) {
        let base = title.base;
        // SAFETY: the caller's promise.
        unsafe {
            let (Some(count), Some(table)) = (
                read::<u32>((base + screens::CONTROLS) as u64).map(|n| n as usize),
                follow((base + screens::CONTROLS + 4) as u64),
            ) else {
                return;
            };
            if !(1..=4096).contains(&count) {
                return;
            }
            if self.table != (table, count) {
                self.know(table, count);
            }
            if self.frame.is_multiple_of(EVERY) {
                if !self.recorded {
                    for action in (0..ACTIONS).map(|i| 1 << i) {
                        title.lists(key_source(action));
                        title.lists(second_source(action));
                    }
                    self.recorded = true;
                }
                let found = self.mappings(base);
                let (mut alone, mut beside) = (0, 0);
                for &(mapping, control) in &found {
                    let action = self.actions.get(usize::from(control)).copied();
                    if let Some(action) = action.filter(|&a| a != 0) {
                        match self.add(title, mapping, action) {
                            Some(true) => alone |= action,
                            Some(false) => beside |= action,
                            None => {}
                        }
                    }
                }
                self.make(title, &found);
                if self.after_full {
                    let (one, other) = self.add_beside_full(title);
                    (alone, beside) = (alone | one, beside | other);
                }
                alone |= self.made.iter().fold(0, |all, m| all | m.action);
                // Counted anew: the title makes its mappings again when the
                // layout changes, and a key whose action is not bound any
                // more is the pad's button.
                BOUND.store(alone, Ordering::Release);
                BOUND_BESIDE.store(beside, Ordering::Release);
                let new = (alone | beside) & !self.told;
                if new != 0 {
                    self.told |= new;
                    tracing::info!("mouse: actions {new:#x} bound (VICTORY_MOUSE_ACTIONS=1)");
                }
            }
            self.frame += 1;
            self.follow_jump(title);
        }
    }

    unsafe fn know(&mut self, table: u64, count: usize) {
        self.table = (table, count);
        self.jump = None;
        self.lacking = Default::default();
        // SAFETY: the caller's promise.
        let hash = |i: usize| unsafe { read::<u32>(table + i as u64 * CONTROL + CONTROL_HASH) };
        self.actions = (0..count)
            .map(|i| {
                let hash = hash(i);
                if hash == Some(JUMP) {
                    self.jump = Some(i as u16);
                }
                if let Some(at) = MADE.iter().position(|m| Some(m.0) == hash) {
                    self.lacking[at] = Some(i as u16);
                }
                ADDED.iter().find(|a| Some(a.0) == hash).map_or(0, |a| a.1)
            })
            .collect();
    }

    /// The mappings, active or not, of the actions' controls and the jump's.
    unsafe fn mappings(&self, base: usize) -> Vec<(u64, u16)> {
        let mut found: Vec<(u64, u16)> = Vec::new();
        let mut take = |mapping: u64, control: u16| {
            let ours = self
                .actions
                .get(usize::from(control))
                .is_some_and(|&a| a != 0)
                || self.jump == Some(control);
            if ours && !found.iter().any(|f| f.0 == mapping) {
                found.push((mapping, control));
            }
        };
        // SAFETY: the caller's promise.
        unsafe {
            for (i, &action) in self.actions.iter().enumerate() {
                if action != 0 || self.jump == Some(i as u16) {
                    for mapping in self.own(i as u16) {
                        take(mapping, i as u16);
                    }
                }
            }
            every_mapping(
                base,
                |source| PAD.contains(&source),
                |_, mapping| {
                    if let Some(control) = read::<u16>(mapping + 0x18) {
                        take(mapping, control);
                    }
                },
            );
        }
        found
    }

    /// The mappings a control has of its own.
    unsafe fn own(&self, control: u16) -> Vec<u64> {
        let at = self.table.0 + u64::from(control) * CONTROL;
        // SAFETY: the caller's promise.
        unsafe {
            let count = read::<u32>(at + 4).filter(|&n| n <= 16).unwrap_or(0);
            let Some(list) = follow(at + 8) else {
                return Vec::new();
            };
            (0..u64::from(count))
                .filter_map(|i| follow(list + i * 8))
                .collect()
        }
    }

    /// Gives one mapping our source for `action`, if it has none yet. Whether
    /// that is one of its own; `None`: it has none.
    unsafe fn add(&mut self, title: &Title, mapping: u64, action: u32) -> Option<bool> {
        // SAFETY: the caller's promise. What is written is the mapping's
        // set, and for a plain one its states, each made whole before the
        // mapping gets it; what was there stays the title's.
        unsafe {
            let set = follow(mapping + 0x10)?;
            let kind = (read::<u64>(mapping)? as usize).wrapping_sub(title.base);
            let plain = kind == PLAIN;
            if !plain && kind != STEPS && kind != THRESHOLD {
                return None;
            }
            if self.done.get(&mapping) == Some(&set) {
                return Some(plain);
            }
            let (room, count) = (read::<u32>(set)?, read::<u32>(set + 4)?);
            if !(1..=32).contains(&count) || count > room {
                return None;
            }
            let first = follow(set + 8)?;
            let mut sources = Vec::with_capacity(count as usize);
            for at in (0..u64::from(count)).map(|i| first + i * 12) {
                sources.push((read(at)?, read(at + 4)?, read(at + 8)?));
            }
            let ours = if plain {
                key_source(action)
            } else {
                second_source(action)
            };
            if !sources.iter().any(|s: &Source| s.0 == ours || s.1 == ours) {
                let (to, _) = added(&sources, action, plain)?;
                let states = if plain {
                    // A state for each source: a new one as its owner has it.
                    let (states, results) =
                        (read::<u32>(mapping + 0x4c)?, read::<u32>(mapping + 0x2c)?);
                    if states != count || results != count {
                        return None;
                    }
                    let old = follow(mapping + 0x50)?;
                    let fresh = read::<u32>(follow(mapping + 8)? + 0x10)?;
                    let new = Some(title.allocate(to.len() * 8)).filter(|&s| pointer(s))?;
                    for i in 0..u64::from(count) {
                        ((new + i * 8) as *mut u64).write_unaligned(read(old + i * 8)?);
                    }
                    ((new + u64::from(count) * 8) as *mut u64).write_unaligned(fresh.into());
                    Some(new)
                } else {
                    None
                };
                let new = title.set_of(&to)?;
                fence(Ordering::Release);
                if let Some(states) = states {
                    // The states first: never fewer than sources.
                    ((mapping + 0x50) as *mut u64).write_volatile(states);
                    ((mapping + 0x48) as *mut u32).write_volatile(to.len() as u32);
                    ((mapping + 0x4c) as *mut u32).write_volatile(to.len() as u32);
                    fence(Ordering::Release);
                }
                ((mapping + 0x10) as *mut u64).write_volatile(new);
                if read::<u8>(mapping + 0x41) == Some(1) {
                    title.list_beside(mapping, &sources, ours);
                }
                self.done.insert(mapping, new);
            } else {
                self.done.insert(mapping, set);
            }
            Some(plain)
        }
    }

    /// Gives the mappings the full mode left on the controls of [`MADE`] our
    /// source; which actions got one of their own, and which one beside.
    unsafe fn add_beside_full(&mut self, title: &Title) -> (u32, u32) {
        let (mut alone, mut beside) = (0, 0);
        for ((_, action), control) in MADE.into_iter().zip(self.lacking) {
            if self.made.iter().any(|m| m.action == action) {
                continue;
            }
            let Some(control) = control else { continue };
            // SAFETY: the caller's promise.
            unsafe {
                for mapping in self.own(control) {
                    match self.add(title, mapping, action) {
                        Some(true) => alone |= action,
                        Some(false) => beside |= action,
                        None => {}
                    }
                }
            }
        }
        (alone, beside)
    }

    /// Makes the mappings the console's build lacks, where the jump has its.
    unsafe fn make(&mut self, title: &Title, found: &[(u64, u16)]) -> Option<()> {
        if self.made.len() == MADE.len() || self.makes >= MAKES {
            return None;
        }
        // SAFETY: the caller's promise.
        unsafe {
            let jumps = || found.iter().filter(|f| Some(f.1) == self.jump).map(|f| f.0);
            let jump = jumps()
                .find(|&m| read::<u8>(m + 0x41) == Some(1))
                .or_else(|| jumps().next())?;
            let (owner, stamp) = (follow(jump + 8)?, read::<u8>(jump + 0x1a)?);
            for ((_, action), control) in MADE.into_iter().zip(self.lacking) {
                let Some(control) = control else {
                    continue;
                };
                if self.made.iter().any(|m| m.action == action) {
                    continue;
                }
                // One the title has a mapping for is left to it.
                let own = self.table.0 + u64::from(control) * CONTROL + 4;
                if read::<u32>(own) != Some(0) {
                    continue;
                }
                let set = title.set_of(&[(key_source(action), ALONE, 0)])?;
                let id = [control as u8, (control >> 8) as u8, stamp, 0];
                let make: unsafe extern "C" fn(u64, u64, *const u8) -> u64 =
                    std::mem::transmute(title.base + MAKE.rva);
                let mapping = Some(make(owner, set, id.as_ptr())).filter(|&m| pointer(m))?;
                self.makes += 1;
                self.made.push(Made {
                    action,
                    mapping,
                    control,
                });
            }
        }
        Some(())
    }

    /// Whether `made` is still the mapping it was made as.
    unsafe fn is_ours(&self, title: &Title, made: &Made) -> bool {
        // SAFETY: the caller's promise.
        let (kind, control) =
            unsafe { (read::<u64>(made.mapping), read::<u16>(made.mapping + 0x18)) };
        let known = MADE.iter().zip(self.lacking);
        kind == Some((title.base + PLAIN) as u64)
            && control == Some(made.control)
            && known
                .into_iter()
                .any(|(m, at)| m.1 == made.action && at == control)
    }

    /// The mappings made are on whenever one of the jump's is, and belong to
    /// the layout that one belongs to. The title may let a layout go when
    /// another is chosen (its code asks each time whether it is there), and
    /// switching a mapping on calls its owner: so the owner comes first, and
    /// without a jump that is on they are only switched off, which calls
    /// nothing.
    unsafe fn follow_jump(&mut self, title: &Title) {
        // SAFETY: the caller's promise.
        let made: Vec<Made> = (self.made.iter().copied())
            .filter(|m| unsafe { self.is_ours(title, m) })
            .collect();
        if made.len() != self.made.len() {
            tracing::warn!("mouse: a mapping made is not ours any more and is left alone");
            self.made = made;
        }
        let Some(jump) = self.jump.filter(|_| !self.made.is_empty()) else {
            return;
        };
        // SAFETY: the caller's promise.
        unsafe {
            let on = |m: u64| read::<u8>(m + 0x41) == Some(1);
            let mut live = self.own(jump).into_iter().find(|&m| on(m));
            if live.is_none() {
                every_mapping(
                    title.base,
                    |source| PAD.contains(&source),
                    |_, mapping| {
                        if read::<u16>(mapping + 0x18) == Some(jump) && on(mapping) {
                            live = Some(mapping);
                        }
                    },
                );
            }
            let owner = live.and_then(|m| follow(m + 8));
            let jumps = owner.is_some();
            for &Made {
                action, mapping, ..
            } in &self.made
            {
                if let Some(owner) = owner
                    && read::<u64>(mapping + 8) != Some(owner)
                {
                    ((mapping + 8) as *mut u64).write_volatile(owner);
                    fence(Ordering::Release);
                }
                if on(mapping) != jumps {
                    let switch: unsafe extern "C" fn(u64, u8) =
                        std::mem::transmute(title.base + ACTIVE.rva);
                    switch(mapping, u8::from(jumps));
                }
                if jumps
                    && let Some(lists) = title.lists(key_source(action))
                    && !title.lists_it(lists, mapping)
                {
                    title.append(lists, lists, mapping);
                }
            }
        }
    }

    /// Tells the title which of our sources are down, each change once.
    unsafe fn send(&mut self, title: &Title, wanted: u32) {
        // SAFETY: data of the image.
        let world = unsafe { read::<u64>((title.base + PLAYER) as u64) }.is_some_and(|p| p != 0);
        if !self.heard {
            return;
        }
        for (source, down, flags) in to_send(
            &self.sent,
            if world { wanted } else { 0 },
            BOUND.load(Ordering::Acquire),
            BOUND_BESIDE.load(Ordering::Acquire),
        ) {
            // (The title compares as well, and a NaN is no value's equal.)
            let (value, last) = (
                f32::from(u8::from(down)),
                self.sent.entry(source).or_insert(f32::NAN),
            );
            // SAFETY: the caller's promise; `last` and `flags` are ours.
            unsafe {
                let set: unsafe extern "C" fn(usize, *mut f32, u32, *const u32, f32) =
                    std::mem::transmute(title.base + SET.rva);
                set(title.base + KEYBOARD, last, source, &flags, value);
            }
            *last = value;
        }
    }
}

/// The sources of ours the title is to be told of: which, whether down, and
/// the title's flags for it. `sent`: what it has. A source in use whose state
/// it does not have, and one no longer in use that it has down.
fn to_send(
    sent: &HashMap<u32, f32>,
    wanted: u32,
    alone: u32,
    beside: u32,
) -> Vec<(u32, bool, u32)> {
    let mut to = Vec::new();
    for action in (0..ACTIONS).map(|i| 1 << i) {
        for (source, bound, flags) in [
            (key_source(action), alone & action != 0, [0xb, 7]),
            (second_source(action), beside & action != 0, [3, 3]),
        ] {
            let has = sent.get(&source).map(|&value| value != 0.0);
            let down = bound && wanted & action != 0;
            if has != Some(down) && (bound || has.is_some()) {
                to.push((source, down, flags[usize::from(down)]));
            }
        }
    }
    to
}

/// Hooks the update; nothing of the title's is changed where a place is not
/// as known.
///
/// # Safety
/// As [`super::at_start`].
pub(super) unsafe fn install(base: usize, size: usize) -> Result<(), String> {
    const CALLED: [&Place; 9] = [
        &SUBSCRIBE, &LOCK, &UNLOCK, &ALLOCATE, &FIND, &APPEND, &MAKE, &ACTIVE, &SET,
    ];
    // SAFETY: the caller's promise; the update's entry is whole
    // instructions with no relative operand (the disassembly).
    unsafe {
        for place in CALLED {
            bytes(place, base, size)?;
        }
        let entry = bytes(&UPDATE, base, size)?;
        hook_entry(base + UPDATE.rva, &entry, update).map_err(|e| format!("{}: {e}", UPDATE.name))
    }
}

/// The hook is in and the rest of the mouse too.
pub(super) fn start() {
    ON.store(true, Ordering::Release);
}

/// The same once `VICTORY_MOUSE=full` had the controls.
pub(super) fn start_after_full() {
    AFTER_FULL.store(true, Ordering::Release);
    start();
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::super::test_title;
    use super::*;

    #[test]
    fn every_action_has_sources_of_its_own() {
        let all: Vec<u32> = (0..ACTIONS)
            .flat_map(|i| [key_source(1 << i), second_source(1 << i)])
            .collect();
        for (i, source) in all.iter().enumerate() {
            assert!(!all[..i].contains(source));
            assert!(is_source(*source));
            // Not the pad's, not the cursor's buttons.
            assert!(!PAD.contains(source) && ![0x1040, 0x1041].contains(source));
        }
        let mapped = ADDED.iter().chain(&MADE).fold(0, |all, a| all | a.1);
        assert_eq!(mapped, (1 << ACTIONS) - 1);
    }

    #[test]
    fn a_mapping_keeps_its_sources_and_gets_ours() {
        let sources = [(0x3007, ALONE, 5), (0x3012, ALONE, 1)];
        let (to, own) = added(&sources, SHOULDER, true).unwrap();
        assert!(own && to[..2] == sources);
        assert_eq!(to[2], (key_source(SHOULDER), ALONE, 5));
        // Its stages are as many as its sources: ours goes beside them, and
        // not where two are held already.
        let sources = [(0x3007, ALONE, 5), (0x3006, 0x3008, 5), (0x3012, ALONE, 1)];
        let (to, own) = added(&sources, SHOULDER, false).unwrap();
        assert!(!own && to.len() == 3);
        assert_eq!(to[0], (0x3007, second_source(SHOULDER), 5));
        assert_eq!(to[1..], sources[1..]);
        assert!(added(&sources[1..], SHOULDER, false).is_none());
    }

    #[test]
    fn only_bound_actions_are_sent() {
        let mut has = HashMap::from([
            (key_source(THROW), 1.0),
            (key_source(DIVE), 0.0),
            (second_source(DIVE), 0.0),
        ]);
        assert_eq!(to_send(&HashMap::new(), DIVE, 0, 0), []);
        assert_eq!(
            to_send(&has, DIVE, DIVE | THROW, DIVE),
            [
                (key_source(THROW), false, 0xb),
                (key_source(DIVE), true, 7),
                (second_source(DIVE), true, 3),
            ]
        );
        has.insert(key_source(THROW), 0.0);
        assert_eq!(to_send(&has, 0, DIVE | THROW, DIVE), []);
    }

    /// An action the title takes no more, with its key down: the title is
    /// told once that it is up.
    #[test]
    fn an_action_unbound_is_let_go() {
        let mut has = HashMap::from([(key_source(DIVE), 1.0)]);
        let up = [(key_source(DIVE), false, 0xb)];
        assert_eq!(to_send(&has, DIVE, 0, 0), up);
        has.insert(key_source(DIVE), 0.0);
        assert_eq!(to_send(&has, DIVE, 0, 0), []);
    }

    thread_local! {
        /// What the title's functions were called with on this thread.
        static CALLED: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Call {
        Heard(u8),
        /// A mapping, on or off, and its owner then.
        Active(u64, u8, u64),
        /// The value before was one, a source, flags, a value.
        Set(bool, u32, u32, f32),
    }
    fn called() -> Vec<Call> {
        CALLED.take()
    }
    unsafe extern "C" fn subscribe(device: u8) {
        CALLED.with_borrow_mut(|c| c.push(Call::Heard(device)));
    }
    unsafe extern "C" fn active(mapping: u64, on: u8) {
        // SAFETY: the test's mapping.
        let owner = unsafe {
            ((mapping + 0x41) as *mut u8).write(on);
            ((mapping + 8) as *const u64).read()
        };
        CALLED.with_borrow_mut(|c| c.push(Call::Active(mapping, on, owner)));
    }
    unsafe extern "C" fn set(_: usize, last: *mut f32, source: u32, flags: *const u32, to: f32) {
        // SAFETY: the caller's own words.
        let (last, flags) = unsafe { (*last, *flags) };
        CALLED.with_borrow_mut(|c| c.push(Call::Set(!last.is_nan(), source, flags, to)));
    }
    /// No record for any source.
    unsafe extern "C" fn find(_: usize, _: *mut u64, _: *const u32) -> usize {
        0
    }

    /// One at a time: what is bound is the process's.
    static ALONE_HERE: Mutex<()> = Mutex::new(());

    /// A table with the dive, the jump and the two the console lacks, and the
    /// title's functions.
    fn stand_in() -> (test_title::Title, u64) {
        let mut title = test_title::Title::new();
        title.code(SUBSCRIBE.rva, subscribe as *const () as usize);
        title.code(ACTIVE.rva, active as *const () as usize);
        title.code(SET.rva, set as *const () as usize);
        title.code(FIND.rva, find as *const () as usize);
        let table = title.heap(CONTROL as usize * 4);
        for (i, hash) in [joaat("INPUT_DIVE"), JUMP, MADE[0].0, MADE[1].0]
            .into_iter()
            .enumerate()
        {
            title.write(table + i as u64 * CONTROL + CONTROL_HASH, hash);
        }
        title.put(screens::CONTROLS, 4u32);
        title.put(screens::CONTROLS + 4, table);
        title.put(SOURCES, 0u32);
        (title, table)
    }

    /// A plain mapping of `control` with one source.
    fn plain(title: &mut test_title::Title, control: u16, owner: u64, on: bool) -> u64 {
        let mapping = title.heap(0x60);
        title.write(mapping, (title.base + PLAIN) as u64);
        title.write(mapping + 8, owner);
        title.write(mapping + 0x18, control);
        title.write(mapping + 0x41, u8::from(on));
        mapping
    }

    /// `mapping` is the only one `control` has.
    fn give(title: &mut test_title::Title, table: u64, control: u16, mapping: u64) {
        let list = title.heap(8);
        title.write(list, mapping);
        let at = table + u64::from(control) * CONTROL;
        title.write(at + 4, 1u32);
        title.write(at + 8, list);
    }

    /// The title may let a layout go when another is chosen, and calls
    /// through the owner of a mapping it switches on.
    #[test]
    fn a_mapping_made_goes_over_to_the_new_layout_first() {
        let (mut title, table) = stand_in();
        let (old, new) = (title.heap(0x20), title.heap(0x20));
        let jump = plain(&mut title, 1, old, true);
        give(&mut title, table, 1, jump);
        let mapping = plain(&mut title, 2, old, false);
        let mut engine = Engine::default();
        let at = Title { base: title.base };
        // SAFETY: the test's stand-in for the image, on this thread alone.
        unsafe {
            engine.know(table, 4);
            engine.made.push(Made {
                action: NEXT_WEAPON,
                mapping,
                control: 2,
            });
            engine.follow_jump(&at);
            assert_eq!(called(), [Call::Active(mapping, 1, old)]);
            // Another layout, its jump off at first: off, and nothing else.
            let jump = plain(&mut title, 1, new, false);
            give(&mut title, table, 1, jump);
            engine.follow_jump(&at);
            assert_eq!(called(), [Call::Active(mapping, 0, old)]);
            // On: the owner is the new one's before the title is called.
            title.write(jump + 0x41, 1u8);
            engine.follow_jump(&at);
            assert_eq!(called(), [Call::Active(mapping, 1, new)]);
            // Changed with the jump on all along: there too.
            let jump = plain(&mut title, 1, old, true);
            give(&mut title, table, 1, jump);
            engine.follow_jump(&at);
            assert_eq!(called(), []);
            assert_eq!(read::<u64>(mapping + 8), Some(old));
        }
    }

    /// Memory that is not the mapping made any more is not touched.
    #[test]
    fn a_mapping_that_is_not_ours_any_more_is_left_alone() {
        for (at_byte, value) in [(0, 0x1234_u64), (0x18, 7)] {
            let (mut title, table) = stand_in();
            let (old, new) = (title.heap(0x20), title.heap(0x20));
            let jump = plain(&mut title, 1, new, true);
            give(&mut title, table, 1, jump);
            let mapping = plain(&mut title, 2, old, false);
            title.write(mapping + at_byte, value);
            let mut engine = Engine::default();
            // SAFETY: as above.
            unsafe {
                engine.know(table, 4);
                engine.made.push(Made {
                    action: NEXT_WEAPON,
                    mapping,
                    control: 2,
                });
                engine.follow_jump(&Title { base: title.base });
                assert_eq!(read::<u64>(mapping + 8), Some(old));
            }
            assert_eq!((called(), engine.made.len()), (vec![], 0));
        }
    }

    /// The controls stopped hearing the keyboard with a key down, which was
    /// let go meanwhile: the title is told that it is up.
    #[test]
    fn a_key_let_go_unheard_does_not_stick() {
        let _alone = ALONE_HERE.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut title, _) = stand_in();
        title.put(PLAYER, 1u64);
        let at = Title { base: title.base };
        let devices = |title: &mut test_title::Title, keyboard: u8| {
            for i in 0..8 {
                title.put(DEVICES + i * 0x30, 0xffu8);
            }
            title.put(DEVICES, 1u8);
            title.put(DEVICES + 0x30, keyboard);
        };
        let key = key_source(DIVE);
        let mut engine = Engine::default();
        // SAFETY: as above.
        unsafe {
            devices(&mut title, 0);
            assert!(engine.hear(&at));
            BOUND.store(DIVE, Ordering::Release);
            engine.send(&at, DIVE);
            assert_eq!(called(), [Call::Set(false, key, 7, 1.0)]);
            devices(&mut title, 0xff);
            assert!(!engine.hear(&at));
            assert_eq!(called(), [Call::Heard(0)]);
            // Meanwhile the key is the pad's button.
            assert_eq!(BOUND.load(Ordering::Acquire), 0);
            devices(&mut title, 0);
            assert!(engine.hear(&at));
            BOUND.store(DIVE, Ordering::Release);
            engine.send(&at, 0);
            assert_eq!(called(), [Call::Set(false, key, 0xb, 0.0)]);
            engine.send(&at, 0);
            assert_eq!(called(), []);
        }
        BOUND.store(0, Ordering::Release);
    }

    /// The title made its mappings anew and one of them cannot be bound: its
    /// key is the pad's button again, not nothing.
    #[test]
    fn what_is_bound_is_counted_anew() {
        let _alone = ALONE_HERE.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut title, table) = stand_in();
        let owner = title.heap(0x20);
        let set_with = |title: &mut test_title::Title, source: u32| {
            let set = title.heap(0x20);
            title.write(set, [1u32, 1]);
            title.write(set + 8, set + 0x10);
            title.write(set + 0x10, [source, ALONE, 0]);
            set
        };
        let dive = plain(&mut title, 0, owner, true);
        let set = set_with(&mut title, key_source(DIVE));
        title.write(dive + 0x10, set);
        give(&mut title, table, 0, dive);
        let mut engine = Engine::default();
        let at = Title { base: title.base };
        // SAFETY: as above.
        unsafe {
            engine.bind(&at);
            assert_eq!(BOUND.load(Ordering::Acquire), DIVE);
            // Nothing changed: still bound at the next look.
            engine.frame = EVERY;
            engine.bind(&at);
            assert_eq!(BOUND.load(Ordering::Acquire), DIVE);
            // A new one, whose states are not as many as its sources.
            let dive = plain(&mut title, 0, owner, true);
            let set = set_with(&mut title, 0x3005);
            title.write(dive + 0x10, set);
            give(&mut title, table, 0, dive);
            engine.frame = 2 * EVERY;
            engine.bind(&at);
        }
        assert_eq!(BOUND.load(Ordering::Acquire), 0);
    }

    /// The full mode ended and left a mapping where the console's build has
    /// none: the action goes beside its keys. (The title's own there is left
    /// alone, as ever.)
    #[test]
    fn a_mapping_the_full_mode_left_gets_our_source() {
        let _alone = ALONE_HERE.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut title, table) = stand_in();
        let owner = title.heap(0x20);
        let next = plain(&mut title, 2, owner, true);
        let set = title.heap(0x20);
        title.write(set, [1u32, 1]);
        title.write(set + 8, set + 0x10);
        title.write(set + 0x10, [key_source(NEXT_WEAPON), ALONE, 0]);
        title.write(next + 0x10, set);
        give(&mut title, table, 2, next);
        let at = Title { base: title.base };
        for (after_full, bound) in [(false, 0), (true, NEXT_WEAPON)] {
            let mut engine = Engine {
                after_full,
                ..Engine::default()
            };
            // SAFETY: as above.
            unsafe { engine.bind(&at) };
            assert_eq!(BOUND.load(Ordering::Acquire), bound);
        }
        BOUND.store(0, Ordering::Release);
    }

    /// The lists of mappings, as the title has them, hold what is to be
    /// bound whether it is active or not.
    #[test]
    fn mappings_are_found_before_they_are_active() {
        let mut title = test_title::Title::new();
        let table = title.heap(CONTROL as usize * 3);
        title.write(table + CONTROL_HASH, joaat("INPUT_DIVE"));
        title.write(table + CONTROL + CONTROL_HASH, JUMP);
        title.write(table + 2 * CONTROL + CONTROL_HASH, joaat("INPUT_RELOAD"));
        let own = title.heap(8);
        let mapping = title.heap(0x60);
        title.write(own, mapping);
        title.write(table + 4, 1u32);
        title.write(table + 8, own);
        // The jump's, listed under a button of the pad's.
        let groups = title.heap(GROUP as usize);
        for i in 0..16 {
            title.write(groups + i, 0xffu8);
        }
        let (jump, list) = (title.heap(0x60), title.heap(8));
        title.write(jump + 0x18, 1u16);
        title.write(list, jump);
        title.write(groups, 1u8);
        title.write(groups + 0x10, 0x3006u32);
        title.write(groups + 0x1c, 1u32);
        title.write(groups + 0x20, list);
        title.put(SOURCES, 1u32);
        title.put(SOURCES + 8, groups);
        let mut engine = Engine::default();
        // SAFETY: the test's stand-in for the image.
        let found = unsafe {
            engine.know(table, 3);
            engine.mappings(title.base)
        };
        assert_eq!(engine.actions, [DIVE, 0, 0]);
        assert_eq!(found, [(mapping, 0), (jump, 1)]);
    }
}
