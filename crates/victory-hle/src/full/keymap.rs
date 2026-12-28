//! The keyboard and the mouse's buttons by action in the title's own input
//! mapper (`crate::full::core`).
//!
//! - The list of keys is a file outside the repository (`crate::full::lists`;
//!   its form is in larp's docs/key-tables.md): per binding an id
//!   (`INPUT_JUMP`; `INPUT_MOVE_UD:UP`: the key pushes the stick up;
//!   `0x1234ABCD`: an action without a known name), two keys and its routes.
//!   Its pad source and the contexts it is on in come from the title
//!   ([`fit`]), at each compile.
//! - The player's file (`keymappings.xml`, `VICTORY_KEYMAP_FILE`) holds only the
//!   bindings that differ.
//! - Each key of a binding is a named source of ours, mapped with the
//!   sequences the title's own pad mapping of the action uses (hold, double
//!   press); the menus part puts them in after each compile of the title's
//!   control data ([`plan_with_reel`]). A stick direction gets the flags that
//!   make the key give what the stick gives with the title's present invert
//!   and southpaw settings.
//! - The title only lets an action be on where its context allows it. Where
//!   one key still needs different places, the table has routes ([`Routes`]):
//!   by context, by the player's state, by the prompt on screen. Esc has a
//!   rule of its own: a "back" in the menus, the pause elsewhere, sent there
//!   as [`KEY_ESC_GAME`].
//!
//! Two states are kept apart: the table with the player's keys ([`bindings`]),
//! and what the mapper has ([`Live`]) once the title has compiled it.
//!
//! From larp-macos (`crates/larp-hle/src/keymap.rs` and its tables,
//! GPL-3.0-or-later). Its page that sets the keys in the game is not here.

#[cfg(test)]
mod conflicts;
mod file;
mod plan;
mod prompts;
mod routes;
mod table;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

pub(crate) use plan::{Plan, Slot, reel_aliases_exclusive};
#[allow(unused_imports)] // The prompts ask for all of them.
pub(crate) use prompts::{
    fishing_prompt_live, fishing_prompt_tick, note_fishing_prompt, prompt_world_tick,
};
#[cfg(test)]
pub(crate) use routes::ALIAS_CODES;
pub(crate) use routes::Routes;
pub(crate) use table::{Binding, Dir, Disputed, keys_fault};
pub(crate) use table::{KEY_ESC_GAME, KEY_ESCAPE};

use table::parse_default;

/// A set of bindings with everything worked out from it: never changed, so
/// that whoever reads it sees one state.
pub(crate) struct Live {
    pub bindings: Vec<Binding>,
    pub routes: Routes,
    analog: Vec<AnalogTrigger>,
    /// The actions Esc is a "back" of.
    esc: Vec<u32>,
}

impl Live {
    fn of(bindings: Vec<Binding>) -> Self {
        let routes = Routes::of(&bindings);
        let analog = analog_triggers(&bindings);
        let esc = esc_cancel_actions_of(&bindings, &routes);
        Self {
            bindings,
            routes,
            analog,
            esc,
        }
    }

    /// The trigger actions the button reaches as a value with the contexts
    /// `on`; none: it goes as a key.
    pub(crate) fn analog_trigger_actions(
        &self,
        param: u32,
        on: &[u32],
    ) -> impl Iterator<Item = u32> {
        analog_actions_of(&self.analog, param, on)
    }

    /// The keys, and everything the title says of their actions that this is
    /// made from ([`table::fit`]): the player can change the pad's layout in
    /// the title's settings, and the routes, the triggers and the prompts go
    /// by it.
    fn same_keys(&self, bindings: &[Binding]) -> bool {
        fn compared(b: &Binding) -> impl PartialEq + '_ {
            let pad = (b.axis, b.default_flags, &b.pad);
            (&b.id, b.keys, &b.own_contexts, &b.route, pad)
        }
        self.bindings
            .iter()
            .map(compared)
            .eq(bindings.iter().map(compared))
    }
}

/// The keys before the title's word on them: none. The tests have no title:
/// for them, the list as it is.
fn at_first() -> Vec<Binding> {
    if cfg!(test) { LIST.clone() } else { Vec::new() }
}

