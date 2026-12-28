//! The default key table and its rules, checked without the title.

use crate::full::sample::{id, id_name};
use std::collections::HashSet;

use super::conflicts::{
    Conflict, apparent, conflicts_of, from_of, measured_sets, mirror_pairs_as_its_twin,
    on_together, same_pad_button,
};
use super::file::{apply_user, parse_user};
use super::plan::{SEQ_DIRECT, key_flags, plan_of};
use super::routes::{ALIAS_CODES, is_alias, routable};
use super::table::{Dir, Route, StateRoute, name_of};
use super::*;
use crate::full::inputnames;
use crate::full::namehash::joaat;

const KEY_A: u32 = 0x41;
const KEY_C: u32 = 0x43;
const KEY_E: u32 = 0x45;
const KEY_F: u32 = 0x46;
const KEY_H: u32 = 0x48;
const KEY_N: u32 = 0x4e;
const KEY_O: u32 = 0x4f;
const KEY_Q: u32 = 0x51;
const KEY_S: u32 = 0x53;
const KEY_W: u32 = 0x57;
const KEY_BACK: u32 = 0x08;
const KEY_CAPITAL: u32 = 0x14;
const KEY_SPACE: u32 = 0x20;
const KEY_UP: u32 = 0x26;
const MOUSE_LEFT: u32 = 0x1000;
const MOUSE_RIGHT: u32 = 0x1001;
const MOUSE_SIDE_1: u32 = 0x1003;
const MOUSE_SIDE_2: u32 = 0x1004;
const WHEEL_UP: u32 = 0x1008;
const WHEEL_DOWN: u32 = 0x1009;

const IN_VEHICLE: u32 = joaat("InVehicle");
const ON_FOOT: u32 = joaat("OnFoot");
fn radar_mode() -> u32 {
    id("radar mode")
}
/// A minigame whose script reads both triggers as values.
fn drill() -> u32 {
    id("drill")
}

/// A state no route asks for.
const PLAY: u32 = !crate::full::input_state::ARMED;

/// Two actions of F with a route by prompt: the first by a marker in the
/// prompt's text, the second for as long as its prompt is shown.
fn f_by_marker() -> u32 {
    id("F by marker")
}
fn f_while_shown() -> u32 {
    id("F while shown")
}

/// The default table with its routes.
struct Fixture {
    bindings: Vec<Binding>,
    routes: Routes,
}

impl Fixture {
    fn new() -> Self {
        let (bindings, bad) = parse_default(crate::full::lists::get().keys);
        assert!(bad.is_empty(), "{bad:?}");
        let routes = Routes::of(&bindings);
        Self { bindings, routes }
    }

    fn row(&self, id: &str) -> &Binding {
        self.bindings
            .iter()
            .find(|b| b.id == id)
            .unwrap_or_else(|| panic!("{id} in the table"))
    }

    fn at(&self, id: &str) -> usize {
        self.bindings
            .iter()
            .position(|b| b.id == id)
            .unwrap_or_else(|| panic!("{id} in the table"))
    }

    /// The number the row's key is mapped on first.
    fn slot(&self, id: &str, key: u32) -> u32 {
        self.routes.slot_param(self.row(id), key)
    }

    /// Every number the row's key is mapped on.
    fn slots(&self, id: &str, key: u32) -> Vec<u32> {
        self.routes.slot_params(self.row(id), key)
    }

    /// Where a press goes with no prompt on screen and no state known.
    fn press(&self, key: u32, on: &[u32]) -> u32 {
        self.routes.param(key, on, &[], 0)
    }

    fn conflicts(&self) -> Vec<Conflict> {
        conflicts_of(&self.bindings, &Routes::of(&self.bindings))
    }

    fn analog(&self, button: u32, on: &[u32]) -> Vec<u32> {
        analog_actions_of(&analog_triggers(&self.bindings), button, on).collect()
    }
}

fn plan_for(bindings: Vec<Binding>, sequences: &dyn Fn(u32) -> Vec<u32>, reel: bool) -> Plan {
    plan_of(
        Arc::new(Live::of(bindings)),
        sequences,
        &|_, _| Some(2),
        reel,
    )
}

fn listed(real: &[Conflict]) -> Vec<String> {
    real.iter()
        .map(|c| format!("{} {} x {}", c.key, c.first, c.second))
        .collect()
}

/// The pair `a` x `b` is among the conflicts, in either order.
fn has_pair(real: &[Conflict], a: &str, b: &str) -> bool {
    real.iter()
        .any(|c| (c.first == a && c.second == b) || (c.first == b && c.second == a))
}

// ---- the table -------------------------------------------------------------

/// The mode was not asked for in the tests: the virtual pad keeps the keys.
#[test]
fn the_pad_keeps_its_keys_with_the_mode_off() {
    assert!(!live());
}

#[test]
fn w_drives_every_vehicle_with_a_trigger() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    for (action, context) in [
        ("INPUT_VEH_PUSHBIKE_PEDAL_ALT", id("pushbike")),
        ("INPUT_VEH_OAR_DRIVEN_BOAT_ACCELERATE", id("boat")),
        ("INPUT_VEH_BOAT_ACCELERATE", id("boat")),
    ] {
        let b = t.row(action);
        assert_eq!(b.keys[0], Some(KEY_W), "{action}");
        assert_eq!(b.pad, "PAD_R2", "{action}");
        assert!(b.own_contexts.contains(&context), "{action}");
    }
    // The pedal without a pad source can be bound, but has no key of its own.
    assert_eq!(t.row("INPUT_VEH_PUSHBIKE_PEDAL").keys, [None; 2]);
    assert_eq!(t.row("INPUT_VEH_CAR_ACCELERATE").keys[0], Some(KEY_W));
}

/// Each side button has one action, wherever the title lets it on.
#[test]
fn the_side_buttons_have_one_action_each() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    for (id, key, button) in [
        ("INPUT_WEAPON_SPECIAL", KEY_H, MOUSE_SIDE_1),
        ("INPUT_SPECIAL_ABILITY", KEY_CAPITAL, MOUSE_SIDE_2),
    ] {
        let b = t.row(id);
        assert_eq!(b.keys, [Some(key), Some(button)], "{id}");
        assert!(b.route.is_none() && b.prompt_route.is_none(), "{id}");
        assert_eq!(t.slots(id, key), vec![key], "{id}");
        assert_eq!(t.slots(id, button), vec![button], "{id}");
        assert_eq!(t.press(button, &[ON_FOOT]), button, "{id}");
        let rows: Vec<&str> = t
            .bindings
            .iter()
            .filter(|b| b.keys.contains(&Some(button)))
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(rows, vec![id], "{button:#x}");
    }
}

