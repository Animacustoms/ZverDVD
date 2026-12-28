//! What the title shows, read from its own state: whom the mouse is for.
//!
//! Nothing is hooked or written. The flags, the interface's component table
//! and the table of controls are read as Florida v0.10.2 reads them
//! (`camera_look.rs`, GPL-3.0-or-later; the controls after vodka), each
//! through [`super::memory`]. The poll thread reads ([`look_again`]).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;

use super::layout::{Layout, Layouts};
use super::memory::{follow, read, read_bytes};
use super::seat::{self, Seat};

/// The title's clock, in ms.
const TITLE_MS: usize = 0x0abb_ef40;
/// Bytes that are not 0 while the start screens, a pause of the player's, of
/// a menu's or of the system's is on.
const FRONT_END: usize = 0x0984_8c01;
const PAUSES: [usize; 3] = [0x0abb_e2e0, 0x0abb_e2e1, 0x0744_6278];
/// The player's character; 0 until the world is there.
pub(super) const PLAYER: usize = 0x0ab5_6e38;
/// The interface's manager: at +0x20 its components as (hash, pointer) by
/// hash, at +0x28 how many. One of them is shown by the words the usual
/// "shown" function (of the vtable's +0x28) reads.
const INTERFACE: usize = 0x0999_abd8;
const USUAL_SHOWN: usize = 0x04df_8430;
/// The controls (count, then at +4 the table) and the sources they read (a
/// hash table of groups of 16: count, at +8 the groups).
pub(super) const CONTROLS: usize = 0x0ab7_7bd4;
pub(super) const SOURCES: usize = 0x0ab7_7e80;
/// Past the last of the addresses above.
pub(super) const LAST_RVA: usize = 0x0abc_0000;

/// Components of the interface, by the hash of their names.
const QUICK_SELECT: u32 = 0x2c79_0e9c;
const PAUSE_MENU: u32 = 0x01c4_6ad2;
const SHOP_MENU: u32 = 0x4ce0_2008;

/// A control's size and fields: the hash of its name, its flags.
pub(super) const CONTROL: u64 = 0x160;
pub(super) const CONTROL_HASH: u64 = 0x128;
pub(super) const CONTROL_FLAGS: u64 = 0x158;
pub(super) const CONTROL_ENABLED: u8 = 2;
/// A group's size, a source's, and the right stick's two axes as sources.
pub(super) const GROUP: u64 = 0x790;
pub(super) const SOURCE: u64 = 0x78;
const RIGHT_STICK: [u32; 2] = [0x3012, 0x3013];

/// The triggers and the left stick as sources.
const LEFT_TRIGGER: u32 = 0x3009;
const RIGHT_TRIGGER: u32 = 0x300c;
const LEFT_STICK: [u32; 2] = [0x3010, 0x3011];