/// The list with the player's keys, as the files have it.
static LIST: LazyLock<Vec<Binding>> = LazyLock::new(load);
/// The list with what the title says of its actions ([`fit`]); empty before
/// the title loaded its contexts.
static TABLE: LazyLock<Mutex<Vec<Binding>>> = LazyLock::new(|| Mutex::new(at_first()));
/// What the mapper has; nothing before the first compile with our keys.
static LIVE: LazyLock<Mutex<Arc<Live>>> =
    LazyLock::new(|| Mutex::new(Arc::new(Live::of(at_first()))));
/// The title compiled its control data at least once.
static COMPILED: AtomicBool = AtomicBool::new(false);
/// Our mappings went into the mapper at least once.
static INJECTED: AtomicBool = AtomicBool::new(false);
/// A compile is asked for, done at the start of the mapper's next update.
static RECOMPILE: AtomicBool = AtomicBool::new(false);
/// Counts the times other keys went into the mapper.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The bindings and routes the mapper has.
pub(crate) fn in_mapper() -> Arc<Live> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The keys go to the title's mapper by action now: the device is attached
/// and our mappings are in.
pub(crate) fn live() -> bool {
    INJECTED.load(Ordering::Relaxed)
        && crate::full::plays()
        && crate::full::input_state::keyboard_attached()
}

/// Where the player's file is looked for; before [`read_files`].
pub(crate) fn data_is_in(folder: &std::path::Path) {
    file::is_in(folder);
}

/// Reads the list and the player's file: before the title runs, so that no
/// thread of it waits for the disk.
pub(crate) fn read_files() {
    LazyLock::force(&LIST);
}

/// The title has other contexts now: the keys go in with the next compile,
/// which is asked for if one was done already.
pub(crate) fn contexts_changed() {
    if COMPILED.load(Ordering::Acquire) {
        queue_stock_recompile();
    }
}

/// The list, without the title's word on it.
pub(crate) fn list() -> &'static [Binding] {
    &LIST
}

/// The list has a row for `action`.
pub(crate) fn is_listed(action: u32) -> bool {
    static LISTED: LazyLock<HashSet<u32>> =
        LazyLock::new(|| LIST.iter().map(|b| b.action_hash).collect());
    LISTED.contains(&action)
}

/// The minigames' own actions, by the names of the list; the touch swipes of
/// the interactions are none.
pub(crate) fn minigame_actions() -> &'static HashSet<u32> {
    static ACTIONS: LazyLock<HashSet<u32>> = LazyLock::new(|| {
        let own = |b: &&Binding| {
            b.action.starts_with("INPUT_MINIGAME_") && !b.action.contains("TOUCH_SWIPE")
        };
        LIST.iter().filter(own).map(|b| b.action_hash).collect()
    });
    &ACTIONS
}

/// `list` with the title's contexts and pad sources, and the actions it does
/// not name ([`table::by_button`]); how many rows and keys it lost ([`table::fit`]);
/// the actions without a name that got no key.
pub(crate) fn fitted(
    list: &[Binding],
    data: &crate::full::inputrules::Data,
    pads: &dyn Fn(u32) -> Vec<(u32, u8)>,
) -> (Vec<Binding>, [usize; 2], Vec<Disputed>) {
    let (mut rows, lost) = table::fit(list, &|a| data.owners(a).to_vec(), pads);
    let (more, disputed) = table::by_button(&rows, &data.owned(), pads);
    rows.extend(more);
    (rows, lost, disputed)
}

/// How many contexts the routes of `list` name that the title does not have: a
/// slip in a name, which no reader of the list can see.
pub(crate) fn unknown_in_routes(list: &[Binding], data: &crate::full::inputrules::Data) -> usize {
    let routes = list.iter().filter_map(|b| b.route.as_ref());
    let named: HashSet<u32> = routes.flat_map(|r| r.contexts.iter().copied()).collect();
    named.iter().filter(|&&c| data.row(c).is_none()).count()
}

/// How many actions these are.
pub(crate) fn disputed_actions(disputed: &[Disputed]) -> usize {
    let actions: HashSet<u32> = disputed.iter().map(|d| d.action).collect();
    actions.len()
}

