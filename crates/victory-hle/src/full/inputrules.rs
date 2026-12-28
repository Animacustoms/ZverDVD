//! Rules of the keyboard and mouse taken from the title's input-context
//! data (`crate::full::titledata`, build 1.0.2.1), not from lists of
//! screen names: per context, its game group (`GameMenu`, `Minigame`,
//! `GameMode`, `MAIN`...) and its OWN actions. The children of the game's
//! own contexts (group `MAIN`) are left out on purpose: through them `OnFoot`
//! holds the menu cancels and the cursor actions, and Esc would never be the
//! pause on foot.
//!
//! - [`esc_route`]: Esc is a screen's "back" when a context on now (not of
//!   group `MAIN`) has an action the key table binds to Esc that is not the
//!   pause, in its `Actions` or through its child contexts
//!   ; an action it only lets through
//!   (`AllowedActions`) does not count. Else Esc is the pause. The caller
//!   gives the contexts on and the table's Esc actions, so a rebind follows.
//! - [`reads_cursor`]: the context owns `INPUT_CURSOR_X` / `_ACCEPT`.
//! - [`menu_cursor_data`]: a screen where the mouse is let go: it
//!   reads the cursor; or it has no walking action of its own and is in
//!   `GameMenu`, or is a list menu (own up, down, accept and cancel) outside
//!   `MAIN`, `GameMode` and `Minigame`.
//!
//! From larp-macos (`crates/larp-hle/src/inputrules.rs`, GPL-3.0-or-later).

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicPtr, Ordering};

pub use crate::full::namehash::joaat;

/// One input context of the title.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// The game group, 0 for none.
    pub group: u32,
    /// Its own actions and those it lets through, without the disallowed.
    pub actions: Vec<u32>,
    children: Vec<u32>,
    /// Its own actions without the disallowed.
    own: Vec<u32>,
    disallowed: Vec<u32>,
}

/// How the lists of the player's tell a context the title has no name for: by
/// the actions it owns and those it does not (`@INPUT_A&INPUT_B&!INPUT_C`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sign {
    with: Vec<u32>,
    without: Vec<u32>,
}

impl Sign {
    fn parse(text: &str) -> Result<Sign, String> {
        let mut sign = Sign::default();
        for one in text.split('&').map(str::trim) {
            match one.strip_prefix('!') {
                Some(action) => sign.without.push(by_name(action)?),
                None => sign.with.push(by_name(one)?),
            }
        }
        if sign.with.is_empty() {
            return Err(format!("{text:?} names no action the context has"));
        }
        Ok(sign)
    }

