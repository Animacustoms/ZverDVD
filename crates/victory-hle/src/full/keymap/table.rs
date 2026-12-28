//! The key table: what a row says and how the default table is read.
//!
//! From larp-macos (`crates/larp-hle/src/keymap/table.rs`, GPL-3.0-or-later).

use crate::full::inputnames;
use crate::full::inputrules::{self, Sign};
use crate::full::namehash::joaat;

use super::prompts::parse_prompt_rule;
use super::routes::is_alias;

/// The key Esc is sent as outside the menus (VK 0xE8 is unassigned).
pub(crate) const KEY_ESC_GAME: u32 = 0xe8;
pub(crate) const KEY_ESCAPE: u32 = 0x1b;
pub(super) const MOUSE_FIRST: u32 = 0x1000;
pub(super) const MOUSE_END: u32 = 0x100a;

/// Which way a binding moves its action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// A button (the key's value, 0 or 1).
    Button,
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    /// The stick's value that way: the engine's sticks are +1 right and down.
    pub(super) fn stick_value(self) -> i32 {
        match self {
            Dir::Right | Dir::Down => 1,
            Dir::Left | Dir::Up => -1,
            Dir::Button => 1,
        }
    }
}

/// Where a binding's keys are live (column 15 (route)): `[KEY:]` for one key
/// of the binding (none: every key), then with any of these contexts of the
/// title on, or (`!`) with none of them on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub key: Option<u32>,
    pub not: bool,
    pub contexts: Vec<u32>,
    /// The contexts told by a sign, one each; [`fit`] puts them among
    /// `contexts`.
    pub signs: Vec<Sign>,
    /// A route by prompt: the action whose prompt on screen picks the alias
    /// (the contexts are then empty and unused).
    pub prompt: Option<u32>,
    /// A route by the player's state (`crate::full::playerstate`): its contexts,
    /// when there are any, must hold too.
    pub state: Option<StateRoute>,
}

/// The state part of a route (column 15 `[KEY:][!]state:NAME[;contexts]`,
/// "armed, the right button aims in the car; unarmed, it interacts").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateRoute {
    /// The name in the table (`armed`).
    pub name: &'static str,
    /// Its bit of `crate::full::playerstate::bits`.
    pub bit: u32,
    /// `!state:...`: the bit off.
    pub not: bool,
    /// `KEY:state:...`: only that key of the binding is routed (the
    /// binding's other key stays everywhere: the d-pad's up arrow
    /// interacts armed or not).
    pub key: Option<u32>,
}

/// The states a route can name, and their bits.
const STATE_NAMES: [(&str, u32); 1] = [("armed", crate::full::input_state::ARMED)];

impl Route {
    /// `[KEY:]InVehicle`, `[KEY:]!1234ABCD`, `A,@INPUT_B` ([`parse_contexts`]); a state route
    /// (see [`StateRoute`]). The error says what of it cannot be read.
    pub(super) fn parse(text: &str) -> Result<Route, String> {
        let t = text.trim();
        if t.contains("state:") {
            return Route::parse_state(t);
        }
        let (key, rest) = match t.split_once(':') {
            Some((k, c)) => (Some(routed_key(k)?), c),
            None => (None, t),
        };
        let (not, contexts, signs) = parse_contexts(rest)?;
        Ok(Route {
            key,
            not,
            contexts,
            signs,
            prompt: None,
            state: None,
        })
    }

    /// `[KEY:][!]state:NAME[;[!]HASH,HASH]`.
    fn parse_state(t: &str) -> Result<Route, String> {
        let at = t.find("state:").unwrap_or(t.len());
        let (head, tail) = t.split_at(at);
        let (head, not) = match head.strip_suffix('!') {
            Some(h) => (h, true),
            None => (head, false),
        };
        let key = match head.strip_suffix(':') {
            Some(key) => Some(routed_key(key)?),
            None if head.is_empty() => None,
            None => return Err(format!("{head:?} before the state is no key and a colon")),
        };
        let rest = tail.strip_prefix("state:").unwrap_or(tail);
        let (name, (ctx_not, contexts, signs)) = match rest.split_once(';') {
            Some((n, c)) => (n, parse_contexts(c)?),
            None => (rest, (false, Vec::new(), Vec::new())),
        };
        let &(name, bit) = STATE_NAMES
            .iter()
            .find(|(n, _)| *n == name.trim())
            .ok_or_else(|| format!("{name:?} is no state"))?;
        Ok(Route {
            key: None,
            not: ctx_not,
            contexts,
            signs,
            prompt: None,
            state: Some(StateRoute {
                name,
                bit,
                not,
                key,
            }),
        })
    }

