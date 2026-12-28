//! The mappings the title's control data has no entry for: the mouse's, and
//! a key for every action of `crate::full::keymap`.
//!
//! What the title does (build 1.0.2.1):
//! - The control data is parsed into a "root" ([`ROOT_SIZE`] bytes) and
//!   compiled into a "resolver", one per user; `resolver[0]` is the root.
//!   [`ACTIVATE_SET`] adds a mapping set of the root to the resolver's map of
//!   actions: 12-byte mappings `{action, sequence, source}`, all hashes.
//!   [`COMPILE`] then fills the resolver's map of compiled sources:
//!   [`BUILD_SOURCE`] looks the named sources of a source key up in the root
//!   and turns them into input parameters (`crate::full::inputnames`). It ends by
//!   telling the resolver's listeners to rebuild ([`NOTIFY`]).
//! - The data has no mapping for the `INPUT_CURSOR_*` actions and none on a
//!   key, so there is no empty place to fill: the mappings are missing.
//!
//! What this does, through the title's own functions: after each compile,
//! `resolver[0]` points for a moment at a copy of the root whose set map
//! holds two sets of ours and whose named sources are ours. The title adds
//! those sets and compiles their sources, the real root goes back, and the
//! listeners are told. The title keeps copies of its own; nothing of ours is
//! referenced once [`inject`] returns. The events themselves come from the
//! keyboard and mouse device (`crate::full::core`).
//!
//! The mouse handling this goes with is ported from Darner (GPL-3.0, TrustNo1,
//! git.gtahub.st/trustno1/Darner, release v2026.12.04.01), whose licence this
//! module is under too.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::{Image, Part};
use crate::full::inputrules::{AxisMode, MouseAxis};
use crate::full::memcheck;
use crate::full::namehash::joaat;

/// The resolver's compile of the sources (`rcx` = resolver), detoured.
const COMPILE: usize = 0x01c8_2440;
/// `push r15; push r14; push r13`: whole instructions, no branch or
/// RIP-relative operand, the function's entry.
const COMPILE_PROLOGUE: Hashed = Hashed::new(6, "3d55bbeaa91b99fa");
/// `0x1c82440..0x1c82458`: up to `mov eax, [rcx + 0x18]; mov [rsp + 0x30], rcx`.
const COMPILE_CODE: Hashed = Hashed::new(24, "7811792f61ab717c");
/// Its call of `BUILD_SOURCE` (`0x1c82602`) and its tail `jmp NOTIFY` (`0x1c82671`).
const COMPILE_BUILD_CALL: usize = 0x01c8_2602;
const COMPILE_BUILD_CALL_BYTES: Hashed = Hashed::new(5, "1ba39e6a77a91ebc");
const COMPILE_TAIL: usize = 0x01c8_2671;
const COMPILE_TAIL_BYTES: Hashed = Hashed::new(5, "2a0b602ef2564be5");

/// Adds a mapping set of the root to the resolver (`rcx` = resolver, `edx` = set hash).
const ACTIVATE_SET: usize = 0x041c_7c00;
/// `0x41c7c00..0x41c7c38`: reads `[rcx]` (root) and the set map at `root + 0x70/+0x78`.
const ACTIVATE_SET_CODE: Hashed = Hashed::new(56, "5ec64e79246f6701");
/// Compiles one source key (`rcx` = resolver, `edx` = count, `r8` = items,
/// `r9d` = key, 5th = user overrides or null).
const BUILD_SOURCE: usize = 0x041c_8330;
const BUILD_SOURCE_CODE: Hashed = Hashed::new(32, "5eeb0242acc1bf64");
/// The chain that reads the named sources from `resolver[0] + 0x20`:
/// `0x41c83c9` passes the resolver to `0x180be60`, which passes `[resolver]`
/// to `0x180c110`, which calls `0x3744e0` (`lea rax, [rcx + 0x20]; ret`).
const NAMED_CHAIN: [(usize, Hashed); 4] = [
    (0x041c_83c9, Hashed::new(15, "e56562730463af10")),
    (0x0180_beb2, Hashed::new(8, "8373f4377786a1ba")),
    (0x0180_c132, Hashed::new(5, "5ba9cacc7c9b798a")),
    (0x0037_44e0, Hashed::new(5, "2ae75a2d7d64099e")),
];
/// Tells the resolver's listeners to rebuild (`rcx` = resolver).
const NOTIFY: usize = 0x0589_5ff0;
const NOTIFY_CODE: Hashed = Hashed::new(16, "77f26f6ec119331f");

/// The mapper object, as the title hands it to a device (`lea rax, [rip + ..]`).
const MAPPER: usize = 0x0ab7_7b90;
const MAPPER_REF: usize = 0x041c_949a;
const MAPPER_REF_CODE: Hashed = Hashed::new(7, "41af97edb7810f08");
/// The mapper's busy count: the title compiles, and rebuilds its action
/// bindings, only while it is 0.
const MAPPER_BUSY: usize = MAPPER + 0x28;
/// The action records: count, then the array of [`RECORD_SIZE`]-byte records.
const RECORDS_COUNT: usize = MAPPER + 0x44;
const RECORDS: usize = MAPPER + 0x48;
const RECORD_SIZE: usize = 0x160;
/// "Rebuild the action bindings", a byte: set by the resolver's listener
/// after every compile, taken by the first step of the mapper's update.
const MAPPER_REBUILD: usize = MAPPER + 0x2788;

/// The parsed control data's size, and where its maps are.
const ROOT_SIZE: usize = 0x98;
const ROOT_NAMED: usize = 0x20;
const ROOT_SOURCES: usize = 0x30;
const ROOT_SETS: usize = 0x70;
/// The resolver's fields.
const RESOLVER_COMPILED: usize = 0x18;
const RESOLVER_ACTIONS: usize = 0x28;
const RESOLVER_LAYOUT: usize = 0x48;

/// The parameters (the parameter table at `0x65efe60`).
const MOUSE_LEFT: u32 = 0x1000;
const MOUSE_RIGHT: u32 = 0x1001;
const MOUSE_MIDDLE: u32 = 0x1002;
const MOUSE_EXTRABTN1: u32 = 0x1003;
const MOUSE_EXTRABTN2: u32 = 0x1004;
const MOUSE_WHEEL_UP: u32 = 0x1008;
const MOUSE_WHEEL_DOWN: u32 = 0x1009;
const CURSOR_X: u32 = 0x2000;
const CURSOR_Y: u32 = 0x2001;
const CURSOR_ACCEPT: u32 = 0x2002;
const MOUSE_X: u32 = 0x100a;
const MOUSE_Y: u32 = 0x100b;
const PAD_LX: u32 = 0x3010;
const PAD_LY: u32 = 0x3011;
const PAD_RX: u32 = 0x3012;
const PAD_RY: u32 = 0x3013;
const INVALID_SOURCE: u32 = 0xf000;

/// Sequences of the data: `NONZERO` (most of the mappings, the
/// `*_HOLD` actions included) and `PRESSED, PRESSED` (a double press).
const SEQ_DIRECT: u32 = 0x96d0_4da8;
const SEQ_DOUBLE: u32 = 0xfbe1_582a;

/// One mouse source of ours: its name and its parameters.
struct Source {
    name: &'static str,
    param: u32,
    param2: u32,
}