/// Makes the table for the compile under way: from the title's contexts and
/// from the `pads` of its active mappings. Without contexts there is none.
pub(crate) fn fit(pads: &dyn Fn(u32) -> Vec<(u32, u8)>) {
    // Before the contexts are looked at: a list that comes from here on asks
    // for a compile of its own.
    COMPILED.store(true, Ordering::Release);
    let data = crate::full::inputrules::data();
    if data.len() == 0 {
        return;
    }
    let (table, [no_stick, no_context], disputed) = fitted(&LIST, data, pads);
    let disputed = disputed_actions(&disputed);
    let left_out = Routes::of(&table).left_out();
    if no_stick + no_context + left_out + disputed != 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                no_stick,
                no_context,
                left_out,
                disputed,
                "key mappings: directions of actions on no stick; keys left out for want of the context they are for; keys with two uses too many, which do both everywhere; actions the list does not name whose button's key does something else there, left without one (said once)"
            );
        });
    }
    *TABLE.lock().unwrap_or_else(|e| e.into_inner()) = table;
}

pub(crate) fn note_injected() {
    INJECTED.store(true, Ordering::Relaxed);
}

/// The title's mappings are without ours.
pub(crate) fn note_out() {
    INJECTED.store(false, Ordering::Relaxed);
}

/// Asks for a compile whatever the keys are (the reel's aliases failed their
/// check: the plain bindings go back in).
pub(crate) fn queue_stock_recompile() {
    RECOMPILE.store(true, Ordering::Release);
}

/// Takes the wish for a compile, at the start of the mapper's update.
pub(crate) fn take_recompile() -> bool {
    RECOMPILE.swap(false, Ordering::AcqRel)
}

/// A compile is asked for and not done yet.
pub(crate) fn recompile_asked() -> bool {
    RECOMPILE.load(Ordering::Acquire)
}

/// The keys of `plan` are in the mapper: called once its mappings were found
/// there, so that a compile that stopped early changes nothing here. True
/// when they differ from the ones before.
pub(crate) fn note_in_mapper(plan: &Plan) -> bool {
    let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    if Arc::ptr_eq(&live, &plan.made_from) || live.same_keys(&plan.made_from.bindings) {
        return false;
    }
    *live = plan.made_from.clone();
    drop(live);
    GENERATION.fetch_add(1, Ordering::Relaxed);
    true
}

/// Changes when other keys went into the mapper, not when the table is
/// edited: who keeps something made from [`in_mapper`] makes it again then.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// Where a press goes.
// ---------------------------------------------------------------------------

/// The parameter a press of `key` goes to the mapper as, with the contexts
/// `on` ([`Routes::param`]).
pub(crate) fn press_param(key: u32, on: &[u32]) -> u32 {
    let live = in_mapper();
    if !live.routes.has(key) {
        return key;
    }
    let shown = prompts::on_screen(
        &live.routes,
        live.routes.aliases_of(key).filter_map(|(_, r)| r.prompt),
        on,
    );
    live.routes
        .param(key, on, &shown, crate::full::input_state::player_bits())
}

fn contexts_on() -> Arc<[u32]> {
    crate::full::inputcontexts::active_contexts().unwrap_or_default()
}

/// The alias of `action`'s route by prompt while its prompt is on screen:
/// the key that does the action now, for its icon.
pub(crate) fn prompt_alias_on_screen(action: u32) -> Option<u32> {
    let live = in_mapper();
    let alias = live.routes.prompt_alias(action)?;
    (!prompts::on_screen(&live.routes, std::iter::once(action), &contexts_on()).is_empty())
        .then_some(alias)
}

/// The action has a route by prompt.
pub(crate) fn prompt_watched(action: u32) -> bool {
    in_mapper().routes.rule(action).is_some()
}

/// The title built a prompt of `action` with this text, by its owner
/// (widget, world prompt; 0: not known).
pub(crate) fn note_prompt_from(action: u32, text: &str, owner: (usize, usize)) {
    prompts::note(&in_mapper().routes, action, text, owner);
}

/// The key an alias stands for.
pub(crate) fn alias_key(param: u32) -> Option<u32> {
    in_mapper().routes.alias_key(param)
}

/// A pad trigger's action the minigames' scripts read as a value, on a key.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AnalogTrigger {
    key: u32,
    action: u32,
    /// The minigames it is on in.
    contexts: Vec<u32>,
}