    /// The route of `action` by its prompt on screen.
    pub(super) fn by_prompt(action: u32) -> Route {
        Route {
            key: None,
            not: false,
            contexts: Vec::new(),
            signs: Vec::new(),
            prompt: Some(action),
            state: None,
        }
    }

    /// A route by the title's contexts alone.
    pub(crate) fn is_context(&self) -> bool {
        self.prompt.is_none() && self.state.is_none()
    }

    /// Whether the route holds with these contexts on (none known: none on,
    /// so a `!` route holds and a plain one does not).
    pub(crate) fn holds(&self, on: &[u32]) -> bool {
        self.contexts.iter().any(|c| on.contains(c)) != self.not
    }

    /// A state route holds with these contexts on and the player's state
    /// `bits` (its contexts, if any, and its bit on or, `!`, off).
    pub(crate) fn holds_state(&self, on: &[u32], bits: u32) -> bool {
        let Some(s) = self.state else {
            return false;
        };
        (self.contexts.is_empty() || self.holds(on)) && ((bits & s.bit != 0) != s.not)
    }

    /// Puts the context of each sign among the contexts; false when a sign
    /// is not that of exactly one.
    fn settle(&mut self, owners: &dyn Fn(u32) -> Vec<u32>) -> bool {
        for sign in std::mem::take(&mut self.signs) {
            let [context] = sign.contexts(owners)[..] else {
                return false;
            };
            if !self.contexts.contains(&context) {
                self.contexts.push(context);
            }
        }
        true
    }

    /// The route is for `key` (a context or state route may name one key of the binding).
    pub(crate) fn applies_to(&self, key: u32) -> bool {
        self.key
            .or_else(|| self.state.and_then(|s| s.key))
            .is_none_or(|k| k == key)
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        if let Some(action) = self.prompt {
            return format!("prompt:{action:08X}");
        }
        let list = self
            .contexts
            .iter()
            .map(|c| format!("{c:08X}"))
            .chain(self.signs.iter().map(Sign::text))
            .collect::<Vec<_>>()
            .join(",");
        let list = if self.not { format!("!{list}") } else { list };
        let Some(s) = self.state else {
            let key = self
                .key
                .map_or_else(String::new, |k| format!("{}:", name_of(k)));
            return format!("{key}{list}");
        };
        let key = s
            .key
            .map_or_else(String::new, |k| format!("{}:", name_of(k)));
        let not = if s.not { "!" } else { "" };
        let ctx = if self.contexts.is_empty() && self.signs.is_empty() {
            String::new()
        } else {
            format!(";{list}")
        };
        format!("{key}{not}state:{}{ctx}", s.name)
    }
}

/// `InVehicle`, `!1234ABCD`, `A,@INPUT_B`: (`!`, the contexts by name or hash,
/// the signs).
fn parse_contexts(text: &str) -> Result<(bool, Vec<u32>, Vec<Sign>), String> {
    let t = text.trim();
    let (not, rest) = match t.strip_prefix('!') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (contexts, signs) = inputrules::named_contexts(rest)?;
    Ok((not, contexts, signs))
}

fn routed_key(name: &str) -> Result<u32, String> {
    parse_key(name.trim()).ok_or_else(|| format!("{name:?} is no key"))
}

/// `[+]KEY:RULE` of the 16th column: the key and the rule, which can be read
/// ([`parse_prompt_rule`]).
fn parse_prompt_route(text: &str) -> Result<(u32, String), String> {
    let (key, rule) = text
        .split_once(':')
        .ok_or_else(|| format!("{text:?} has no key and a colon"))?;
    let key = routed_key(key.strip_prefix('+').unwrap_or(key))?;
    parse_prompt_rule(rule)?;
    Ok((key, rule.trim().to_owned()))
}