/// The mapper gives a press to one binding of a button only, so two script
/// actions that are on together never share a mouse button, unless they are
/// the same pad button.
#[test]
fn script_actions_of_one_context_never_share_a_mouse_button() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    assert_eq!(t.row("INPUT_SCRIPT_LT").keys, [Some(MOUSE_RIGHT), None]);
    assert_eq!(t.row("INPUT_SCRIPT_RT").keys, [Some(MOUSE_LEFT), None]);
    assert_eq!(
        t.row("INPUT_SCRIPT_RRIGHT").keys,
        [Some(KEY_ESCAPE), Some(KEY_BACK)]
    );
    assert_eq!(t.row("INPUT_SCRIPT_RUP").keys, [Some(KEY_E), None]);
    let quit = t.row("INPUT_SCRIPT_RRIGHT");
    for id in ["INPUT_MINIGAME_QUIT", "INPUT_FRONTEND_CANCEL"] {
        let other = t.row(id);
        assert!(other.keys.contains(&Some(KEY_BACK)), "{id} on Backspace");
        assert!(
            quit.sources.iter().any(|s| other.sources.contains(s)),
            "{id}: the same pad button"
        );
    }
    let script: Vec<&Binding> = t
        .bindings
        .iter()
        .filter(|b| b.action.starts_with("INPUT_SCRIPT_"))
        .collect();
    let mut shared = Vec::new();
    for (i, a) in script.iter().enumerate() {
        for b in &script[i + 1..] {
            let key = a
                .keys
                .iter()
                .flatten()
                .find(|&&k| (0x1000..0x1005).contains(&k) && b.keys.contains(&Some(k)));
            let together = a.own_contexts.iter().any(|c| b.own_contexts.contains(c));
            let same_button = a.sources.iter().any(|s| b.sources.contains(s));
            if let Some(&k) = key
                && together
                && !same_button
            {
                shared.push(format!("{} {} x {}", name_of(k), a.id, b.id));
            }
        }
    }
    assert!(shared.is_empty(), "{shared:?}");
}

/// A bad line is told and left out; the others stay.
#[test]
fn a_bad_line_of_the_table_is_named() {
    let text = "OnFoot\tINPUT_JUMP\tKEY_NOSUCH\t\t-\t\tOnFoot\t\nshort\tline\nOnFoot\tINPUT_JUMP:SIDEWAYS\t\t\t-\t\tOnFoot\t\nOnFoot\tINPUT_MOVE_UD:UP\t\t\t-\tPAD_RDOWN\tOnFoot\t\n";
    let (bindings, bad) = parse_default(text);
    assert_eq!(bindings.len(), 2);
    assert_eq!(bindings[0].keys, [None; 2]);
    assert_eq!(bad.len(), 3, "{bad:?}");
}

// ---- Esc -------------------------------------------------------------------

#[test]
fn esc_goes_back_and_does_not_pause_there() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let esc = esc_cancel_actions_of(&t.bindings, &t.routes);
    for back in [
        "INPUT_GAME_MENU_CANCEL",
        "INPUT_FRONTEND_CANCEL",
        "INPUT_SCRIPT_RRIGHT",
    ] {
        assert!(esc.contains(&joaat(back)), "{back}");
    }
    for pause in ["INPUT_FRONTEND_PAUSE", "INPUT_FRONTEND_PAUSE_ALTERNATE"] {
        assert!(!esc.contains(&joaat(pause)), "{pause}");
    }
    // The rules' own tests use a copy of these actions.
    let mut fixture = crate::full::inputrules::tests::esc_cancel_actions().to_vec();
    fixture.sort_unstable();
    assert_eq!(esc, fixture);
}

/// An edited table that was not compiled yet changes nothing of what the
/// mapper has: Esc, the routes and the keys shown follow the mapper. The
/// only test that writes `LIVE` and `GENERATION`.
#[test]
fn an_edit_counts_only_once_it_is_in_the_mapper() {
    crate::full::sample::needs_sample!();
    let _lock = crate::full::testtitle::test_lock();
    let before = in_mapper();
    let cancel = joaat("INPUT_FRONTEND_CANCEL");
    let mut edited = before.bindings.clone();
    let i = edited
        .iter()
        .position(|b| b.action_hash == cancel && b.keys.contains(&Some(KEY_ESCAPE)))
        .expect("Esc goes back in the menus");
    edited[i].keys = edited[i].keys.map(|k| k.filter(|&k| k != KEY_ESCAPE));
    let id = edited[i].id.clone();
    let plan = plan_for(edited, &|_| vec![SEQ_DIRECT], false);
    let generation_before = generation();
    assert!(
        esc_cancel_actions().contains(&cancel),
        "a plan alone writes nothing"
    );

    assert!(note_in_mapper(&plan));
    assert_eq!(generation(), generation_before + 1);
    assert!(!esc_cancel_actions().contains(&cancel));
    let shown = bindings_in_mapper();
    assert!(
        !shown
            .iter()
            .find(|b| b.id == id)
            .expect("the row")
            .keys
            .contains(&Some(KEY_ESCAPE))
    );
    // The title compiled the same keys again: nothing new.
    assert!(!note_in_mapper(&plan));
    assert_eq!(generation(), generation_before + 1);

    assert!(note_in_mapper(&plan_for(
        before.bindings.clone(),
        &|_| vec![SEQ_DIRECT],
        false
    )));
    assert!(esc_cancel_actions().contains(&cancel));

    // The same keys, but the title has the action elsewhere now, as after a
    // change of the pad's layout in its settings.
    let pad = |name: &str| inputnames::param_by_name(name).expect("a pad's");
    let trigger = joaat("INPUT_SCRIPT_RT");
    let turn = joaat("INPUT_MOVE_UD");
    let fitted = |button: &str, (stick, flags): (&str, u8), contexts: &[u32]| {
        let pads = |action: u32| match action {
            a if a == trigger => vec![(pad(button), 0)],
            a if a == turn => vec![(pad(stick), flags)],
            _ => Vec::new(),
        };
        let owners = |_: u32| contexts.to_vec();
        super::table::fit(list(), &owners, &pads).0
    };
    // Each differs from the one before it in one thing.
    let layouts = [
        fitted("PAD_R2", ("PAD_LY", 2), &[1]),
        fitted("PAD_R1", ("PAD_LY", 2), &[1]),
        fitted("PAD_R1", ("PAD_RY", 2), &[1]),
        fitted("PAD_R1", ("PAD_RY", 1), &[1]),
        fitted("PAD_R1", ("PAD_RY", 1), &[2]),
    ];
    for (n, layout) in layouts.into_iter().enumerate() {
        let pads = |b: &Binding| b.action_hash == trigger || b.action_hash == turn;
        assert!(layout.iter().any(pads), "{n}");
        let generation_before = generation();
        for new in [true, false] {
            let plan = plan_for(layout.clone(), &|_| vec![SEQ_DIRECT], false);
            assert_eq!(note_in_mapper(&plan), new, "{n}");
        }
        assert_eq!(generation(), generation_before + 1, "{n}");
    }
    let as_before = plan_for(before.bindings.clone(), &|_| vec![SEQ_DIRECT], false);
    assert!(note_in_mapper(&as_before));
}

// ---- pressure --------------------------------------------------------------

