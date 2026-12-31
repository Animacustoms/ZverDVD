//! mac: the heap slots noted at a mip handle ([`super::Entry::slots`]): one
//! table while they are [`FEW`] or fewer, as nearly every handle's are, and
//! past that pieces, each with the noted ones of a run of [`RUN`] slots of a
//! heap.
//!
//! It was one table however long until 29 December 2026. Such a table moves as
//! a whole when it grows, and here that is under the registry's lock, for which
//! the threads that write slots wait: 16384 slots took 2.6 ms (M1 Max, the
//! native build), and in a drive of 35 minutes one grew to 229,376 and moved
//! (12 ms, measured apart). An exchange of the handle's texture copied it whole
//! under the same lock (13 ms).
//!
//! In pieces no more than a run's slots move at a time (33 KB), and the table
//! of the runs is short: a heap of the title's of 1,245,184 slots has 4864. The
//! runs are those of the heaps' stripe locks and of
//! [`crate::descriptor::metal::slot_records`]. Pieces for every list were
//! dearer for the short ones, by half to twice (a first slot 116 ns and not 50,
//! noted again 26 and not 16): those keep the table. A list that went over to
//! pieces stays in them.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use super::Slot;
use crate::fast_keys::WordHash;

/// The slots of a run.
pub(super) const RUN: usize = 256;

/// A heap (its address) and a slot of it.
pub(super) type At = (usize, u32);

/// A heap and a run of it: its slots' index without the low eight bits.
pub(super) type RunAt = (usize, u32);

/// How many slots a list has in one table: as many as one of 1024 places takes. Going over to pieces moves them once,
/// where the table would have moved them to one of twice the size. (One that slots went from may move to that size
/// before: places given up do not always count as room again.)
pub(super) const FEW: usize = 896;

/// A run of more slots than this says where each lies ([`Run::at`]).
const INDEXED: usize = 16;

type Quick = BuildHasherDefault<WordHash>;

/// The places of a table that has room for `room`: 8 for 7, a power of two; none before its first. (At least: places
/// given up do not always count as room.)
fn table_places(room: usize) -> usize {
    if room == 0 { 0 } else { (room * 8 / 7).next_power_of_two() }
}

pub(super) fn run_of((heap, index): At) -> RunAt {
    (heap, index >> 8)
}

/// The noted slots of a run: `slots[i]` is the one whose index ends in `low[i]`. No two are the same, and there is
/// always one.
#[derive(Default)]
struct Run {
    low: Vec<u8>,
    slots: Vec<Slot>,
    /// `at[l]` is the place of the slot whose index ends in `l`, if there is one: else anything (`low` tells).
    at: Option<Box<[u8; RUN]>>,
}

impl Run {
    fn place(&self, low: u8) -> Option<usize> {
        match &self.at {
            Some(at) => Some(usize::from(at[usize::from(low)])).filter(|&place| self.low.get(place) == Some(&low)),
            None => self.low.iter().position(|&l| l == low),
        }
    }

    /// Adds a slot whose `low` is not there.
    fn push(&mut self, low: u8, slot: Slot) {
        self.low.push(low);
        self.slots.push(slot);
        if let Some(at) = &mut self.at {
            at[usize::from(low)] = (self.low.len() - 1) as u8;
        } else if self.low.len() > INDEXED {
            let mut at = Box::new([0; RUN]);
            for (place, &low) in self.low.iter().enumerate() {
                at[usize::from(low)] = place as u8;
            }
            self.at = Some(at);
        }
    }

    fn drop_place(&mut self, place: usize) {
        self.low.swap_remove(place);
        self.slots.swap_remove(place);
        // (The last one lies there now.)
        if let (Some(at), Some(&moved)) = (&mut self.at, self.low.get(place)) {
            at[usize::from(moved)] = place as u8;
        }
    }
}

/// The slots noted at a handle.
pub(super) enum List {
    Few(HashMap<At, Slot, Quick>),
    Many(Box<Runs>),
}