/// The title's hash of a name (Jenkins, one at a time, in lower case).
pub(super) const fn joaat(name: &str) -> u32 {
    let name = name.as_bytes();
    let (mut h, mut i) = (0u32, 0);
    while i < name.len() {
        h = h.wrapping_add(name[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// The radio's list of stations takes the right stick too, and is no
/// mini-game.
const RADIO: u32 = 0x69cf_4b1f;
/// The looks of play, on foot and in a vehicle.
const LOOKS: [u32; 8] = [
    joaat("INPUT_LOOK_LR"),
    joaat("INPUT_LOOK_UD"),
    joaat("INPUT_LOOK_UP_ONLY"),
    joaat("INPUT_LOOK_DOWN_ONLY"),
    joaat("INPUT_LOOK_LEFT_ONLY"),
    joaat("INPUT_LOOK_RIGHT_ONLY"),
    joaat("INPUT_VEH_LOOK_LR"),
    joaat("INPUT_VEH_LOOK_UD"),
];
/// Controls of the mini-games that read the right stick by its place: locks
/// and car doors, wires, a safe's dial, fishing, things turned by hand.
const GAMES: [u32; 58] = [
    joaat("INPUT_LOCKPICK_RIGHT_LR"),
    joaat("INPUT_LOCKPICK_RIGHT_UD"),
    joaat("INPUT_LOCKPICK_LR"),
    joaat("INPUT_LOCKPICK_UD"),
    joaat("INPUT_LOCKPICK_X"),
    joaat("INPUT_LOCKPICK_Y"),
    joaat("INPUT_LOCKPICK_AXIS_X"),
    joaat("INPUT_LOCKPICK_AXIS_Y"),
    joaat("INPUT_LOCKPICK_ROTATE_X"),
    joaat("INPUT_LOCKPICK_ROTATE_Y"),
    joaat("INPUT_LOCKPICK_SINGLE_STICK_LR"),
    joaat("INPUT_LOCKPICK_SINGLE_STICK_UD"),
    joaat("INPUT_SLIMJIM_LR"),
    joaat("INPUT_SLIMJIM_UD"),
    joaat("INPUT_SLIMJIM_RIGHT_LR"),
    joaat("INPUT_SLIMJIM_RIGHT_UD"),
    joaat("INPUT_SLIMJIM_X"),
    joaat("INPUT_SLIMJIM_Y"),
    joaat("INPUT_VEH_LOCKPICK_LR"),
    joaat("INPUT_VEH_LOCKPICK_UD"),
    joaat("INPUT_VEH_LOCKPICK_RIGHT_LR"),
    joaat("INPUT_VEH_LOCKPICK_RIGHT_UD"),
    joaat("INPUT_VEH_SLIMJIM_LR"),
    joaat("INPUT_VEH_SLIMJIM_UD"),
    joaat("INPUT_VEH_HOTWIRE_LR"),
    joaat("INPUT_VEH_HOTWIRE_UD"),
    joaat("INPUT_VEH_HOTWIRE_RIGHT_LR"),
    joaat("INPUT_VEH_HOTWIRE_RIGHT_UD"),
    joaat("INPUT_VEHICLE_LOCKPICK_LR"),
    joaat("INPUT_VEHICLE_LOCKPICK_UD"),
    joaat("INPUT_CARJACK_LR"),
    joaat("INPUT_CARJACK_UD"),
    joaat("INPUT_HIJACK_LR"),
    joaat("INPUT_HIJACK_UD"),
    joaat("INPUT_DOOR_LOCKPICK_LR"),
    joaat("INPUT_DOOR_LOCKPICK_UD"),
    joaat("INPUT_HOTWIRE_RIGHT_LR"),
    joaat("INPUT_HOTWIRE_RIGHT_UD"),
    joaat("INPUT_HOTWIRE_LR"),
    joaat("INPUT_HOTWIRE_UD"),
    joaat("INPUT_SAFE_CRACK_LR"),
    joaat("INPUT_SAFE_CRACK_UD"),
    joaat("INPUT_SAFE_DIAL_LR"),
    joaat("INPUT_SAFE_DIAL_UD"),
    joaat("INPUT_MINIGAME_FISHING_RIGHT_AXIS_X"),
    joaat("INPUT_MINIGAME_FISHING_RIGHT_AXIS_Y"),
    joaat("INPUT_MINIGAME_ROTATE_RIGHT_STICK_X"),
    joaat("INPUT_MINIGAME_ROTATE_RIGHT_STICK_Y"),
    joaat("INPUT_MINIGAME_RIGHT_AXIS_X"),
    joaat("INPUT_MINIGAME_RIGHT_AXIS_Y"),
    joaat("INPUT_MINIGAME_RIGHT_LR"),
    joaat("INPUT_MINIGAME_RIGHT_UD"),
    joaat("INPUT_MINIGAME_RIGHT_STICK_X"),
    joaat("INPUT_MINIGAME_RIGHT_STICK_Y"),
    joaat("INPUT_MINIGAME_STICK_LR"),
    joaat("INPUT_MINIGAME_STICK_UD"),
    // The slim jim at a van's door, whose names are not known.
    0x8ca2_e22a,
    0xbba2_a415,
];

/// A script's own reading of the triggers: a drill, a workout.
const SCRIPT_LEFT: u32 = joaat("INPUT_SCRIPT_LT");
const SCRIPT_RIGHT: u32 = joaat("INPUT_SCRIPT_RT");
/// Controls only the drill has beside them (names not known; found by
/// Strykus for vodka-macos).
const DRILL: [u32; 3] = [0x296a_fcea, 0xb291_5fe0, 0x597c_337f];

/// Who reads the triggers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Triggers {
    /// Play.
    #[default]
    Usual,
    /// A script reads both: pressed or not (a workout).
    Pair,
    /// A script reads how far both are pressed.
    Drill,
}

/// Who reads the right stick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stick {
    /// The look, or nobody.
    #[default]
    Look,
    /// A mini-game of [`GAMES`].
    Game,
    /// Something else while no look does: most likely a mini-game.
    Unknown,
    Radio,
}

/// What the title shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Screens {
    /// The world is there (once the player's character is).
    pub world: bool,
    /// The start screens, a pause, a shop.
    pub menu: bool,
    /// The wheel of weapons is open.
    pub wheel: bool,
    pub stick: Stick,
    pub triggers: Triggers,
    pub seat: Seat,
    /// Where the actions are on the pad.
    pub layout: Layout,
}

/// The image, once every hook is in; 0 without.
static BASE: AtomicUsize = AtomicUsize::new(0);

pub(super) fn found(base: usize) {
    BASE.store(base, Ordering::Release);
}

/// The image's base, once every hook is in.
pub(super) fn base() -> Option<usize> {
    Some(BASE.load(Ordering::Acquire)).filter(|&base| base != 0)
}

/// Microseconds, never 0.
pub(crate) fn now() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_micros() as u64 + 1
}