/// Both buttons give the same values in a minigame that reads both triggers,
/// and never let go to press again while the script's action follows them.
#[test]
fn both_buttons_press_the_same_way_in_a_minigame() {
    crate::full::sample::needs_sample!();
    use crate::full::triggerpressure::{Config, Ramp, Rearm, title_reads};
    let t = Fixture::new();
    let on = [ON_FOOT, drill()];
    let script = |h: u32| {
        t.bindings
            .iter()
            .any(|b| b.action_hash == h && b.action.starts_with("INPUT_SCRIPT_"))
    };
    let on_there = |h: u32| {
        t.bindings
            .iter()
            .any(|b| b.action_hash == h && b.own_contexts.iter().any(|c| on.contains(c)))
    };
    // Held 90 updates, let go 30, held 30 with two notches down at the 10th, let go 60.
    let pattern: Vec<(bool, i32)> = (0..210)
        .map(|n| match n {
            0..90 => (true, 0),
            90..120 => (false, 0),
            130 => (true, -2),
            120..150 => (true, 0),
            _ => (false, 0),
        })
        .collect();
    let config = Config::of([None; 2], [None; 3]);
    let curve = |button: u32| {
        let actions = t.analog(button, &on);
        assert!(!actions.is_empty(), "{button:#x}");
        let (mut ramp, mut rearm) = (Ramp::default(), Rearm::new());
        let mut last = 0.0;
        let mut out = Vec::new();
        for &(held, notches) in &pattern {
            // The title has read the last update's value.
            let states = actions
                .iter()
                .map(|&h| Some((on_there(h), if script(h) { last } else { 0.0 })));
            let v = ramp.step(held, 1.0 / 60.0, notches, &config);
            assert!(
                !(held && rearm.observe(v, title_reads(states))),
                "{button:#x}: let go while it rises"
            );
            last = v;
            out.push(v);
        }
        out
    };
    let (left, right) = (curve(MOUSE_LEFT), curve(MOUSE_RIGHT));
    assert_eq!(left, right);
    assert_eq!(left[89], 1.0, "held: up to the full press");
    assert!(
        left[119] > 0.6 && left[119] < 0.75,
        "let go: down slowly, {}",
        left[119]
    );
    assert!(
        (left[131] - left[130]).abs() < 1e-6 && left[140] == left[130],
        "the wheel holds the value"
    );
}

/// Only what the scripts read as a value gets one, and only in a minigame.
#[test]
fn the_buttons_have_pressure_only_for_the_scripts() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    assert!(crate::full::inputrules::is_minigame(drill()));
    for ctx in [drill(), id("context 4"), id("context 5"), id("context 6")] {
        assert!(
            !t.analog(MOUSE_LEFT, &[ON_FOOT, ctx]).is_empty(),
            "{ctx:08X} left"
        );
        assert!(
            !t.analog(MOUSE_RIGHT, &[ON_FOOT, ctx]).is_empty(),
            "{ctx:08X} right"
        );
    }
    assert_eq!(
        t.analog(MOUSE_LEFT, &[ON_FOOT, drill()]),
        vec![joaat("INPUT_SCRIPT_RT")],
        "the attack stays a key"
    );
    assert!(
        t.analog(KEY_E, &[ON_FOOT, drill()]).is_empty(),
        "a button's key"
    );
    assert!(
        t.analog(MOUSE_RIGHT, &[ON_FOOT]).is_empty(),
        "the aim on foot"
    );
    // Minigames that read the title's own aim and attack as pressed or not.
    for ctx in [
        id("context 7"),
        id("context 8"),
        id("context 9"),
        id("context 10"),
        id("context 11"),
        id("context 12"),
        id("context 13"),
        id("context 14"),
        id("context 15"),
        id("context 16"),
        id("context 17"),
        id("context 18"),
        id("context 19"),
        id("context 20"),
        id("context 21"),
        id("context 22"),
    ] {
        assert!(
            t.analog(MOUSE_RIGHT, &[ON_FOOT, ctx]).is_empty(),
            "{ctx:08X}: the right button"
        );
    }
    for ctx in [
        id("context 14"),
        id("context 15"),
        id("context 16"),
        id("context 17"),
        id("context 18"),
        id("context 22"),
        id("context 20"),
        id("context 19"),
        id("context 23"),
    ] {
        assert!(
            t.analog(MOUSE_LEFT, &[ON_FOOT, ctx]).is_empty(),
            "{ctx:08X}: the left button"
        );
    }
}

// ---- routes ----------------------------------------------------------------

/// Q is one number in a vehicle and another elsewhere; an unrouted binding
/// of Q hears both; a key without routes stays itself.
#[test]
fn a_context_chooses_the_route() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let route = |id: &str| t.row(id).route.as_ref().map(Route::text);
    let in_vehicle = format!("{IN_VEHICLE:08X}");
    assert_eq!(
        route("INPUT_VEH_OPEN_VEHICLE_MENU").as_deref(),
        Some(in_vehicle.as_str())
    );
    assert_eq!(
        route("INPUT_COVER").as_deref(),
        Some(format!("!{in_vehicle}").as_str())
    );
    let in_car = t.slot("INPUT_VEH_OPEN_VEHICLE_MENU", KEY_Q);
    let on_foot = t.slot("INPUT_COVER", KEY_Q);
    assert!(
        is_alias(in_car) && is_alias(on_foot) && in_car != on_foot,
        "{in_car:#x} {on_foot:#x}"
    );
    assert_eq!(t.press(KEY_Q, &[IN_VEHICLE]), in_car);
    assert_eq!(t.press(KEY_Q, &[ON_FOOT]), on_foot);
    assert_eq!(
        t.press(KEY_Q, &[]),
        on_foot,
        "contexts not known: not in a vehicle"
    );
    assert_eq!(t.press(KEY_F, &[IN_VEHICLE]), KEY_F);
    let brake = t
        .bindings
        .iter()
        .find(|b| b.route.is_none() && b.prompt_route.is_none() && b.keys.contains(&Some(KEY_Q)));
    let params = t
        .routes
        .slot_params(brake.expect("an unrouted binding of Q"), KEY_Q);
    assert!(
        [KEY_Q, in_car, on_foot].iter().all(|p| params.contains(p)),
        "{params:x?}"
    );
    assert_eq!(t.routes.alias_key(in_car), Some(KEY_Q));
}

/// A menu over the car owns "switch": Q goes to it there, though its route
/// keeps it out of the car. A route that names its contexts stays as it is.
#[test]
fn a_context_on_top_wins_over_a_base_route() {
    crate::full::sample::needs_sample!();
    let menu_in_car = id("menu in a car");
    let aiming = id("aiming");
    let t = Fixture::new();
    let switch = t.slot("INPUT_SWITCH_CHARACTER", KEY_Q);
    let radio = t.slot("INPUT_VEH_OPEN_VEHICLE_MENU", KEY_Q);
    assert!(is_alias(switch) && is_alias(radio) && switch != radio);
    assert_eq!(t.press(KEY_Q, &[IN_VEHICLE]), radio);
    assert_eq!(t.press(KEY_Q, &[IN_VEHICLE, menu_in_car]), switch);
    assert_eq!(
        t.press(KEY_Q, &[menu_in_car, IN_VEHICLE]),
        switch,
        "whatever the order"
    );
    assert_eq!(t.press(KEY_Q, &[ON_FOOT, menu_in_car]), switch);
    assert_eq!(t.press(KEY_Q, &[ON_FOOT]), switch);
    assert_eq!(t.press(MOUSE_LEFT, &[ON_FOOT, aiming]), MOUSE_LEFT);
}

/// In every set of contexts measured on together, a route that only keeps an
/// action off a base context does not hide it from a context on top.
#[test]
fn a_route_never_hides_an_action_of_a_context_on_top() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let mut checked = 0;
    let mut hidden = Vec::new();
    for set in measured_sets() {
        let tops: Vec<u32> = set
            .iter()
            .copied()
            .filter(|&c| !crate::full::inputrules::is_main(c))
            .collect();
        for b in &t.bindings {
            let Some(r) = b.route.as_ref().filter(|r| r.is_context()) else {
                continue;
            };
            let base_only = r.not
                && r.contexts
                    .iter()
                    .all(|&c| crate::full::inputrules::is_main(c));
            if !base_only || !b.own_contexts.iter().any(|c| tops.contains(c)) {
                continue;
            }
            for &k in b.keys.iter().flatten().filter(|&&k| r.applies_to(k)) {
                let Some((alias, _)) = t.routes.aliases_of(k).find(|(_, other)| *other == r) else {
                    continue;
                };
                checked += 1;
                let got = t.press(k, set);
                if got != alias {
                    hidden.push(format!(
                        "{} {} in {set:08X?}: {}",
                        name_of(k),
                        b.id,
                        t.routes.name(got)
                    ));
                }
            }
        }
    }
    assert!(checked > 0);
    assert!(hidden.is_empty(), "{hidden:?}");
}