/// One binding: an action (or a direction of an axis action) and two keys.
#[derive(Clone, Debug)]
pub struct Binding {
    /// The group it shows under (the context: `OnFoot`, `FrontendMenu`...).
    pub group: String,
    /// `INPUT_JUMP`, `INPUT_MOVE_UD:UP`, `0x1234ABCD`.
    pub id: String,
    /// `INPUT_JUMP` or `0x1234ABCD` (no name).
    pub action: String,
    /// The joaat of the lower-case name: what the control data holds.
    pub action_hash: u32,
    pub dir: Dir,
    /// The stick (`PAD_LX`...) of a direction, 0 for a button.
    pub axis: u32,
    /// Its flags in the default table (used while the title's are not known).
    pub default_flags: u8,
    /// The pad source in the title's data (`PAD_RDOWN`, `PAD_LY/2`).
    pub pad: String,
    /// `title`, `classic`, `pcref`, `stick`, `role`, `-`.
    pub origin: String,
    /// For the check of the list in the tests alone. Where each key (slot order) comes from (column 9):
    /// `r` the default PC layout gives the action this key, `g` the classic PC layout's list does, `b`
    /// both, `0` another source. Two bindings share a key without a conflict
    /// only when it comes from the same layout in both (measured: the classic
    /// layout's F to enter and the default PC layout's F of the melee attack punched the car).
    #[cfg_attr(not(test), expect(dead_code))]
    pub key_from: [u8; 2],
    /// The title's contexts that have the action as their own (hash): two
    /// bindings are on together only if they share one.
    pub own_contexts: Vec<u32>,
    /// The pad sources of the action in the reference sets (hash of the
    /// mapping's source): "same pad button" only between bindings that
    /// share one of them.
    pub sources: Vec<u32>,
    /// The pad's digital buttons of all the action's sources, no axes
    /// (`botoes`, 14th column, optional): two bindings sharing one are the
    /// same pad button (the LB fires `TAB_LEFT` and `TAB_LEFT_ALT`).
    pub buttons: Vec<String>,
    /// The route of the binding's keys (column 15 (route)); `None`: everywhere.
    pub route: Option<Route>,
    /// The route by prompt (column 16 (route by prompt), `KEY:MARKER`): that key's
    /// slot goes only by the action's prompt on screen with the marker.
    pub prompt_route: Option<(u32, String)>,
    /// A SHARED route by prompt (column 16 `+KEY:MARKER`): with the prompt on
    /// screen the key goes only to this action, as any route by prompt; without
    /// it the slot stays on its key (and its context route) as if unrouted.
    pub prompt_shared: bool,
    /// The table's keys and the keys in use (after the user's file).
    pub defaults: [Option<u32>; 2],
    pub keys: [Option<u32>; 2],
}

/// The first line of the list of keys that cannot be read, and why.
pub(crate) fn keys_fault(text: &str) -> Option<String> {
    parse_default(text).1.into_iter().next()
}