const SOURCES: [Source; 15] = [
    Source {
        name: "CURSOR_X",
        param: CURSOR_X,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "CURSOR_Y",
        param: CURSOR_Y,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_LEFT",
        param: MOUSE_LEFT,
        param2: CURSOR_ACCEPT,
    },
    Source {
        name: "MOUSE_RIGHT",
        param: MOUSE_RIGHT,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_MIDDLE",
        param: MOUSE_MIDDLE,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_WHEEL_UP",
        param: MOUSE_WHEEL_UP,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_WHEEL_DOWN",
        param: MOUSE_WHEEL_DOWN,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_EXTRABTN1",
        param: MOUSE_EXTRABTN1,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_EXTRABTN2",
        param: MOUSE_EXTRABTN2,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_X",
        param: MOUSE_X,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "MOUSE_Y",
        param: MOUSE_Y,
        param2: INVALID_SOURCE,
    },
    // The weapon wheel's selection (`INPUT_RADIAL_MENU_NAV_*`): the same
    // relative axes in sources of their own, so the wheel keeps its own
    // flags (the look sources take the camera's invert option).
    Source {
        name: "RADIAL_MOUSE_X",
        param: MOUSE_X,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "RADIAL_MOUSE_Y",
        param: MOUSE_Y,
        param2: INVALID_SOURCE,
    },
    // The flight stick (`VICTORY_FLIGHT_MOUSE`, `keymap_mouse_axes.tsv` mode
    // `flight`): the same axes in sources of their own, with the flags of the
    // aircraft's own left-stick mapping (the title's flight invert, if any),
    // not the camera's or the wheel's.
    Source {
        name: "FLIGHT_MOUSE_X",
        param: MOUSE_X,
        param2: INVALID_SOURCE,
    },
    Source {
        name: "FLIGHT_MOUSE_Y",
        param: MOUSE_Y,
        param2: INVALID_SOURCE,
    },
];
const S_X: usize = 0;
const S_Y: usize = 1;
const S_LEFT: usize = 2;
const S_RIGHT: usize = 3;
const S_MIDDLE: usize = 4;
const S_WHEEL_UP: usize = 5;
const S_WHEEL_DOWN: usize = 6;
const S_X1: usize = 7;
const S_X2: usize = 8;
const S_MOUSE_X: usize = 9;
const S_MOUSE_Y: usize = 10;
const S_RADIAL_X: usize = 11;
const S_RADIAL_Y: usize = 12;
const S_FLIGHT_X: usize = 13;
const S_FLIGHT_Y: usize = 14;

/// `(action, source, the sticks whose flags it takes)`: a mouse axis is
/// inverted when the title's active stick mapping of the action is.
type AxisMapping = (&'static str, usize, &'static [u32]);

/// The camera on the mouse's relative axes.
const LOOK_MAPPINGS: [AxisMapping; 2] = [
    ("INPUT_LOOK_LR", S_MOUSE_X, &[PAD_RX, PAD_LX]),
    ("INPUT_LOOK_UD", S_MOUSE_Y, &[PAD_RY, PAD_LY]),
];
/// The weapon wheel's selection by its two named actions; the ones without a
/// name come from [`wheel_axes`].
const RADIAL_MAPPINGS: [AxisMapping; 2] = [
    ("INPUT_RADIAL_MENU_NAV_LR", S_RADIAL_X, &[PAD_RX, PAD_LX]),
    ("INPUT_RADIAL_MENU_NAV_UD", S_RADIAL_Y, &[PAD_RY, PAD_LY]),
];

/// The actions without a name that a wheel's own context has on the right
/// stick, for the sources of the wheel: not named in the list of keys, owned
/// by a context that also opens the wheel and is none of the base ones.
/// larp-macos has two of them by their hash.
pub(crate) fn wheel_axes(
    data: &crate::full::inputrules::Data,
    listed: &dyn Fn(u32) -> bool,
    pads: &dyn Fn(u32) -> Vec<(u32, u8)>,
) -> Vec<(u32, usize)> {
    let wheels = data.owners(joaat("INPUT_OPEN_WHEEL_MENU"));
    let of_a_wheel = |c: &u32| wheels.contains(c) && !data.is_base(*c);
    let mut out = Vec::new();
    for (action, contexts) in data.owned() {
        if listed(action) || !contexts.iter().any(of_a_wheel) {
            continue;
        }
        let on = |axis| pads(action).iter().any(|&(param, _)| param == axis);
        if on(PAD_RX) {
            out.push((action, S_RADIAL_X));
        } else if on(PAD_RY) {
            out.push((action, S_RADIAL_Y));
        }
    }
    out
}
/// The actions whose stick mapping gives the flight axes their flags.
const FLIGHT_FLAGS_FROM: [AxisMapping; 2] = [
    ("INPUT_VEH_FLY_ROLL_LR", S_FLIGHT_X, &[PAD_LX, PAD_RX]),
    ("INPUT_VEH_FLY_PITCH_UD", S_FLIGHT_Y, &[PAD_LY, PAD_RY]),
];

/// The stick axes a context that switches the camera off has as actions of
/// its own (`keymap_mouse_axes.tsv`): the stick minigames. The camera does
/// not read the mouse there. Those of the camera and of the wheel are left
/// out: they have their mapping, and a second source would change them
/// everywhere.
fn minigame_axes() -> Vec<(&'static str, usize)> {
    crate::full::inputrules::axis_lines()
        .iter()
        .filter(|r| r.mode != AxisMode::Flight)
        .filter(|r| {
            !LOOK_MAPPINGS
                .iter()
                .chain(&RADIAL_MAPPINGS)
                .any(|m| m.0 == r.action)
        })
        .map(|r| {
            (
                r.action,
                if r.axis == MouseAxis::X {
                    S_RADIAL_X
                } else {
                    S_RADIAL_Y
                },
            )
        })
        .collect()
}

/// The aircraft's pitch and roll, only with the flight mouse asked for.
fn flight_axes() -> Vec<(&'static str, usize)> {
    if !crate::full::vehicle::flight_mouse_wanted() {
        return Vec::new();
    }
    crate::full::inputrules::axis_lines()
        .iter()
        .filter(|r| r.mode == AxisMode::Flight)
        .map(|r| {
            (
                r.action,
                if r.axis == MouseAxis::X {
                    S_FLIGHT_X
                } else {
                    S_FLIGHT_Y
                },
            )
        })
        .collect()
}

/// Whole axis, not inverted: what the default layout's right stick uses.
const FLAGS_WHOLE_AXIS: u8 = 2;

/// The cursor's mappings, as the engine's own keyboard and mouse layout has
/// them: accept on the left button, cancel on the right, scroll on the wheel.
const MAPPINGS: [(&str, u32, usize); 19] = [
    ("INPUT_CURSOR_X", SEQ_DIRECT, S_X),
    ("INPUT_CURSOR_Y", SEQ_DIRECT, S_Y),
    ("INPUT_CURSOR_ACCEPT", SEQ_DIRECT, S_LEFT),
    ("INPUT_CURSOR_ACCEPT_HOLD", SEQ_DIRECT, S_LEFT),
    ("INPUT_CURSOR_ACCEPT_DOUBLE_CLICK", SEQ_DOUBLE, S_LEFT),
    ("INPUT_CURSOR_CANCEL", SEQ_DIRECT, S_RIGHT),
    ("INPUT_CURSOR_CANCEL_HOLD", SEQ_DIRECT, S_RIGHT),
    ("INPUT_CURSOR_CANCEL_DOUBLE_CLICK", SEQ_DOUBLE, S_RIGHT),
    ("INPUT_CURSOR_SCROLL_UP", SEQ_DIRECT, S_WHEEL_UP),
    ("INPUT_CURSOR_SCROLL_DOWN", SEQ_DIRECT, S_WHEEL_DOWN),
    ("INPUT_CURSOR_SCROLL_CLICK", SEQ_DIRECT, S_MIDDLE),
    ("INPUT_CURSOR_SCROLL_HOLD", SEQ_DIRECT, S_MIDDLE),
    ("INPUT_CURSOR_SCROLL_DOUBLE_CLICK", SEQ_DOUBLE, S_MIDDLE),
    ("INPUT_CURSOR_FORWARD_CLICK", SEQ_DIRECT, S_X1),
    ("INPUT_CURSOR_FORWARD_HOLD", SEQ_DIRECT, S_X1),
    ("INPUT_CURSOR_FORWARD_DOUBLE_CLICK", SEQ_DOUBLE, S_X1),
    ("INPUT_CURSOR_BACKWARD_CLICK", SEQ_DIRECT, S_X2),
    ("INPUT_CURSOR_BACKWARD_HOLD", SEQ_DIRECT, S_X2),
    ("INPUT_CURSOR_BACKWARD_DOUBLE_CLICK", SEQ_DOUBLE, S_X2),
];

/// The hashes of our two sets.
const MOUSE_SET: u32 = joaat("larp_menu_mappings");
const KEY_SET: u32 = joaat("larp_keys");

fn named_key(i: usize) -> u32 {
    joaat(&format!("larp_named_{}", SOURCES[i].name))
}