/// F goes to the action whose prompt is on screen; with none, or two that
/// last as long, F stays F.
#[test]
fn a_prompt_on_screen_chooses_the_route() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let marked = t.slot(&id_name("F by marker"), KEY_F);
    let shown = t.slot(&id_name("F while shown"), KEY_F);
    assert!(is_alias(marked) && is_alias(shown) && marked != shown);
    assert_eq!(
        t.slot(&id_name("F by marker"), KEY_E),
        KEY_E,
        "its other key has no route"
    );
    let press = |prompts: &[u32]| t.routes.param(KEY_F, &[ON_FOOT], prompts, 0);
    assert_eq!(press(&[f_by_marker()]), marked);
    assert_eq!(press(&[f_while_shown()]), shown);
    assert_eq!(press(&[]), KEY_F);
    assert_eq!(
        press(&[f_by_marker(), f_while_shown()]),
        shown,
        "the one that lasts wins"
    );
    assert_eq!(
        press(&[f_while_shown(), joaat("INPUT_SHOP_SPECIAL")]),
        KEY_F,
        "two that last: neither"
    );
    assert_eq!(press(&[0x1234_5678]), KEY_F, "a prompt of another action");
    assert_eq!(
        t.slots("INPUT_ENTER", KEY_F),
        vec![KEY_F],
        "entering a vehicle is not on their numbers"
    );
}

/// A shared rule: with the prompt the key does only that action, without it
/// the key is where it was.
#[test]
fn a_shared_prompt_route_keeps_the_key() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let aim = t.row("INPUT_AIM");
    assert!(aim.prompt_shared);
    assert_eq!(
        aim.prompt_route.as_ref().map(|(k, _)| *k),
        Some(MOUSE_RIGHT)
    );
    let params = t.slots("INPUT_AIM", MOUSE_RIGHT);
    assert!(
        params.contains(&MOUSE_RIGHT) && params.iter().any(|&p| is_alias(p)),
        "{params:x?}"
    );

    let info = t.row("INPUT_INTERACT_LOCKON_TARGET_INFO");
    assert!(info.prompt_shared);
    let on_foot = t.press(KEY_Q, &[ON_FOOT]);
    assert_ne!(on_foot, KEY_Q);
    let params = t.slots(&info.id, KEY_Q);
    assert!(params.contains(&on_foot), "{params:x?}");
    let with_prompt = t.routes.param(KEY_Q, &[ON_FOOT], &[info.action_hash], 0);
    assert!(params.contains(&with_prompt) && with_prompt != on_foot);

    assert!(
        t.row("INPUT_MINIGAME_FISHING_RIGHT_AXIS_X:LEFT")
            .prompt_shared
    );
    assert!(
        t.slots("INPUT_MINIGAME_FISHING_RIGHT_AXIS_X:LEFT", KEY_A)
            .contains(&KEY_A)
    );
}

/// While the reel's prompt is up S moves both halves of the reel's stick and
/// neither walks nor moves the rod; without it S is everybody's.
#[test]
fn both_halves_of_the_reels_stick_follow_its_prompt() {
    crate::full::sample::needs_sample!();
    const FISHING: u32 = joaat("MinigameFishing");
    let t = Fixture::new();
    let (reel, half) = (
        "INPUT_MINIGAME_FISHING_RIGHT_AXIS_Y:DOWN",
        "INPUT_MINIGAME_FISHING_RIGHT_AXIS_DOWN_ONLY",
    );
    let (walk, rod) = (
        "INPUT_MOVE_UD:DOWN",
        "INPUT_MINIGAME_FISHING_LEFT_AXIS_Y:DOWN",
    );
    let on = [ON_FOOT, FISHING];
    let hears = |id: &str, p: u32| t.slots(id, KEY_S).contains(&p);
    let plain = t.press(KEY_S, &on);
    assert!([reel, half, walk, rod].iter().all(|id| hears(id, plain)));
    let p = t.routes.param(KEY_S, &on, &[t.row(reel).action_hash], 0);
    assert!(is_alias(p), "{p:#x}");
    assert!(hears(reel, p) && hears(half, p));
    assert!(!hears(walk, p) && !hears(rod, p));
}

/// A rule with a window of its own; without its prompt the key is another
/// action's, which is never on its number.
#[test]
fn a_prompt_rule_can_have_a_window() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let detach = t.row("INPUT_VEH_DETACH");
    assert_eq!(
        detach.prompt_route.as_ref().map(|(k, m)| (*k, m.as_str())),
        Some((KEY_O, "@750"))
    );
    let alias = t.slot("INPUT_VEH_DETACH", KEY_O);
    assert!(is_alias(alias));
    assert_eq!(
        t.routes
            .param(KEY_O, &[IN_VEHICLE], &[detach.action_hash], 0),
        alias
    );
    assert_eq!(t.press(KEY_O, &[IN_VEHICLE]), KEY_O);
    assert_eq!(t.slots(&id_name("O"), KEY_O), vec![KEY_O]);
}

#[test]
fn a_state_route_parses_and_holds() {
    use crate::full::input_state::ARMED;
    let r = Route::parse("MOUSE_RIGHT:!state:armed;InVehicle").expect("a state route");
    assert_eq!(
        r.state,
        Some(StateRoute {
            name: "armed",
            bit: ARMED,
            not: true,
            key: Some(MOUSE_RIGHT)
        })
    );
    assert_eq!(
        (r.not, r.contexts.as_slice(), r.prompt),
        (false, &[IN_VEHICLE][..], None)
    );
    assert_eq!(Route::parse(&r.text()).as_ref(), Ok(&r), "{}", r.text());
    assert!(r.applies_to(MOUSE_RIGHT) && !r.applies_to(KEY_UP));
    assert!(r.holds_state(&[IN_VEHICLE], PLAY));
    assert!(!r.holds_state(&[IN_VEHICLE], PLAY | ARMED));
    assert!(!r.holds_state(&[ON_FOOT], PLAY), "its context off");
    assert!(
        !r.holds_state(&[], 0),
        "contexts not known: not in a vehicle"
    );
    let plain = Route::parse("state:armed").expect("no key, no contexts");
    assert_eq!(plain.state.map(|s| (s.key, s.not)), Some((None, false)));
    assert!(plain.contexts.is_empty() && plain.applies_to(KEY_UP) && plain.applies_to(MOUSE_RIGHT));
    assert!(plain.holds_state(&[], ARMED) && !plain.holds_state(&[IN_VEHICLE], PLAY));
    assert_eq!(plain.text(), "state:armed");
    let off_car = Route::parse("state:armed;!InVehicle").expect("negated contexts");
    assert!(off_car.holds_state(&[ON_FOOT], ARMED) && !off_car.holds_state(&[IN_VEHICLE], ARMED));
    for bad in [
        "state:",
        "state:swimming",
        "!state:xyz",
        "KEY_XYZZY:state:armed",
        "MOUSE_RIGHT!state:armed",
        "state:armed;",
        "state:armed;zz",
    ] {
        assert!(Route::parse(bad).is_err(), "{bad}");
    }
    let ctx = Route::parse("InVehicle").expect("a context route");
    assert!(
        ctx.state.is_none() && !ctx.holds_state(&[IN_VEHICLE], ARMED) && ctx.applies_to(KEY_UP)
    );
}