    /// The contexts it is true of; `owners`: those that own an action.
    pub(crate) fn contexts(&self, owners: &dyn Fn(u32) -> Vec<u32>) -> Vec<u32> {
        let mut out = owners(self.with[0]);
        for &action in &self.with[1..] {
            let these = owners(action);
            out.retain(|c| these.contains(c));
        }
        for &action in &self.without {
            let these = owners(action);
            out.retain(|c| !these.contains(c));
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> String {
        let with = self.with.iter().map(|a| format!("{a:08X}"));
        let without = self.without.iter().map(|a| format!("!{a:08X}"));
        format!("@{}", with.chain(without).collect::<Vec<_>>().join("&"))
    }
}

/// Our own words for the places our list of keys tells a key by, with the
/// title's names for them.
const PLACES: [(&str, u32); 3] = [
    ("on_foot", joaat("OnFoot")),
    ("in_vehicle", joaat("InVehicle")),
    ("target_lock", joaat("InteractionLockOn")),
];

/// One of [`PLACES`], a name's hash, or a hash as it is. A name starts with a
/// capital letter, as all the title's do.
fn by_name(name: &str) -> Result<u32, String> {
    if let Some(&(_, place)) = PLACES.iter().find(|(word, _)| *word == name) {
        return Ok(place);
    }
    match u32::from_str_radix(name, 16) {
        Ok(hash) if name.len() == 8 => Ok(hash),
        _ if name.starts_with(|c: char| c.is_ascii_uppercase()) => Ok(joaat(name)),
        _ => Err(format!("{name:?} is no name and no hash")),
    }
}

/// `OnFoot,1234ABCD,@INPUT_B`: the contexts by name or hash, and the signs.
/// One part that cannot be read spoils them all: without it a key would work
/// where the list does not want it.
pub(crate) fn named_contexts(text: &str) -> Result<(Vec<u32>, Vec<Sign>), String> {
    let (mut contexts, mut signs) = (Vec::new(), Vec::new());
    for one in text.split(',').map(str::trim) {
        match one.strip_prefix('@') {
            Some(sign) => signs.push(Sign::parse(sign)?),
            None => contexts.push(by_name(one)?),
        }
    }
    Ok((contexts, signs))
}

/// What the rules know of the title's contexts.
#[derive(Default)]
pub(crate) struct Data {
    contexts: HashMap<u32, Context>,
    /// Each context's effective actions as the title works them out: its own,
    /// plus its children's effective ones, minus its disallowed ones
    /// (`AllowedActions` is not part of it). Sorted.
    effective: HashMap<u32, Vec<u32>>,
    /// The contexts that own each action, sorted.
    owners: HashMap<u32, Vec<u32>>,
    /// The list of the mouse's axes, with these contexts.
    axes: Vec<AxisRow>,
    /// The contexts where the title reads a row's axis as the stick's
    /// POSITION, and those of them that want the left button held.
    position: Vec<u32>,
    click: Vec<u32>,
}

impl Data {
    fn of(contexts: HashMap<u32, Context>) -> Self {
        fn eff(
            c: u32,
            of: &HashMap<u32, Context>,
            memo: &mut HashMap<u32, Vec<u32>>,
            path: &mut Vec<u32>,
        ) -> Vec<u32> {
            if let Some(s) = memo.get(&c) {
                return s.clone();
            }
            let Some(node) = of.get(&c) else {
                return Vec::new();
            };
            if path.contains(&c) {
                return Vec::new();
            }
            path.push(c);
            let mut s = node.own.clone();
            for &ch in &node.children {
                s.extend(eff(ch, of, memo, path));
            }
            s.retain(|a| !node.disallowed.contains(a));
            s.sort_unstable();
            s.dedup();
            path.pop();
            memo.insert(c, s.clone());
            s
        }
        let mut keys: Vec<u32> = contexts.keys().copied().collect();
        keys.sort_unstable();
        let mut effective = HashMap::new();
        let mut owners: HashMap<u32, Vec<u32>> = HashMap::new();
        for c in keys {
            eff(c, &contexts, &mut effective, &mut Vec::new());
            for &a in &contexts[&c].own {
                let list = owners.entry(a).or_default();
                if list.last() != Some(&c) {
                    list.push(c);
                }
            }
        }
        let mut out = Self {
            contexts,
            effective,
            owners,
            ..Self::default()
        };
        let lines = crate::full::lists::get().axes.lines();
        let rows = lines.filter_map(|l| parse_axis_row(l, &|a| out.owners(a).to_vec()));
        out.axes = rows.collect();
        for row in &out.axes {
            let (AxisMode::Position(list) | AxisMode::ClickPosition(list)) = &row.mode else {
                continue;
            };
            let click = matches!(row.mode, AxisMode::ClickPosition(_));
            for &c in list {
                if !out.position.contains(&c) {
                    out.position.push(c);
                }
                if click && !out.click.contains(&c) {
                    out.click.push(c);
                }
            }
        }
        out
    }

    pub(crate) fn len(&self) -> usize {
        self.contexts.len()
    }

    /// One of the game's own contexts (group `MAIN`: on foot, in a vehicle).
    pub(crate) fn is_base(&self, hash: u32) -> bool {
        self.contexts
            .get(&hash)
            .is_some_and(|c| c.group == GROUP_MAIN)
    }

    /// A child of one of those.
    fn is_under_base(&self, hash: u32) -> bool {
        let mut base = self.contexts.values().filter(|c| c.group == GROUP_MAIN);
        base.any(|c| c.children.contains(&hash))
    }

    /// The contexts that own `action`.
    pub(crate) fn owners(&self, action: u32) -> &[u32] {
        self.owners.get(&action).map_or(&[], Vec::as_slice)
    }

    /// Every action that some context owns, with those contexts, by hash.
    pub(crate) fn owned(&self) -> Vec<(u32, &[u32])> {
        let mut out: Vec<_> = self.owners.iter().map(|(&a, c)| (a, &c[..])).collect();
        out.sort_unstable();
        out
    }

    /// As larp's tables have a context: its group and actions; its children,
    /// own and disallowed actions.
    pub(crate) fn row(&self, hash: u32) -> Option<crate::full::sample::Row> {
        let c = self.contexts.get(&hash)?;
        Some(crate::full::sample::Row {
            all: Some((c.group, c.actions.clone())),
            tree: Some([c.children.clone(), c.own.clone(), c.disallowed.clone()]),
        })
    }
}

/// The rules of the contexts as the title loaded them.
pub(crate) fn of_title(contexts: &[crate::full::titledata::Context]) -> Data {
    let one = |c: &crate::full::titledata::Context| {
        let without = |lists: [&[u32]; 2]| {
            let mut out: Vec<u32> = Vec::new();
            for &a in lists.into_iter().flatten() {
                if a != 0 && !out.contains(&a) && !c.disallowed.contains(&a) {
                    out.push(a);
                }
            }
            out
        };
        Context {
            group: c.group,
            actions: without([&c.actions, &c.allowed]),
            children: c.children.clone(),
            own: without([&c.actions, &[]]),
            disallowed: c.disallowed.clone(),
        }
    };
    Data::of(contexts.iter().map(|c| (c.hash, one(c))).collect())
}

/// The newest data, from [`Box::leak`], or null. An older one stays for
/// whoever reads it: the title loads its few files of contexts once.
static DATA: AtomicPtr<Data> = AtomicPtr::new(std::ptr::null_mut());

/// The title has these contexts now.
pub(crate) fn set(contexts: &[crate::full::titledata::Context]) {
    // Release: whoever finds the pointer finds what is behind it.
    DATA.store(Box::leak(Box::new(of_title(contexts))), Ordering::Release);
}

/// What is known; nothing before the title loaded its contexts.
pub(crate) fn data() -> &'static Data {
    static NONE: LazyLock<Data> = LazyLock::new(Data::default);
    #[cfg(test)]
    if let Some(data) = tests::sample_data() {
        return data;
    }
    // SAFETY: null, or a leaked box nobody writes to or frees.
    unsafe { DATA.load(Ordering::Acquire).as_ref() }.unwrap_or_else(|| &NONE)
}

pub fn context(hash: u32) -> Option<&'static Context> {
    data().contexts.get(&hash)
}

const GROUP_GAME_MENU: u32 = joaat("GameMenu");
const GROUP_MAIN: u32 = joaat("MAIN");
const GROUP_GAME_MODE: u32 = joaat("GameMode");
const GROUP_MINIGAME: u32 = joaat("Minigame");
const CURSOR_ACTIONS: [u32; 2] = [joaat("INPUT_CURSOR_X"), joaat("INPUT_CURSOR_ACCEPT")];
const WALKING: [u32; 2] = [joaat("INPUT_MOVE_LR"), joaat("INPUT_MOVE_UD")];
const LIST_GAME_MENU: [u32; 4] = [
    joaat("INPUT_GAME_MENU_UP"),
    joaat("INPUT_GAME_MENU_DOWN"),
    joaat("INPUT_GAME_MENU_ACCEPT"),
    joaat("INPUT_GAME_MENU_CANCEL"),
];
const LIST_FRONTEND: [u32; 4] = [
    joaat("INPUT_FRONTEND_UP"),
    joaat("INPUT_FRONTEND_DOWN"),
    joaat("INPUT_FRONTEND_ACCEPT"),
    joaat("INPUT_FRONTEND_CANCEL"),
];

