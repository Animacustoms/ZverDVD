//! mac: `VICTORY_WARM_RELATED=1|count` (off by default, in no profile): pipelines made ahead because one like them was
//! drawn with.
//!
//! A run starts early the pipelines an earlier run drew with ([`super::library::wanted_early`]). One no run has used
//! is made when the first draw asks for it, and that draw is left out until it is there. The rule guesses some of
//! those: a pipeline with the same shaders, in the same order and a pixel shader among them, as one that was drawn
//! with, in this run or in an earlier one, but with another state.
//!
//! The rule is vodka-macos' `LARP_WARM_SIBLINGS` (`pipeline/created.rs`, `sibling_keys`, there after frizzynero's
//! Whiskey v0.1.1; GPL-3.0), and so is the limit of [`LIMIT`] a run: the title creates some 60,000 pipelines. The code
//! is ours, and it also goes by what this run draws with.
//!
//! - `=count` makes nothing ahead. It says how many of the pipelines no earlier run had used the rule would have named
//!   at least [`LEAD`] before their first use, and how many it named in all. That is the most the rule could give:
//!   workers busy with loading may not make one in [`LEAD`], and one new to the run may be made within its draw's
//!   wait, with nothing left out.
//! - `=1` starts them too, [`BATCH`] at a time and only when the workers have run out of other work.
//!
//! With a full list from earlier runs most families count as drawn with from the start, and the limit is spent in the
//! order of naming, so perhaps while loading: what counts is the number among the first [`LIMIT`]. Passes over the
//! screen are left out ([`Pending::family`]). vodka also asks for free memory before a guess (`prediction_room`); we
//! do not, so not for a Mac with 16 GB as it is.
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::make::Pending;

/// The most pipelines started for the rule in a run.
const LIMIT: usize = 128;
/// How many go to the workers at a time.
const BATCH: usize = 4;
/// Named this long before its first use a pipeline is taken to be made by then.
const LEAD: Duration = Duration::from_millis(500);
const LINE_EVERY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    On,
}

/// The switch's value; `None`: not understood.
fn parse(value: Option<&str>) -> Option<Mode> {
    match value.map_or("", str::trim) {
        "" | "0" => Some(Mode::Off),
        "count" => Some(Mode::Count),
        "1" => Some(Mode::On),
        _ => None,
    }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_WARM_RELATED").ok();
        let mode = parse(value.as_deref()).unwrap_or_else(|| {
            tracing::warn!("VICTORY_WARM_RELATED={}: not understood (1 or count), off", value.as_deref().unwrap_or(""));
            Mode::Off
        });
        match mode {
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_WARM_RELATED=count: pipelines with the shaders of one drawn with are counted, none is made for it"),
            Mode::On => tracing::info!("VICTORY_WARM_RELATED=1: pipelines with the shaders of one drawn with are made ahead, {LIMIT} at most"),
        }
        mode
    })
}

/// The pipelines of one set of shaders.
struct Family<T> {
    /// One of them was drawn with, in this run or an earlier one.
    used: bool,
    /// Those the rule has not named and nothing has drawn with.
    known: Vec<(u64, T)>,
}

/// What the rule knows: `T` a pipeline, named by a key.
struct Families<T> {
    of: HashMap<u64, Family<T>>,
    /// The keys created so far (the title creates some twice).
    seen: HashSet<u64>,
    /// The keys drawn with in this run.
    drawn: HashSet<u64>,
    /// When the rule named a key, and as which of the run.
    named: HashMap<u64, (Instant, usize)>,
    /// Those named and not yet handed to the workers.
    ready: VecDeque<T>,
    count: Counts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    /// First uses of pipelines no earlier run had used (with a pixel shader).
    late: u64,
    /// Of them named [`LEAD`] before; and of those, among the first [`LIMIT`].
    hit: u64,
    hit_within: u64,
    /// Of them named, but later than that.
    short: u64,
}

impl<T> Families<T> {
    fn new() -> Self {
        Self {
            of: HashMap::new(),
            seen: HashSet::new(),
            drawn: HashSet::new(),
            named: HashMap::new(),
            ready: VecDeque::new(),
            count: Counts::default(),
        }
    }

    /// Pipeline `key` of `family` was created; `wanted`: an earlier run drew with it.
    fn created(&mut self, family: u64, key: u64, wanted: bool, item: T, now: Instant) {
        if !self.seen.insert(key) {
            return;
        }
        let of = self.of.entry(family).or_insert_with(|| Family { used: false, known: Vec::new() });
        of.used |= wanted;
        if !wanted {
            of.known.push((key, item));
        }
        self.name(family, now);
    }

    /// Pipeline `key` of `family` is drawn with, one of those created with that key for the first time in this run.
    fn used(&mut self, family: u64, key: u64, wanted: bool, now: Instant) {
        if !self.drawn.insert(key) {
            return;
        }
        if !wanted {
            self.count.late += 1;
            match self.named.get(&key) {
                Some(&(at, place)) if now.saturating_duration_since(at) >= LEAD => {
                    self.count.hit += 1;
                    self.count.hit_within += u64::from(place < LIMIT);
                }
                Some(_) => self.count.short += 1,
                None => {}
            }
        }
        let of = self.of.entry(family).or_insert_with(|| Family { used: false, known: Vec::new() });
        of.used = true;
        of.known.retain(|(k, _)| *k != key);
        self.name(family, now);
    }