/// In a vehicle the right button aims with a weapon in hand, even with a
/// person's prompt up, and interacts without one; out of it the button is
/// itself. The up arrow interacts either way.
#[test]
fn the_right_button_follows_the_weapon_in_hand() {
    crate::full::sample::needs_sample!();
    use crate::full::input_state::ARMED;
    let t = Fixture::new();
    let lockon = joaat("INPUT_INTERACT_LOCKON_VEH");
    let interact = t.slot("INPUT_INTERACT_LOCKON_VEH", MOUSE_RIGHT);
    let aim = t.slot("INPUT_VEH_AIM", MOUSE_RIGHT);
    assert!(is_alias(interact) && is_alias(aim) && aim != interact);
    assert_eq!(
        t.slots("INPUT_INTERACT_LOCKON_VEH", MOUSE_RIGHT),
        vec![interact]
    );
    assert_eq!(t.slots("INPUT_INTERACT_LOCKON_VEH", KEY_UP), vec![KEY_UP]);
    for id in [
        "INPUT_VEH_AIM",
        "INPUT_VEH_CAR_AIM",
        "INPUT_VEH_PASSENGER_AIM",
        "INPUT_VEH_BOAT_AIM",
    ] {
        assert_eq!(t.slots(id, MOUSE_RIGHT), vec![aim], "{id}");
    }
    // An unrouted binding of the button stays off the state's numbers.
    let on_foot = t.slots("INPUT_AIM", MOUSE_RIGHT);
    assert!(
        on_foot.len() == 2 && !on_foot.contains(&aim) && !on_foot.contains(&interact),
        "{on_foot:x?}"
    );
    let press = |on: &[u32], prompts: &[u32], bits| t.routes.param(MOUSE_RIGHT, on, prompts, bits);
    let car = [IN_VEHICLE];
    assert_eq!(press(&car, &[], PLAY | ARMED), aim);
    assert_eq!(press(&car, &[lockon], PLAY | ARMED), aim);
    assert_eq!(press(&car, &[], PLAY), interact);
    assert_eq!(press(&car, &[], 0), interact, "state not read: no weapon");
    assert_eq!(press(&[ON_FOOT], &[], PLAY | ARMED), MOUSE_RIGHT);
    assert_eq!(t.routes.param(KEY_UP, &car, &[], PLAY | ARMED), KEY_UP);
}

/// In the weapon wheel a notch pages the items, elsewhere it goes through
/// the radar's places; the wheel's unrouted actions hear both.
#[test]
fn a_notch_follows_the_weapon_wheel() {
    crate::full::sample::needs_sample!();
    let weapon_wheel = id("weapon wheel");
    let t = Fixture::new();
    let places = t.press(WHEEL_UP, &[ON_FOOT]);
    assert!(is_alias(places) && t.routes.alias_key(places) == Some(WHEEL_UP));
    assert_eq!(t.press(WHEEL_UP, &[ON_FOOT, weapon_wheel]), WHEEL_UP);
    assert_eq!(t.slots("INPUT_POI_CYCLE_PREV", WHEEL_UP), vec![places]);
    assert!(
        t.slots("INPUT_HUD_QUICK_SELECT_PREV_ITEM", WHEEL_UP)
            .contains(&WHEEL_UP)
    );
    for (id, notch) in [
        ("INPUT_TOGGLE_WEAPON_SCOPE", WHEEL_UP),
        ("INPUT_ACCURATE_AIM", WHEEL_DOWN),
    ] {
        let params = t.slots(id, notch);
        assert!(
            params.contains(&notch) && params.contains(&t.press(notch, &[ON_FOOT])),
            "{id}: {params:x?}"
        );
    }
}

/// The left button sets the destination in the radar mode and only there:
/// no attack then, no destination on a shot.
#[test]
fn the_left_button_sets_the_destination_only_in_the_radar_mode() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    assert_eq!(t.row("INPUT_PING_SP").keys, [Some(KEY_N), Some(MOUSE_LEFT)]);
    let ping = t.press(MOUSE_LEFT, &[ON_FOOT, radar_mode()]);
    assert!(is_alias(ping) && t.routes.alias_key(ping) == Some(MOUSE_LEFT));
    assert_eq!(t.press(MOUSE_LEFT, &[IN_VEHICLE, radar_mode()]), ping);
    assert_eq!(t.press(MOUSE_LEFT, &[ON_FOOT]), MOUSE_LEFT);
    assert_eq!(t.press(MOUSE_LEFT, &[IN_VEHICLE]), MOUSE_LEFT);
    assert_eq!(t.slots("INPUT_PING_SP", MOUSE_LEFT), vec![ping]);
    // The attack has the button with a weapon in hand, not in the radar mode.
    let attack = t.slot("INPUT_ATTACK", MOUSE_LEFT);
    assert!(is_alias(attack) && attack != ping);
    assert_eq!(t.slots("INPUT_ATTACK", MOUSE_LEFT), vec![attack]);
    assert_eq!(
        t.routes
            .param(MOUSE_LEFT, &[ON_FOOT], &[], crate::full::input_state::ARMED),
        attack
    );
    assert!(is_alias(t.press(KEY_N, &[ON_FOOT, radar_mode()])));
    assert_eq!(t.press(KEY_N, &[ON_FOOT]), KEY_N);
}

/// C focuses on foot and in the car, with "look behind" of the same pad
/// button on the same number; in the radar mode it is the radar's.
#[test]
fn c_focuses_everywhere_but_in_the_radar_mode() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let focus = t.slot("INPUT_FOCUS_CAM_HOLD", KEY_C);
    let radar = t.slot("INPUT_REGULAR_RADAR", KEY_C);
    assert!(is_alias(focus) && is_alias(radar) && focus != radar);
    assert_eq!(t.press(KEY_C, &[IN_VEHICLE]), focus);
    assert_eq!(t.press(KEY_C, &[ON_FOOT]), focus);
    assert_eq!(t.press(KEY_C, &[IN_VEHICLE, radar_mode()]), radar);
    let behind = t.slots("INPUT_LOOK_BEHIND", KEY_C);
    assert!(
        behind.contains(&focus) && behind.contains(&radar),
        "{behind:x?}"
    );
}

/// A route on a context the rules do not know would never hold.
#[test]
fn routes_name_known_contexts() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    assert!(
        t.bindings.iter().any(|b| b.route.is_some()),
        "no route read"
    );
    let unknown: Vec<String> = t
        .bindings
        .iter()
        .flat_map(|b| {
            b.route
                .iter()
                .flat_map(|r| &r.contexts)
                .chain(&b.own_contexts)
                .map(move |h| (b, *h))
        })
        .filter(|&(_, h)| crate::full::inputrules::context(h).is_none())
        .map(|(b, h)| format!("{} {h:08X}", b.id))
        .collect();
    assert!(unknown.is_empty(), "{unknown:?}");
}

