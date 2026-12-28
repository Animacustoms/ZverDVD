//! mac: `VICTORY_WATER_ORDER=probe` (off by default), log only: how the
//! title's water pass falls around the turn of its water disturbers' banks.
//!
//! The title keeps what disturbs water (foam, ripples) in two managers, each
//! with two banks of records: writers add to one, readers use the other.
//! Once a frame a job worker turns both managers' banks round and empties the
//! new ones to write to. The water pass, which adds records and reads them,
//! runs on a recording thread, before that turn or after it, with nothing
//! that orders the two. Two things can come of it:
//!
//! - a pass before its frame's turn adds to a bank that already has the pass
//!   of the frame before: one generation then holds two frames, and another
//!   none (foam that doubles and drops out);
//! - inside one pass the title reads the number of records once under the
//!   manager's lock and then again at seven places without it: a turn
//!   between them gives the later ones another bank's number.
//!
//! This counts how often either happens and changes nothing: every call goes
//! on to the title's own function with its own arguments, once, and its
//! result is given back. None of the title's memory is read; a manager is
//! told by its address alone. A lock of ours another thread holds is not
//! waited for: that event is left out, and counted as left out.
//!
//! From larp-macos (7ee22266, GPL-3.0-or-later, crates/larp-hle/src/
//! water_order.rs): the places, the two counts and their tests. Only its
//! probe is here. Its cure (records held back and added after the turn, the
//! number of records held steady) is not taken, and `=1` is refused.
//! Different here: the turn is met at its function's start, not at the jump
//! into it, and the records are those the pass asks to add (its three
//! calls), not those that reach the manager. No code of the title's is
//! stored, only offsets and hashes (docs/asset-policy.md).

// (Placed on Windows alone; what it counts is tested natively as well.)
#![cfg_attr(not(windows), allow(dead_code))]

pub const SWITCH: &str = "VICTORY_WATER_ORDER";

/// Frame swaps between two looks at the counts for the line.
const LINE_EVERY_SWAPS: u64 = 150;

/// What was so when a water pass began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Open {
    /// The generation it began in ([`Ledger::rotations`]); 0: before the first turn.
    generation: u64,
    /// It began before its swap's turn.
    early: bool,
}

/// How the passes fell around the turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Ledger {
    rotations: u64,
    /// The swap count at the last turn.
    rotated_at: u64,
    /// Passes that began in the generation now open.
    passes_here: u64,
    passes: u64,
    records: u64,
    /// Passes after their frame's turn, before it, and with a turn inside.
    late: u64,
    early: u64,
    split: u64,
    /// Generations closed by a turn one swap after the last.
    closed: u64,
    /// Of those, the ones where no pass or more than one began.
    anomalous: u64,
}

impl Ledger {
    const fn new() -> Self {
        Self {
            rotations: 0,
            rotated_at: 0,
            passes_here: 0,
            passes: 0,
            records: 0,
            late: 0,
            early: 0,
            split: 0,
            closed: 0,
            anomalous: 0,
        }
    }

    /// A pass has begun at swap count `began`. It counts in the generation it
    /// begins in, also where a turn falls inside it.
    fn pass_begins(&mut self, began: u64) -> Open {
        if self.rotations == 0 {
            return Open::default();
        }
        self.passes_here += 1;
        Open {
            generation: self.rotations,
            early: self.rotated_at < began,
        }
    }

    /// That pass has returned, having asked for `records` to be added.
    fn pass_ends(&mut self, open: Open, records: u64) {
        self.passes += 1;
        self.records += records;
        if open.generation == 0 {
            return;
        }
        if open.generation != self.rotations {
            self.split += 1;
        } else if open.early {
            self.early += 1;
        } else {
            self.late += 1;
        }
    }