/// The title's own clock, in ms.
pub(super) fn title_ms() -> Option<u32> {
    // SAFETY: a word of the image's data.
    base().map(|base| unsafe { ((base + TITLE_MS) as *const u32).read_unaligned() })
}

/// The controls' places in the title's table, looked up again when it moves.
#[derive(Default)]
struct Known {
    table: (u64, usize),
    games: Vec<u16>,
    looks: Vec<u16>,
}

#[derive(Default)]
struct Reader {
    known: Known,
    /// The parts that take many reads, and when they were made.
    slow: Option<(u64, Stick, Triggers, Seat)>,
    /// The triggers were a drill's.
    drill: bool,
    layouts: Layouts,
    /// The layout, for whom (at the wheel or not) and when read.
    layout: Option<(u64, bool, Layout)>,
}

/// How long the stick's reader and the seat stay as read (µs).
const SLOW: u64 = 50_000;
/// And the layout, which takes every mapping of the pad's.
const SLOWER: u64 = 500_000;

/// What the title shows now.
pub(crate) fn look_again() -> Screens {
    static READER: Mutex<Reader> = Mutex::new(Reader {
        known: Known {
            table: (0, 0),
            games: Vec::new(),
            looks: Vec::new(),
        },
        slow: None,
        drill: false,
        layouts: Layouts::NEW,
        layout: None,
    });
    let Some(base) = base() else {
        return Screens::default();
    };
    let mut reader = READER.lock().unwrap_or_else(PoisonError::into_inner);
    // SAFETY: the image `install` checked.
    unsafe { reader.read(base, now()) }
}

impl Reader {
    /// # Safety
    /// `base` is the image of build 1.0.2.1 (or a test's stand-in).
    unsafe fn read(&mut self, base: usize, now: u64) -> Screens {
        // SAFETY: data of the image; what it points to is read with care.
        unsafe {
            let at = |rva: usize| (base + rva) as u64;
            let on = |rva: usize| read::<u8>(at(rva)).is_some_and(|b| b != 0);
            let world = read::<u64>(at(PLAYER)).is_some_and(|p| p != 0);
            if on(FRONT_END) || !world {
                // (Without a world and without the start screens: videos and
                // loading, which take no pointer.)
                (self.slow, self.drill, self.layout) = (None, false, None);
                return Screens {
                    world,
                    menu: on(FRONT_END),
                    ..Screens::default()
                };
            }
            let menu =
                PAUSES.into_iter().any(on) || shown(base, PAUSE_MENU) || shown(base, SHOP_MENU);
            if menu {
                // (The settings are changed in one.)
                (self.slow, self.layout) = (None, None);
                return Screens {
                    world,
                    menu,
                    ..Screens::default()
                };
            }
            let (stick, triggers, seat) = match self.slow {
                Some((then, stick, triggers, seat)) if now.saturating_sub(then) < SLOW => {
                    (stick, triggers, seat)
                }
                _ => {
                    let seat = seat::read_seat(base);
                    let (stick, triggers) = self.known.readers(base);
                    let triggers = self.triggers(triggers, seat);
                    self.slow = Some((now, stick, triggers, seat));
                    (stick, triggers, seat)
                }
            };
            let layout = self.layout(base, now, seat);
            Screens {
                world,
                menu,
                wheel: shown(base, QUICK_SELECT),
                stick,
                triggers,
                seat,
                layout,
            }
        }
    }