/// No alias is a key a keyboard sends, a key the title names, one the key
/// page offers or one of the default table.
#[test]
fn aliases_are_no_real_key() {
    crate::full::sample::needs_sample!();
    // Codes Windows' table leaves unassigned, undefined or reserved, or
    // keeps for makers and terminals no PC layout has.
    let unused = |p: u32| {
        matches!(p, 0x0e..=0x0f | 0x3a..=0x40 | 0x5e | 0x97..=0x9f | 0xb8..=0xb9 | 0xe0 | 0xe3..=0xe4
            | 0xe9..=0xef | 0xf6..=0xfc)
    };
    for (i, &p) in ALIAS_CODES.iter().enumerate() {
        assert!(p != KEY_ESCAPE && p != KEY_ESC_GAME, "{p:#x}");
        assert!(!ALIAS_CODES[..i].contains(&p), "{p:#x} twice");
        assert!(unused(p), "{p:#x}: a keyboard may send it");
        assert!(
            inputnames::param_name(p).is_none(),
            "{p:#x} has a name in the title's key table"
        );
    }
    assert!(ALIAS_CODES.iter().all(|&p| is_alias(p)));
    assert!(
        Fixture::new()
            .bindings
            .iter()
            .all(|b| b.keys.iter().flatten().all(|k| !is_alias(*k)))
    );
}

#[test]
fn every_route_of_the_table_has_a_number() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    assert_eq!(t.routes.left_out(), 0);
    let mut routed = 0;
    for b in &t.bindings {
        for &k in b.keys.iter().flatten() {
            let wants = b.prompt_route.as_ref().is_some_and(|(pk, _)| *pk == k)
                || b.route.as_ref().is_some_and(|r| r.applies_to(k));
            if !wants || !routable(k) {
                continue;
            }
            routed += 1;
            let alias = t
                .routes
                .routed_param(b, k)
                .unwrap_or_else(|| panic!("{} {}: no number", b.id, name_of(k)));
            assert!(
                is_alias(alias) && t.routes.alias_key(alias) == Some(k),
                "{} {alias:#x}",
                b.id
            );
        }
    }
    assert!(routed > 0, "no route read");
}

/// Keys the player moves around use up no numbers: each table counts anew.
#[test]
fn edits_do_not_use_up_the_numbers() {
    crate::full::sample::needs_sample!();
    let mut t = Fixture::new();
    let i = t.at("INPUT_COVER");
    for key in (0x41..=0x5a).chain(0x30..=0x39) {
        t.bindings[i].keys = [Some(key), None];
        assert_eq!(Routes::of(&t.bindings).left_out(), 0, "{}", name_of(key));
    }
}

/// More routes than numbers: the rest go as their keys and are counted.
#[test]
fn a_route_without_a_number_goes_as_its_key() {
    crate::full::sample::needs_sample!();
    let mut row = Fixture::new().row("INPUT_COVER").clone();
    let rows: Vec<Binding> = (0..60)
        .map(|n| {
            row.route = Some(Route {
                key: None,
                not: false,
                contexts: vec![n],
                signs: Vec::new(),
                prompt: None,
                state: None,
            });
            row.clone()
        })
        .collect();
    let routes = Routes::of(&rows);
    assert_eq!(routes.left_out(), 60 - ALIAS_CODES.len());
    assert_eq!(routes.slot_param(&rows[59], KEY_Q), KEY_Q);
    assert_eq!(routes.param(KEY_Q, &[59], &[], 0), KEY_Q);
}

// ---- the plan --------------------------------------------------------------

/// A key gets the sequence of the title's own pad mapping, also a chord's.
#[test]
fn a_key_gets_the_titles_own_sequence() {
    crate::full::sample::needs_sample!();
    const CHORD: u32 = 0xfbe1_582a;
    let t = Fixture::new();
    let special = t.row("INPUT_SPECIAL_ABILITY").action_hash;
    let plan = plan_for(
        t.bindings.clone(),
        &|a| vec![if a == special { CHORD } else { SEQ_DIRECT }],
        false,
    );
    let seqs: Vec<u32> = plan
        .mappings
        .iter()
        .filter(|m| m.0 == special)
        .map(|m| m.1)
        .collect();
    assert!(
        !seqs.is_empty() && seqs.iter().all(|&s| s == CHORD),
        "{seqs:x?}"
    );
}

/// A row that repeats a pad button's named action goes in only while the
/// title has that pad mapping.
#[test]
fn a_mirror_row_needs_the_pad_mapping() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let named: HashSet<u32> = t
        .bindings
        .iter()
        .filter(|b| b.origin != "mirror")
        .map(|b| b.action_hash)
        .collect();
    let mirrors: HashSet<u32> = t
        .bindings
        .iter()
        .filter(|b| b.origin == "mirror" && b.keys != [None; 2] && !named.contains(&b.action_hash))
        .map(|b| b.action_hash)
        .collect();
    assert!(!mirrors.is_empty());
    let mapped = |p: &Plan| p.mappings.iter().filter(|m| mirrors.contains(&m.0)).count();
    assert_eq!(
        mapped(&plan_for(t.bindings.clone(), &|_| Vec::new(), false)),
        0
    );
    assert!(mapped(&plan_for(t.bindings.clone(), &|_| vec![SEQ_DIRECT], false)) > 0);
}

/// Two slots of one name would share a source in the title.
#[test]
fn every_slot_of_the_plan_has_a_name_of_its_own() {
    crate::full::sample::needs_sample!();
    let plan = plan_for(Fixture::new().bindings, &|_| vec![SEQ_DIRECT], true);
    let names: HashSet<u32> = plan
        .slots
        .iter()
        .flat_map(|s| [s.named, s.source])
        .collect();
    assert_eq!(names.len(), plan.slots.len() * 2);
}

/// The key gives what the stick gives at its end, as the pad's flags say.
#[test]
fn a_key_moves_as_the_stick_does() {
    // (pad flags, way, the key's flags)
    for (pad, dir, want) in [
        (2, Dir::Right, 0),
        (2, Dir::Left, 3),
        (3, Dir::Right, 3),
        (3, Dir::Left, 0),
        (0, Dir::Down, 0),
        (0, Dir::Up, 1),
        (1, Dir::Up, 0),
        (1, Dir::Down, 1),
    ] {
        assert_eq!(key_flags(pad, dir), want, "{pad} {dir:?}");
    }
}

/// While the mouse drives the reel, only the table's own keys of its stick
/// are on the four numbers; a key the player added stays itself.
#[test]
fn the_reel_takes_only_the_tables_keys() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let aliases = [0xef, 0xe3, 0xe4, 0xf6];
    for (id, i) in [
        ("INPUT_MINIGAME_FISHING_RIGHT_AXIS_X:LEFT", 0),
        ("INPUT_MINIGAME_FISHING_RIGHT_AXIS_X:RIGHT", 1),
        ("INPUT_MINIGAME_FISHING_RIGHT_AXIS_Y:DOWN", 2),
        ("INPUT_MINIGAME_FISHING_RIGHT_AXIS_DOWN_ONLY", 2),
        ("INPUT_MINIGAME_FISHING_RIGHT_AXIS_Y:UP", 3),
    ] {
        let (row, k) = (t.row(id), crate::full::fishing_mouse::KEYS[i]);
        assert_eq!(
            t.routes.reel_slot_params(row, k, Some(aliases)),
            [u32::from(aliases[i])],
            "{id}"
        );
        assert!(
            t.routes.reel_slot_params(row, k, None).contains(&k),
            "{id} without the mouse"
        );
        assert!(
            t.routes
                .reel_slot_params(row, 0x4c, Some(aliases))
                .contains(&0x4c),
            "{id} on a key of the player's"
        );
    }
    for row in t
        .bindings
        .iter()
        .filter(|r| crate::full::fishing_mouse::pad_for(r.action_hash).is_none())
    {
        for &k in row.keys.iter().flatten() {
            assert_eq!(
                t.routes.reel_slot_params(row, k, Some(aliases)),
                t.routes.slot_params(row, k),
                "{}",
                row.id
            );
        }
    }
}