    /// The banks have been turned at swap count `swaps`.
    fn rotated(&mut self, swaps: u64) {
        if self.rotations != 0 && swaps == self.rotated_at + 1 {
            self.closed += 1;
            if self.passes_here != 1 {
                self.anomalous += 1;
            }
        }
        self.rotations += 1;
        self.rotated_at = swaps;
        self.passes_here = 0;
    }
}

/// The numbers of records a thread's water pass has read under the locks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reads {
    /// A water pass runs on this thread.
    active: bool,
    locked: [Option<i32>; 2],
}

impl Reads {
    const IDLE: Self = Self {
        active: false,
        locked: [None; 2],
    };
    const ENTERED: Self = Self {
        active: true,
        locked: [None; 2],
    };

    /// `count` was read under the lock of `manager`; a later one replaces it.
    fn locked(&mut self, manager: usize, count: i32) {
        if self.active {
            self.locked[manager] = Some(count);
        }
    }

    /// `count` was read of `manager` without its lock: whether it is the
    /// number read under it (`None`: the pass has read none there).
    fn same(&self, manager: usize, count: i32) -> Option<bool> {
        self.locked[manager]
            .filter(|_| self.active)
            .map(|locked| locked == count)
    }
}

/// The line: `of` the passes, `reads` without the lock after one with it,
/// `other` of them another number, `skipped` events left out.
fn line(of: &Ledger, reads: u64, other: u64, skipped: u64) -> String {
    format!(
        "{SWITCH}: {} water passes since the start ({} records asked for): {} after their frame's turn of the banks, {} before it, {} with a turn inside; \
         of {} generations closed one swap apart {} had no pass or more than one; \
         numbers of records read without the lock after one with it {}, of them another number {}; events left out {}",
        of.passes,
        of.records,
        of.late,
        of.early,
        of.split,
        of.closed,
        of.anomalous,
        reads,
        other,
        skipped
    )
}

/// What the switch asks for: `Ok(false)` nothing, `Ok(true)` the count.
fn asked(value: Option<&str>) -> Result<bool, String> {
    match value.map(str::trim) {
        None | Some("" | "0") => Ok(false),
        Some(v) if v.eq_ignore_ascii_case("probe") => Ok(true),
        Some(other) => Err(format!(
            "{SWITCH}={other}: only `probe` is known here, which counts and changes nothing; nothing is placed"
        )),
    }
}