/// The list's bindings, and its lines with something that cannot be read. A
/// key whose route cannot be read is none: it would work everywhere.
pub(super) fn parse_default(text: &str) -> (Vec<Binding>, Vec<String>) {
    let mut out = Vec::new();
    let mut bad = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 8 {
            bad.push(format!("line {}: {} columns", n + 1, f.len()));
            continue;
        }
        let id = f[1].trim();
        let (action, dir) = match id.split_once(':') {
            Some((a, "UP")) => (a, Dir::Up),
            Some((a, "DOWN")) => (a, Dir::Down),
            Some((a, "LEFT")) => (a, Dir::Left),
            Some((a, "RIGHT")) => (a, Dir::Right),
            Some(_) => {
                bad.push(format!("line {}: id {id}", n + 1));
                continue;
            }
            None => (id, Dir::Button),
        };
        let action_hash = match action.strip_prefix("0x") {
            Some(hex) => match u32::from_str_radix(hex, 16) {
                Ok(h) => h,
                Err(_) => {
                    bad.push(format!("line {}: hash {action}", n + 1));
                    continue;
                }
            },
            None => joaat(action),
        };
        let pad = f[5].trim().to_owned();
        let (axis, default_flags) = match pad.split_once('/') {
            Some((a, fl)) => (
                inputnames::param_by_name(a).unwrap_or(0),
                fl.parse::<u8>().unwrap_or(2),
            ),
            None => (0, 0),
        };
        let mut key = |s: &str| -> Option<u32> {
            let s = s.trim();
            if s.is_empty() {
                return None;
            }
            let k = parse_key(s).filter(|&k| is_bindable(k));
            if k.is_none() {
                bad.push(format!("line {}: key {s}", n + 1));
            }
            k
        };
        let mut defaults = [key(f[2]), key(f[3])];
        let column = |at: usize| f.get(at).map(|v| v.trim()).filter(|v| !v.is_empty());
        let mut route = None;
        match column(14).map(Route::parse).transpose() {
            Ok(read) => route = read,
            Err(why) => {
                bad.push(format!("line {}: route: {why}", n + 1));
                defaults = [None; 2];
            }
        }
        let mut prompt_route = None;
        match column(15).map(parse_prompt_route).transpose() {
            Ok(read) => prompt_route = read,
            Err(why) => {
                bad.push(format!("line {}: route by prompt: {why}", n + 1));
                defaults = [None; 2];
            }
        }
        out.push(Binding {
            group: f[0].trim().to_owned(),
            id: id.to_owned(),
            action: action.to_owned(),
            action_hash,
            dir,
            axis: if dir == Dir::Button { 0 } else { axis },
            default_flags,
            pad,
            origin: f[4].trim().to_owned(),
            key_from: f.get(8).map_or([b'0'; 2], |v| {
                let v = v.trim().as_bytes();
                if v == b"1" {
                    [b'r'; 2]
                } else {
                    [
                        v.first().copied().unwrap_or(b'0'),
                        v.get(1).copied().unwrap_or(b'0'),
                    ]
                }
            }),
            own_contexts: f
                .get(9)
                .map(|v| {
                    v.split(',')
                        .filter_map(|h| u32::from_str_radix(h.trim(), 16).ok())
                        .collect()
                })
                .unwrap_or_default(),
            sources: f
                .get(10)
                .map(|v| {
                    v.split(',')
                        .filter_map(|h| u32::from_str_radix(h.trim(), 16).ok())
                        .collect()
                })
                .unwrap_or_default(),
            buttons: f
                .get(13)
                .map(|v| {
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            route,
            prompt_route,
            prompt_shared: f.get(15).is_some_and(|v| v.trim().starts_with('+')),
            defaults,
            keys: defaults,
        });
    }
    (out, bad)
}

/// The rows of the list with what the title says of their actions: the
/// contexts that own each (`owners`), and its pad source among the active
/// mappings (`pads`: parameter and flags). How many rows were left out: a
/// direction of an action the title has on no stick; and how many keys: of a
/// route whose context the title does not tell.
pub(super) fn fit(
    list: &[Binding],
    owners: &dyn Fn(u32) -> Vec<u32>,
    pads: &dyn Fn(u32) -> Vec<(u32, u8)>,
) -> (Vec<Binding>, [usize; 2]) {
    let mut no_context = 0;
    let mut out = Vec::with_capacity(list.len());
    for b in list {
        let found = pads(b.action_hash);
        let axes: &[u32] = match b.dir {
            Dir::Button => &[],
            Dir::Left | Dir::Right => &[0x3010, 0x3012],
            Dir::Up | Dir::Down => &[0x3011, 0x3013],
        };
        let of = if axes.is_empty() {
            found.first()
        } else {
            found.iter().find(|(param, _)| axes.contains(param))
        };
        if !axes.is_empty() && of.is_none() {
            continue;
        }
        let mut b = b.clone();
        b.own_contexts = owners(b.action_hash);
        if let Some(mut route) = b.route.take() {
            if route.settle(owners) {
                b.route = Some(route);
            } else {
                // Without its route the key would work everywhere: none.
                for key in &mut b.keys {
                    if key.is_some_and(|k| route.applies_to(k)) {
                        *key = None;
                        no_context += 1;
                    }
                }
            }
        }
        (b.axis, b.default_flags, b.pad) = match of {
            None => (0, 0, String::new()),
            Some(&(param, flags)) => {
                let name = inputnames::param_label(param);
                match (0x3010..=0x3013).contains(&param) {
                    true => (
                        if axes.is_empty() { 0 } else { param },
                        flags,
                        format!("{name}/{flags}"),
                    ),
                    false => (0, 0, name),
                }
            }
        };
        out.push(b);
    }
    let no_stick = list.len() - out.len();
    (out, [no_stick, no_context])
}

/// The key of a pad button for an action the list does not name.
const BY_BUTTON: [(&str, &str); 14] = [
    ("PAD_R2", "MOUSE_LEFT"),
    ("PAD_L2", "MOUSE_RIGHT"),
    ("PAD_RUP", "KEY_E"),
    ("PAD_RLEFT", "KEY_R"),
    ("PAD_RDOWN", "KEY_SPACE"),
    ("PAD_RRIGHT", "KEY_F"),
    ("PAD_L1", "KEY_TAB"),
    ("PAD_R1", "KEY_Q"),
    ("PAD_L3", "KEY_LSHIFT"),
    ("PAD_R3", "KEY_C"),
    ("PAD_LUP", "KEY_UP"),
    ("PAD_LDOWN", "KEY_DOWN"),
    ("PAD_LLEFT", "KEY_LEFT"),
    ("PAD_LRIGHT", "KEY_RIGHT"),
];
/// And of the left stick's two halves; the right one is the mouse's.
const BY_STICK: [(&str, [(Dir, &str, &str); 2]); 2] = [
    (
        "PAD_LX",
        [(Dir::Left, "LEFT", "KEY_A"), (Dir::Right, "RIGHT", "KEY_D")],
    ),
    (
        "PAD_LY",
        [(Dir::Up, "UP", "KEY_W"), (Dir::Down, "DOWN", "KEY_S")],
    ),
];

/// An action without a name that got no key, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Disputed {
    pub action: u32,
    pub key: u32,
    /// The first listed action that has the key.
    pub with: u32,
    /// A context both are in.
    pub context: u32,
}

