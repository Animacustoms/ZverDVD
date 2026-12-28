//! A look at what the full mode would make of the title's data, for a run
//! that plays as ever (`VICTORY_FULL_CHECK=1`, off without it; not together
//! with `VICTORY_MOUSE=full`). Three functions of the title are watched, each
//! does all its own work, and nothing of the title is written. The log gets
//! numbers only: how many of larp-macos' rows ([`crate::full::sample`], a
//! folder outside the repository, `VICTORY_KEY_TABLES`) come out the same,
//! and whether the title loads its contexts before it compiles its mappings.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use victory_loader::hook_set::HookSet;

use crate::full::core::Image;
use crate::full::inputnames;
use crate::full::inputrules::{self, Data};
use crate::full::keymap;
use crate::full::namehash::joaat;
use crate::full::sample::Sample;

/// The switch.
pub(crate) const SWITCH: &str = "VICTORY_FULL_CHECK";
/// Lines of one kind at most.
const MOST_LINES: u32 = 8;
/// Places that ask for contexts, at most.
const MOST_ASKERS: usize = 64;
/// A context's askers are looked up this many times.
const LOOKS: u32 = 3;

/// The sample; there once the check is on.
static SAMPLE: OnceLock<Sample> = OnceLock::new();
static BASE: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicUsize = AtomicUsize::new(0);
static COMPILES: AtomicU32 = AtomicU32::new(0);
/// The compiles before the first contexts came.
static EARLY: AtomicU32 = AtomicU32::new(0);
/// Compiles before the title's data was there, and from data not known.
static EMPTY: AtomicU32 = AtomicU32::new(0);
static OTHERS: AtomicU32 = AtomicU32::new(0);
static REPORTS: AtomicU32 = AtomicU32::new(0);

/// The check is asked for.
pub(crate) fn asked() -> bool {
    crate::full::switch::asked(SWITCH) == Some(true)
}

/// The check runs: the hooks only look.
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if ON_HERE.get() {
        return true;
    }
    SAMPLE.get().is_some()
}

#[cfg(test)]
thread_local! {
    /// The check runs for this thread alone.
    pub(crate) static ON_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The title asked for `hash` as far as the check knows.
#[cfg(test)]
pub(crate) fn saw(hash: u32) -> bool {
    let askers = ASKERS.lock().unwrap_or_else(PoisonError::into_inner);
    askers.as_ref().is_some_and(|a| a.looks.contains_key(&hash))
}

/// Puts the three watches in; how many.
///
/// # Safety
/// As [`crate::full::install`].
pub(crate) unsafe fn install(base: usize, size: usize) -> Result<usize, String> {
    let folder = crate::full::lists::folder().ok_or("there is no folder for the tables")?;
    let sample = crate::full::sample::read(&folder)?;
    let image = Image { base, size };
    let mut set = HookSet::new();
    crate::full::titledata::plan(&image, &mut set)?;
    crate::full::menumappings::plan(&image, &mut set)?;
    crate::full::inputcontexts::plan(&image, &mut set)?;
    let hooks = set.len();
    BASE.store(base, Ordering::Release);
    SIZE.store(size, Ordering::Release);
    // Before the hooks are in: they ask [`on`].
    let _ = SAMPLE.set(sample);
    keymap::read_files();
    // SAFETY: the caller's promise, and the parts': whole instructions of
    // build 1.0.2.1, hooks of the replaced functions' signatures.
    drop(unsafe { set.place(base, size) }.map_err(|e| e.to_string())?);
    Ok(hooks)
}

/// What came out of a comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    /// Contexts of the title, and of the sample's two tables.
    contexts: usize,
    actions_rows: usize,
    actions_same: usize,
    tree_rows: usize,
    tree_same: usize,
    menus: usize,
    menus_known: usize,
}

/// The actions the sample's tables were cut down to.
fn known_actions(list: &[keymap::Binding]) -> HashSet<u32> {
    let cursor = ["INPUT_CURSOR_X", "INPUT_CURSOR_ACCEPT"];
    let list = list.iter().map(|b| b.action_hash);
    list.chain(cursor.map(joaat)).collect()
}

