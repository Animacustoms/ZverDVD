//! Which button of the pad each action is on now, by the title's own
//! settings: the keyboard's keys are for actions, and the title has more
//! than one layout for a pad.
//!
//! Read only: neither the title's mappings nor its settings change. From
//! vodka-macos (`crates/larp-hle/src/native_actions.rs`, GPL-3.0-or-later).
//! There an action not to be read makes the whole layout the usual one; here
//! a layout once read whole stays while nothing read speaks against it, for
//! a scene that switches a few actions off has not changed the settings.

use super::memory::{follow, read};
use super::screens::{CONTROL, joaat, live_control, mappings};

/// Buttons and triggers by the title's numbers for them, less 0x3000.
pub(crate) const Y: u8 = 4;
pub(crate) const B: u8 = 5;
pub(crate) const A: u8 = 6;
pub(crate) const X: u8 = 7;
pub(crate) const LB: u8 = 8;
pub(crate) const LT: u8 = 9;
pub(crate) const LS: u8 = 10;
pub(crate) const RB: u8 = 11;
pub(crate) const RT: u8 = 12;
pub(crate) const RS: u8 = 13;
const SOURCES: std::ops::Range<u32> = 0x3000..0x3010;
/// No second source beside the first.
const ALONE: u32 = 0xf000;

/// An action, where the keyboard's table has it (the title's Standard
/// layout), and whether it is for one kind of vehicle, which goes first.
type Action = (u32, u8, bool);

const FOOT: [Action; 9] = [
    (joaat("INPUT_JUMP"), A, false),
    (joaat("INPUT_SPRINT"), LS, false),
    (joaat("INPUT_DUCK"), B, false),
    (joaat("INPUT_RELOAD"), X, false),
    (joaat("INPUT_ENTER"), Y, false),
    (joaat("INPUT_COVER"), RB, false),
    (joaat("INPUT_AIM"), LT, false),
    (joaat("INPUT_ATTACK"), RT, false),
    (joaat("INPUT_LOOK_BEHIND"), RS, false),
];
const DRIVING: [Action; 12] = [
    (joaat("INPUT_VEH_ACCELERATE"), RT, false),
    (joaat("INPUT_VEH_BRAKE"), LT, false),
    (joaat("INPUT_VEH_ATTACK"), RB, false),
    (joaat("INPUT_VEH_HANDBRAKE"), A, false),
    (joaat("INPUT_VEH_HORN"), LS, false),
    (joaat("INPUT_VEH_EXIT"), Y, false),
    (joaat("INPUT_VEH_CAR_ACCELERATE"), RT, true),
    (joaat("INPUT_VEH_CAR_BRAKE"), LT, true),
    (joaat("INPUT_VEH_CAR_ATTACK"), RB, true),
    (joaat("INPUT_VEH_BOAT_ACCELERATE"), RT, true),
    (joaat("INPUT_VEH_BOAT_BRAKE"), LT, true),
    (joaat("INPUT_VEH_BOAT_ATTACK"), RB, true),
];

/// Where the title has what the keyboard's table has on a button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout([u8; 16]);

impl Default for Layout {
    fn default() -> Self {
        Layout(std::array::from_fn(|i| i as u8))
    }
}

impl Layout {
    pub(crate) fn of(self, usual: u8) -> u8 {
        self.0[usize::from(usual)]
    }

    #[cfg(test)]
    pub(crate) fn with(moves: &[(u8, u8)]) -> Self {
        let mut layout = Self::default();
        for &(from, to) in moves {
            layout.0[usize::from(from)] = to;
        }
        layout
    }
}

/// The sources each action was found on, by its usual one.
#[derive(Default)]
struct Found {
    any: [u16; 16],
    kind: [u16; 16],
}

/// The layouts read so far.
#[derive(Default)]
pub(super) struct Layouts {
    /// Whole ones, on foot and driving.
    whole: [Option<Layout>; 2],
}

impl Layouts {
    pub(super) const NEW: Layouts = Layouts {
        whole: [None, None],
    };

    /// # Safety
    /// `base` is the image of build 1.0.2.1 (or a test's stand-in), `controls`
    /// its table of controls and their count.
    pub(super) unsafe fn read(
        &mut self,
        base: usize,
        controls: (u64, usize),
        driving: bool,
    ) -> Layout {
        let actions: &[Action] = if driving { &DRIVING } else { &FOOT };
        // SAFETY: the caller's promise.
        let found = unsafe { found(base, controls, actions) }.unwrap_or_default();
        let sources = std::array::from_fn(|i| {
            if found.kind[i] != 0 {
                found.kind[i]
            } else {
                found.any[i]
            }
        });
        let whole = &mut self.whole[usize::from(driving)];
        let (layout, all) = resolve(actions, &sources, *whole);
        // (One that what was read speaks against is no longer the title's.)
        *whole = if all {
            Some(layout)
        } else {
            whole.filter(|&whole| whole == layout)
        };
        layout
    }
}