#[test]
fn the_reels_numbers_must_be_its_own() {
    crate::full::sample::needs_sample!();
    let mut plan = plan_for(Fixture::new().bindings, &|_| vec![SEQ_DIRECT], true);
    assert!(reel_aliases_exclusive(&plan));
    let aliases = plan
        .reel_aliases
        .expect("the default table has the reel's routes");
    let source = plan
        .slots
        .iter()
        .find(|s| s.param == u32::from(aliases[0]))
        .expect("a slot on it")
        .source;
    plan.mappings
        .push((joaat("INPUT_LOOK_LR"), SEQ_DIRECT, source, 0));
    assert!(!reel_aliases_exclusive(&plan), "another action on it");
    plan.mappings.pop();
    plan.mappings
        .retain(|(action, ..)| *action != crate::full::fishing_mouse::DOWN);
    assert!(!reel_aliases_exclusive(&plan), "one of its actions missing");
}

// ---- conflicts -------------------------------------------------------------

#[test]
fn the_default_table_has_no_conflict() {
    crate::full::sample::needs_sample!();
    let real = Fixture::new().conflicts();
    assert!(real.is_empty(), "{:?}", listed(&real));
}

/// One press was measured to do both, so the pair on one key is a conflict.
#[test]
fn enter_and_melee_on_one_key_is_a_conflict() {
    crate::full::sample::needs_sample!();
    let mut t = Fixture::new();
    let key = t.row("INPUT_ENTER").keys[0].expect("a key to enter");
    assert!(on_together(
        t.row("INPUT_ENTER"),
        t.row("INPUT_MELEE_ATTACK")
    ));
    let i = t.at("INPUT_MELEE_ATTACK");
    // As if the table had it so, with the key's origin.
    t.bindings[i].keys = [Some(key), None];
    t.bindings[i].defaults = t.bindings[i].keys;
    t.bindings[i].key_from = [b'r', b'0'];
    let real = t.conflicts();
    assert!(
        has_pair(&real, "INPUT_ENTER", "INPUT_MELEE_ATTACK"),
        "{:?}",
        listed(&real)
    );
}

/// A key the player put on a binding comes from no layout, whatever the
/// binding's old key came from.
#[test]
fn a_new_key_does_not_keep_the_old_ones_origin() {
    crate::full::sample::needs_sample!();
    let mut t = Fixture::new();
    let (duck, jump) = (t.at("INPUT_DUCK"), t.at("INPUT_JUMP"));
    assert_eq!(t.bindings[jump].keys[0], Some(KEY_SPACE));
    assert!(matches!(t.bindings[duck].key_from[0], b'r' | b'b'));
    t.bindings[duck].keys[0] = Some(KEY_SPACE);
    assert_eq!(from_of(&t.bindings[duck], KEY_SPACE), b'0');
    let real = t.conflicts();
    assert!(
        has_pair(&real, "INPUT_DUCK", "INPUT_JUMP"),
        "{:?}",
        listed(&real)
    );
    // The table's key in the other slot keeps its origin.
    t.bindings[jump].keys = [None, Some(KEY_SPACE)];
    assert_eq!(
        from_of(&t.bindings[jump], KEY_SPACE),
        t.bindings[jump].key_from[0]
    );
}

/// A row that repeats a pad button pairs as the named action of that button
/// does, and only while that one is on the key.
#[test]
fn a_mirror_row_pairs_as_its_twin() {
    crate::full::sample::needs_sample!();
    let t = Fixture::new();
    let (mirror, action) = (t.row(&id_name("mirror")), t.row("INPUT_CONTEXT_ACTION"));
    assert_eq!(mirror.keys, [Some(MOUSE_LEFT), None]);
    assert_eq!(mirror.origin, "mirror");
    assert!(
        apparent(mirror, action, MOUSE_LEFT).is_none(),
        "alone it is a conflict"
    );
    let on_key: Vec<&Binding> = t
        .bindings
        .iter()
        .filter(|b| b.keys.contains(&Some(MOUSE_LEFT)))
        .collect();
    assert!(mirror_pairs_as_its_twin(
        &on_key, mirror, action, MOUSE_LEFT
    ));
    let without: Vec<&Binding> = on_key
        .iter()
        .copied()
        .filter(|b| b.id == mirror.id || same_pad_button(mirror, b).is_none())
        .collect();
    assert!(!mirror_pairs_as_its_twin(
        &without, mirror, action, MOUSE_LEFT
    ));
}

// ---- the player's file -----------------------------------------------------

#[test]
fn the_players_file_changes_the_keys_it_names() {
    crate::full::sample::needs_sample!();
    let xml = "<CustomMappings><Actions>\
        <Item key=\"INPUT_DUCK\"><Item><Item>KEY_SPACE</Item></Item><Item /></Item>\
        </Actions></CustomMappings>";
    let mut t = Fixture::new();
    let duck = t.at("INPUT_DUCK");
    let (used, unknown) = apply_user(&mut t.bindings, parse_user(xml).expect("well formed"));
    assert_eq!((used, unknown.len()), (1, 0));
    assert_eq!(t.bindings[duck].keys, [Some(KEY_SPACE), None]);
    assert!(has_pair(&t.conflicts(), "INPUT_DUCK", "INPUT_JUMP"));
}

/// A key or an action this version does not know changes nothing.
#[test]
fn what_the_file_says_and_we_do_not_know_is_named() {
    crate::full::sample::needs_sample!();
    let xml = "<CustomMappings><Actions>\
        <Item key=\"INPUT_DUCK\"><Item><Item>KEY_NOSUCH</Item></Item><Item /></Item>\
        <Item key=\"INPUT_OF_ANOTHER_VERSION\"><Item><Item>KEY_Q</Item></Item><Item /></Item>\
        </Actions></CustomMappings>";
    let mut t = Fixture::new();
    let (used, unknown) = apply_user(&mut t.bindings, parse_user(xml).expect("well formed"));
    assert_eq!(used, 0);
    assert_eq!(unknown, ["INPUT_DUCK", "INPUT_OF_ANOTHER_VERSION"]);
    let duck = t.at("INPUT_DUCK");
    assert_eq!(t.bindings[duck].keys, t.bindings[duck].defaults);
}

#[test]
fn a_file_in_another_form_is_refused() {
    for bad in [
        "",
        "<CustomMappings></CustomMappings>",
        "<Actions><Item key=\"INPUT_DUCK\"><Item><Item>KEY_Q</Item></Item></Item></Actions>",
        "<Actions><Item key=\"INPUT_DUCK\"><Item><Item>KEY_Q",
        "<Actions><Other /></Actions>",
        // Cut off between two entries, or inside a comment.
        "<Actions><Item key=\"INPUT_DUCK\"><Item><Item>KEY_Q</Item></Item><Item /></Item>",
        "<Actions><Item key=\"INPUT_DUCK\"><Item /><Item /></Item><!-- <Actions></Actions>",
    ] {
        assert!(parse_user(bad).is_err(), "{bad}");
    }
    assert_eq!(
        parse_user("<CustomMappings><Actions /></CustomMappings>").map(|v| v.len()),
        Ok(0)
    );
}