/// What says yes in a menu.
const ACCEPT: [u32; 2] = [
    joaat("INPUT_GAME_MENU_ACCEPT"),
    joaat("INPUT_FRONTEND_ACCEPT"),
];
/// The player still moves the character where one of these is on, whatever
/// else the context has: the mouse stays the camera's.
const IN_PLAY: [u32; 6] = [
    joaat("INPUT_ENTER"),
    joaat("INPUT_VEH_EXIT"),
    joaat("INPUT_SPRINT"),
    joaat("INPUT_SWITCH_CHARACTER"),
    // The phone's camera, and a thing turned in the hand: the mouse aims.
    joaat("INPUT_CELLPHONE_ZOOM"),
    joaat("INPUT_INSPECT_LR"),
];

/// The title reads the mouse pointer in this context (its own
/// `INPUT_CURSOR_X` or `INPUT_CURSOR_ACCEPT`).
pub fn reads_cursor(hash: u32) -> bool {
    context(hash).is_some_and(|c| c.actions.iter().any(|a| CURSOR_ACTIONS.contains(a)))
}

/// Why the mouse is let go in this context (`None`: not a menu).
pub fn menu_cursor_data(hash: u32) -> Option<&'static str> {
    let c = context(hash)?;
    // What the title puts beside being on foot or in a vehicle is no screen,
    // unless it reads the pointer.
    let beside_play = !reads_cursor(hash) && data().is_under_base(hash);
    menu_reason(c).filter(|_| !beside_play)
}

fn menu_reason(c: &Context) -> Option<&'static str> {
    let has = |set: &[u32]| c.actions.iter().any(|a| set.contains(a));
    if has(&CURSOR_ACTIONS) {
        return Some("reads the cursor (INPUT_CURSOR_*)");
    }
    if c.actions.iter().any(|a| WALKING.contains(a)) {
        return None;
    }
    if !has(&ACCEPT) || has(&IN_PLAY) {
        return None;
    }
    if c.group == GROUP_GAME_MENU {
        return Some("game group GameMenu");
    }
    let all = |set: &[u32; 4]| set.iter().all(|a| c.actions.contains(a));
    if (all(&LIST_GAME_MENU) || all(&LIST_FRONTEND))
        && ![GROUP_MAIN, GROUP_GAME_MODE, GROUP_MINIGAME].contains(&c.group)
    {
        return Some("list menu (own up, down, accept and cancel)");
    }
    None
}

/// The context is a menu's by the title's data ([`menu_cursor_data`]) and no
/// minigame. The interface's own list of its menus was not found in memory:
/// this knows ten of the twelve larp-macos measured.
pub fn ui_menu_context(hash: u32) -> bool {
    menu_cursor_data(hash).is_some() && !plays_as_minigame(hash)
}

/// A list that would be a menu, but the mouse is not let go: the player may
/// still be in control there. Only the game can tell; the check counts them
/// (`crate::full::check`).
pub(crate) fn doubtful_menu(hash: u32) -> bool {
    context(hash).is_some_and(|c| {
        !ui_menu_context(hash)
            && !plays_as_minigame(hash)
            && LIST_GAME_MENU.iter().all(|a| c.actions.contains(a))
    })
}

/// Why Esc is a screen's "back" now: the context on and its action (its own
/// or one of its child contexts').
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EscCancel {
    pub context: u32,
    pub action: u32,
}

/// The context is one of the game's own (group `MAIN`: on foot, in a
/// vehicle). Also read by the routes by context (`crate::full::keymap`: a context
/// on top of these wins over a route that only the base contexts turn off).
pub(crate) fn is_main(hash: u32) -> bool {
    data().is_base(hash)
}

/// The context is a minigame's (group `Minigame`): Esc's "back" by the pad's B
/// ([`context_back`]) and the triggers' partial pressure (`crate::full::triggerpressure`).
pub(crate) fn is_minigame(hash: u32) -> bool {
    context(hash).is_some_and(|c| c.group == GROUP_MINIGAME)
}

/// A context that plays as a minigame for Esc's "back" by the script's B: of the `Minigame`
/// group, or outside it with an own `INPUT_MINIGAME_*` action (the touch swipes of the
/// interactions left out) and not a child of the game's own contexts: the vault is outside the
/// group, owns `INPUT_MINIGAME_MOVE_LR`, and its B is the script's.
pub(crate) fn plays_as_minigame(ctx: u32) -> bool {
    let Some(c) = context(ctx) else { return false };
    if c.group == GROUP_MINIGAME {
        return true;
    }
    let own_minigame = c
        .actions
        .iter()
        .any(|a| crate::full::keymap::minigame_actions().contains(a));
    let under_main = data().is_under_base(ctx);
    own_minigame && !is_main(ctx) && !under_main
}

/// A context's Esc "back": in its own `Actions` (`through_children` false)
/// or through its child contexts (true). `None` for the game's own contexts.
///
/// A script's pad mirror on Esc (`INPUT_SCRIPT_RRIGHT`, the pad's B the
/// scripts read: `crate::full::keymap::script_pad_action`) is a "back" only in a
/// minigame's context ([`plays_as_minigame`]); the lock-on, `NoPlayerControl`
/// and the menus that also list that action keep their own rule.
fn context_back(
    ctx: u32,
    through_children: bool,
    is_esc_cancel: &impl Fn(u32) -> bool,
) -> Option<u32> {
    if is_main(ctx) {
        return None;
    }
    let data = data();
    let node = data.contexts.get(&ctx)?;
    let minigame = plays_as_minigame(ctx);
    let back =
        |a: u32| is_esc_cancel(a) && (minigame || !crate::full::keymap::script_pad_action(a));
    if !through_children {
        return node.own.iter().copied().find(|&a| back(a));
    }
    node.children
        .iter()
        .filter(|&&ch| !is_main(ch))
        .filter_map(|ch| data.effective.get(ch))
        .flat_map(|actions| actions.iter().copied())
        .find(|&a| back(a) && !node.disallowed.contains(&a))
}