fn contexts(data: &Data, sample: &Sample, known: &HashSet<u32>) -> Counts {
    let set = |list: &[u32]| -> HashSet<u32> {
        let list = list.iter().copied();
        list.filter(|a| known.contains(a)).collect()
    };
    let every = |list: &[u32]| -> HashSet<u32> { list.iter().copied().collect() };
    let mut out = Counts {
        contexts: data.len(),
        menus: sample.menus.len(),
        ..Counts::default()
    };
    for (&hash, row) in &sample.contexts {
        let ours = data.row(hash).unwrap_or_default();
        if let Some((group, actions)) = &row.all {
            out.actions_rows += 1;
            let same = |(g, a): &(u32, Vec<u32>)| g == group && set(a) == set(actions);
            out.actions_same += usize::from(ours.all.as_ref().is_some_and(same));
        }
        if let Some([children, own, not]) = &row.tree {
            out.tree_rows += 1;
            let same = |[c, o, n]: &[Vec<u32>; 3]| {
                every(c) == every(children) && set(o) == set(own) && set(n) == set(not)
            };
            out.tree_same += usize::from(ours.tree.as_ref().is_some_and(same));
        }
    }
    let menus = sample.menus.iter();
    out.menus_known = menus.filter(|&&h| inputrules::ui_menu_context(h)).count();
    out
}

/// How the rows of the list come out: `(rows, on no stick, own contexts the
/// same, pad source the same)`.
fn rows(list: &[keymap::Binding], ours: &[keymap::Binding]) -> [usize; 4] {
    let by_id: HashMap<&str, &keymap::Binding> = ours.iter().map(|b| (b.id.as_str(), b)).collect();
    let lost = list.iter().filter(|b| !by_id.contains_key(b.id.as_str()));
    let mut out = [list.len(), lost.count(), 0, 0];
    for b in list {
        let Some(o) = by_id.get(b.id.as_str()) else {
            continue;
        };
        let set = |c: &[u32]| c.iter().copied().collect::<HashSet<u32>>();
        out[2] += usize::from(set(&o.own_contexts) == set(&b.own_contexts));
        let source = |b: &keymap::Binding| b.pad.split('/').next().map(str::to_owned);
        out[3] += usize::from(source(o) == source(b));
    }
    out
}

/// The title handed a file of contexts over.
pub(crate) fn loaded() {
    let files = crate::full::titledata::files();
    if files == 1 {
        EARLY.store(COMPILES.load(Ordering::Acquire), Ordering::Release);
    }
    if files <= MOST_LINES {
        tracing::info!(
            files,
            contexts = inputrules::data().len(),
            compiles_before = COMPILES.load(Ordering::Acquire),
            "full check: input contexts loaded"
        );
    }
}

/// The resolvers the title compiled, in the order it first did, each with
/// whether the data was there at its last compile. The mode plays once one of
/// them has its keys, so more than one ready would need telling apart.
#[derive(Default)]
struct Resolvers(Vec<(usize, bool)>);

impl Resolvers {
    const MOST: usize = 64;

    /// A compile of the one at `at`: its number, how many there are and how
    /// many of them are ready, when that is news.
    fn note(&mut self, at: usize, ready: bool) -> Option<[usize; 3]> {
        let number = match self.0.iter().position(|r| r.0 == at) {
            Some(i) if self.0[i].1 == ready => return None,
            Some(i) => i,
            None if self.0.len() >= Self::MOST => return None,
            None => {
                self.0.push((at, ready));
                self.0.len() - 1
            }
        };
        self.0[number].1 = ready;
        let are = self.0.iter().filter(|r| r.1).count();
        Some([number, self.0.len(), are])
    }
}

/// The title compiled the resolver at `at`; `ready`: from its whole data.
pub(crate) fn resolver_compiled(at: usize, ready: bool) {
    static RESOLVERS: Mutex<Resolvers> = Mutex::new(Resolvers(Vec::new()));
    let mut all = RESOLVERS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some([number, resolvers, resolvers_ready]) = all.note(at, ready) {
        tracing::info!(
            number,
            ready,
            resolvers,
            resolvers_ready,
            "full check: a set of mappings compiled"
        );
    }
}

/// What the title compiled its mappings from.
pub(crate) enum Saw<'a> {
    /// Nothing yet: the mode would wait for the next compile.
    Early,
    /// Not the data of build 1.0.2.1: the mode would end.
    Other,
    /// Its data; this reads the active mappings of an action.
    Pads(&'a dyn Fn(u32) -> Vec<(u32, u8)>),
}