    /// The drill's own controls may go while it is squeezed: it stays one
    /// for as long as a script reads both triggers.
    fn triggers(&mut self, read: Triggers, seat: Seat) -> Triggers {
        let on_foot = seat == Seat::None;
        self.drill = on_foot && (read == Triggers::Drill || self.drill && read == Triggers::Pair);
        match read {
            _ if !on_foot => Triggers::Usual,
            Triggers::Pair if self.drill => Triggers::Drill,
            read => read,
        }
    }

    /// # Safety
    /// As [`Reader::read`].
    unsafe fn layout(&mut self, base: usize, now: u64, seat: Seat) -> Layout {
        let driving = match seat {
            Seat::None => false,
            Seat::Driver => true,
            Seat::Pilot | Seat::Passenger => return Layout::default(),
        };
        match self.layout {
            Some((then, whose, layout))
                if whose == driving && now.saturating_sub(then) < SLOWER =>
            {
                layout
            }
            _ => {
                // SAFETY: the caller's promise.
                let layout = unsafe {
                    match self.known.table(base) {
                        Some(controls) => self.layouts.read(base, controls, driving),
                        None => Layout::default(),
                    }
                };
                self.layout = Some((now, driving, layout));
                layout
            }
        }
    }
}

/// Whether the interface's component of name `hash` is ready and shown.
///
/// # Safety
/// As [`Reader::read`].
unsafe fn shown(base: usize, hash: u32) -> bool {
    // SAFETY: the caller's promise.
    let find = || unsafe {
        let manager = follow((base + INTERFACE) as u64)?;
        let entries = follow(manager + 0x20)?;
        let (mut low, mut high) = (0, u64::from(read::<u16>(manager + 0x28)?));
        while low < high {
            let middle = low + (high - low) / 2;
            let entry = entries + middle * 16;
            match read::<u32>(entry)?.cmp(&hash) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => {
                    let component = follow(entry + 8)?;
                    let table = follow(component)?;
                    // Another "shown" function reads other words.
                    let usual = read::<u64>(table + 0x28)? == (base + USUAL_SHOWN) as u64;
                    let ready =
                        read::<u8>(component + 0x3a)? == 2 && read::<u16>(component + 0x38)? == 0;
                    let how = read::<u32>(component + 0x34)?;
                    return Some(usual && ready && (how & 2 != 0 || how & 1 == 0));
                }
            }
        }
        None
    };
    find().unwrap_or(false)
}

impl Known {
    /// Who reads the right stick and the triggers; the look and play where
    /// that cannot be read.
    ///
    /// # Safety
    /// As [`Reader::read`].
    unsafe fn readers(&mut self, base: usize) -> (Stick, Triggers) {
        // SAFETY: the caller's promise.
        unsafe {
            let Some(controls) = self.table(base) else {
                *self = Known::default();
                return Default::default();
            };
            self.fed(base, controls).unwrap_or_default()
        }
    }

    /// The controls' table and count, with [`Known::games`] and
    /// [`Known::looks`] for it.
    unsafe fn table(&mut self, base: usize) -> Option<(u64, usize)> {
        // SAFETY: the caller's promise.
        unsafe {
            let count = read::<u32>((base + CONTROLS) as u64)? as usize;
            let table = follow((base + CONTROLS + 4) as u64)?;
            if !(1..=4096).contains(&count) {
                return None;
            }
            if self.table != (table, count) {
                let (mut games, mut looks) = (Vec::new(), Vec::new());
                for i in 0..count as u16 {
                    let hash = read::<u32>(table + u64::from(i) * CONTROL + CONTROL_HASH)?;
                    if GAMES.contains(&hash) {
                        games.push(i);
                    }
                    if LOOKS.contains(&hash) {
                        looks.push(i);
                    }
                }
                *self = Known {
                    table: (table, count),
                    games,
                    looks,
                };
            }
        }
        Some(self.table)
    }