/// An entry the player put in a comment does not count, and the ones beside
/// it do.
#[test]
fn a_comment_in_the_players_file_is_left_out() {
    let xml = "<?xml version=\"1.0\"?><!-- mine --><CustomMappings><Actions>\
        <!-- <Item key=\"INPUT_JUMP\"><Item><Item>KEY_H</Item></Item><Item /></Item> -->\
        <Item key=\"INPUT_DUCK\"><Item><!-- was: KEY_C --><Item>KEY_Q</Item></Item><Item /></Item>\
        <!----></Actions></CustomMappings>";
    let duck = ("INPUT_DUCK".to_owned(), [Some("KEY_Q".to_owned()), None]);
    assert_eq!(parse_user(xml), Ok(vec![duck]));
}

/// A file as an editor may leave it: its keys do not count.
#[test]
fn a_file_that_cannot_be_read_changes_nothing() {
    crate::full::sample::needs_sample!();
    let xml = "<CustomMappings><Actions>\
        <Item key=\"INPUT_DUCK\"><Item><Item>KEY_SPACE</Item></Item><Item /></Item>\
        </Actions></CustomMappings>";
    let utf16: Vec<u8> = "\u{feff}"
        .encode_utf16()
        .chain(xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let place =
        std::env::temp_dir().join(format!("victory-keymappings-{}.xml", std::process::id()));
    let changes = |bytes: &[u8]| {
        std::fs::write(&place, bytes).expect("a file of the test's own");
        let mut t = Fixture::new();
        read_user(&mut t.bindings, &place);
        let duck = t.row("INPUT_DUCK");
        duck.keys != duck.defaults
    };
    let read = [xml.as_bytes(), &utf16, b"<Other />"].map(changes);
    std::fs::remove_file(&place).expect("the test's own file");
    assert_eq!(read, [true, false, false]);
}

// ---- what the title says of the list's actions -----------------------------

/// The contexts and the pad's source of an action come from the title, not
/// from the list: a stick for a direction, the first source for a button.
#[test]
fn the_title_fills_what_the_list_leaves_out() {
    let list = "\tINPUT_JUMP\tKEY_SPACE\t\ttitle\tPAD_L1\t\t\t0\tAAAA0001\n\
                \tINPUT_MOVE_UD:UP\tKEY_W\t\tstick\t\t\t\t0\n\
                \tINPUT_MOVE_LR:LEFT\tKEY_A\t\tstick\t\t\t\t0\n\
                \tINPUT_ATTACK\tMOUSE_LEFT\t\ttitle\tPAD_R2\t\t\t0\n";
    let (list, bad) = parse_default(list);
    assert!(bad.is_empty(), "{bad:?}");
    let owners = |a: u32| match a {
        a if a == joaat("INPUT_JUMP") => vec![1, 2],
        _ => Vec::new(),
    };
    let pads = |a: u32| match a {
        a if a == joaat("INPUT_JUMP") => vec![(0x3012, 2), (0x3010, 2)],
        a if a == joaat("INPUT_MOVE_UD") => vec![(0x3012, 0), (0x3011, 2)],
        _ => Vec::new(),
    };
    let (table, left_out) = super::table::fit(&list, &owners, &pads);
    let ids: Vec<&str> = table.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["INPUT_JUMP", "INPUT_MOVE_UD:UP", "INPUT_ATTACK"]);
    assert_eq!(left_out, [1, 0], "the title has INPUT_MOVE_LR on no stick");
    assert_eq!(table[0].own_contexts, [1, 2]);
    assert_eq!((table[1].axis, table[1].default_flags), (0x3011, 2));
    assert_eq!(table[1].pad, "PAD_LY/2");
    assert_eq!(table[2].pad, "", "the list's own word does not count");
}

/// An action the list does not name gets the key of its pad button, but not
/// one that already does something else where the action mostly is.
#[test]
fn an_action_without_a_name_goes_by_its_pad_button() {
    let (mut listed, _) = parse_default("\tINPUT_JUMP\tKEY_E\t\ttitle\t\t\t\n");
    listed[0].own_contexts = vec![1, 2];
    listed[0].pad = "PAD_L1".into();
    let rup = inputnames::param_by_name("PAD_RUP").expect("a button");
    let r2 = inputnames::param_by_name("PAD_R2").expect("a trigger");
    let pads = |a: u32| match a {
        10..=12 => vec![(rup, 0)],
        13 => vec![(r2, 0)],
        14 => vec![(0x3010, 2)],
        16 => vec![(0x3012, 2)],
        _ => Vec::new(),
    };
    let jump = joaat("INPUT_JUMP");
    let owned: [(u32, &[u32]); 8] = [
        (10, &[1, 3]),
        (11, &[1, 3, 4]),
        (12, &[5]),
        (13, &[1]),
        (14, &[1]),
        (15, &[1]),
        (16, &[1]),
        (jump, &[1, 2]),
    ];
    let (rows, disputed) = super::table::by_button(&listed, &owned, &pads);
    let got: Vec<(&str, Option<u32>)> = rows.iter().map(|b| (b.id.as_str(), b.keys[0])).collect();
    assert_eq!(
        got,
        [
            ("0x0000000C", Some(KEY_E)),
            ("0x0000000D", Some(MOUSE_LEFT)),
            ("0x0000000E:LEFT", Some(KEY_A)),
            ("0x0000000E:RIGHT", Some(0x44)),
        ],
        "10 and 11 are on where E jumps too; 15 is on no button; 16 is the mouse's"
    );
    let who = |d: &super::table::Disputed| (d.action, d.with, d.context);
    let who: Vec<_> = disputed.iter().map(who).collect();
    assert_eq!(who, [(10, jump, 1), (11, jump, 1)]);
    let (by_hash, _) = parse_default("\t0x0000000B\tKEY_F\t\ttitle\t\t\t\n");
    assert_eq!(by_hash.len(), 1);
    assert!(
        super::table::by_button(&by_hash, &owned, &pads)
            .0
            .is_empty()
    );
}

/// A context without a name goes by an action only it owns; without one such
/// context the key stays off, it must not work everywhere.
#[test]
fn a_route_finds_its_context_by_an_action_only_it_owns() {
    let route = Route::parse("!@INPUT_REGULAR_RADAR,InVehicle").expect("a route");
    assert!(route.not && route.contexts == [IN_VEHICLE]);
    assert_eq!(Route::parse(&route.text()).as_ref(), Ok(&route));
    let line = "\tINPUT_PING_SP\tKEY_N\tMOUSE_LEFT\ttitle\t\t\t\t\t\t\t\t\t\tMOUSE_LEFT:@INPUT_REGULAR_RADAR\n";
    let (list, bad) = parse_default(line);
    assert!(bad.is_empty(), "{bad:?}");
    let radar = joaat("INPUT_REGULAR_RADAR");
    let with = |owners: &'static [u32]| {
        let of = move |a: u32| if a == radar { owners.to_vec() } else { vec![1] };
        let (mut rows, lost) = super::table::fit(&list, &of, &|_| Vec::new());
        let row = rows.remove(0);
        (row.keys, row.route.map(|r| r.contexts), lost)
    };
    let n = Some(0x4e);
    assert_eq!(with(&[7]), ([n, Some(MOUSE_LEFT)], Some(vec![7]), [0, 0]));
    assert_eq!(with(&[]), ([n, None], None, [0, 1]));
    assert_eq!(with(&[7, 8]), ([n, None], None, [0, 1]));
}