/// The title compiled its mappings.
pub(crate) fn compiled(saw: Saw) {
    let compiles = COMPILES.fetch_add(1, Ordering::AcqRel) + 1;
    let pads = match saw {
        Saw::Pads(pads) => pads,
        Saw::Early | Saw::Other => {
            let other = matches!(saw, Saw::Other);
            let count = if other { &OTHERS } else { &EMPTY };
            let count = count.fetch_add(1, Ordering::AcqRel) + 1;
            if count <= MOST_LINES {
                tracing::info!(
                    compiles,
                    count,
                    "full check: compiled {}",
                    if other {
                        "from data the mode does not know: it would end"
                    } else {
                        "before the data was there: the mode would wait"
                    }
                );
            }
            return;
        }
    };
    let data = inputrules::data();
    let Some(sample) = SAMPLE.get() else {
        return;
    };
    if data.len() == 0 || REPORTS.fetch_add(1, Ordering::AcqRel) >= MOST_LINES {
        return;
    }
    let list = keymap::list();
    let c = contexts(data, sample, &known_actions(list));
    let (ours, [_, no_context], disputed) = keymap::fitted(list, data, pads);
    let [all, no_stick, own_same, pad_same] = rows(list, &ours);
    let wheel = crate::full::menumappings::wheel_axes(data, &keymap::is_listed, pads).len();
    // Actions the title has and the list does not: with their own button's key.
    let unlisted = ours
        .iter()
        .filter(|b| !keymap::is_listed(b.action_hash))
        .count();
    tracing::info!(
        compiles,
        compiles_before_contexts = EARLY.load(Ordering::Acquire),
        compiles_before_data = EMPTY.load(Ordering::Acquire),
        routes_unknown = keymap::unknown_in_routes(list, data),
        contexts = c.contexts,
        actions = format!("{} of {}", c.actions_same, c.actions_rows),
        tree = format!("{} of {}", c.tree_same, c.tree_rows),
        menus = format!("{} of {}", c.menus_known, c.menus),
        keys_contexts = format!("{own_same} of {all}"),
        keys_pad = format!("{pad_same} of {all}"),
        no_stick,
        no_context,
        disputed = keymap::disputed_actions(&disputed),
        unlisted,
        wheel,
        "full check: the same as the sample"
    );
    let mut askers = ASKERS.lock().unwrap_or_else(PoisonError::into_inner);
    let askers = askers.get_or_insert_default();
    askers.disputed = disputed;
    // Those the title asked for before this compile.
    let asked: Vec<u32> = askers.looks.keys().copied().collect();
    for hash in asked {
        askers.tell(hash);
    }
}

/// Who asks for menus' contexts and who for others: by the place in the
/// title, how many different contexts of each kind.
#[derive(Default)]
struct Askers {
    looks: HashMap<u32, u32>,
    by_place: HashMap<usize, [HashSet<u32>; 2]>,
    /// The actions left without a key, of the last compile.
    disputed: Vec<keymap::Disputed>,
    /// Told already: a disputed action in a context, a doubtful menu.
    told: HashSet<(u32, u32)>,
}

impl Askers {
    /// The disputed actions of the context `hash` that were not told yet, and
    /// whether it is a doubtful menu not told yet (`doubtful`: it is one).
    fn news(&mut self, hash: u32, doubtful: bool) -> (Vec<keymap::Disputed>, bool) {
        let mut new = self.disputed.clone();
        new.retain(|d| d.context == hash && self.told.insert((d.action, hash)));
        (new, doubtful && self.told.insert((0, hash)))
    }

    /// Logs them. That a context was asked for says that the action could be
    /// used there, not that the player did.
    fn tell(&mut self, hash: u32) {
        let (disputed, menu) = self.news(hash, inputrules::doubtful_menu(hash));
        for d in disputed {
            tracing::info!(
                action = format!("{:08X}", d.action),
                key = inputnames::param_label(d.key),
                with = format!("{:08X}", d.with),
                context = format!("{hash:08X}"),
                "full check: an action without a key could be used here"
            );
        }
        if menu {
            tracing::info!(
                context = format!("{hash:08X}"),
                "full check: a doubtful menu was asked for; the mouse would stay the camera's"
            );
        }
    }

    /// The numbers of the place when they changed.
    fn note(&mut self, place: usize, hash: u32, menu: bool) -> Option<[usize; 2]> {
        if self.by_place.len() >= MOST_ASKERS && !self.by_place.contains_key(&place) {
            return None;
        }
        let kinds = self.by_place.entry(place).or_default();
        let new = kinds[usize::from(!menu)].insert(hash);
        new.then(|| [kinds[0].len(), kinds[1].len()])
    }
}

static ASKERS: Mutex<Option<Askers>> = Mutex::new(None);