    /// Goes through what the title has the right stick's axes, the triggers
    /// and the left stick feed.
    unsafe fn fed(&self, base: usize, controls: (u64, usize)) -> Option<(Stick, Triggers)> {
        let (mut game, mut look, mut radio, mut other) = (false, false, false, false);
        let (mut left, mut right, mut drill) = (false, false, false);
        // SAFETY: the caller's promise.
        unsafe {
            mappings(
                base,
                controls,
                |source| {
                    RIGHT_STICK.contains(&source)
                        || LEFT_STICK.contains(&source)
                        || [LEFT_TRIGGER, RIGHT_TRIGGER].contains(&source)
                },
                |source, _, control, hash| {
                    if !RIGHT_STICK.contains(&source) {
                        left |= source == LEFT_TRIGGER && hash == SCRIPT_LEFT;
                        right |= source == RIGHT_TRIGGER && hash == SCRIPT_RIGHT;
                        drill |= DRILL.contains(&hash);
                    } else if self.games.contains(&control) {
                        game = true;
                    } else if self.looks.contains(&control) {
                        look = true;
                    } else if hash == RADIO {
                        radio = true;
                    } else {
                        other = true;
                    }
                },
            )?;
        }
        let stick = match (game, look, radio, other) {
            (true, ..) => Stick::Game,
            // (With no look in the table its absence says nothing.)
            _ if self.looks.is_empty() => Stick::Look,
            (_, true, ..) | (_, _, false, false) => Stick::Look,
            (_, _, true, _) => Stick::Radio,
            (.., true) => Stick::Unknown,
        };
        let triggers = match (left && right, drill) {
            (false, _) => Triggers::Usual,
            (true, false) => Triggers::Pair,
            (true, true) => Triggers::Drill,
        };
        Some((stick, triggers))
    }
}

/// The control of an active mapping, and its name's hash (0 past the
/// table); `None` where the mapping or the control is switched off.
///
/// # Safety
/// As [`Reader::read`]; `controls` is the table and its count.
pub(super) unsafe fn live_control(
    mapping: u64,
    (table, count): (u64, usize),
) -> Option<(u16, u32)> {
    // SAFETY: the caller's promise.
    unsafe {
        if read::<u8>(mapping + 0x41)? != 1 {
            return None;
        }
        let control = read::<u16>(mapping + 0x18)?;
        if usize::from(control) >= count {
            return Some((control, 0));
        }
        let at = table + u64::from(control) * CONTROL;
        (read::<u8>(at + CONTROL_FLAGS)? & CONTROL_ENABLED != 0)
            .then_some((control, read::<u32>(at + CONTROL_HASH)?))
    }
}

/// Every mapping the title has switched on under a source that is `wanted`:
/// its source, itself, its control and the control's hash. `None` where the
/// table of sources cannot be read.
///
/// # Safety
/// As [`live_control`].
pub(super) unsafe fn mappings(
    base: usize,
    controls: (u64, usize),
    wanted: impl Fn(u32) -> bool,
    mut each: impl FnMut(u32, u64, u16, u32),
) -> Option<()> {
    // SAFETY: the caller's promise.
    unsafe {
        every_mapping(base, wanted, |source, mapping| {
            if let Some((control, hash)) = live_control(mapping, controls) {
                each(source, mapping, control, hash);
            }
        })
    }
}