fn source_key(i: usize) -> u32 {
    joaat(&format!("larp_source_{}", SOURCES[i].name))
}

/// An action by its name, or by its hash (`0x..`) where it has none.
fn action_hash(name: &str) -> u32 {
    name.strip_prefix("0x")
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .unwrap_or_else(|| joaat(name))
}

/// The mouse's mappings: `{action, sequence, index of the source}`.
fn mouse_mappings() -> &'static [(u32, u32, usize)] {
    static LIST: LazyLock<Vec<(u32, u32, usize)>> = LazyLock::new(|| {
        let axes = LOOK_MAPPINGS
            .iter()
            .chain(&RADIAL_MAPPINGS)
            .map(|&(action, source, _)| (action, source));
        let axes = axes.chain(minigame_axes()).chain(flight_axes());
        let axes = axes.map(|(action, source)| (action_hash(action), SEQ_DIRECT, source));
        MAPPINGS
            .iter()
            .map(|&(action, sequence, source)| (action_hash(action), sequence, source))
            .chain(axes)
            .collect()
    });
    &LIST
}

// ---------------------------------------------------------------------------
// Our data in the layout of the title's maps.
// ---------------------------------------------------------------------------

/// Marks an empty slot in a map's control bytes; a used one has `key & 0x7f`.
const EMPTY: u8 = 0x80;

/// A group of the named-source map: 16 control bytes, 16 `{key, param, param2}`.
#[repr(C, align(16))]
struct NamedGroup {
    control: [u8; 16],
    entries: [[u32; 3]; 16],
}
const _: () = assert!(size_of::<NamedGroup>() == 0xd0);

/// An entry of the set map: the key and the set's array of mappings.
#[repr(C)]
#[derive(Clone, Copy)]
struct SetEntry {
    key: u32,
    pad: u32,
    capacity: u32,
    count: u32,
    items: *const Mapping,
}
const _: () =
    assert!(size_of::<SetEntry>() == 0x18 && std::mem::offset_of!(SetEntry, items) == 0x10);

#[repr(C, align(16))]
struct SetGroup {
    control: [u8; 16],
    entries: [SetEntry; 16],
}
const _: () = assert!(size_of::<SetGroup>() == 0x190);

#[repr(C)]
#[derive(Clone, Copy)]
struct Mapping {
    action: u32,
    sequence: u32,
    source: u32,
}
const _: () = assert!(size_of::<Mapping>() == 12);

/// An item of a source: `{named source, 2nd named source, flags}`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SourceItem {
    named: u32,
    named2: u32,
    /// Bit 1: the whole axis; bit 0: inverted. 0 for buttons and keys.
    flags: u8,
    pad: [u8; 3],
}
const _: () =
    assert!(size_of::<SourceItem>() == 12 && std::mem::offset_of!(SourceItem, flags) == 8);

/// A map's header in the root and the resolver.
#[repr(C)]
#[derive(Clone, Copy)]
struct MapHeader {
    groups: u32,
    count: u32,
    data: usize,
}
const _: () = assert!(size_of::<MapHeader>() == 0x10);

#[repr(C, align(16))]
struct FakeRoot([u8; ROOT_SIZE]);

impl FakeRoot {
    fn set_map(&mut self, at: usize, map: MapHeader) {
        self.0[at..at + 4].copy_from_slice(&map.groups.to_le_bytes());
        self.0[at + 4..at + 8].copy_from_slice(&map.count.to_le_bytes());
        self.0[at + 8..at + 16].copy_from_slice(&map.data.to_le_bytes());
    }
}

/// The named sources in the title's layout: a key goes into the first group
/// from `(key >> 7) & (groups - 1)` with an empty slot. At most half full, so
/// that every search of the title ends at an empty slot. A key twice is put
/// in once.
fn named_map(entries: &[[u32; 3]]) -> Vec<NamedGroup> {
    let mut groups = 1usize;
    while groups * 8 < entries.len() {
        groups *= 2;
    }
    let empty = || NamedGroup {
        control: [EMPTY; 16],
        entries: [[0; 3]; 16],
    };
    let mut map: Vec<NamedGroup> = std::iter::repeat_with(empty).take(groups).collect();
    let mut seen = HashSet::new();
    for e in entries.iter().filter(|e| seen.insert(e[0])) {
        let mut g = (e[0] as usize >> 7) & (groups - 1);
        loop {
            if let Some(slot) = map[g].control.iter().position(|&c| c == EMPTY) {
                map[g].control[slot] = (e[0] & 0x7f) as u8;
                map[g].entries[slot] = *e;
                break;
            }
            g = (g + 1) & (groups - 1);
        }
    }
    map
}

/// The set map with our sets, at most 16. The entries point into `sets`.
fn set_map(sets: &[(u32, &[Mapping])]) -> Box<SetGroup> {
    let none = SetEntry {
        key: 0,
        pad: 0,
        capacity: 0,
        count: 0,
        items: std::ptr::null(),
    };
    let mut group = Box::new(SetGroup {
        control: [EMPTY; 16],
        entries: [none; 16],
    });
    for (i, (key, mappings)) in sets.iter().enumerate().take(16) {
        let count = mappings.len() as u32;
        group.control[i] = (key & 0x7f) as u8;
        group.entries[i] = SetEntry {
            key: *key,
            pad: 0,
            capacity: count,
            count,
            items: mappings.as_ptr(),
        };
    }
    group
}

// ---------------------------------------------------------------------------
// Reading the title's maps.
// ---------------------------------------------------------------------------

/// A map of the title: groups of 16 control bytes and 16 entries, each
/// entry's key first. Every read is guarded, so a map that is not one, or
/// went away, has no entry.
#[derive(Clone, Copy)]
struct Map {
    groups: u32,
    data: usize,
    /// The bytes of an entry.
    entry: usize,
}

impl Map {
    fn read(at: usize, entry: usize) -> Option<Self> {
        // SAFETY: a guarded read of a header the title keeps at a fixed place
        // of an object it handed to us; a wrong one only gives numbers.
        let (groups, data) =
            unsafe { (memcheck::read::<u32>(at)?, memcheck::read::<usize>(at + 8)?) };
        let fine = groups == 0 || (groups.is_power_of_two() && groups <= 0x1_0000 && data != 0);
        fine.then_some(Self {
            groups,
            data,
            entry,
        })
    }

    /// Where the entry of `key` is.
    fn find(&self, key: u32) -> Option<usize> {
        let mask = self.groups.checked_sub(1)?;
        let mut group = (key >> 7) & mask;
        for _ in 0..self.groups {
            let base = self.data + group as usize * (0x10 + 16 * self.entry);
            // SAFETY: guarded reads inside the map.
            let control: [u8; 16] = unsafe { memcheck::read(base) }?;
            for (slot, _) in control
                .iter()
                .enumerate()
                .filter(|&(_, &c)| u32::from(c) == key & 0x7f)
            {
                let at = base + 0x10 + slot * self.entry;
                // SAFETY: as above.
                if unsafe { memcheck::read::<u32>(at) } == Some(key) {
                    return Some(at);
                }
            }
            if control.contains(&EMPTY) {
                return None;
            }
            group = (group + 1) & mask;
        }
        None
    }

    /// The array of an entry that has one: `(count, items)`.
    fn array(&self, key: u32) -> Option<(u32, usize)> {
        let at = self.find(key)?;
        // SAFETY: guarded reads inside the entry.
        unsafe { Some((memcheck::read(at + 0xc)?, memcheck::read(at + 0x10)?)) }
    }
}

/// The `{sequence, source}` pairs the resolver has for an action.
fn action_pairs(resolver: usize, action: u32) -> Vec<(u32, u32)> {
    let Some((count, items)) =
        Map::read(resolver + RESOLVER_ACTIONS, 0x20).and_then(|m| m.array(action))
    else {
        return Vec::new();
    };
    if count > 64 {
        return Vec::new();
    }
    // SAFETY: guarded reads of the action's array.
    (0..count as usize)
        .map_while(|i| unsafe { memcheck::read::<[u32; 2]>(items + i * 8) })
        .map(|[s, k]| (s, k))
        .collect()
}

/// Whether the resolver has a compiled source `key`.
fn compiled(resolver: usize, key: u32) -> bool {
    Map::read(resolver + RESOLVER_COMPILED, 0x18).is_some_and(|m| m.find(key).is_some())
}