/// The title asked for the context `hash`; called from the hook itself.
pub(crate) fn requested(hash: u32) {
    {
        let mut askers = ASKERS.lock().unwrap_or_else(PoisonError::into_inner);
        let looks = &mut askers.get_or_insert_default().looks;
        if looks.len() >= 4096 {
            return;
        }
        let looks = looks.entry(hash).or_insert(0);
        *looks += 1;
        if *looks > LOOKS {
            return;
        }
        askers.get_or_insert_default().tell(hash);
    }
    let (Some(sample), Some(place)) = (SAMPLE.get(), asker()) else {
        return;
    };
    let mut askers = ASKERS.lock().unwrap_or_else(PoisonError::into_inner);
    let menu = sample.menus.contains(&hash);
    if let Some([menus, others]) = askers.get_or_insert_default().note(place, hash, menu) {
        tracing::info!(
            place = format!("{place:#x}"),
            menus,
            others,
            "full check: contexts asked for from here"
        );
    }
}

/// The first place of the title on this thread's stack.
fn asker() -> Option<usize> {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    let base = BASE.load(Ordering::Acquire);
    let end = base + SIZE.load(Ordering::Acquire);
    let mut frames = [std::ptr::null_mut::<std::ffi::c_void>(); 12];
    // SAFETY: room for the number of frames asked for.
    let n = unsafe {
        RtlCaptureStackBackTrace(
            0,
            frames.len() as u32,
            frames.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    let title = frames[..usize::from(n)].iter().map(|&f| f as usize);
    title
        .into_iter()
        .find(|f| (base..end).contains(f))
        .map(|f| f - base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::full::sample::Row;
    use crate::full::titledata::Context;

    fn sample(contexts: HashMap<u32, Row>) -> Sample {
        Sample {
            keys: "",
            axes: "",
            measured: "",
            pairs: "",
            contexts,
            menus: vec![0x77],
        }
    }

    #[test]
    fn it_is_off_without_its_switch() {
        assert!(!on());
    }

    /// Only the actions of the sample count, in any order; another child or
    /// group is a difference.
    #[test]
    fn a_context_is_the_same_by_the_samples_actions() {
        let title = inputrules::of_title(&[Context {
            hash: 1,
            group: 5,
            actions: vec![10, 11, 99],
            allowed: vec![12],
            disallowed: vec![98],
            children: vec![2],
        }]);
        let known = HashSet::from([10, 11, 12]);
        let row = |group, child| Row {
            all: Some((group, vec![12, 11, 10])),
            tree: Some([vec![child], vec![11, 10], vec![]]),
        };
        let count = |row| {
            let c = contexts(&title, &sample(HashMap::from([(1, row)])), &known);
            (c.actions_same, c.tree_same, c.actions_rows, c.tree_rows)
        };
        assert_eq!(count(row(5, 2)), (1, 1, 1, 1));
        assert_eq!(count(row(6, 3)), (0, 0, 1, 1));
        let gone = contexts(&title, &sample(HashMap::from([(3, row(5, 2))])), &known);
        assert_eq!((gone.actions_same, gone.actions_rows), (0, 1));
    }

    #[test]
    fn the_resolvers_are_counted_and_told_when_one_changes() {
        let mut r = Resolvers::default();
        assert_eq!(r.note(0x100, false), Some([0, 1, 0]));
        assert_eq!(r.note(0x100, false), None);
        assert_eq!(r.note(0x1d0, true), Some([1, 2, 1]));
        assert_eq!(r.note(0x100, true), Some([0, 2, 2]));
        assert_eq!(r.note(0x1d0, false), Some([1, 2, 1]));
    }

    #[test]
    fn a_dispute_and_a_doubtful_menu_are_told_once() {
        let of = |action, context| keymap::Disputed {
            action,
            key: 0x45,
            with: 9,
            context,
        };
        let mut a = Askers {
            disputed: vec![of(1, 5), of(2, 5), of(1, 6)],
            ..Askers::default()
        };
        assert_eq!(a.news(5, true), (vec![of(1, 5), of(2, 5)], true));
        assert_eq!(a.news(5, true), (vec![], false));
        assert_eq!(a.news(6, false), (vec![of(1, 6)], false));
        assert_eq!(a.news(7, false), (vec![], false));
    }

    #[test]
    fn a_place_is_told_when_it_asks_for_something_new() {
        let mut a = Askers::default();
        assert_eq!(a.note(0x100, 1, true), Some([1, 0]));
        assert_eq!(a.note(0x100, 1, true), None);
        assert_eq!(a.note(0x100, 2, false), Some([1, 1]));
        assert_eq!(a.note(0x200, 2, false), Some([0, 1]));
    }
}