/// Rows for the title's actions (`owned`: each with the contexts that own it)
/// that the list does not name: the key that stands for the pad button the
/// title has the action on. Not where a listed action of another button has
/// that key in one of the action's contexts: one press would do two things
/// there that the pad keeps apart. Those stay without a key: the second value,
/// by each context they share. A list that names actions by their hash has them all, and
/// gets none of these.
pub(super) fn by_button(
    listed: &[Binding],
    owned: &[(u32, &[u32])],
    pads: &dyn Fn(u32) -> Vec<(u32, u8)>,
) -> (Vec<Binding>, Vec<Disputed>) {
    if listed.iter().any(|b| b.action.starts_with("0x")) {
        return (Vec::new(), Vec::new());
    }
    let mut disputed = Vec::new();
    let named: std::collections::HashSet<u32> = listed.iter().map(|b| b.action_hash).collect();
    let source = |b: &Binding| b.pad.split('/').next().unwrap_or("").to_owned();
    let mut out = Vec::new();
    for &(action, contexts) in owned.iter().filter(|(a, _)| !named.contains(a)) {
        let Some(&(param, flags)) = pads(action).first() else {
            continue;
        };
        let pad = inputnames::param_label(param);
        let stick = (0x3010..=0x3013).contains(&param);
        let halves: Vec<(Dir, String, &str)> = if stick {
            let of = BY_STICK.iter().find(|(axis, _)| *axis == pad);
            let of = of.into_iter().flat_map(|(_, halves)| halves);
            of.map(|&(dir, way, key)| (dir, format!("0x{action:08X}:{way}"), key))
                .collect()
        } else {
            let of = BY_BUTTON.iter().filter(|(button, _)| *button == pad);
            of.map(|&(_, key)| (Dir::Button, format!("0x{action:08X}"), key))
                .collect()
        };
        for (dir, id, key) in halves {
            let Some(key) = parse_key(key) else { continue };
            let others = || {
                let others = listed.iter().filter(|b| b.keys.contains(&Some(key)));
                others.filter(|b| source(b) != pad)
            };
            let shared = contexts.iter().filter_map(|c| {
                let with = others().find(|b| b.own_contexts.contains(c))?;
                Some(Disputed {
                    action,
                    key,
                    with: with.action_hash,
                    context: *c,
                })
            });
            let before = disputed.len();
            disputed.extend(shared);
            if disputed.len() != before {
                continue;
            }
            out.push(Binding {
                group: String::new(),
                id,
                action: format!("0x{action:08X}"),
                action_hash: action,
                dir,
                axis: if stick { param } else { 0 },
                default_flags: if stick { flags } else { 0 },
                pad: if stick {
                    format!("{pad}/{flags}")
                } else {
                    pad.clone()
                },
                origin: "role".to_owned(),
                key_from: [b'0'; 2],
                own_contexts: contexts.to_vec(),
                sources: Vec::new(),
                buttons: Vec::new(),
                route: None,
                prompt_route: None,
                prompt_shared: false,
                defaults: [Some(key), None],
                keys: [Some(key), None],
            });
        }
    }
    (out, disputed)
}

/// The name of a key, mouse button or wheel notch as the files have it.
#[cfg(test)]
pub(super) fn name_of(param: u32) -> String {
    if param == KEY_ESC_GAME {
        return "KEY_ESC_GAME(0xe8)".to_owned();
    }
    inputnames::param_label(param)
}

/// A key from a name: `KEY_SPACE`, `SPACE`, `Space`, `MOUSE_LEFT`, `W`.
pub fn parse_key(name: &str) -> Option<u32> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    let p =
        inputnames::param_by_name(n).or_else(|| inputnames::param_by_name(&format!("KEY_{n}")))?;
    (p < 0x100 || (MOUSE_FIRST..MOUSE_END).contains(&p)).then_some(p)
}

/// A key a binding can have: one a keyboard or mouse sends.
pub(super) fn is_bindable(param: u32) -> bool {
    (param < 0x100
        && ![KEY_ESC_GAME, crate::full::menumappings::NO_KEY].contains(&param)
        && !is_alias(param))
        || (MOUSE_FIRST..MOUSE_END).contains(&param)
}