/// Every mapping, switched on or not, under a source that is `wanted`.
///
/// # Safety
/// `base` is the image of build 1.0.2.1 (or a test's stand-in).
pub(super) unsafe fn every_mapping(
    base: usize,
    wanted: impl Fn(u32) -> bool,
    mut each: impl FnMut(u32, u64),
) -> Option<()> {
    // SAFETY: the caller's promise.
    unsafe {
        let groups = u64::from(read::<u32>((base + SOURCES) as u64)? & 0x0fff_ffff);
        let first = follow((base + SOURCES + 8) as u64)?;
        if !(1..4096).contains(&groups) {
            return None;
        }
        for group in (0..groups).map(|g| first + g * GROUP) {
            // One byte a source: its top bit is set where there is none.
            let mut used = [0u8; 16];
            if !read_bytes(group, &mut used) {
                return None;
            }
            for at in (0..16u64)
                .filter(|&i| used[i as usize] < 0x80)
                .map(|i| group + 0x10 + i * SOURCE)
            {
                let source = read::<u32>(at)?;
                if !wanted(source) {
                    continue;
                }
                // Two lists of mappings (count, pointer).
                for (length, list) in [(at + 0x0c, at + 0x10), (at + 0x1c, at + 0x20)] {
                    let length = u64::from(read::<u32>(length)?);
                    let Some(list) = follow(list).filter(|_| length <= 256) else {
                        continue;
                    };
                    for i in 0..length {
                        if let Some(mapping) = follow(list + i * 8) {
                            each(source, mapping);
                        }
                    }
                }
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::super::test_title::Title;
    use super::*;

    fn read_now(title: &Title) -> Screens {
        // SAFETY: the test's stand-in for the image.
        unsafe { Reader::default().read(title.base, 1) }
    }

    /// A title with a world and an interface whose components (in the order
    /// of [`COMPONENTS`]) are not shown; their addresses.
    const COMPONENTS: [u32; 3] = [PAUSE_MENU, QUICK_SELECT, SHOP_MENU];
    fn title() -> (Title, [u64; 3]) {
        let mut title = Title::new();
        title.put(FRONT_END, 0u8);
        title.put(PAUSES[0], 0u32);
        title.put(PAUSES[2], 0u32);
        title.put(PLAYER, 0u64);
        let table = title.heap(0x40);
        title.write(table + 0x28, (title.base + USUAL_SHOWN) as u64);
        let entries = title.heap(16 * 3);
        assert!(COMPONENTS.is_sorted());
        let components = std::array::from_fn(|i| {
            let component = title.heap(0x40);
            title.write(component, table);
            title.write(component + 0x34, 1u32);
            title.write(component + 0x38, 0u16);
            title.write(component + 0x3a, 2u8);
            title.write(entries + i as u64 * 16, COMPONENTS[i]);
            title.write(entries + i as u64 * 16 + 8, component);
            component
        });
        let manager = title.heap(0x30);
        title.write(manager + 0x20, entries);
        title.write(manager + 0x28, 3u16);
        title.put(INTERFACE, manager);
        (title, components)
    }

    #[test]
    fn the_screen_is_the_titles_own() {
        let (mut title, components) = title();
        // Loading: no pointer, no capture.
        assert_eq!(read_now(&title), Screens::default());
        title.put(FRONT_END, 1u8);
        assert!(read_now(&title).menu, "the start screens");
        title.put(FRONT_END, 0u8);
        let player = title.heap(0x100);
        title.put(PLAYER, player);
        assert_eq!(
            read_now(&title),
            Screens {
                world: true,
                ..Screens::default()
            }
        );
        title.write(components[1] + 0x34, 2u32);
        assert!(read_now(&title).wheel);
        title.write(components[2] + 0x34, 2u32);
        let shop = read_now(&title);
        assert!(shop.menu && !shop.wheel);
        // Not ready yet: not shown.
        title.write(components[2] + 0x3a, 1u8);
        assert!(!read_now(&title).menu);
        title.put(PAUSES[2], 1u8);
        assert!(read_now(&title).menu, "the system's pause");
    }

    /// The right stick feeds these controls: hash, enabled, mapping active.
    fn stick(feeds: &[(u32, bool, bool)]) -> Stick {
        let feeds: Vec<_> = feeds
            .iter()
            .enumerate()
            .map(|(i, f)| (RIGHT_STICK[i % 2], f.0, f.1, f.2))
            .collect();
        fed(&feeds).0
    }

    /// Sources that feed these controls.
    fn fed(feeds: &[(u32, u32, bool, bool)]) -> (Stick, Triggers) {
        let (mut title, _) = title();
        let table = title.heap(CONTROL as usize * 8);
        // A look there is, whether or not it is fed.
        title.write(table + 7 * CONTROL + CONTROL_HASH, joaat("input_look_lr"));
        title.put(CONTROLS, 8u32);
        title.put(CONTROLS + 4, table);
        let groups = title.heap(GROUP as usize * 2);
        for i in 0..32 {
            title.write(groups + (i / 16) * GROUP + i % 16, 0xffu8);
        }
        // In the second group, so that the first is not all that is read.
        let group = groups + GROUP;
        for (i, &(from, hash, enabled, active)) in feeds.iter().enumerate() {
            let i = i as u64;
            title.write(table + i * CONTROL + CONTROL_HASH, hash);
            title.write(
                table + i * CONTROL + CONTROL_FLAGS,
                if enabled { CONTROL_ENABLED } else { 0 },
            );
            let mapping = title.heap(0x48);
            title.write(mapping + 0x18, i as u16);
            title.write(mapping + 0x41, u8::from(active));
            let list = title.heap(8);
            title.write(list, mapping);
            title.write(group + i, 1u8);
            let source = group + 0x10 + i * SOURCE;
            title.write(source, from);
            title.write(source + 0x0c, 1u32);
            title.write(source + 0x10, list);
        }
        title.put(SOURCES, 2u32);
        title.put(SOURCES + 8, groups);
        // SAFETY: the test's stand-in for the image.
        unsafe { Known::default().readers(title.base) }
    }

    #[test]
    fn a_mini_game_is_known_by_what_the_stick_feeds() {
        let look = joaat("INPUT_LOOK_LR");
        assert_eq!(stick(&[(look, true, true)]), Stick::Look);
        assert_eq!(stick(&[]), Stick::Look);
        assert_eq!(
            stick(&[
                (look, true, true),
                (joaat("INPUT_VEH_HOTWIRE_LR"), true, true)
            ]),
            Stick::Game
        );
        assert_eq!(
            stick(&[(look, true, true), (0x8ca2_e22a, true, true)]),
            Stick::Game
        );
        // Switched off, or its mapping is.
        assert_eq!(
            stick(&[(look, true, true), (joaat("INPUT_LOCKPICK_X"), false, true)]),
            Stick::Look
        );
        assert_eq!(
            stick(&[(look, true, true), (joaat("INPUT_LOCKPICK_X"), true, false)]),
            Stick::Look
        );
        assert_eq!(
            stick(&[(look, false, true), (RADIO, true, true)]),
            Stick::Radio
        );
        assert_eq!(
            stick(&[(look, false, true), (0x1234_5678, true, true)]),
            Stick::Unknown
        );
    }

    #[test]
    fn a_drill_is_a_scripts_pair_of_triggers_with_its_own_control() {
        let left = (LEFT_TRIGGER, SCRIPT_LEFT, true, true);
        let right = (RIGHT_TRIGGER, SCRIPT_RIGHT, true, true);
        let drill = (LEFT_STICK[0], DRILL[1], true, true);
        assert_eq!(fed(&[left, right]).1, Triggers::Pair);
        assert_eq!(fed(&[left, drill]).1, Triggers::Usual);
        assert_eq!(fed(&[left, right, drill]), (Stick::Look, Triggers::Drill));
        let off = (LEFT_STICK[0], DRILL[1], false, true);
        assert_eq!(fed(&[left, right, off]).1, Triggers::Pair);
        // Its control goes while it is squeezed; then the pair does.
        let mut reader = Reader::default();
        for (read, seen) in [
            (Triggers::Pair, Triggers::Pair),
            (Triggers::Drill, Triggers::Drill),
            (Triggers::Pair, Triggers::Drill),
            (Triggers::Usual, Triggers::Usual),
            (Triggers::Pair, Triggers::Pair),
        ] {
            assert_eq!(reader.triggers(read, Seat::None), seen);
        }
        assert_eq!(
            reader.triggers(Triggers::Drill, Seat::Driver),
            Triggers::Usual
        );
        assert_eq!(reader.triggers(Triggers::Pair, Seat::None), Triggers::Pair);
    }

    #[test]
    fn a_table_that_went_away_is_no_mini_game() {
        let mut title = Title::new();
        title.put(CONTROLS, 8u32);
        title.put(CONTROLS + 4, 0x1_2340_0000u64);
        // SAFETY: as above; the pointer leads nowhere.
        assert_eq!(
            unsafe { Known::default().readers(title.base) },
            (Stick::Look, Triggers::Usual)
        );
    }
}