#[cfg(windows)]
mod place {
    use super::*;
    use crate::hook_set::{Hashed, HookSet};
    use crate::phase_count::BUILD;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::*};
    use std::sync::{Mutex, MutexGuard, TryLockError};

    /// The two managers of disturbers (data).
    const MANAGERS: [usize; 2] = [0xa4d_c080, 0xa6f_c7e0];
    const PASS: usize = 0x262_3bd0;
    const SUBMIT: usize = 0x8e_0b50;
    const SWAP: usize = 0x8d_e430;
    const COUNT: usize = 0x62_b420;
    /// The function that calls the water pass, and the turn of the banks.
    const OUTER: usize = 0xa8_dde0;
    const ROTATE: usize = 0x39_5990;

    /// The direct calls that go to ours: where, and what they call.
    pub(super) const PASS_CALL: (usize, usize) = (0xa8_de37, PASS);
    pub(super) const SUBMIT_CALLS: [(usize, usize); 3] = [
        (0xaa_453b, SUBMIT),
        (0xaa_49ed, SUBMIT),
        (0xaa_4b0a, SUBMIT),
    ];
    pub(super) const SWAP_CALL: (usize, usize) = (0x8d_e424, SWAP);
    pub(super) const LOCKED_CALL: (usize, usize) = (0x62_aef0, COUNT);
    pub(super) const UNLOCKED_CALLS: [(usize, usize); 7] = [
        (0x62_ad32, COUNT),
        (0x88_cf4a, COUNT),
        (0x153_4db0, COUNT),
        (0xaa_3aaa, COUNT),
        (0x1fe_3b4e, COUNT),
        (0xd3_0f0e, COUNT),
        (0xd3_0fcf, COUNT),
    ];

    /// The bytes of a direct call at `at` to `to`.
    pub(super) fn call_bytes((at, to): (usize, usize)) -> [u8; 5] {
        let [a, b, c, d] = (to.wrapping_sub(at + 5) as u32).to_le_bytes();
        [0xe8, a, b, c, d]
    }

    static BASE: AtomicUsize = AtomicUsize::new(0);
    static OUTER_WAS: AtomicUsize = AtomicUsize::new(0);
    static ROTATE_WAS: AtomicUsize = AtomicUsize::new(0);
    static SWAPS: AtomicU64 = AtomicU64::new(0);
    static LEDGER: Mutex<Ledger> = Mutex::new(Ledger::new());
    static READS_AFTER: AtomicU64 = AtomicU64::new(0);
    static OTHER_NUMBER: AtomicU64 = AtomicU64::new(0);
    static SKIPPED: AtomicU64 = AtomicU64::new(0);

    thread_local! {
        /// The records the open pass has asked for (`None`: none is open).
        static RECORDS: Cell<Option<u64>> = const { Cell::new(None) };
        static READS: Cell<Reads> = const { Cell::new(Reads::IDLE) };
    }

    type Function = extern "system" fn(usize, usize, usize, usize) -> usize;

    /// The title's function `offset` into its image.
    fn title(offset: usize) -> Function {
        // SAFETY: `BASE` is stored before a call can reach ours; the title's
        // own function there, of four arguments of a word at most.
        unsafe { std::mem::transmute::<usize, Function>(BASE.load(Relaxed) + offset) }
    }

    /// The title's function as it was before its detour.
    fn was(entry: &AtomicUsize) -> Function {
        // SAFETY: stored by `detour` before the function reaches the hook.
        unsafe { std::mem::transmute::<usize, Function>(entry.load(Acquire)) }
    }

    /// The ledger, where no other thread holds it.
    pub(super) fn try_held(ledger: &Mutex<Ledger>) -> Option<MutexGuard<'_, Ledger>> {
        match ledger.try_lock() {
            Ok(held) => Some(held),
            Err(TryLockError::Poisoned(held)) => Some(held.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    fn ledger() -> Option<MutexGuard<'static, Ledger>> {
        let held = try_held(&LEDGER);
        if held.is_none() {
            SKIPPED.fetch_add(1, Relaxed);
        }
        held
    }

    fn manager(at: usize) -> Option<usize> {
        let base = BASE.load(Relaxed);
        MANAGERS.iter().position(|m| base + m == at)
    }

    /// The water pass.
    extern "system" fn pass(a: usize, b: usize, c: usize, d: usize) -> usize {
        // (One inside another is the outer one's.)
        let open = if RECORDS.get().is_none() {
            ledger().map(|mut l| l.pass_begins(SWAPS.load(Relaxed)))
        } else {
            None
        };
        if open.is_some() {
            RECORDS.set(Some(0));
        }
        let result = title(PASS)(a, b, c, d);
        if let Some(open) = open {
            let records = RECORDS.take().unwrap_or(0);
            if let Some(mut l) = ledger() {
                l.pass_ends(open, records);
            }
        }
        result
    }

    /// A record the pass asks to add.
    extern "system" fn submit(a: usize, b: usize, c: usize, d: usize) -> usize {
        if let Some(n) = RECORDS.get() {
            RECORDS.set(Some(n + 1));
        }
        title(SUBMIT)(a, b, c, d)
    }

    /// The turn of both managers' banks (its argument is the first one). It
    /// returns with their locks held, as the title's does.
    extern "system" fn rotate(a: usize, b: usize, c: usize, d: usize) -> usize {
        let result = was(&ROTATE_WAS)(a, b, c, d);
        if manager(a) == Some(0)
            && let Some(mut l) = ledger()
        {
            l.rotated(SWAPS.load(Relaxed));
        }
        result
    }

    /// The engine's frame swap; the line is written here.
    extern "system" fn swap(a: usize, b: usize, c: usize, d: usize) -> usize {
        let result = title(SWAP)(a, b, c, d);
        let swaps = SWAPS.fetch_add(1, Relaxed) + 1;
        if swaps.is_multiple_of(LINE_EVERY_SWAPS) {
            say();
        }
        result
    }

    fn say() {
        static SAID: AtomicU64 = AtomicU64::new(0);
        let Some(now) = ledger().map(|l| *l) else {
            return;
        };
        // (Nothing since the last line: none.)
        if SAID.swap(now.passes + now.closed, Relaxed) != now.passes + now.closed {
            tracing::info!(
                "{}",
                line(
                    &now,
                    READS_AFTER.load(Relaxed),
                    OTHER_NUMBER.load(Relaxed),
                    SKIPPED.load(Relaxed)
                )
            );
        }
    }

    /// The function around the water pass, in which the reads are compared.
    extern "system" fn outer(a: usize, b: usize, c: usize, d: usize) -> usize {
        let before = READS.replace(Reads::ENTERED);
        let result = was(&OUTER_WAS)(a, b, c, d);
        READS.set(before);
        result
    }

    /// The number of records read under the manager's lock.
    extern "system" fn count_locked(a: usize, b: usize, c: usize, d: usize) -> usize {
        let result = title(COUNT)(a, b, c, d);
        if let Some(m) = manager(a) {
            let mut reads = READS.get();
            reads.locked(m, result as i32);
            READS.set(reads);
        }
        result
    }

    /// The same read without it.
    extern "system" fn count_unlocked(a: usize, b: usize, c: usize, d: usize) -> usize {
        let result = title(COUNT)(a, b, c, d);
        if let Some(same) = manager(a).and_then(|m| READS.get().same(m, result as i32)) {
            READS_AFTER.fetch_add(1, Relaxed);
            if !same {
                OTHER_NUMBER.fetch_add(1, Relaxed);
            }
        }
        result
    }

    /// Everything that is placed, and what it relies on.
    pub(super) fn hooks() -> HookSet {
        let mut set = HookSet::new();
        // (The number's own function is called, not changed; its start says it is that one.)
        set.expect(
            "the number of records",
            COUNT,
            Hashed::new(9, "42653394b289ace3"),
        );
        set.expect(
            "the turn of the banks",
            ROTATE,
            Hashed::new(13, "b53c558b3d934636"),
        );
        for manager in MANAGERS {
            set.within("a manager of water disturbers", manager, 8);
        }
        let mut call = |what, site: (usize, usize), hook: Function| {
            set.call_site(what, site.0, &call_bytes(site), hook as usize)
        };
        call("the water pass", PASS_CALL, pass);
        for site in SUBMIT_CALLS {
            call("a record of the water pass", site, submit);
        }
        call("the frame swap", SWAP_CALL, swap);
        call(
            "the number of records under the lock",
            LOCKED_CALL,
            count_locked,
        );
        for site in UNLOCKED_CALLS {
            call(
                "the number of records without the lock",
                site,
                count_unlocked,
            );
        }
        // `push; sub rsp` and `push; push; sub rsp`: whole instructions, none
        // that names a place relative to itself.
        set.detour(
            "the function around the water pass",
            OUTER,
            Hashed::new(5, "98d3c32ace407e54"),
            &[],
            outer as Function as usize,
            &OUTER_WAS,
        );
        set.detour(
            "the turn of the banks",
            ROTATE,
            Hashed::new(6, "f66cd1c11b5a3cd7"),
            &[],
            rotate as Function as usize,
            &ROTATE_WAS,
        );
        set
    }

    /// Places the count in the image of `size` bytes mapped at `base`, whose
    /// original's BLAKE3 (hex) is `build`, where the switch is `probe`. The
    /// start-up line, if it is asked for.
    ///
    /// # Safety
    /// The title's image is mapped at `base` for `size` bytes and stays so;
    /// no thread runs its code yet.
    pub unsafe fn at_start(
        value: Option<&str>,
        build: &str,
        base: usize,
        size: u32,
    ) -> Option<String> {
        match asked(value) {
            Ok(false) => return None,
            Ok(true) => {}
            Err(why) => return Some(why),
        }
        if !build
            .get(..BUILD.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(BUILD))
        {
            return Some(format!(
                "NOT counted ({SWITCH}=probe): not the build it was written for"
            ));
        }
        BASE.store(base, Relaxed);
        // SAFETY: the caller's promise. Each call replaced is a direct call
        // whose bytes are compared, and ours takes and gives what the
        // function it names does; the two functions' first bytes, compared by
        // their hash, are whole instructions with no relative operand.
        Some(match unsafe { hooks().place(base, size as usize) } {
            // (Dropped: the hooks stay in for the run.)
            Ok(placed) => format!(
                "the water pass is counted around the turn of its banks at {} places ({SWITCH}=probe); nothing else changes",
                placed.len()
            ),
            Err(why) => format!("NOT counted ({SWITCH}=probe): {why}"),
        })
    }
}