/// # Safety
/// As [`Layouts::read`].
unsafe fn found(base: usize, controls: (u64, usize), actions: &[Action]) -> Option<Found> {
    let (table, count) = controls;
    let mut found = Found::default();
    let mut add = |mapping: u64, hash: u32| {
        if let Some(&(_, usual, kind)) = actions.iter().find(|a| a.0 == hash) {
            // SAFETY: the caller's promise.
            let sources = unsafe { alone(base, mapping) }.unwrap_or(0);
            let of = if kind {
                &mut found.kind
            } else {
                &mut found.any
            };
            of[usize::from(usual)] |= sources;
        }
    };
    // SAFETY: the caller's promise.
    unsafe {
        // The mappings a control has of its own, then those of the scenes,
        // which are listed by source.
        for i in 0..count as u64 {
            let control = table + i * CONTROL;
            let hash = read::<u32>(control + super::screens::CONTROL_HASH)?;
            if !actions.iter().any(|a| a.0 == hash) {
                continue;
            }
            let own = read::<u32>(control + 4).filter(|&n| n <= 16).unwrap_or(0);
            let Some(list) = follow(control + 8) else {
                continue;
            };
            for k in 0..u64::from(own) {
                if let Some(mapping) = follow(list + k * 8)
                    && live_control(mapping, controls).is_some()
                {
                    add(mapping, hash);
                }
            }
        }
        mappings(
            base,
            controls,
            |source| SOURCES.contains(&source),
            |_, mapping, _, hash| add(mapping, hash),
        )?;
    }
    Some(found)
}

/// The pad's buttons and triggers that work `mapping` alone, as bits; none
/// for a kind of mapping not known.
///
/// # Safety
/// As [`Layouts::read`].
unsafe fn alone(base: usize, mapping: u64) -> Option<u16> {
    /// The plain mapping, the one in steps, the one with a threshold.
    const KINDS: [usize; 3] = [0x065b_4c80, 0x065b_4e00, 0x065b_4f20];
    // SAFETY: the caller's promise.
    unsafe {
        let kind = read::<u64>(mapping)?;
        if !KINDS.iter().any(|k| (base + k) as u64 == kind) {
            return None;
        }
        let set = follow(mapping + 0x10)?;
        let (room, count) = (read::<u32>(set)?, read::<u32>(set + 4)?);
        if count > 32 || count > room {
            return None;
        }
        let entries = follow(set + 8)?;
        let mut sources = 0;
        for entry in (0..u64::from(count)).map(|i| entries + i * 12) {
            let source = read::<u32>(entry)?;
            if SOURCES.contains(&source) && read::<u32>(entry + 4)? == ALONE {
                sources |= 1 << (source - SOURCES.start);
            }
        }
        Some(sources)
    }
}

/// The layout by the `sources` of each action, and whether every action was
/// read. No two actions share a button, and none is where a key of no action
/// goes (the left shoulder, the d-pad): else it is the usual one.
fn resolve(actions: &[Action], sources: &[u16; 16], whole: Option<Layout>) -> (Layout, bool) {
    let usual = Layout::default();
    let mut layout = usual;
    let (mut taken, mut places, mut missing) = (0u16, 0u16, 0u16);
    for &(_, from, _) in actions.iter().filter(|a| !a.2) {
        places |= 1 << from;
        let mask = sources[usize::from(from)];
        let to = if mask == 0 {
            missing |= 1 << from;
            continue;
        } else if mask & (1 << from) != 0 {
            from
        } else if mask.is_power_of_two() {
            mask.trailing_zeros() as u8
        } else {
            return (usual, false);
        };
        if !(Y..=RS).contains(&to) || to == LB || taken & (1 << to) != 0 {
            return (usual, false);
        }
        taken |= 1 << to;
        layout.0[usize::from(from)] = to;
    }
    if missing == 0 {
        return (layout, true);
    }
    let read = |from: u8| places & !missing & (1 << from) != 0;
    if let Some(whole) = whole
        && (Y..=RS).all(|from| !read(from) || whole.of(from) == layout.of(from))
    {
        return (whole, false);
    }
    // One is missing and one place is left: there it is.
    let free = places & !taken;
    if missing.is_power_of_two() && free.is_power_of_two() {
        layout.0[missing.trailing_zeros() as usize] = free.trailing_zeros() as u8;
    } else if missing & taken != 0 {
        return (usual, false);
    }
    (layout, false)
}

#[cfg(test)]
mod tests {
    use super::super::test_title::Title;
    use super::*;

    /// The title's other layout: A sprints, X jumps, B reloads, the left
    /// stick's press crouches.
    const CLASSIC: [(u8, u8); 4] = [(LS, A), (A, X), (X, B), (B, LS)];

    fn sources(layout: Layout, without: &[u8]) -> [u16; 16] {
        let mut sources = [0; 16];
        for (_, from, _) in FOOT {
            if !without.contains(&from) {
                sources[usize::from(from)] = 1 << layout.of(from);
            }
        }
        sources
    }