impl Default for List {
    fn default() -> Self {
        List::Few(HashMap::default())
    }
}

/// What an exchange takes of a list under the registry's lock: the slots themselves, or the runs to [`List::copy`] by.
pub(super) enum Taken {
    All(Vec<(At, Slot)>),
    Runs(Vec<RunAt>),
}

impl List {
    pub(super) fn len(&self) -> usize {
        match self {
            List::Few(table) => table.len(),
            List::Many(runs) => runs.len,
        }
    }

    /// The bytes they take: in the table 145 a place, of which it has 8 for 7 slots at most; in pieces 129 a place, the
    /// table of the runs and what says where a slot lies. Not what the allocator adds, nor that a piece's `low` begins
    /// with 8 places: some 39 bytes more for a run of one slot.
    pub(super) fn bytes(&self) -> usize {
        match self {
            List::Few(table) => table_places(table.capacity()) * (size_of::<(At, Slot)>() + 1),
            List::Many(runs) => runs.places * (size_of::<Slot>() + 1) + runs.indexed * RUN + table_places(runs.runs.capacity()) * (size_of::<(RunAt, Run)>() + 1),
        }
    }

    /// How many pieces they are in: none in a table.
    pub(super) fn pieces(&self) -> usize {
        match self {
            List::Few(_) => 0,
            List::Many(runs) => runs.runs.len(),
        }
    }

    /// Notes `slot` at `at`, in the place of what was noted there.
    #[inline]
    pub(super) fn insert(&mut self, at: At, slot: Slot) {
        match self {
            List::Few(table) if table.len() < FEW => {
                table.insert(at, slot);
            }
            // (Looked for first: a table that is full grows for a slot it has, too.)
            List::Few(table) => match table.get_mut(&at) {
                Some(noted) => *noted = slot,
                None => {
                    self.go_over();
                    self.insert(at, slot);
                }
            },
            List::Many(runs) => runs.insert(at, slot),
        }
    }

    /// From one table to pieces.
    #[cold]
    pub(super) fn go_over(&mut self) {
        if let List::Few(table) = self {
            let mut runs = Box::<Runs>::default();
            for (at, slot) in table.drain() {
                runs.insert(at, slot);
            }
            *self = List::Many(runs);
        }
    }

    #[cfg(test)]
    pub(super) fn get(&self, at: At) -> Option<&Slot> {
        match self {
            List::Few(table) => table.get(&at),
            List::Many(runs) => runs.get(at),
        }
    }

    /// Forgets the slot at `at` if it was noted from record `key`.
    pub(super) fn remove(&mut self, at: At, key: u64) {
        match self {
            List::Few(table) => {
                if table.get(&at).is_some_and(|slot| slot.0 == key) {
                    table.remove(&at);
                }
            }
            List::Many(runs) => runs.remove(at, key),
        }
    }

    /// Goes through the slots noted of a run, each with its place in the run, and forgets those `keep` says false of.
    /// (In the one table through all: a sweep is of long lists.)
    pub(super) fn retain(&mut self, of: RunAt, mut keep: impl FnMut(usize, &Slot) -> bool) {
        match self {
            List::Few(table) => table.retain(|&at, slot| run_of(at) != of || keep(at.1 as usize % RUN, slot)),
            List::Many(runs) => runs.retain(of, keep),
        }
    }

    pub(super) fn taken(&self) -> Taken {
        match self {
            List::Few(table) => Taken::All(table.iter().map(|(&at, &slot)| (at, slot)).collect()),
            List::Many(runs) => Taken::Runs(runs.runs()),
        }
    }

    /// [`Runs::copy`]. A list that said its runs and has none now is of a handle released and made anew since: its slots
    /// were made with what that one shows, and its own exchange makes them again.
    pub(super) fn copy(&self, runs: &[RunAt], out: &mut Vec<(At, Slot)>) -> usize {
        match self {
            List::Few(_) => runs.len(),
            List::Many(list) => list.copy(runs, out),
        }
    }