/// What a compiled source with one binding of one item is made of:
/// `(parameter, 2nd parameter, flags)`. An entry owns an array of bindings;
/// a binding of one item has it inline.
fn compiled_single_source(resolver: usize, key: u32) -> Option<(u32, u32, u8)> {
    let (count, binding) = Map::read(resolver + RESOLVER_COMPILED, 0x18)?.array(key)?;
    if count != 1 {
        return None;
    }
    let items = binding.checked_add(0x10)?;
    // SAFETY: guarded reads of the binding.
    unsafe {
        let inner: [u32; 2] = memcheck::read(binding)?;
        if inner != [1, 1] || memcheck::read::<usize>(binding + 8)? != items {
            return None;
        }
        let [param, param2] = memcheck::read::<[u32; 2]>(items)?;
        // The three bytes after the flags are not set by the title.
        Some((param, param2, memcheck::read::<u8>(items + 8)?))
    }
}

/// A key that stands in for half a stick: whether the title compiled it with
/// the way asked for. On a value of 0..=1 flags 0 and 2 keep it, 3 gives the
/// negative half and 1 makes it 0.
fn reel_slot_matches(item: Option<(u32, u32, u8)>, param: u32, flags: u8) -> bool {
    let way = |f| match f {
        0 | 2 => 1,
        3 => -1,
        1 => 0,
        _ => 2,
    };
    matches!(item, Some((p, INVALID_SOURCE, f)) if p == param && f < 4 && way(f) == way(flags))
}