/// The rows whose key goes as a trigger's partial pressure in a minigame.
/// Only the scripts' pad mirror and the minigames' own actions: the title's
/// other actions on a trigger are read as pressed or not even there, and a
/// falling value would keep them pressed after the release.
fn analog_triggers(bindings: &[Binding]) -> Vec<AnalogTrigger> {
    bindings
        .iter()
        .filter(|b| {
            b.action.starts_with("INPUT_SCRIPT_") || b.action.starts_with("INPUT_MINIGAME_")
        })
        .filter(|b| matches!(b.pad.split('/').next(), Some("PAD_L2" | "PAD_R2")))
        .flat_map(|b| {
            let contexts: Vec<u32> = b
                .own_contexts
                .iter()
                .copied()
                .filter(|&c| crate::full::inputrules::is_minigame(c))
                .collect();
            b.keys.iter().flatten().map(move |&key| AnalogTrigger {
                key,
                action: b.action_hash,
                contexts: contexts.clone(),
            })
        })
        .filter(|t| !t.contexts.is_empty())
        .collect()
}

fn analog_actions_of(rows: &[AnalogTrigger], param: u32, on: &[u32]) -> impl Iterator<Item = u32> {
    rows.iter()
        .filter(move |t| t.key == param && t.contexts.iter().any(|c| on.contains(c)))
        .map(|t| t.action)
}

/// A script's pad mirror (`INPUT_SCRIPT_*`): on Esc it is a "back" only in a
/// minigame's context (`crate::full::inputrules::esc_route`).
pub(crate) fn script_pad_action(action: u32) -> bool {
    in_mapper()
        .bindings
        .iter()
        .any(|b| b.action_hash == action && b.action.starts_with("INPUT_SCRIPT_"))
}

/// The actions Esc is a "back" of: a binding with Esc that does not reach
/// the mapper as the pause's.
pub(crate) fn esc_cancel_actions() -> Vec<u32> {
    in_mapper().esc.clone()
}

fn esc_cancel_actions_of(bindings: &[Binding], routes: &Routes) -> Vec<u32> {
    let mut out: Vec<u32> = bindings
        .iter()
        .filter(|b| {
            b.keys.contains(&Some(KEY_ESCAPE)) && routes.slot_param(b, KEY_ESCAPE) == KEY_ESCAPE
        })
        .map(|b| b.action_hash)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

// ---------------------------------------------------------------------------
// The table.
// ---------------------------------------------------------------------------

fn load() -> Vec<Binding> {
    let (mut bindings, bad) = parse_default(crate::full::lists::get().keys);
    if let Some(first) = bad.first() {
        tracing::warn!(
            count = bad.len(),
            first,
            "key mappings: lines of the default table not used"
        );
    }
    // The player's file counts only for the mode that uses it.
    if let Some(path) = file::path().filter(|_| crate::full::on()) {
        read_user(&mut bindings, &path);
    }
    bindings
}

/// The keys of the player's file at `path` into `bindings`; without one, or
/// with one that cannot be read, they stay.
fn read_user(bindings: &mut [Binding], path: &std::path::Path) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            tracing::warn!(%error, "key mappings: keymappings.xml cannot be read (it must be UTF-8), the default keys are used");
            return;
        }
    };
    match file::parse_user(text.trim_start_matches('\u{feff}')) {
        Ok(entries) => {
            let (used, unknown) = file::apply_user(bindings, entries);
            if !unknown.is_empty() {
                tracing::warn!(
                    entries = %unknown.join(", "),
                    "key mappings: keymappings.xml has entries with an action or key this version does not know; they keep their default keys"
                );
            }
            tracing::info!(changed = used, "key mappings: read from keymappings.xml");
        }
        Err(why) => {
            tracing::warn!(
                why,
                "key mappings: keymappings.xml is not in the expected form, the default keys are used"
            );
        }
    }
}

/// The table's bindings with the player's keys, in the table's order.
pub(crate) fn bindings() -> Vec<Binding> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The bindings with the keys the mapper has: what the prompts show.
pub(crate) fn bindings_in_mapper() -> Vec<Binding> {
    in_mapper().bindings.clone()
}

/// What goes into the mapper for the table as it is now.
pub(crate) fn plan_with_reel(
    sequences: &dyn Fn(u32) -> Vec<u32>,
    stick: &dyn Fn(u32, u32) -> Option<u8>,
    native_reel: bool,
) -> Plan {
    plan::plan_of(
        Arc::new(Live::of(bindings())),
        sequences,
        stick,
        native_reel,
    )
}