#[cfg(windows)]
pub use place::at_start;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_probe_is_known() {
        for off in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert_eq!(asked(off), Ok(false), "{off:?}");
        }
        for probe in ["probe", " PROBE ", "Probe"] {
            assert_eq!(asked(Some(probe)), Ok(true), "{probe:?}");
        }
        for other in ["1", "on", "probes"] {
            assert!(
                asked(Some(other))
                    .unwrap_err()
                    .contains("nothing is placed"),
                "{other:?}"
            );
        }
    }

    /// Passes in each generation closed by the turns, frame by frame:
    /// `history`'s bit is set where the frame's pass came before its turn.
    fn generations(history: u32, frames: u32) -> Vec<u32> {
        let (mut closed, mut here, mut turned) = (Vec::new(), 0, false);
        for f in 0..frames {
            let early = history & (1 << f) != 0;
            here += u32::from(early);
            if turned {
                closed.push(here);
            }
            (here, turned) = (u32::from(!early), true);
        }
        closed
    }

    #[test]
    fn doubled_and_empty_generations_are_counted_in_every_order_of_twelve_frames() {
        const FRAMES: u32 = 12;
        assert_eq!(generations(0b0010, 4), [2, 0, 1], "late, early, late, late");
        for history in 0u32..1 << FRAMES {
            let mut l = Ledger::new();
            for f in 0..FRAMES {
                let swaps = u64::from(f) + 1;
                let early = history & (1 << f) != 0;
                if !early {
                    l.rotated(swaps);
                }
                let open = l.pass_begins(swaps);
                l.pass_ends(open, 3);
                if early {
                    l.rotated(swaps);
                }
            }
            let odd = generations(history, FRAMES)
                .iter()
                .filter(|&&n| n != 1)
                .count() as u64;
            assert_eq!(
                (l.closed, l.anomalous),
                (u64::from(FRAMES) - 1, odd),
                "{history:#b}"
            );
            assert_eq!(
                (l.passes, l.records, l.split),
                (u64::from(FRAMES), 3 * u64::from(FRAMES), 0)
            );
            // (A first pass before any turn is not judged.)
            assert_eq!(
                (l.early, l.late),
                (
                    u64::from((history & !1).count_ones()),
                    u64::from(FRAMES - history.count_ones())
                ),
                "{history:#b}"
            );
        }
    }

    #[test]
    fn a_turn_inside_a_pass_is_neither_early_nor_late() {
        let mut l = Ledger::new();
        l.rotated(1);
        let open = l.pass_begins(2);
        l.rotated(2);
        l.pass_ends(open, 1);
        assert_eq!((l.split, l.early, l.late), (1, 0, 0));
        assert_eq!((l.closed, l.anomalous), (1, 0), "it counts where it began");
        l.rotated(3);
        assert_eq!((l.closed, l.anomalous), (2, 1), "and the next one had none");
        // Two swaps with no turn (a pause, a load): that generation is not judged.
        l.rotated(5);
        assert_eq!((l.closed, l.anomalous), (2, 1));
    }

    #[test]
    fn a_read_is_compared_with_the_last_one_under_its_own_managers_lock() {
        let mut r = Reads::ENTERED;
        assert_eq!(r.same(0, 5), None, "none under the lock yet");
        r.locked(0, 5);
        assert_eq!(
            (r.same(0, 5), r.same(0, 3), r.same(1, 5)),
            (Some(true), Some(false), None)
        );
        r.locked(0, 8);
        assert_eq!((r.same(0, 8), r.same(0, 5)), (Some(true), Some(false)));
        let mut idle = Reads::IDLE;
        idle.locked(0, 5);
        assert_eq!(
            (idle, idle.same(0, 3)),
            (Reads::IDLE, None),
            "outside a pass nothing is kept"
        );
    }

    #[test]
    fn the_line_has_every_count() {
        let l = Ledger {
            passes: 1,
            records: 2,
            late: 3,
            early: 4,
            split: 5,
            closed: 6,
            anomalous: 7,
            ..Ledger::new()
        };
        let line = line(&l, 8, 9, 10);
        for part in [
            "1 water passes",
            "(2 records",
            " 3 after",
            " 4 before",
            " 5 with a turn",
            "of 6 generations",
            "apart 7 had",
            "with it 8,",
            "number 9;",
            "left out 10",
        ] {
            assert!(line.contains(part), "{part:?} is not in {line:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_ledger_another_thread_holds_is_not_waited_for() {
        let ledger = std::sync::Mutex::new(Ledger::new());
        let held = ledger.lock().unwrap();
        assert!(place::try_held(&ledger).is_none());
        drop(held);
        assert!(place::try_held(&ledger).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn another_build_and_another_image_place_nothing() {
        use crate::phase_count::BUILD;
        // SAFETY: nothing is read: the switch or the build is refused first.
        let said = |value, build| unsafe { at_start(value, build, 0x1000, u32::MAX) };
        assert_eq!(said(None, BUILD), None);
        assert!(
            said(Some("1"), BUILD)
                .unwrap()
                .contains("nothing is placed")
        );
        assert!(
            said(Some("probe"), "c99f876b74d4a77f")
                .unwrap()
                .starts_with("NOT counted")
        );
        let set = place::hooks();
        assert_eq!(set.conflicts(), Vec::<String>::new());
        assert_eq!(set.len(), 15);
        // An image of zeros, too small for any of the places.
        let image = vec![0u8; 0x1000];
        // SAFETY: the vector is the image.
        assert!(unsafe { set.check(image.as_ptr() as usize, image.len()) }.is_err());
    }

    /// Every byte the count relies on, in the user's own copy of the image.
    #[cfg(windows)]
    #[test]
    fn the_places_are_in_the_titles_image() {
        let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty())
        else {
            println!(
                "SKIPPED the_places_are_in_the_titles_image: VICTORY_TEST_TITLE_IMAGE names no image"
            );
            return;
        };
        let file = std::fs::read(path).expect("the image");
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let sections = word(pe + 6) & 0xffff;
        let table = pe + 24 + (word(pe + 20) & 0xffff);
        let size = word(pe + 24 + 56);
        // As the loader maps it: each section at its place.
        let mut image = vec![0u8; size];
        for s in (0..sections).map(|i| table + 40 * i) {
            let (long, at, raw, from) = (word(s + 8), word(s + 12), word(s + 16), word(s + 20));
            let n = long.min(raw);
            image[at..at + n].copy_from_slice(&file[from..from + n]);
        }
        // SAFETY: the vector is the image; nothing is written.
        unsafe { place::hooks().check(image.as_ptr() as usize, size) }.expect("every place");
    }
}