    /// All of them, by heap and index.
    #[cfg(test)]
    pub(super) fn all(&self) -> Vec<(At, Slot)> {
        let mut all = match self.taken() {
            Taken::All(all) => all,
            Taken::Runs(runs) => {
                let mut all = Vec::new();
                for run in runs {
                    self.copy(&[run], &mut all);
                }
                all
            }
        };
        all.sort_unstable_by_key(|&(at, _)| at);
        all
    }

    /// Whether what it says of itself is right.
    #[cfg(test)]
    pub(super) fn check(&self) {
        match self {
            List::Few(table) => assert!(table.len() <= FEW, "{} in one table", table.len()),
            List::Many(runs) => runs.check(),
        }
    }
}

/// The slots of a long list by runs.
#[derive(Default)]
pub(super) struct Runs {
    runs: HashMap<RunAt, Run, Quick>,
    /// The slots in all runs, the places those have memory for, and how many runs say where each lies.
    len: usize,
    places: usize,
    indexed: usize,
}

impl Runs {
    /// Notes `slot` at `at`, in the place of what was noted there.
    pub(super) fn insert(&mut self, at: At, slot: Slot) {
        let run = self.runs.entry(run_of(at)).or_default();
        let low = at.1 as u8;
        if let Some(place) = run.place(low) {
            run.slots[place] = slot;
            return;
        }
        if run.slots.len() == run.slots.capacity() {
            // (One, then twice as many, 256 at most: many a run has one slot of the handle's, and `Vec` begins with four.)
            let (had, more) = (run.slots.capacity(), run.slots.len().clamp(1, RUN - run.slots.len()));
            run.slots.reserve_exact(more);
            self.places += run.slots.capacity() - had;
        }
        let had = run.at.is_some();
        run.push(low, slot);
        self.indexed += usize::from(run.at.is_some() && !had);
        self.len += 1;
    }

    #[cfg(test)]
    pub(super) fn get(&self, at: At) -> Option<&Slot> {
        let run = self.runs.get(&run_of(at))?;
        run.place(at.1 as u8).map(|place| &run.slots[place])
    }

    /// Forgets the slot at `at` if it was noted from record `key`.
    pub(super) fn remove(&mut self, at: At, key: u64) {
        let Some(run) = self.runs.get_mut(&run_of(at)) else { return };
        let Some(place) = run.place(at.1 as u8).filter(|&place| run.slots[place].0 == key) else { return };
        run.drop_place(place);
        self.len -= 1;
        self.give_back(run_of(at));
    }

    /// Goes through the slots noted of a run, each with its place in the run, and forgets those `keep` says false of.
    pub(super) fn retain(&mut self, at: RunAt, mut keep: impl FnMut(usize, &Slot) -> bool) {
        let Some(run) = self.runs.get_mut(&at) else { return };
        let had = run.slots.len();
        let mut place = 0;
        while place < run.slots.len() {
            if keep(usize::from(run.low[place]), &run.slots[place]) {
                place += 1;
            } else {
                // (The last one comes here, and is asked of next.)
                run.drop_place(place);
            }
        }
        let gone = had - run.slots.len();
        if gone > 0 {
            self.len -= gone;
            self.give_back(at);
        }
    }

    /// After slots of a run went: it goes too if it is empty; one a quarter full or less keeps room for twice what it has.
    fn give_back(&mut self, at: RunAt) {
        let Some(run) = self.runs.get_mut(&at) else { return };
        let (len, had) = (run.slots.len(), run.slots.capacity());
        if len == 0 {
            self.indexed -= usize::from(run.at.is_some());
            self.runs.remove(&at);
            self.places -= had;
        } else if len * 4 <= had {
            run.slots.shrink_to(len * 2);
            run.low.shrink_to(len * 2);
            self.places -= had - run.slots.capacity();
            if run.slots.capacity() <= INDEXED && run.at.take().is_some() {
                self.indexed -= 1;
            }
        }
    }