    #[test]
    fn a_layout_is_read_whole_or_completed() {
        let classic = Layout::with(&CLASSIC);
        for layout in [Layout::default(), classic] {
            assert_eq!(resolve(&FOOT, &sources(layout, &[]), None), (layout, true));
            for (_, one, _) in FOOT {
                assert_eq!(
                    resolve(&FOOT, &sources(layout, &[one]), None),
                    (layout, false),
                    "without {one}"
                );
            }
        }
        // Two missing whose usual buttons others have: the usual layout.
        let two = sources(classic, &[LS, X]);
        assert_eq!(resolve(&FOOT, &two, None), (Layout::default(), false));
        // Unless the whole was read before.
        assert_eq!(resolve(&FOOT, &two, Some(classic)), (classic, false));
        // Which what is read now may speak against.
        let standard = sources(Layout::default(), &[RT]);
        assert_eq!(
            resolve(&FOOT, &standard, Some(classic)),
            (Layout::default(), false)
        );
    }

    #[test]
    fn no_action_takes_anothers_button() {
        let usual = (Layout::default(), false);
        let with = |from: u8, mask: u16| {
            let mut sources = sources(Layout::default(), &[]);
            sources[usize::from(from)] = mask;
            resolve(&FOOT, &sources, None)
        };
        assert_eq!(with(A, 1 << B), usual, "taken");
        assert_eq!(with(LT, 1 << LB), usual, "the weapon wheel's");
        assert_eq!(with(A, 1 << 1), usual, "the d-pad");
        assert_eq!(with(A, 1 << 14 | 1 << 15), usual, "one of two");
        assert_eq!(with(A, 1 << A | 1 << B).0, usual.0, "the usual one first");
    }

    /// A title whose actions on foot are on `layout`, and its controls.
    fn title(layout: Layout) -> (Title, (u64, usize), Vec<u64>) {
        use super::super::screens::{CONTROL_ENABLED, CONTROL_FLAGS, CONTROL_HASH, SOURCES as MAP};
        let mut title = Title::new();
        title.put(MAP, 0u32);
        title.put(MAP + 8, 0u64);
        let table = title.heap(CONTROL as usize * FOOT.len());
        let mut made = Vec::new();
        for (i, &(hash, from, _)) in FOOT.iter().enumerate() {
            let control = table + i as u64 * CONTROL;
            let (list, mapping) = (title.heap(8), title.heap(0x48));
            let (set, entry) = (title.heap(16), title.heap(24));
            title.write(control + CONTROL_HASH, hash);
            title.write(control + CONTROL_FLAGS, CONTROL_ENABLED);
            title.write(control + 4, 1u32);
            title.write(control + 8, list);
            title.write(list, mapping);
            title.write(mapping, (title.base + 0x065b_4c80) as u64);
            title.write(mapping + 0x10, set);
            title.write(mapping + 0x18, i as u16);
            title.write(mapping + 0x41, 1u8);
            title.write(set, 2u32);
            title.write(set + 4, 2u32);
            title.write(set + 8, entry);
            title.write(entry, 0x3000 + u32::from(layout.of(from)));
            title.write(entry + 4, ALONE);
            // With another held: no button of the action's own.
            title.write(entry + 12, 0x3000 + u32::from(LB));
            title.write(entry + 16, 0x3000 + u32::from(A));
            made.push(mapping);
        }
        (title, (table, FOOT.len()), made)
    }

    #[test]
    fn the_layout_is_the_titles_own() {
        let classic = Layout::with(&CLASSIC);
        let (mut title, controls, made) = title(classic);
        let mut layouts = Layouts::default();
        // SAFETY: the test's stand-in for the image.
        let mut read = |title: &Title| unsafe { layouts.read(title.base, controls, false) };
        // (No sources yet: the walk over them finds none.)
        let groups = title.heap(0x790);
        for i in 0..16 {
            title.write(groups + i, 0xffu8);
        }
        title.put(super::super::screens::SOURCES, 1u32);
        title.put(super::super::screens::SOURCES + 8, groups);
        assert_eq!(read(&title), classic);
        // A scene with two of them off.
        title.write(made[1] + 0x41, 0u8);
        title.write(made[3] + 0x41, 0u8);
        assert_eq!(read(&title), classic);
        // Memory that went away is no layout.
        // SAFETY: as above; the table leads nowhere.
        let gone = unsafe { Layouts::default().read(title.base, (0x1_2340_0000, 9), false) };
        assert_eq!(gone, Layout::default());
    }

    #[test]
    fn a_vehicles_own_actions_go_first() {
        let (common, own) = (
            DRIVING.iter().filter(|a| !a.2).count(),
            DRIVING.iter().filter(|a| a.2),
        );
        assert_eq!(common, 6);
        for action in own {
            assert!(DRIVING.iter().any(|a| !a.2 && a.1 == action.1));
        }
    }
}