/// Where Esc goes. `active`: the contexts on now (in the order the reason is
/// looked for); `is_esc_cancel(action)`: the table binds Esc to the action
/// and it is not the pause. `None`: Esc is the pause.
///
/// A context on gives Esc a "back" when the action is in its `Actions` or
/// reaches it through its child contexts, as the title works out a
/// context's actions (own + children - disallowed): one has only
/// `ACTION_INTERACT` of its own, its exit comes from its child.
/// Contexts with their own "back" are looked for first (so a menu over such
/// a context keeps its own cancel as the reason).
///
/// No "back":
/// - the contexts of the game itself (group `MAIN`: on foot, in a vehicle)
///   and their children: there Esc is the pause. An interaction's exit that
///   the title also lists as an own action of `OnFoot` is a "back" only
///   through the interaction's own context;
/// - an action a context only lets through (`AllowedActions`): the
///   notification banner and the multi-input interactions let
///   the pad's B through to what is below, they do not take it.
pub fn esc_route(active: &[u32], is_esc_cancel: impl Fn(u32) -> bool) -> Option<EscCancel> {
    [false, true].into_iter().find_map(|through_children| {
        active.iter().find_map(|&ctx| {
            context_back(ctx, through_children, &is_esc_cancel).map(|action| EscCancel {
                context: ctx,
                action,
            })
        })
    })
}

// ---------------------------------------------------------------------------
// The mouse axes (`crate::full::lists`).
// ---------------------------------------------------------------------------

/// The right-stick axes of the contexts that switch the camera off (the
/// stick minigames) and the aircraft's pitch and roll, fed by the mouse:
/// `action`, `X|Y`, contexts (hashes), mode (`delta`, `position:<hashes>`,
/// `flight`), tab-separated.

/// The mouse's axis a row takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAxis {
    X,
    Y,
}

/// How the title reads a row's axis.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AxisMode {
    /// As a motion.
    Delta,
    /// As the stick's POSITION in these contexts (a subset of the row's).
    Position(Vec<u32>),
    /// As the stick's POSITION in these contexts, sent only while the left
    /// button is held (0 when it is up): a twin-stick aim whose stick is also
    /// the trigger (`position-click:`, the arcade minigame).
    ClickPosition(Vec<u32>),
    /// The aircraft's pitch and roll, from the pilot's seat.
    Flight,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AxisRow {
    pub action: &'static str,
    pub axis: MouseAxis,
    pub contexts: Vec<u32>,
    pub mode: AxisMode,
}

/// The contexts of a list's column; a sign may be that of several here.
/// ([`axes_fault`] refused a column that cannot be read.)
fn told(text: &str, owners: &dyn Fn(u32) -> Vec<u32>) -> Vec<u32> {
    let (mut contexts, signs) = named_contexts(text).unwrap_or_default();
    for c in signs.iter().flat_map(|s| s.contexts(owners)) {
        if !contexts.contains(&c) {
            contexts.push(c);
        }
    }
    contexts
}

/// The first line of the axes' list that cannot be read, and why.
pub(crate) fn axes_fault(text: &str) -> Option<String> {
    let fault = |line: &str| -> Result<(), String> {
        let f: Vec<&str> = line.split('\t').map(str::trim).collect();
        if f[0].is_empty() {
            return Err("no action".into());
        }
        if !matches!(f.get(1), Some(&("X" | "Y"))) {
            return Err("the axis is neither X nor Y".into());
        }
        if let Some(contexts) = f.get(2).filter(|c| !c.is_empty()) {
            named_contexts(contexts)?;
        }
        let mode = f.get(3).copied().unwrap_or_default();
        match mode.split_once(':') {
            Some(("position" | "position-click", contexts)) => named_contexts(contexts).map(|_| ()),
            None if ["", "delta", "flight"].contains(&mode) => Ok(()),
            _ => Err(format!("{mode:?} is no kind of axis")),
        }
    };
    let lines = text.lines().enumerate();
    lines
        .filter(|(_, l)| !l.starts_with('#') && !l.trim().is_empty())
        .find_map(|(n, l)| Some(format!("line {}: {}", n + 1, fault(l).err()?)))
}

/// One line of the table (`None`: a comment, a blank line or not a row).
fn parse_axis_row(line: &'static str, owners: &dyn Fn(u32) -> Vec<u32>) -> Option<AxisRow> {
    if line.starts_with('#') || line.trim().is_empty() {
        return None;
    }
    let f: Vec<&'static str> = line.split('\t').collect();
    let axis = match f.get(1).map(|s| s.trim()) {
        Some("X") => MouseAxis::X,
        Some("Y") => MouseAxis::Y,
        _ => return None,
    };
    let action = f[0].trim();
    if action.is_empty() {
        return None;
    }
    let contexts = f.get(2).map(|v| told(v, owners)).unwrap_or_default();
    let mode = match f.get(3).map(|m| m.trim()) {
        Some("flight") => AxisMode::Flight,
        Some(m) if m.starts_with("position:") => AxisMode::Position(
            told(&m["position:".len()..], owners)
                .into_iter()
                .filter(|h| contexts.contains(h))
                .collect(),
        ),
        Some(m) if m.starts_with("position-click:") => AxisMode::ClickPosition(
            told(&m["position-click:".len()..], owners)
                .into_iter()
                .filter(|h| contexts.contains(h))
                .collect(),
        ),
        _ => AxisMode::Delta,
    };
    Some(AxisRow {
        action,
        axis,
        contexts,
        mode,
    })
}

/// The rows of the mouse axes' list, with the contexts the title has now.
pub fn mouse_axis_rows() -> &'static [AxisRow] {
    &data().axes
}

/// The same before there are contexts: their actions, axes and kinds only.
pub fn axis_lines() -> &'static [AxisRow] {
    static ROWS: LazyLock<Vec<AxisRow>> = LazyLock::new(|| {
        let lines = crate::full::lists::get().axes.lines();
        lines
            .filter_map(|l| parse_axis_row(l, &|_| Vec::new()))
            .collect()
    });
    &ROWS
}

/// A context whose own right-stick axes take the mouse: a stick minigame
/// (a row that is not the aircraft's).
pub fn is_mouse_axis_context(hash: u32) -> bool {
    mouse_axis_rows()
        .iter()
        .any(|r| r.mode != AxisMode::Flight && r.contexts.contains(&hash))
}

/// The contexts where the title reads a row's axis as the stick's POSITION
/// (there the mouse moves a centred stick, not a motion).
pub fn mouse_axis_position_contexts() -> &'static [u32] {
    &data().position
}