    /// The runs that have a slot, in no order.
    pub(super) fn runs(&self) -> Vec<RunAt> {
        self.runs.keys().copied().collect()
    }

    /// Adds to `out` the slots of the first of `runs`, whole runs until it holds [`RUN`] slots or more, and says how many
    /// runs that were: one at least, and all if they have fewer, but no more than [`RUN`] (it is under a lock, and a run
    /// that went meanwhile has no slots).
    pub(super) fn copy(&self, runs: &[RunAt], out: &mut Vec<(At, Slot)>) -> usize {
        for (i, at) in runs.iter().take(RUN).enumerate() {
            if let Some(run) = self.runs.get(at) {
                out.extend(run.low.iter().zip(&run.slots).map(|(&low, &slot)| ((at.0, at.1 << 8 | u32::from(low)), slot)));
            }
            if out.len() >= RUN {
                return i + 1;
            }
        }
        runs.len().min(RUN)
    }

    /// Whether the counts are right, every run has slots and none has one twice.
    #[cfg(test)]
    pub(super) fn check(&self) {
        assert_eq!(self.len, self.runs.values().map(|r| r.slots.len()).sum::<usize>(), "slots");
        assert_eq!(self.places, self.runs.values().map(|r| r.slots.capacity()).sum::<usize>(), "places");
        assert_eq!(self.indexed, self.runs.values().filter(|r| r.at.is_some()).count(), "runs that say where");
        for (at, run) in &self.runs {
            assert!(run.at.is_some() || run.low.len() <= INDEXED, "{at:?}: {} looked through one by one", run.low.len());
            assert!(run.low.iter().enumerate().all(|(place, &low)| run.place(low) == Some(place)), "{at:?}: not found where it is");
            assert!(!run.slots.is_empty() && run.low.len() == run.slots.len(), "{at:?}: {} and {}", run.low.len(), run.slots.len());
            let mut seen = [false; RUN];
            assert!(run.low.iter().all(|&low| !std::mem::replace(&mut seen[usize::from(low)], true)), "{at:?}: one twice");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// The slots of the title's largest heap.
    const HEAP: u32 = 1_245_184;

    /// A slot that says its key in every part.
    fn slot(key: u64) -> Slot {
        (key, [key as u32; 14], [!key as u32; 16])
    }

    struct Dice(u64);

    impl Dice {
        fn next(&mut self, below: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) % below
        }
    }

    /// Random notes, removals and sweeps of a run, few and many slots to a run by turns, against a plain table: in a list
    /// that begins as one table, and in one of runs from the start. Runs go and come again, none fills to the last slot:
    /// that is the next test.
    #[test]
    fn the_runs_hold_what_a_plain_table_holds() {
        for (seed, long) in (1..=8u64).flat_map(|seed| [(seed, false), (seed, true)]) {
            let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let (mut runs, mut plain) = (List::default(), HashMap::<At, Slot>::new());
            if long {
                runs.go_over();
            }
            // (Two runs and a part of a third in each of two heaps.)
            for step in 0..60_000u64 {
                let filling = step / 6_000 % 2 == 0;
                let at = (1 + dice.next(2) as usize, dice.next(600) as u32);
                match dice.next(100) {
                    0 => {
                        let modulus = 2 + dice.next(5);
                        let of = run_of(at);
                        let mut asked = Vec::new();
                        runs.retain(of, |low, s| {
                            asked.push(low as u32);
                            s.0 % modulus != 0
                        });
                        asked.sort_unstable();
                        let mut there: Vec<u32> = plain.keys().filter(|&&a| run_of(a) == of).map(|a| a.1 & 255).collect();
                        there.sort_unstable();
                        assert_eq!(asked, there, "seed {seed}, step {step}: each is asked of once");
                        plain.retain(|&a, s| run_of(a) != of || s.0 % modulus != 0);
                    }
                    n if (n < 98) == filling => {
                        runs.insert(at, slot(step + 1));
                        plain.insert(at, slot(step + 1));
                    }
                    n => {
                        // (Every eighth with a record it was not noted from: it stays.)
                        let key = plain.get(&at).map_or(7, |s| s.0) + u64::from(n % 8 == 0);
                        runs.remove(at, key);
                        if plain.get(&at).is_some_and(|s| s.0 == key) {
                            plain.remove(&at);
                        }
                    }
                }
                assert_eq!(runs.len(), plain.len(), "seed {seed}, step {step}");
                assert_eq!(runs.get(at), plain.get(&at), "seed {seed}, step {step}: {at:?}");
                if step % 64 == 0 {
                    runs.check();
                    let mut all: Vec<(At, Slot)> = plain.iter().map(|(&at, &s)| (at, s)).collect();
                    all.sort_unstable_by_key(|&(at, _)| at);
                    assert!(runs.all() == all, "seed {seed}, step {step}: not the same slots");
                }
            }
            for (at, s) in plain {
                runs.remove(at, s.0);
            }
            runs.check();
            assert_eq!((runs.len(), runs.pieces()), (0, 0), "seed {seed}: something is left");
        }
    }

    /// All 256 slots of a run: noted, noted again in their places, taken away one by one, and noted once more.
    #[test]
    fn a_full_run_holds_every_slot_and_comes_again_after_it_went() {
        let mut runs = Runs::default();
        let at = |i: u32| (1usize, 512 + i * 37 % 256);
        for round in 0..2u64 {
            for (again, i) in (0..2u64).flat_map(|again| (0..256u32).map(move |i| (again, i))) {
                let key = 1 + round * 1000 + again * 500 + u64::from(i);
                runs.insert(at(i), slot(key));
                runs.check();
                assert_eq!((runs.len, runs.get(at(i))), (if again == 0 { i as usize + 1 } else { RUN }, Some(&slot(key))));
            }
            assert_eq!((runs.places, runs.indexed, runs.runs.len()), (RUN, 1, 1), "no more places than a run has slots");
            for n in 0..256u32 {
                let i = n * 91 % 256;
                runs.remove(at(i), 1 + round * 1000 + 500 + u64::from(i));
                runs.check();
                assert_eq!((runs.len, runs.get(at(i))), (255 - n as usize, None));
            }
            assert_eq!((runs.places, runs.indexed, runs.runs.len()), (0, 0, 0), "an empty run goes");
        }
    }

    #[test]
    fn a_copy_takes_whole_runs_until_it_has_enough() {
        let mut runs = Runs::default();
        (0..100).for_each(|i| runs.insert((1, i), slot(1)));
        (256..512).for_each(|i| runs.insert((1, i), slot(2)));
        runs.insert((2, 5), slot(3));
        let order = [(1, 0), (3, 9), (1, 1), (2, 0)];
        let mut out = Vec::new();
        assert_eq!(runs.copy(&order, &mut out), 3, "100 are too few, a run that is not there has none");
        assert_eq!(out.len(), 356);
        out.clear();
        assert_eq!(runs.copy(&order[3..], &mut out), 1);
        assert_eq!(out, [((2, 5), slot(3))]);
        assert_eq!(runs.copy(&[], &mut out), 0);
        out.clear();
        assert_eq!((runs.copy(&[(4, 0); 300], &mut out), out.len()), (RUN, 0), "no longer under the lock for runs that went");
    }

    #[test]
    fn a_tables_places_are_those_it_has() {
        assert_eq!([0, 3, 7, 14, 28, 448, FEW, 1792].map(table_places), [0, 4, 8, 16, 32, 512, 1024, 2048]);
        assert_eq!(List::default().bytes(), 0);
    }

    #[test]
    fn a_run_left_mostly_empty_gives_memory_back() {
        let mut list = List::default();
        list.go_over();
        (0..256).for_each(|i| list.insert((1, i), slot(1)));
        let full = list.bytes();
        for (left, most) in [(10, full / 3), (3, full / 20)] {
            list.retain((1, 0), |low, _| low < left);
            list.check();
            assert_eq!(list.len(), left);
            assert!(list.bytes() < most, "{left} left: {} of {full}", list.bytes());
        }
    }

    /// A list goes over to runs with the first slot past [`FEW`], holds the same then and later, and stays in them.
    #[test]
    fn a_long_list_goes_over_to_runs_and_holds_the_same() {
        // (No two alike below 5000.)
        let at = |i: u32| (1 + i as usize % 2, i * 37 % 5000);
        let (mut list, mut plain) = (List::default(), HashMap::<At, Slot>::new());
        let same = |list: &List, plain: &HashMap<At, Slot>| {
            list.check();
            let mut all: Vec<(At, Slot)> = plain.iter().map(|(&at, &s)| (at, s)).collect();
            all.sort_unstable_by_key(|&(at, _)| at);
            assert!(list.all() == all && list.len() == all.len(), "{} noted, {} wanted, or not the same", list.len(), all.len());
        };
        for i in 0..2000u32 {
            list.insert(at(i), slot(u64::from(i) + 1));
            plain.insert(at(i), slot(u64::from(i) + 1));
            assert_eq!(matches!(list, List::Few(_)), (i as usize) < FEW, "{i}");
            assert_eq!(matches!(list.taken(), Taken::All(_)), (i as usize) < FEW, "{i}");
            if i as usize == FEW - 1 {
                // (Full: a slot it has is no reason to go over.)
                list.insert(at(7), slot(8000));
                plain.insert(at(7), slot(8000));
                assert!(matches!(list, List::Few(_)));
            }
            if [FEW - 1, FEW, 1999].contains(&(i as usize)) {
                same(&list, &plain);
            }
        }
        for i in (0..2000).step_by(3) {
            list.insert(at(i), slot(9000 + u64::from(i)));
            plain.insert(at(i), slot(9000 + u64::from(i)));
        }
        same(&list, &plain);
        for i in 10..2000 {
            let key = plain.remove(&at(i)).unwrap().0;
            list.remove(at(i), key + 1);
            list.remove(at(i), key);
        }
        same(&list, &plain);
        assert!(matches!(list, List::Many(_)), "it goes back and forth");
    }

    /// Printed, not judged (meant for a release build): what a note costs in the list and in one table of all slots, as
    /// until 29 December 2026, and the longest single one, which is where such a table moves; then what the going over to
    /// runs takes, which is under the registry's lock.
    #[test]
    #[ignore = "a measurement: by name, alone, in a release build"]
    fn what_a_note_costs_in_runs_and_in_one_table() {
        const MANY: u32 = 229_377; // (one more than fits a table of 2^18 places)
        fn timed(mut note: impl FnMut(u32), n: u32) -> (f64, Duration) {
            let (began, mut last, mut longest) = (Instant::now(), Instant::now(), Duration::ZERO);
            for i in 0..n {
                note(i);
                // (The clock is read every 16th time: it costs as much as a note.)
                if i % 16 == 15 {
                    let now = Instant::now();
                    longest = longest.max(now - last);
                    last = now;
                }
            }
            (began.elapsed().as_secs_f64() * 1e9 / f64::from(n), longest)
        }
        fn middle(mut all: Vec<(f64, Duration)>) -> String {
            all.sort_by(|a, b| a.0.total_cmp(&b.0));
            let ns = all[all.len() / 2].0;
            all.sort_by_key(|a| a.1);
            format!("{ns:.0} ns, 16 of them at most {:.3} ms", all[all.len() / 2].1.as_secs_f64() * 1e3)
        }
        // How the slots lie: one after another; five apart; all over the heap.
        for (how, step) in [("side by side", 1u64), ("five apart", 5), ("all over", 1_000_003)] {
            let at = |i: u32| (1usize, (u64::from(i) * step % u64::from(HEAP)) as u32);
            let mut took: [Vec<(f64, Duration)>; 4] = Default::default();
            for turn in 0..9u64 {
                let mut runs = List::default();
                let mut plain = HashMap::<At, Slot>::new();
                let sides: [usize; 2] = if turn % 2 == 0 { [0, 1] } else { [1, 0] };
                for side in sides {
                    for again in 0..2u64 {
                        // (The second time in another order: the slots are there already.)
                        let nth = |i: u32| if again == 0 { i } else { (u64::from(i) * 100_003 % u64::from(MANY)) as u32 };
                        let s = slot(turn + again + 1);
                        took[side * 2 + again as usize].push(if side == 0 {
                            timed(|i| runs.insert(at(nth(i)), s), MANY)
                        } else {
                            timed(|i| _ = plain.insert(at(nth(i)), s), MANY)
                        });
                    }
                }
                assert_eq!((runs.len(), plain.len()), (MANY as usize, MANY as usize));
            }
            let [new, new_again, old, old_again] = took.map(middle);
            println!("{MANY} slots, {how}: runs: new {new}; there already {new_again} | one table: new {old}; there already {old_again}");
        }
        // Many handles with a slot or a few.
        for (handles, each) in [(8192usize, 1u32), (8192, 8), (1024, 60), (64, FEW as u32), (16, 2000)] {
            let mut took: [Vec<(f64, Duration)>; 4] = Default::default();
            for turn in 0..9usize {
                let mut runs: Vec<List> = (0..handles).map(|_| List::default()).collect();
                let mut plain: Vec<HashMap<At, Slot>> = (0..handles).map(|_| HashMap::new()).collect();
                let n = handles as u32 * each;
                let at = |i: u32| (1usize, (u64::from(i) * 1_000_003 % u64::from(HEAP)) as u32);
                for side in [turn % 2, 1 - turn % 2] {
                    for again in 0..2 {
                        let s = slot(again as u64 + 1);
                        took[side * 2 + again].push(if side == 0 {
                            timed(|i| runs[i as usize % handles].insert(at(i), s), n)
                        } else {
                            timed(|i| _ = plain[i as usize % handles].insert(at(i), s), n)
                        });
                    }
                }
            }
            let [new, new_again, old, old_again] = took.map(middle);
            println!("{handles} handles of {each}: runs: new {new}; there already {new_again} | one table each: new {old}; there already {old_again}");
        }
        // A list that stays short while slots go and others come: its table moves now and then all the same.
        const STAY: u32 = 800;
        let at = |i: u32| (1usize, (u64::from(i) * 1_000_003 % u64::from(HEAP)) as u32);
        let mut took: [Vec<(f64, Duration)>; 2] = Default::default();
        for turn in 0..9usize {
            for side in [turn % 2, 1 - turn % 2] {
                let (mut list, mut plain) = (List::default(), HashMap::<At, Slot>::new());
                for i in 0..STAY {
                    list.insert(at(i), slot(1));
                    plain.insert(at(i), slot(1));
                }
                took[side].push(if side == 0 {
                    timed(
                        |i| {
                            list.remove(at(i), 1);
                            list.insert(at(i + STAY), slot(1));
                        },
                        MANY,
                    )
                } else {
                    timed(
                        |i| {
                            plain.remove(&at(i));
                            plain.insert(at(i + STAY), slot(1));
                        },
                        MANY,
                    )
                });
                assert!(matches!(list, List::Few(_)));
            }
        }
        let [new, old] = took.map(middle);
        println!("a list of {STAY}, one slot goes and another comes: runs: {new} | one table: {old}");
        for (how, step) in [("side by side", 1u64), ("all over", 1_000_003)] {
            let mut took: Vec<Duration> = (0..101)
                .map(|_| {
                    let mut list = List::default();
                    (0..FEW as u64).for_each(|i| list.insert((1, (i * step % u64::from(HEAP)) as u32), slot(1)));
                    let began = Instant::now();
                    list.go_over();
                    began.elapsed()
                })
                .collect();
            took.sort_unstable();
            println!("a list of {FEW}, {how}, goes over to runs in {:?} (the middle of 101), {:?} at most", took[50], took[100]);
        }
    }
}