/// The `(parameter, flags)` of everything the title's active mappings have on
/// an action.
fn title_params(resolver: usize, root: usize, action: u32) -> Vec<(u32, u8)> {
    let (Some(sources), Some(named)) = (
        Map::read(root + ROOT_SOURCES, 0x18),
        Map::read(root + ROOT_NAMED, 0xc),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (_, source) in action_pairs(resolver, action) {
        let Some((count, items)) = sources.array(source).filter(|&(count, _)| count <= 16) else {
            continue;
        };
        for i in 0..count as usize {
            // SAFETY: guarded reads of the source's items and of the entry
            // the map gave.
            let read = unsafe {
                let item = items + i * size_of::<SourceItem>();
                memcheck::read::<u32>(item)
                    .zip(memcheck::read::<u8>(item + 8))
                    .and_then(|(name, flags)| {
                        Some((memcheck::read::<u32>(named.find(name)? + 4)?, flags))
                    })
            };
            out.extend(read);
        }
    }
    out
}

/// The flags of the first of the `wanted` sticks that has the whole axis: the
/// right one, or the left in a mirrored layout.
fn stick_flags(found: &[(u32, u8)], wanted: &[u32]) -> Option<u8> {
    wanted.iter().find_map(|w| {
        found
            .iter()
            .find(|&&(p, flags)| p == *w && flags & 2 != 0)
            .map(|&(_, flags)| flags)
    })
}

/// The flags of `axis`, or of the same axis of the other stick.
fn axis_flags(found: &[(u32, u8)], axis: u32) -> Option<u8> {
    [axis, axis ^ 2]
        .iter()
        .find_map(|a| found.iter().find(|(p, _)| p == a).map(|&(_, flags)| flags))
}

// ---------------------------------------------------------------------------
// The compile detour.
// ---------------------------------------------------------------------------

type CompileFn = unsafe extern "C" fn(usize) -> u64;
type ActivateSetFn = unsafe extern "C" fn(usize, u32);
type BuildSourceFn = unsafe extern "C" fn(usize, u32, *const SourceItem, u32, usize);
type NotifyFn = unsafe extern "C" fn(usize);

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_COMPILE: AtomicUsize = AtomicUsize::new(0);
/// The resolvers our mappings went into.
static RESOLVERS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
/// The compiled sources of every key slot so far, with their named ones: a
/// pair of ours is not the title's. A compile clears the title's sources but
/// not an action's pairs, so a slot that is gone keeps its pairs; its source
/// is made again on [`NO_KEY`], or the action would keep its last state.
static KEY_SOURCES: LazyLock<Mutex<HashMap<u32, u32>>> = LazyLock::new(Mutex::default);
/// A virtual key no keyboard has and nobody here sends (reserved by Windows):
/// what is on it is let go.
pub(crate) const NO_KEY: u32 = 0x07;
/// The reel's keys did not compile as wanted once: they keep the plain way.
static REEL_FALLBACK_ONLY: AtomicBool = AtomicBool::new(false);

thread_local! {
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// Writes one warning per run and place.
macro_rules! warn_once {
    ($($arg:tt)*) => {{
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::warn!($($arg)*);
        }
    }};
}

/// In place of [`COMPILE`]: the title's compile, then ours. The caller gets the
/// title's answer.
unsafe extern "C" fn compile_hook(resolver: usize) -> u64 {
    // Acquire: pairs with the store the detour made before the hook was in.
    let original = ORIGINAL_COMPILE.load(Ordering::Acquire);
    // SAFETY: the copy of the title's function the detour kept, with the
    // argument the title gave.
    let answer = unsafe { std::mem::transmute::<usize, CompileFn>(original)(resolver) };
    if crate::full::check::on() {
        crate::full::core::guarded(|| look(resolver));
        return answer;
    }
    if !crate::full::on() || INSIDE.with(|c| c.replace(true)) {
        return answer;
    }
    // (A panic: the root is back by then, [`Swapped`].)
    // SAFETY: the resolver the title just compiled, on its thread.
    added(|| unsafe { inject(resolver) });
    INSIDE.with(|c| c.set(false));
    answer
}

/// A panic must not cross into the title; it ends the mode.
fn added(inject: impl FnOnce() + std::panic::UnwindSafe) {
    if std::panic::catch_unwind(inject).is_err() {
        crate::full::give_up("adding the keys to the title's mappings failed");
    }
}

/// What the title compiled its mappings from.
enum Compiled {
    /// Nothing yet: its data, its layout or a map of the data is not there.
    /// The title compiles again once they are.
    Early,
    /// Not the data of build 1.0.2.1.
    Other,
    /// The root, and a copy of it.
    From(usize, Box<FakeRoot>),
}

/// # Safety
/// None but that reads are guarded: any address will do.
fn compiled_from(resolver: usize) -> Compiled {
    // SAFETY: guarded reads of the resolver's fields and of its root.
    let (root, layout, copy) = unsafe {
        let root = memcheck::read::<usize>(resolver).unwrap_or(0);
        let mut copy = Box::new(FakeRoot([0; ROOT_SIZE]));
        let whole = root != 0 && memcheck::read_bytes(root, &mut copy.0);
        (
            root,
            memcheck::read::<u32>(resolver + RESOLVER_LAYOUT).unwrap_or(0),
            whole.then_some(copy),
        )
    };
    let Some(copy) = copy.filter(|_| layout != 0) else {
        return Compiled::Early;
    };
    let maps = [
        (root + ROOT_NAMED, 0xc),
        (root + ROOT_SOURCES, 0x18),
        (root + ROOT_SETS, 0x18),
    ]
    .map(|(at, entry)| Map::read(at, entry).map(|m| m.groups));
    if maps.contains(&None) {
        Compiled::Other
    } else if maps.contains(&Some(0)) {
        Compiled::Early
    } else {
        Compiled::From(root, copy)
    }
}

/// The resolvers with our keys. The title may have more than one, and an
/// empty one says nothing of the others.
static KEYED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Our keys are in `resolver`'s mappings, or are not.
fn keyed(resolver: usize, now: bool) {
    let any = {
        let mut keyed = KEYED.lock().unwrap_or_else(|e| e.into_inner());
        keyed.retain(|&r| r != resolver);
        if now {
            keyed.push(resolver);
        }
        !keyed.is_empty()
    };
    if !any {
        crate::full::keymap::note_out();
    }
    crate::full::keys_are_in(any);
}

/// The compile only looked at (`crate::full::check`).
fn look(resolver: usize) {
    use crate::full::check::{Saw, compiled, resolver_compiled};
    let from = compiled_from(resolver);
    resolver_compiled(resolver, matches!(from, Compiled::From(..)));
    match from {
        Compiled::Early => compiled(Saw::Early),
        Compiled::Other => compiled(Saw::Other),
        Compiled::From(root, _) => {
            compiled(Saw::Pads(&|action| title_params(resolver, root, action)));
        }
    }
}

/// `resolver[0]` points at our copy of the root until this drops.
struct Swapped {
    resolver: usize,
    root: usize,
}

impl Swapped {
    /// # Safety
    /// `resolver` is a live resolver no other thread uses now, and `ours` a
    /// root that outlives the value returned.
    unsafe fn new(resolver: usize, root: usize, ours: usize) -> Option<Self> {
        // SAFETY: the resolver's first field, which held `root`.
        unsafe { memcheck::write::<usize>(resolver, ours) }.then_some(Self { resolver, root })
    }
}

impl Drop for Swapped {
    fn drop(&mut self) {
        // SAFETY: the field written in `new`, given its own value back.
        if !unsafe { memcheck::write::<usize>(self.resolver, self.root) } {
            tracing::error!("key mappings: the title's control data could not be put back");
        }
    }
}

/// The keys' plan, from the title's own mappings of each action (their
/// sequences and a stick's flags), read before ours go in.
fn key_plan(resolver: usize, root: usize) -> crate::full::keymap::Plan {
    let mut ours: HashSet<u32> = (0..SOURCES.len()).map(source_key).collect();
    ours.extend(KEY_SOURCES.lock().unwrap_or_else(|e| e.into_inner()).keys());
    let sequences = |action: u32| {
        let pairs = action_pairs(resolver, action).into_iter();
        let mut out: Vec<u32> = pairs
            .filter(|(_, source)| !ours.contains(source))
            .map(|(seq, _)| seq)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    let stick = |action: u32, axis: u32| axis_flags(&title_params(resolver, root, action), axis);
    // The reel goes on the mouse only where it is on the right stick; a
    // mirrored layout keeps the ordinary keys.
    let reel = !REEL_FALLBACK_ONLY.load(Ordering::Relaxed)
        && [
            (crate::full::fishing_mouse::X, PAD_RX),
            (crate::full::fishing_mouse::Y, PAD_RY),
        ]
        .iter()
        .all(|&(action, axis)| {
            stick_flags(&title_params(resolver, root, action), &[axis]).is_some()
        });
    let mut plan = crate::full::keymap::plan_with_reel(&sequences, &stick, reel);
    let mut known = KEY_SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    let gone = slots_gone(&known, &plan.slots);
    known.extend(plan.slots.iter().map(|s| (s.source, s.named)));
    plan.slots.extend(gone);
    plan
}

/// The slots of earlier plans that `now` lacks, on no key.
fn slots_gone(
    known: &HashMap<u32, u32>,
    now: &[crate::full::keymap::Slot],
) -> Vec<crate::full::keymap::Slot> {
    let there: HashSet<u32> = now.iter().map(|s| s.source).collect();
    let mut gone: Vec<_> = known
        .iter()
        .filter(|(source, _)| !there.contains(source))
        .map(|(&source, &named)| crate::full::keymap::Slot {
            named,
            source,
            param: NO_KEY,
            flags: 0,
        })
        .collect();
    gone.sort_unstable_by_key(|s| s.source);
    gone
}

/// The mouse sources' items, the axes with the flags of the title's sticks.
fn mouse_items(resolver: usize, root: usize) -> [SourceItem; SOURCES.len()] {
    let mut items = std::array::from_fn(|i| SourceItem {
        named: named_key(i),
        named2: 0,
        flags: 0,
        pad: [0; 3],
    });
    for (action, source, wanted) in LOOK_MAPPINGS
        .iter()
        .chain(&RADIAL_MAPPINGS)
        .chain(&FLIGHT_FLAGS_FROM)
    {
        let found = title_params(resolver, root, action_hash(action));
        items[*source].flags = stick_flags(&found, wanted).unwrap_or(FLAGS_WHOLE_AXIS);
    }
    items
}

/// Adds our sets and sources to `resolver` through the title's functions.
///
/// # Safety
/// `resolver` is the resolver the title just compiled, on its thread, and the
/// module's bytes were compared ([`PART`]).
unsafe fn inject(resolver: usize) {
    // Acquire: pairs with the store in `placed`.
    let base = BASE.load(Ordering::Acquire);
    if base == 0 || resolver == 0 {
        return;
    }
    let (root, mut copy) = match compiled_from(resolver) {
        Compiled::From(root, copy) => (root, copy),
        Compiled::Early => return keyed(resolver, false),
        Compiled::Other => {
            crate::full::give_up("the title's control data is not as in build 1.0.2.1");
            return;
        }
    };

    let pads = |action| title_params(resolver, root, action);
    crate::full::keymap::fit(&pads);
    let plan = key_plan(resolver, root);
    let wheel = wheel_axes(
        crate::full::inputrules::data(),
        &crate::full::keymap::is_listed,
        &pads,
    );
    let wheel = wheel.into_iter().map(|(a, i)| (a, SEQ_DIRECT, i));
    let mouse: Vec<(u32, u32, usize)> = mouse_mappings().iter().copied().chain(wheel).collect();
    let mut used: Vec<usize> = mouse.iter().map(|m| m.2).collect();
    used.sort_unstable();
    used.dedup();
    if used
        .iter()
        .map(|&i| source_key(i))
        .chain(plan.slots.iter().map(|s| s.source))
        .any(|key| compiled(resolver, key))
    {
        crate::full::give_up("the title already has a source with a key of ours");
        return;
    }

    let items = mouse_items(resolver, root);
    let key_items: Vec<SourceItem> = plan
        .slots
        .iter()
        .map(|s| SourceItem {
            named: s.named,
            named2: 0,
            flags: s.flags,
            pad: [0; 3],
        })
        .collect();
    let mouse_set: Vec<Mapping> = mouse
        .iter()
        .map(|&(action, sequence, i)| Mapping {
            action,
            sequence,
            source: source_key(i),
        })
        .collect();
    let key_set: Vec<Mapping> = plan
        .mappings
        .iter()
        .map(|&(action, sequence, source, _)| Mapping {
            action,
            sequence,
            source,
        })
        .collect();
    let names = SOURCES
        .iter()
        .enumerate()
        .map(|(i, s)| [named_key(i), s.param, s.param2]);
    let names: Vec<[u32; 3]> = names
        .chain(
            plan.slots
                .iter()
                .map(|s| [s.named, s.param, INVALID_SOURCE]),
        )
        .collect();
    let named = named_map(&names);
    let sets = set_map(&[(MOUSE_SET, &mouse_set), (KEY_SET, &key_set)]);
    let count = named
        .iter()
        .flat_map(|g| g.control)
        .filter(|&c| c != EMPTY)
        .count() as u32;
    copy.set_map(
        ROOT_NAMED,
        MapHeader {
            groups: named.len() as u32,
            count,
            data: named.as_ptr() as usize,
        },
    );
    copy.set_map(
        ROOT_SETS,
        MapHeader {
            groups: 1,
            count: 2,
            data: &raw const *sets as usize,
        },
    );

    // SAFETY: addresses of title functions whose bytes were compared, with
    // the signatures the title calls them with.
    let (activate, build, notify) = unsafe {
        (
            std::mem::transmute::<usize, ActivateSetFn>(base + ACTIVATE_SET),
            std::mem::transmute::<usize, BuildSourceFn>(base + BUILD_SOURCE),
            std::mem::transmute::<usize, NotifyFn>(base + NOTIFY),
        )
    };
    // SAFETY: the title just wrote to this resolver on this thread, and
    // `copy` lives to the end of this function.
    let Some(swapped) = (unsafe { Swapped::new(resolver, root, &raw const *copy as usize) }) else {
        crate::full::give_up("the title's list of mappings could not be written");
        return;
    };
    // SAFETY: the title's functions on its own resolver and thread. They read
    // our root, maps and items, all alive here, and copy what they keep. No
    // lock of ours is held.
    unsafe {
        activate(resolver, MOUSE_SET);
        for &i in &used {
            build(resolver, 1, &items[i], source_key(i), 0);
        }
        // None before the title loaded its contexts.
        if !key_set.is_empty() {
            activate(resolver, KEY_SET);
        }
        for (item, slot) in key_items.iter().zip(&plan.slots) {
            build(resolver, 1, item, slot.source, 0);
        }
    }
    drop(swapped);
    check(resolver, &mouse_set, &plan);
    {
        let mut list = RESOLVERS.lock().unwrap_or_else(|e| e.into_inner());
        if !list.contains(&resolver) {
            list.push(resolver);
        }
    }
    // SAFETY: the title's function, on its resolver with its own root back.
    unsafe { notify(resolver) };
}

/// Reads back what the title made of our mappings, and tells the key table.
fn check(resolver: usize, mouse: &[Mapping], plan: &crate::full::keymap::Plan) {
    let there = |action, sequence, source| {
        action_pairs(resolver, action).contains(&(sequence, source)) && compiled(resolver, source)
    };
    let missing = mouse
        .iter()
        .filter(|m| !there(m.action, m.sequence, m.source))
        .count();
    let mut keys_missing = 0usize;
    let mut reel_wrong =
        plan.reel_aliases.is_some() && !crate::full::keymap::reel_aliases_exclusive(plan);
    for &(action, sequence, source, _) in &plan.mappings {
        let in_place = there(action, sequence, source);
        keys_missing += usize::from(!in_place);
        if plan.reel_aliases.is_some()
            && crate::full::fishing_mouse::pad_for(action).is_some()
            && let Some(slot) = plan.slots.iter().find(|s| s.source == source)
        {
            let item = compiled_single_source(resolver, source);
            reel_wrong |= !in_place || !reel_slot_matches(item, slot.param, slot.flags);
        }
    }
    if missing + keys_missing != 0 {
        warn_once!(
            mouse = missing,
            keys = keys_missing,
            of = mouse.len() + plan.mappings.len(),
            "key mappings: the title did not take all of ours; those keys do nothing (said once)"
        );
    }
    if keys_missing < plan.mappings.len() {
        crate::full::keymap::note_injected();
        if crate::full::keymap::note_in_mapper(plan) {
            crate::full::core::ui::keys_changed();
        }
    }
    keyed(resolver, keys_missing < plan.mappings.len());
    crate::full::fishing_mouse::set_layout(plan.reel_aliases, !reel_wrong);
    if reel_wrong && !REEL_FALLBACK_ONLY.swap(true, Ordering::Relaxed) {
        // The next compile gives the reel its ordinary keys.
        crate::full::keymap::queue_stock_recompile();
        tracing::warn!("fishing: the reel cannot go on the mouse; it keeps its keys");
    }
    static SAID: AtomicBool = AtomicBool::new(false);
    if !plan.mappings.is_empty() && !SAID.swap(true, Ordering::Relaxed) {
        tracing::info!(
            mouse = mouse.len(),
            keys = plan.mappings.len(),
            "key mappings: added to the title's control data"
        );
    }
}

// ---------------------------------------------------------------------------
// The mapper: compiling again, and the reel's values.
// ---------------------------------------------------------------------------

/// `crate::full::keymap::apply` was asked and not done yet.
fn recompile_pending() -> bool {
    BASE.load(Ordering::Acquire) != 0 && crate::full::keymap::recompile_asked()
}

/// The new keys compiled, at the start of the mapper's update with its lock
/// held. A compile frees the arrays the title's action bindings point into
/// and only asks for new bindings, which the first step of the update makes:
/// compiled anywhere later in the update, the rest of it would read freed
/// memory. False: not now, the mapper is busy or nothing was asked.
fn recompile_at_update_start() -> bool {
    let base = BASE.load(Ordering::Acquire);
    if !recompile_pending() {
        return false;
    }
    // SAFETY: a guarded read of the mapper's field inside the image.
    if unsafe { memcheck::read::<u32>(base + MAPPER_BUSY) } != Some(0)
        || !crate::full::keymap::take_recompile()
    {
        return false;
    }
    let list = {
        let mut list = RESOLVERS.lock().unwrap_or_else(|e| e.into_inner());
        // A resolver the title gave up no longer has a source of ours.
        list.retain(|&resolver| compiled(resolver, source_key(S_X)));
        list.clone()
    };
    for &resolver in &list {
        // SAFETY: the title's compile (detoured, bytes compared), on a
        // resolver that still holds our sources, under the mapper's lock as
        // the title's own callers hold it. No lock of ours is held.
        unsafe { std::mem::transmute::<usize, CompileFn>(base + COMPILE)(resolver) };
    }
    if list.is_empty() {
        warn_once!(
            "key mappings: no control data to put the new keys into; they come with the title's next compile (said once)"
        );
    }
    !list.is_empty()
}

/// After the update that followed: the bindings must have been made again.
fn after_update_rebuild() {
    // SAFETY: a guarded read of the mapper's flag inside the image.
    if unsafe { memcheck::read::<u8>(BASE.load(Ordering::Acquire) + MAPPER_REBUILD) } != Some(0) {
        warn_once!(
            "key mappings: the title did not rebuild its action bindings after new keys (said once)"
        );
    }
}

/// The reel's five actions as the last update left them. `None` for one that
/// could not be read, which is not the same as "no input".
fn reel_readback() -> Option<[crate::full::core::ui::ReelAction; 5]> {
    use crate::full::fishing_mouse::{DOWN, LEFT_X, LEFT_Y, X, Y};
    const HASH: usize = 0x128;
    const STATE: usize = 0xd0;
    const FLAGS: usize = 0x158;
    const HASHES: [u32; 5] = [X, Y, DOWN, LEFT_X, LEFT_Y];
    /// Where the five records are, for one array of records.
    #[derive(Default)]
    struct Found {
        rows: usize,
        count: usize,
        at: [Option<usize>; 5],
    }
    static FOUND: Mutex<Found> = Mutex::new(Found {
        rows: 0,
        count: 0,
        at: [None; 5],
    });
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return None;
    }
    crate::full::input_state::with_mapper_lock(|| {
        // SAFETY: guarded reads: fields of the mapper inside the image, then
        // records within the count it gives; the lock keeps the array.
        unsafe {
            let rows = memcheck::read::<usize>(base + RECORDS)?;
            let count = usize::try_from(memcheck::read::<u32>(base + RECORDS_COUNT)?).ok()?;
            if rows == 0 || !(2..=0x4000).contains(&count) {
                return None;
            }
            let at = {
                let mut found = FOUND.lock().unwrap_or_else(|e| e.into_inner());
                if (found.rows, found.count) != (rows, count) {
                    let mut at = [None; 5];
                    for i in 1..count {
                        let hash = memcheck::read::<u32>(rows + i * RECORD_SIZE + HASH)?;
                        if let Some(j) = HASHES.iter().position(|&h| h == hash) {
                            at[j] = Some(rows + i * RECORD_SIZE);
                        }
                    }
                    *found = Found { rows, count, at };
                }
                found.at
            };
            Some(std::array::from_fn(|i| {
                let at = at[i]?;
                if memcheck::read::<u32>(at + HASH)? != HASHES[i] {
                    return None;
                }
                let live = memcheck::read::<u8>(at + FLAGS)? & 2 != 0;
                if memcheck::read::<u32>(at + STATE + 4)? == 0 {
                    return Some((live, None));
                }
                // The newest state: `{parameter << 8 | device, value}`.
                let [input, value] =
                    memcheck::read::<[u32; 2]>(memcheck::read::<usize>(at + STATE + 8)?)?;
                let value = f32::from_bits(value);
                value
                    .is_finite()
                    .then_some((live, Some((input >> 8, value))))
            }))
        }
    })
    .flatten()
}

// ---------------------------------------------------------------------------
// The part.
// ---------------------------------------------------------------------------

/// The mappings of the mouse and the keys.
pub(crate) const PART: Part = Part {
    name: "key mappings",
    plan,
    placed,
};

pub(crate) fn plan(image: &Image, set: &mut HookSet) -> Result<(), String> {
    crate::full::lists::load()?;
    if MAPPER_REBUILD >= image.size {
        return Err("the image is too small".to_owned());
    }
    let expected: [(&'static str, usize, Hashed); 7] = [
        ("the compile of the control data", COMPILE, COMPILE_CODE),
        (
            "its call for a source",
            COMPILE_BUILD_CALL,
            COMPILE_BUILD_CALL_BYTES,
        ),
        (
            "its jump to the listeners",
            COMPILE_TAIL,
            COMPILE_TAIL_BYTES,
        ),
        (
            "the activation of a mapping set",
            ACTIVATE_SET,
            ACTIVATE_SET_CODE,
        ),
        ("the compile of a source", BUILD_SOURCE, BUILD_SOURCE_CODE),
        ("the word to the listeners", NOTIFY, NOTIFY_CODE),
        ("the mapper", MAPPER_REF, MAPPER_REF_CODE),
    ];
    for (what, at, bytes) in expected {
        set.expect(what, at, bytes);
    }
    for (at, bytes) in NAMED_CHAIN {
        set.expect("the lookup of a named source", at, bytes);
    }
    set.detour(
        "the compile of the control data",
        COMPILE,
        COMPILE_PROLOGUE,
        &[],
        compile_hook as *const () as usize,
        &ORIGINAL_COMPILE,
    );
    Ok(())
}

fn placed(image: &Image) {
    let _ = crate::full::core::ui::MAPPINGS.set(crate::full::core::ui::Mappings {
        recompile_pending,
        recompile_at_update_start,
        after_update_rebuild,
        reel_readback,
    });
    // Release: pairs with the loads in the hook and the functions above.
    BASE.store(image.base, Ordering::Release);
}

// (It runs code of the title's with x86-64 assembly around it: not in the native ARM64 build's tests.)
#[cfg(all(test, target_arch = "x86_64"))]
mod title_test;

#[cfg(test)]
mod tests {
    use super::*;

    /// The title's caller gets what its compile answers.
    #[test]
    fn the_caller_gets_the_titles_answer() {
        const ANSWER: u64 = 0xA5A5_0004_0000_0000;
        unsafe extern "C" fn title(resolver: usize) -> u64 {
            ANSWER + resolver as u64
        }
        let _lock = crate::full::testtitle::test_lock();
        let was = ORIGINAL_COMPILE.swap(title as *const () as usize, Ordering::AcqRel);
        // SAFETY: the original is the above; the mode is off, so nothing looks at the resolver.
        let answer = unsafe { compile_hook(7) };
        ORIGINAL_COMPILE.store(was, Ordering::Release);
        assert_eq!(answer, ANSWER + 7);
    }

    /// A resolver without a layout, or whose data has an empty map, is one the
    /// title compiles again: the mode waits. A map that is none ends it, and so
    /// does a panic.
    #[test]
    fn data_not_there_yet_is_waited_for_and_other_data_ends_the_mode() {
        let _lock = crate::full::testtitle::test_lock();
        BASE.store(1, Ordering::Release);
        let compile = |groups: [u32; 3], layout: u64| {
            let mut root = Box::new([0u64; ROOT_SIZE / 8]);
            for (at, groups) in [ROOT_NAMED, ROOT_SOURCES, ROOT_SETS]
                .into_iter()
                .zip(groups)
            {
                root[at / 8] = u64::from(groups);
                root[at / 8 + 1] = 0x1000;
            }
            let mut resolver = Box::new([0u64; 0x20]);
            resolver[0] = root.as_ptr() as u64;
            resolver[RESOLVER_LAYOUT / 8] = layout;
            // SAFETY: refused before anything of the title's is called.
            unsafe { inject(resolver.as_ptr() as usize) };
        };
        let on = crate::full::on_in_this_test();
        for (groups, layout) in [([1; 3], 0), ([0, 1, 1], 1), ([1, 0, 1], 1), ([1, 1, 0], 1)] {
            crate::full::keys_are_in(true);
            compile(groups, layout);
            assert!(crate::full::on() && !crate::full::plays(), "{groups:?}");
        }
        drop(on);
        for groups in [[3, 1, 1], [1, 3, 1], [1, 1, 3], [0, 1, 3]] {
            let why = crate::full::ended_by(|| compile(groups, 1));
            assert_eq!(why, "the title's control data is not as in build 1.0.2.1");
        }
        BASE.store(0, Ordering::Release);
        let why = crate::full::ended_by(|| added(|| panic!("on purpose")));
        assert_eq!(why, "adding the keys to the title's mappings failed");
    }

    /// The title has more than one resolver: an empty one takes nothing from
    /// the one that has the keys.
    #[test]
    fn the_keys_of_one_resolver_are_not_the_others() {
        let _lock = crate::full::testtitle::test_lock();
        let _on = crate::full::on_in_this_test();
        for (resolver, now, plays) in [
            (1, true, true),
            (2, false, true),
            (2, true, true),
            (1, false, true),
            (2, false, false),
        ] {
            keyed(resolver, now);
            assert_eq!(crate::full::plays(), plays, "{resolver} {now}");
        }
    }

    /// A map of the title with the entries `(key, count, items)`, and its
    /// header; for entries of 0x18 bytes in one group.
    fn one_group(entries: &[(u32, u32, usize)]) -> (Box<[u64; 0x190 / 8]>, MapHeader) {
        let mut group = Box::new([0x8080_8080_8080_8080u64; 0x190 / 8]);
        group[2..].fill(0);
        // SAFETY: the group's own memory as bytes.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(group.as_mut_ptr().cast::<u8>(), 0x190) };
        for (i, &(key, count, items)) in entries.iter().enumerate() {
            bytes[i] = (key & 0x7f) as u8;
            let at = 0x10 + i * 0x18;
            bytes[at..at + 4].copy_from_slice(&key.to_le_bytes());
            bytes[at + 0xc..at + 0x10].copy_from_slice(&count.to_le_bytes());
            bytes[at + 0x10..at + 0x18].copy_from_slice(&items.to_le_bytes());
        }
        let data = group.as_ptr() as usize;
        (
            group,
            MapHeader {
                groups: 1,
                count: entries.len() as u32,
                data,
            },
        )
    }

    #[test]
    fn a_named_map_is_found_by_the_titles_search() {
        // 900 keys, more than one round of the groups, and one key twice.
        let mut entries: Vec<[u32; 3]> = (0..900u32)
            .map(|i| [joaat(&format!("k{i}")), i, INVALID_SOURCE])
            .collect();
        entries.push([entries[5][0], 77, 0]);
        let map = named_map(&entries);
        assert!(map.len().is_power_of_two() && map.len() * 8 >= 900);
        let header = MapHeader {
            groups: map.len() as u32,
            count: 900,
            data: map.as_ptr() as usize,
        };
        let read = Map::read(&raw const header as usize, 0xc).expect("a map");
        for e in &entries[..900] {
            let at = read.find(e[0]).expect("every key is found");
            // SAFETY: inside `map`, alive here.
            assert_eq!(unsafe { ((at + 4) as *const u32).read() }, e[1]);
        }
        assert_eq!(read.find(joaat("not there")), None);
        drop(map);
    }

    #[test]
    fn a_header_that_is_no_map_has_no_entries() {
        for (groups, data) in [(3, 0x10_0000), (0x20_0000, 0x10_0000), (1, 0)] {
            let header = MapHeader {
                groups,
                count: 0,
                data,
            };
            assert!(
                Map::read(&raw const header as usize, 0x18).is_none(),
                "{groups} {data:#x}"
            );
        }
        // A map whose memory is not there.
        let header = MapHeader {
            groups: 1,
            count: 1,
            data: 0x1_0000,
        };
        let map = Map::read(&raw const header as usize, 0x18).expect("a header");
        assert_eq!(map.find(1), None);
        let none = MapHeader {
            groups: 0,
            count: 0,
            data: 0,
        };
        assert_eq!(
            Map::read(&raw const none as usize, 0x18).and_then(|m| m.find(1)),
            None
        );
    }

    #[test]
    fn our_sets_are_in_the_titles_layout() {
        let mouse = [Mapping {
            action: 1,
            sequence: 2,
            source: 3,
        }; 2];
        let keys = [Mapping {
            action: 4,
            sequence: 5,
            source: 6,
        }];
        let group = set_map(&[(MOUSE_SET, &mouse), (KEY_SET, &keys)]);
        let header = MapHeader {
            groups: 1,
            count: 2,
            data: &raw const *group as usize,
        };
        let map = Map::read(&raw const header as usize, 0x18).expect("a map");
        assert_eq!(map.array(MOUSE_SET), Some((2, mouse.as_ptr() as usize)));
        assert_eq!(map.array(KEY_SET), Some((1, keys.as_ptr() as usize)));
        drop(group);
    }

    #[test]
    fn the_flags_come_from_the_titles_own_stick_mapping() {
        // The action has one source of two items: a button and the right
        // stick, whole and inverted.
        let (action, source, button, stick) =
            (0x51u32, 0x1234_5678u32, 0x0b0b_0b0bu32, 0x0c0c_0c01u32);
        let named = named_map(&[
            [button, 0x3000, INVALID_SOURCE],
            [stick, PAD_RX, INVALID_SOURCE],
        ]);
        let items = [
            SourceItem {
                named: button,
                named2: 0,
                flags: 0,
                pad: [0; 3],
            },
            SourceItem {
                named: stick,
                named2: 0,
                flags: 3,
                pad: [0; 3],
            },
        ];
        let (sources, sources_header) = one_group(&[(source, 2, items.as_ptr() as usize)]);
        let mut root = Box::new(FakeRoot([0; ROOT_SIZE]));
        root.set_map(
            ROOT_NAMED,
            MapHeader {
                groups: named.len() as u32,
                count: 2,
                data: named.as_ptr() as usize,
            },
        );
        root.set_map(ROOT_SOURCES, sources_header);
        // The resolver's map of actions has entries of 0x20 bytes.
        let pairs = [[SEQ_DIRECT, source]];
        let mut actions = Box::new([0u64; 0x210 / 8]);
        actions[..2].fill(0x8080_8080_8080_8080);
        // SAFETY: the group's own memory.
        unsafe {
            let at = actions.as_mut_ptr().cast::<u8>();
            at.write(0x51);
            at.add(0x10).cast::<u32>().write(action);
            at.add(0x1c).cast::<u32>().write(1);
            at.add(0x20).cast::<usize>().write(pairs.as_ptr() as usize);
        }
        let mut resolver = [0u64; 10];
        resolver[RESOLVER_ACTIONS / 8] = 1;
        resolver[RESOLVER_ACTIONS / 8 + 1] = actions.as_ptr() as u64;
        let (resolver_at, root_at) = (resolver.as_ptr() as usize, &raw const *root as usize);
        assert_eq!(action_pairs(resolver_at, action), [(SEQ_DIRECT, source)]);
        let found = title_params(resolver_at, root_at, action);
        assert_eq!(found, [(0x3000, 0), (PAD_RX, 3)]);
        assert_eq!(stick_flags(&found, &[PAD_RX, PAD_LX]), Some(3));
        assert_eq!(stick_flags(&found, &[PAD_RY]), None);
        assert_eq!(axis_flags(&found, PAD_LX), Some(3), "a mirrored layout");
        assert_eq!(axis_flags(&found, PAD_RY), None);
        drop((sources, actions, root, named));
    }

    #[test]
    fn the_root_goes_back_whatever_happens() {
        let mut resolver = Box::new([0x1111usize; 2]);
        let at = resolver.as_mut_ptr() as usize;
        let caught = std::panic::catch_unwind(|| {
            // SAFETY: our own box.
            let swapped = unsafe { Swapped::new(at, 0x1111, 0x2222) };
            // SAFETY: as above.
            assert_eq!(unsafe { (at as *const usize).read_volatile() }, 0x2222);
            assert!(swapped.is_none(), "leave with the root swapped");
        });
        assert!(caught.is_err());
        // SAFETY: as above.
        assert_eq!(unsafe { (at as *const usize).read_volatile() }, 0x1111);
        drop(resolver);
    }

    #[test]
    fn a_compiled_source_of_one_item_is_read_and_others_are_not() {
        let (key, param) = (0x51u32, 0xefu32);
        let mut binding = Box::new([0u64; 4]);
        let items = binding.as_ptr() as usize + 0x10;
        *binding = [
            0x1_0000_0001,
            items as u64,
            (u64::from(INVALID_SOURCE) << 32) | u64::from(param),
            0,
        ];
        let read = |binding: &[u64; 4], count| {
            let (group, header) = one_group(&[(key, count, binding.as_ptr() as usize)]);
            let mut resolver = [0u64; 5];
            resolver[RESOLVER_COMPILED / 8] = 1;
            resolver[RESOLVER_COMPILED / 8 + 1] = header.data as u64;
            let at = resolver.as_ptr() as usize;
            let out = (
                compiled_single_source(at, key),
                compiled_single_source(at, key + 1),
                compiled(at, key),
            );
            drop(group);
            out
        };
        assert_eq!(
            read(&binding, 1),
            (Some((param, INVALID_SOURCE, 0)), None, true)
        );
        assert_eq!(read(&binding, 2).0, None);
        binding[0] = 0x2_0000_0001;
        assert_eq!(read(&binding, 1).0, None);
        binding[0] = 0x1_0000_0001;
        binding[1] = 0;
        assert_eq!(read(&binding, 1).0, None);
    }

    #[test]
    fn a_reel_key_must_turn_the_way_asked_for() {
        for (a, b) in [(0, 0), (2, 0), (0, 2), (2, 2), (3, 3)] {
            assert!(reel_slot_matches(Some((0xef, INVALID_SOURCE, a)), 0xef, b));
        }
        for wrong in [
            None,
            Some((0xe4, INVALID_SOURCE, 3)),
            Some((0xef, 12, 3)),
            Some((0xef, INVALID_SOURCE, 0)),
            Some((0xef, INVALID_SOURCE, 1)),
        ] {
            assert!(!reel_slot_matches(wrong, 0xef, 3));
        }
    }

    /// A slot the keys no longer have is made again, on a key nobody has.
    #[test]
    fn a_slot_that_is_gone_goes_on_no_key() {
        let slot = |source, param| crate::full::keymap::Slot {
            named: source + 100,
            source,
            param,
            flags: 3,
        };
        let known = HashMap::from([(1, 101), (2, 102), (3, 103)]);
        let gone: Vec<_> = slots_gone(&known, &[slot(2, 0x45)])
            .iter()
            .map(|s| (s.source, s.named, s.param, s.flags))
            .collect();
        assert_eq!(gone, [(1, 101, NO_KEY, 0), (3, 103, NO_KEY, 0)]);
        assert!(slots_gone(&known, &[slot(1, 1), slot(2, 1), slot(3, 1)]).is_empty());
        assert!(!crate::full::keymap::ALIAS_CODES.contains(&NO_KEY));
    }

    /// Only what has no name, is on the right stick and belongs to a wheel.
    #[test]
    fn a_wheels_actions_without_a_name_get_the_mouse() {
        use crate::full::titledata::Context;
        let wheel = joaat("INPUT_OPEN_WHEEL_MENU");
        let of = |hash, group, actions: &[u32]| Context {
            hash,
            group,
            actions: actions.to_vec(),
            ..Context::default()
        };
        let data = crate::full::inputrules::of_title(&[
            of(1, 0, &[wheel, 10, 11, 12, 13]),
            of(2, joaat("MAIN"), &[wheel, 14]),
            of(3, 0, &[15]),
        ]);
        let pads = |a: u32| match a {
            10 | 13 | 14 | 15 => vec![(PAD_RX, 2)],
            11 => vec![(PAD_RY, 2)],
            _ => vec![(0x3000, 0)],
        };
        let listed = |a: u32| a == wheel || a == 13;
        assert_eq!(
            wheel_axes(&data, &listed, &pads),
            [(10, S_RADIAL_X), (11, S_RADIAL_Y)]
        );
    }

    #[test]
    fn the_camera_has_one_mouse_source() {
        crate::full::sample::needs_sample!();
        let actions: Vec<&str> = minigame_axes().iter().map(|a| a.0).collect();
        assert!(
            !actions.contains(&"INPUT_LOOK_LR") && !actions.contains(&"INPUT_LOOK_UD"),
            "{actions:?}"
        );
        assert!(
            actions.contains(&"INPUT_LOCKPICK_SINGLE_STICK_LR"),
            "{actions:?}"
        );
        assert!(
            actions.contains(&"INPUT_SCRIPT_RIGHT_AXIS_X"),
            "{actions:?}"
        );
    }
}