/// The position contexts whose stick is sent only while the left button is
/// held (`position-click:`): a twin-stick aim, where the stick is also the
/// trigger (the arcade minigame reads `INPUT_LOOK_LR` != 0 as
/// "aim and fire").
pub fn mouse_axis_click_contexts() -> &'static [u32] {
    &data().click
}

/// The camera's look actions (`INPUT_LOOK_LR/UD`) carry the centred stick
/// in this position context: there the camera's look node must run the
/// title's stick code (a held position, not a motion).
pub fn look_is_position(context: u32) -> bool {
    context != 0
        && mouse_axis_rows().iter().any(|r| {
            matches!(r.action, "INPUT_LOOK_LR" | "INPUT_LOOK_UD")
                && matches!(&r.mode, AxisMode::Position(h) | AxisMode::ClickPosition(h) if h.contains(&context))
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::full::sample::{id, needs_sample, sample};

    /// The rules of larp's tables, where they are there.
    pub(crate) fn sample_data() -> Option<&'static Data> {
        static DATA: LazyLock<Option<Data>> = LazyLock::new(|| {
            let one = |r: &crate::full::sample::Row| {
                let (group, actions) = r.all.clone().unwrap_or_default();
                let [children, own, disallowed] = r.tree.clone().unwrap_or_default();
                Context {
                    group,
                    actions,
                    children,
                    own,
                    disallowed,
                }
            };
            let of = &sample()?.contexts;
            Some(Data::of(of.iter().map(|(&h, r)| (h, one(r))).collect()))
        });
        DATA.as_ref()
    }

    fn listed(tree: bool) -> Vec<u32> {
        let all = sample().expect("the sample").contexts.iter();
        all.filter(|(_, r)| {
            if tree {
                r.tree.is_some()
            } else {
                r.all.is_some()
            }
        })
        .map(|(&h, _)| h)
        .collect()
    }

    /// Without the sample: the rules on made-up contexts, the way the title
    /// hands them over.
    #[test]
    fn the_rules_come_from_what_the_title_loaded() {
        use crate::full::titledata::Context as Loaded;
        let data = of_title(&[
            Loaded {
                hash: 1,
                group: 9,
                actions: vec![10, 11, 11],
                allowed: vec![12, 13],
                disallowed: vec![11, 13, 21],
                children: vec![2],
            },
            Loaded {
                hash: 2,
                actions: vec![20, 21],
                // Back to its parent: this must end.
                children: vec![1],
                ..Loaded::default()
            },
        ]);
        let one = &data.contexts[&1];
        assert_eq!(
            (one.group, &one.actions[..], &one.own[..]),
            (9, &[10, 12][..], &[10][..])
        );
        assert_eq!(data.effective[&1], [10, 20]);
        assert_eq!(data.owners(20), [2]);
        assert_eq!(data.owners(11), [0; 0]);
        assert_eq!(data.len(), 2);
    }

    /// The actions the default key table binds to Esc, the two pauses left
    /// out (what the key table gives the rule; its own tests check this list).
    pub(crate) fn esc_cancel_actions() -> [u32; 14] {
        [
            joaat("INPUT_MINIGAME_QUIT"),
            joaat("INPUT_QUIT"),
            joaat("INPUT_FRONTEND_CANCEL"),
            joaat("INPUT_FRONTEND_RRIGHT"),
            joaat("INPUT_MAP_MENU_CANCEL"),
            joaat("INPUT_GAME_MENU_CANCEL"),
            joaat("INPUT_CAMERA_BACK"),
            joaat("INPUT_CELLPHONE_CANCEL"),
            joaat("INPUT_FEED_MESSAGE_BACK"),
            joaat("INPUT_FRONTEND_KEYMAPPING_CANCEL"),
            joaat("INPUT_REPLAY_TOGGLE_TIMELINE"),
            joaat("INPUT_SCRIPT_RRIGHT"),
            id("pad B of a menu"),
            // The desk interaction's exit (pad B; also an own action of `OnFoot`).
            id("desk exit"),
        ]
    }

    fn esc_actions() -> Vec<u32> {
        esc_cancel_actions().to_vec()
    }

    fn route(active: &[u32]) -> Option<EscCancel> {
        let esc = esc_actions();
        esc_route(active, |a| esc.contains(&a))
    }

    const ON_FOOT: u32 = joaat("OnFoot");
    /// The social feed menu's context (its name is left out of the data).
    fn feed_menu() -> u32 {
        id("feed")
    }
    const IN_VEHICLE: u32 = joaat("InVehicle");

    #[test]
    fn the_kept_contexts_and_the_rule_for_the_rest() {
        needs_sample!();
        assert!(!listed(false).is_empty());
        // A context left out is one every rule reads as no context: each
        // kept one has an action or is in GameMenu.
        assert!(
            listed(false)
                .into_iter()
                .filter_map(context)
                .all(|c| !c.actions.is_empty() || c.group == GROUP_GAME_MENU)
        );
        let shop = context(joaat("ShopCatalogue")).expect("ShopCatalogue");
        assert_eq!(shop.group, GROUP_GAME_MENU);
        assert!(shop.actions.contains(&joaat("INPUT_GAME_MENU_CANCEL")));
    }

    #[test]
    fn the_hash_is_the_titles() {
        assert_eq!(joaat("gamemenu"), joaat("GameMenu"));
    }

    #[test]
    fn the_pause_is_not_a_back() {
        for pause in ["INPUT_FRONTEND_PAUSE", "INPUT_FRONTEND_PAUSE_ALTERNATE"] {
            assert!(!esc_cancel_actions().contains(&joaat(pause)), "{pause}");
        }
    }

    /// Esc in the drill's context (group `Minigame`) is its own B (`INPUT_SCRIPT_RRIGHT`, its quit), not the
    /// pause; on foot it stays the pause, and the contexts outside the minigames
    /// that also list that action (lock-on, `NoPlayerControl`) do not take Esc for it.
    #[test]
    fn esc_quits_a_minigame_by_its_b_and_stays_the_pause_elsewhere() {
        needs_sample!();
        let drill = id("drill");
        let b = joaat("INPUT_SCRIPT_RRIGHT");
        assert_eq!(
            route(&[ON_FOOT, drill]),
            Some(EscCancel {
                context: drill,
                action: b
            })
        );
        assert_eq!(route(&[ON_FOOT]), None);
        // Every context outside the minigames that lists the B as its own action
        // (taken from the tree, not named by hand) leaves Esc to its other rules.
        let others = data().owners(b).iter().copied();
        let others: Vec<u32> = others.filter(|&c| !plays_as_minigame(c)).collect();
        assert!(
            !others.is_empty(),
            "some context outside the minigames lists the B"
        );
        for other in others {
            assert_ne!(
                route(&[ON_FOOT, other]).map(|e| e.action),
                Some(b),
                "{other:#x}: not the minigame's B"
            );
        }
    }

    /// the vault is outside the `Minigame` group but owns `INPUT_MINIGAME_MOVE_LR`; its B
    /// (the script's) is Esc's back. A
    /// child of `OnFoot` with minigame actions (the child of OnFoot) and `NoPlayerControl` are not minigames.
    #[test]
    fn a_context_with_minigame_actions_outside_the_group_quits_by_its_b() {
        needs_sample!();
        let vault = id("vault");
        let b = joaat("INPUT_SCRIPT_RRIGHT");
        assert!(plays_as_minigame(vault));
        assert_eq!(route(&[ON_FOOT, vault]).map(|e| e.action), Some(b));
        assert!(
            !plays_as_minigame(id("child of OnFoot")),
            "a child of OnFoot"
        );
        assert!(!plays_as_minigame(joaat("NoPlayerControl")));
        assert!(!plays_as_minigame(ON_FOOT));
    }

    /// An interaction's context (the desk) on top of `OnFoot`; its exit (pad B) is Esc's "back",
    /// while `OnFoot` alone, which also lists that exit, keeps the pause.
    #[test]
    fn esc_leaves_the_desk_and_stays_the_pause_on_foot() {
        needs_sample!();
        let desk = id("desk");
        assert_eq!(
            route(&[desk, ON_FOOT]),
            Some(EscCancel {
                context: desk,
                action: id("desk exit")
            })
        );
        assert_eq!(
            route(&[ON_FOOT, desk]),
            Some(EscCancel {
                context: desk,
                action: id("desk exit")
            })
        );
        assert_eq!(route(&[ON_FOOT]), None);
    }

    /// A shop (ShopCatalogue and NoPlayerControl, both asked for every
    /// frame): Esc is the shop's cancel.
    #[test]
    fn esc_in_the_shop_is_the_shops_cancel() {
        needs_sample!();
        let r = route(&[ON_FOOT, joaat("NoPlayerControl"), joaat("ShopCatalogue")]);
        assert_eq!(
            r,
            Some(EscCancel {
                context: joaat("ShopCatalogue"),
                action: joaat("INPUT_GAME_MENU_CANCEL")
            })
        );
    }

    /// `esc_route` on its own, with the predicate given directly: the first
    /// context of `active` with an action the predicate takes wins; a context
    /// whose cancel is not bound is passed over; nothing bound is the pause.
    #[test]
    fn esc_route_follows_the_order_and_the_binding() {
        needs_sample!();
        let shop = joaat("ShopCatalogue");
        let map = joaat("map");
        let game_cancel = joaat("INPUT_GAME_MENU_CANCEL");
        let map_cancel = joaat("INPUT_MAP_MENU_CANCEL");
        let both = |a: u32| a == game_cancel || a == map_cancel;

        // Both cancels bound: the first context in `active` gives its own.
        assert_eq!(
            esc_route(&[shop, map], both),
            Some(EscCancel {
                context: shop,
                action: game_cancel
            })
        );
        assert_eq!(
            esc_route(&[map, shop], both),
            Some(EscCancel {
                context: map,
                action: map_cancel
            })
        );

        // The shop still first, only the map's cancel bound (a rebind): the
        // shop has nothing bound, so Esc falls through to the map.
        assert_eq!(
            esc_route(&[shop, map], |a| a == map_cancel),
            Some(EscCancel {
                context: map,
                action: map_cancel
            })
        );

        // A predicate that takes neither: no context, Esc is the pause.
        assert_eq!(esc_route(&[shop, map], |_| false), None);
    }

    /// The menus that worked before keep their back.
    #[test]
    fn esc_in_the_old_menus_is_still_back() {
        needs_sample!();
        let front = route(&[ON_FOOT, joaat("FrontendMenu")]).map(|r| r.action);
        assert!(
            front == Some(joaat("INPUT_FRONTEND_CANCEL"))
                || front == Some(joaat("INPUT_FRONTEND_RRIGHT")),
            "{front:x?}"
        );
        assert_eq!(
            route(&[ON_FOOT, joaat("map")]).map(|r| r.action),
            Some(joaat("INPUT_MAP_MENU_CANCEL"))
        );
        assert_eq!(
            route(&[ON_FOOT, id("message")]).map(|r| r.action),
            Some(joaat("INPUT_FEED_MESSAGE_BACK"))
        );
        for menu in [
            "GameMenu",
            "Wardrobe",
            "LobbyMenu",
            "InspectItem",
            "DocumentMenus",
        ] {
            assert!(route(&[ON_FOOT, joaat(menu)]).is_some(), "{menu}");
        }
        assert!(route(&[ON_FOOT, feed_menu()]).is_some());
    }

    /// Every set of contexts MEASURED on in play without a screen
    /// (`keymap_contexts.tsv`, the requests of the logs)
    /// keeps Esc for the pause.
    #[test]
    fn esc_in_play_is_the_pause() {
        needs_sample!();
        let sets: [&[u32]; 13] = [
            &[ON_FOOT],
            &[IN_VEHICLE],
            &[joaat("NoPlayerControl")],
            &[ON_FOOT, joaat("InteractionLockOn")],
            &[ON_FOOT, joaat("PrecisionAimContext")],
            &[ON_FOOT, joaat("PrecisionAimContext"), id("aiming")],
            &[ON_FOOT, id("aiming")],
            &[IN_VEHICLE, id("radar mode")],
            &[IN_VEHICLE, joaat("InteractionLockOn")],
            &[ON_FOOT, id("slim jim")],
            &[IN_VEHICLE, id("lockpick")],
            &[
                ON_FOOT,
                id("weapon wheel"),
                id("context 1"),
                id("context 2"),
                id("context 3"),
            ],
            &[id("parachute fall"), ON_FOOT, joaat("PARACHUTE")],
        ];
        for set in sets {
            assert_eq!(route(set), None, "{set:08x?}");
        }
    }

    /// A context with its exit by its child, over `OnFoot`: its exit is `INPUT_GAME_MENU_CANCEL`,
    /// which it has only through its child. Esc is its exit, not
    /// the pause; the pause menu opened over it keeps its own cancel as reason.
    #[test]
    fn esc_leaves_a_context_through_its_child_context() {
        needs_sample!();
        let parent = id("exit by its child");
        let cancel = joaat("INPUT_GAME_MENU_CANCEL");
        assert!(!owns_by_tree(parent, cancel));
        assert!(owns_by_tree(id("the exit child"), cancel));
        assert_eq!(
            route(&[ON_FOOT, parent]),
            Some(EscCancel {
                context: parent,
                action: cancel
            })
        );
        assert_eq!(
            route(&[parent, ON_FOOT]),
            Some(EscCancel {
                context: parent,
                action: cancel
            })
        );
        let front = route(&[ON_FOOT, parent, joaat("FrontendMenu")]).map(|r| r.context);
        assert_eq!(front, Some(joaat("FrontendMenu")));
    }

    /// The notification banner: a HUD overlay that only lets the pad's B through (`AllowedActions`); Esc
    /// stays the pause, on foot and in a vehicle. The same for the
    /// multi-input interactions, which also only let B through.
    #[test]
    fn esc_is_the_pause_under_the_notification_banner() {
        needs_sample!();
        let banner = id("banner");
        assert!(
            context(banner).is_some_and(|c| c.actions.contains(&joaat("INPUT_GAME_MENU_CANCEL")))
        );
        assert_eq!(route(&[ON_FOOT, banner]), None);
        assert_eq!(route(&[IN_VEHICLE, banner]), None);
        assert_eq!(
            route(&[ON_FOOT, joaat("InteractionMultiInputRightTrigger")]),
            None
        );
        assert_eq!(
            route(&[ON_FOOT, joaat("InteractionMultiInputRightTriggerActiveUse")]),
            None
        );
        // A screen opened while the banner is up keeps its back.
        assert_eq!(
            route(&[ON_FOOT, banner, joaat("FrontendMenu")]).map(|r| r.context),
            Some(joaat("FrontendMenu"))
        );
    }

    /// `OnFoot` and `InVehicle` reach the menu cancels through their
    /// children (the phone, the frontend...): never a "back" by themselves.
    #[test]
    fn the_games_own_contexts_do_not_descend() {
        needs_sample!();
        let cancel = joaat("INPUT_GAME_MENU_CANCEL");
        let effective = &data().effective;
        assert!(effective.get(&ON_FOOT).is_some_and(|e| e.contains(&cancel)));
        assert!(
            effective
                .get(&IN_VEHICLE)
                .is_some_and(|e| e.contains(&cancel))
        );
        assert_eq!(route(&[ON_FOOT]), None);
        assert_eq!(route(&[IN_VEHICLE]), None);
        assert_eq!(route(&[ON_FOOT, IN_VEHICLE]), None);
    }

    fn owns_by_tree(ctx: u32, action: u32) -> bool {
        context(ctx).is_some_and(|n| n.own.contains(&action))
    }

    /// How many contexts read the mouse pointer.
    pub(crate) fn cursor_context_count() -> usize {
        listed(false)
            .into_iter()
            .filter(|&h| reads_cursor(h))
            .count()
    }

    #[test]
    fn cursor_contexts_are_fourteen() {
        needs_sample!();
        assert_eq!(cursor_context_count(), 14);
    }

    #[test]
    fn menu_cursor_by_data() {
        needs_sample!();
        for menu in [
            "ShopCatalogue",
            "Wardrobe",
            "GameMenu",
            "LobbyMenu",
            "FrontendMenu",
            "map",
            "GameMenuMouse",
        ] {
            assert!(menu_cursor_data(joaat(menu)).is_some(), "{menu}");
        }
        for play in [
            "OnFoot",
            "InVehicle",
            "NoPlayerControl",
            "AnimalControlSet",
            "InteractionLockOn",
            "PrecisionAimContext",
            "PARACHUTE",
        ] {
            assert!(menu_cursor_data(joaat(play)).is_none(), "{play}");
        }
        assert!(menu_cursor_data(feed_menu()).is_some());
        // The debug context that has every action walks: not a menu.
        assert!(menu_cursor_data(id("every action")).is_none());
    }

    /// The lists tell a context without a name by what it owns.
    #[test]
    fn a_sign_is_what_a_context_owns_and_what_not() {
        let (a, b) = (joaat("INPUT_A"), joaat("INPUT_B"));
        let of = |action| match action {
            x if x == a => vec![1, 2, 3],
            x if x == b => vec![2, 3],
            0x11 => vec![3],
            _ => Vec::new(),
        };
        let (contexts, signs) =
            named_contexts("OnFoot, 0000000A,@INPUT_B&INPUT_A&!00000011,@INPUT_C").unwrap();
        assert_eq!(contexts, [joaat("OnFoot"), 10]);
        let (ours, _) = named_contexts("on_foot,in_vehicle,target_lock").unwrap();
        let theirs = ["OnFoot", "InVehicle", "InteractionLockOn"].map(joaat);
        assert_eq!(ours, theirs, "our words for places");
        let told_by: Vec<_> = signs.iter().map(|s| s.contexts(&of)).collect();
        assert_eq!(told_by, [vec![2], vec![]]);
        assert_eq!(told("@INPUT_A&!INPUT_B,00000001,@INPUT_B", &of), [1, 2, 3]);
        for bad in [
            "",
            "@",
            "@!INPUT_A",
            "zz",
            "@INPUT_A&",
            "OnFoot,@",
            "OnFoot,",
        ] {
            assert!(named_contexts(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_line_of_the_axes_that_cannot_be_read_is_named() {
        let list = "# a remark\n\nINPUT_A\tX\t\tdelta\nINPUT_B\tY\tOnFoot\tposition:OnFoot\n";
        assert_eq!(axes_fault(list), None);
        for bad in [
            "\tX",
            "INPUT_A\tZ",
            "INPUT_A\tX\tOnFoot,@typo",
            "INPUT_A\tX\tOnFoot\tposition:typo",
            "INPUT_A\tX\tOnFoot\tpozition:OnFoot",
            "INPUT_A\tX\tOnFoot\tdeltas",
        ] {
            let fault = axes_fault(&format!("{list}{bad}\n")).expect(bad);
            assert!(fault.starts_with("line 5: "), "{fault}");
        }
        if let Some(sample) = sample() {
            assert_eq!(axes_fault(sample.axes), None);
        }
    }

    /// The mouse stays the camera's where the player still gets into a car,
    /// runs or changes the character, and where nothing can be chosen.
    #[test]
    fn a_context_of_play_is_no_menu() {
        let of = |group: u32, more: &[&str]| {
            let list = LIST_GAME_MENU
                .into_iter()
                .chain(more.iter().map(|a| joaat(a)));
            let c = Context {
                group,
                actions: list.collect(),
                ..Context::default()
            };
            menu_reason(&c).is_some()
        };
        assert!(of(GROUP_GAME_MENU, &[]) && of(0, &[]));
        // The phone has these two, and larp-macos lets the mouse go on it.
        assert!(of(0, &["INPUT_AIM", "INPUT_DUCK"]));
        for play in [
            "INPUT_ENTER",
            "INPUT_VEH_EXIT",
            "INPUT_SPRINT",
            "INPUT_SWITCH_CHARACTER",
            "INPUT_CELLPHONE_ZOOM",
            "INPUT_INSPECT_LR",
        ] {
            assert!(!of(GROUP_GAME_MENU, &[play]) && !of(0, &[play]), "{play}");
        }
        let only = |action: &str| Context {
            group: GROUP_GAME_MENU,
            actions: vec![joaat(action)],
            ..Context::default()
        };
        assert!(menu_reason(&only("INPUT_GAME_MENU_CANCEL")).is_none());
        assert!(menu_reason(&only("INPUT_GAME_MENU_ACCEPT")).is_some());
        let mut pointer = only("INPUT_CURSOR_X");
        pointer.actions.push(joaat("INPUT_SPRINT"));
        assert!(menu_reason(&pointer).is_some(), "the title reads a pointer");
    }

    /// The interface's menus larp-macos measured: the title's data tells ten
    /// of the twelve, and not those of play.
    #[test]
    fn the_interfaces_menus_by_the_data() {
        needs_sample!();
        let menus = &sample().expect("the sample").menus;
        let known = menus.iter().filter(|&&h| ui_menu_context(h)).count();
        assert_eq!((known, menus.len()), (10, 12));
        assert!(doubtful_menu(joaat("InspectItem")) && !ui_menu_context(joaat("InspectItem")));
        for out in ["OnFoot", "InVehicle", "NoPlayerControl", "PhotoMode"] {
            assert!(!ui_menu_context(joaat(out)), "{out}");
        }
    }

    /// The mouse axes' rows name only contexts of this table (the rules
    /// read the same contexts).
    #[test]
    fn mouse_axes_name_known_contexts() {
        needs_sample!();
        let unknown: Vec<String> = mouse_axis_rows()
            .iter()
            .flat_map(|r| r.contexts.iter().map(move |&h| (r.action, h)))
            .filter(|&(_, h)| context(h).is_none())
            .map(|(a, h)| format!("{a} {h:08X}"))
            .collect();
        assert!(unknown.is_empty(), "{unknown:?}");
    }

    /// Every line of the mouse axes' table is a row and its mode parses.
    #[test]
    fn the_mouse_axes_rows_parse() {
        needs_sample!();
        let rows = mouse_axis_rows();
        let lines = crate::full::lists::get()
            .axes
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .count();
        assert_eq!(rows.len(), lines);
        assert_eq!(
            rows.iter().filter(|r| r.mode == AxisMode::Flight).count(),
            4
        );
        assert_eq!(rows.iter().filter(|r| r.mode == AxisMode::Delta).count(), 5);
        assert_eq!(
            mouse_axis_position_contexts(),
            &[
                id("lockpick"),
                id("slim jim"),
                id("arcade"),
                id("twin shooter")
            ]
        );
        assert!(is_mouse_axis_context(id("script stick")));
        // The aircraft's context is not a stick minigame's.
        assert!(!is_mouse_axis_context(id("aircraft")));
    }

    /// The arcade minigames (the arcade and the twin shooter): their look stick is a
    /// centred stick sent only with the left button held, and only there; the
    /// two lock contexts keep the plain position (their camera is off: the
    /// look actions are not theirs).
    #[test]
    fn the_arcade_aim_is_a_click_position_on_the_look_stick() {
        needs_sample!();
        let arcade = id("arcade");
        let twin = id("twin shooter");
        assert_eq!(mouse_axis_click_contexts(), &[arcade, twin]);
        for action in ["INPUT_LOOK_LR", "INPUT_LOOK_UD"] {
            let row = mouse_axis_rows()
                .iter()
                .find(|r| r.action == action)
                .expect(action);
            assert_eq!(row.contexts, vec![arcade, twin]);
            assert_eq!(row.mode, AxisMode::ClickPosition(vec![arcade, twin]));
        }
        assert!(look_is_position(arcade) && look_is_position(twin));
        // Outside them the look stays the camera's motion; the twin-shooter's variant without the
        // look (the twin shooter without the look) too.
        for other in [
            0,
            id("slim jim"),
            id("lockpick"),
            joaat("OnFoot"),
            joaat("PrecisionAimContext"),
            id("twin shooter without the look"),
        ] {
            assert!(!look_is_position(other), "{other:08X}");
        }
        assert!(is_mouse_axis_context(arcade));
    }
}