    /// Names what is known of `family`, if it has been drawn with.
    fn name(&mut self, family: u64, now: Instant) {
        let Some(of) = self.of.get_mut(&family).filter(|of| of.used) else { return };
        for (key, item) in of.known.drain(..) {
            let place = self.named.len();
            self.named.insert(key, (now, place));
            if place < LIMIT {
                self.ready.push_back(item);
            }
        }
    }

    fn line(&self) -> String {
        let c = self.count;
        format!(
            "related pipelines (VICTORY_WARM_RELATED), since the start: {} drawn with that no earlier run had used; of them named {} ms ahead by \
             their shaders {} ({} among the first {LIMIT}), named later than that {}, not named {}; named in all {}",
            c.late,
            LEAD.as_millis(),
            c.hit,
            c.hit_within,
            c.short,
            c.late - c.hit - c.short,
            self.named.len(),
        )
    }
}

struct State {
    families: Families<std::sync::Weak<Pending>>,
    said: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(state.get_or_insert_with(|| State { families: Families::new(), said: None }))
}

/// The title created `p`. One load without the switch.
pub(super) fn created(p: &Arc<Pending>) {
    if mode() == Mode::Off {
        return;
    }
    let Some((family, key)) = p.family() else { return };
    let wanted = super::library::wanted_early(&p.key);
    with(|s| s.families.created(family, key, wanted, Arc::downgrade(p), Instant::now()));
}

/// `p` is drawn with for the first time. One load without the switch.
pub(super) fn used(p: &Arc<Pending>) {
    if mode() == Mode::Off {
        return;
    }
    let Some((family, key)) = p.family() else { return };
    let wanted = super::library::wanted_early(&p.key);
    let now = Instant::now();
    let line = with(|s| {
        s.families.used(family, key, wanted, now);
        let due = s.said.is_none_or(|at| now.duration_since(at) >= LINE_EVERY);
        if due {
            s.said = Some(now);
        }
        due.then(|| s.families.line())
    });
    if let Some(line) = line {
        tracing::info!("{line}");
    }
    if super::make::waiting() == 0 {
        feed();
    }
}

/// The workers have nothing left to make: the next few of the rule's, with
/// `=1`. (Called with no lock of the queues held.)
pub(super) fn feed() {
    if mode() != Mode::On {
        return;
    }
    let next: Vec<_> = with(|s| {
        let n = s.families.ready.len().min(BATCH);
        s.families.ready.drain(..n).collect()
    });
    for p in next.iter().filter_map(std::sync::Weak::upgrade) {
        super::make::begin(&p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_as_written() {
        for (value, want) in [
            (None, Some(Mode::Off)),
            (Some("0"), Some(Mode::Off)),
            (Some("count"), Some(Mode::Count)),
            (Some(" 1 "), Some(Mode::On)),
            (Some("all"), None),
        ] {
            assert_eq!(parse(value), want, "{value:?}");
        }
    }

    /// The others of a family are named once one of it is drawn with, whichever comes first, and none of another.
    #[test]
    fn a_draw_names_the_pipelines_with_its_shaders() {
        let now = Instant::now();
        let mut f = Families::new();
        for (family, key) in [(1, 10), (1, 11), (2, 20), (1, 11)] {
            f.created(family, key, false, key, now);
        }
        assert!(f.ready.is_empty(), "named before any was drawn with");
        f.used(1, 10, false, now);
        assert_eq!(f.ready, [11]);
        // One created later is named at once; one an earlier run used needs no naming, and names the others.
        f.created(1, 12, false, 12, now);
        f.created(2, 21, true, 21, now);
        assert_eq!(f.ready, [11, 12, 20]);
        assert_eq!(f.named.len(), 3);
    }

    /// A first use counts as named ahead only if that was [`LEAD`] before; one an earlier run used is not counted.
    #[test]
    fn a_first_use_is_told_by_when_it_was_named() {
        let now = Instant::now();
        let mut f = Families::new();
        for key in 0..4 {
            f.created(1, key, key == 0, key, now);
        }
        f.used(1, 0, true, now);
        f.used(1, 1, false, now + LEAD);
        f.used(1, 2, false, now + LEAD / 2);
        f.used(7, 70, false, now);
        // The title creates some twice: the second one's first use is no other pipeline's.
        f.used(1, 1, false, now + LEAD);
        f.used(7, 70, false, now);
        assert_eq!(f.count, Counts { late: 3, hit: 1, hit_within: 1, short: 1 });
        let line = f.line();
        assert!(line.contains(": 3 drawn with that no earlier run had used; of them named 500 ms ahead by their shaders 1 (1 among the first 128)"), "{line}");
        assert!(line.ends_with("named later than that 1, not named 1; named in all 3"), "{line}");
    }

    /// Past the limit pipelines are still named, for the count, and not started.
    #[test]
    fn no_more_than_the_limit_are_started() {
        let now = Instant::now();
        let mut f = Families::new();
        f.created(1, 0, true, 0, now);
        for key in 1..=LIMIT as u64 + 5 {
            f.created(1, key, false, key, now);
        }
        assert_eq!((f.ready.len(), f.named.len()), (LIMIT, LIMIT + 5));
        f.used(1, LIMIT as u64 + 5, false, now + LEAD);
        assert_eq!(f.count, Counts { late: 1, hit: 1, hit_within: 0, short: 0 });
    }
}
