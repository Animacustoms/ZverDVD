//! mac: `VICTORY_SLOT_LATE=close` (off by default): a view heap's changed slots of plain buffer views are made when a
//! list closes, all in one pass, not at each draw that finds a few of them.
//!
//! D3D12 lets a title write a table's descriptors until the list that reads them is submitted, and every submission makes
//! all slots told of ([`super::reports`]) before it runs. A draw that finds a slot changed makes it early, and needs that
//! only of a texture (whether its depth twin or its copy back is due): never of a constant buffer view or a plain buffer
//! view. Made five at a time by six threads a slot costs about 680 ns, in one pass with the lock taken once about 116
//! (test `14bd0f0c`; the locks are fought over less in the game).
//!
//! * A draw passes a changed slot by if it is of a plain buffer view and its mark stands now: whoever takes the mark makes
//!   the slot, and the submission of this list takes all there are. A slot nothing told of is made at the draw, as ever.
//! * A closing list makes what is told of so far on its own thread ([`super::sync_told_at_close`]). It waits for nobody:
//!   where `BUILDING` is busy the rest keep their marks, for the submission. The marks stay until the slots are made
//!   ([`super::reports::early`]), so a submission that comes meanwhile makes them itself.
//! * A submission holds `metal_ahead`'s lock from taking marks until its slots are written ([`super::metal_ahead::call`]):
//!   another's must not find the marks of its lists taken and the slots not made.
//! * The wraps of the slots made so are held by every submission of the frame and of the next until the GPU is done with
//!   it ([`hold`], [`held`]), as a slot made at a draw has its wrap held by the list.
//! * A list is looked up again at its submission where memory was added since it was begun, too (`metal::queue`): the empty
//!   slots its draws met saw to that by chance.
//!
//! `check`: draws make their slots as ever, and those `close` would have passed by are counted, and those it would not;
//! the line says what the counting took. `VICTORY_METAL_AB=slot_late` with `close`: in every other 64 frames. The halves do
//! not show all it costs: submissions take turns, wraps are held and lists looked up again in both. For that, a run
//! without the switch.
//!
//! After HybridMac's `WINMAC_SLOT_LATE` (changed: see `NOTICE.txt`), GPL-3.0-or-later. There a draw passes by without
//! asking for the mark, and a pass of its own writes the slots; here the writer is the one there was.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use super::metal::MetalHeap;
use super::reports;
use crate::metal::memory::Pins;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Late {
    #[default]
    Off,
    Check,
    Close,
    /// [`Late::Close`] in half B of `VICTORY_METAL_AB=slot_late`.
    Halves,
}

fn late_of(value: Option<&str>, ab: Option<&str>) -> Late {
    match (value.map(str::trim), ab.map(str::trim)) {
        (Some("check"), _) => Late::Check,
        (Some("close"), Some("slot_late")) => Late::Halves,
        (Some("close"), _) => Late::Close,
        _ => Late::Off,
    }
}

#[cfg(test)]
pub(super) static TEST: Mutex<Option<Late>> = Mutex::new(None);

/// The switch. Needs `VICTORY_SLOT_DIRECT=1`, whose shapes say which views are of plain buffers.
fn set() -> Late {
    #[cfg(test)]
    if let Some(late) = *TEST.lock().unwrap_or_else(|e| e.into_inner()) {
        return late;
    }
    static SET: OnceLock<Late> = OnceLock::new();
    *SET.get_or_init(|| {
        let (value, ab) = (std::env::var("VICTORY_SLOT_LATE").ok(), std::env::var("VICTORY_METAL_AB").ok());
        let late = late_of(value.as_deref(), ab.as_deref());
        if late != Late::Off && !super::metal::direct_on() {
            tracing::warn!("VICTORY_SLOT_LATE does nothing: it needs VICTORY_SLOT_DIRECT=1");
            return Late::Off;
        }
        match late {
            Late::Off if ab.is_some_and(|ab| ab.trim() == "slot_late") => tracing::warn!("VICTORY_METAL_AB=slot_late does nothing: its switch (VICTORY_SLOT_LATE=close) is off"),
            Late::Off => {}
            Late::Check => tracing::info!("VICTORY_SLOT_LATE=check: the changed slots of buffer views that =close would leave to the closing of lists are counted; they are made at the draw, as without it"),
            _ => tracing::info!(halves = late == Late::Halves, "VICTORY_SLOT_LATE=close: changed slots of buffer views are made when a list closes, the rest at the submission"),
        }
        late
    })
}

/// Whether slots may be left to the closing of lists in this run: what guards that is on in both halves.
#[inline]
pub(crate) fn closes() -> bool {
    matches!(set(), Late::Close | Late::Halves)
}

/// A slot was not made after its submission: lists to come leave none, till the run ends.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Whether they are now.
fn passes_now() -> bool {
    if STOPPED.load(Relaxed) {
        return false;
    }
    match set() {
        Late::Close => true,
        Late::Halves => crate::frame::half_b(crate::frame::current()),
        _ => false,
    }
}

/// One in this many slots passed by is looked at after the next submission ([`look`]).
const LOOKED_AT: u32 = 64;
/// One in this many looks of `check` is timed.
const TIMED: u32 = 256;

/// What a list's draws met, counted on its thread and added up at its Close.
#[derive(Default)]
pub(crate) struct Seen {
    counting: bool,
    passes: bool,
    told: u32,
    untold: u32,
    timed: [u64; 2],
    looked: Vec<(u64, u32)>,
}

impl Seen {
    /// Of a new list.
    pub(crate) fn begin() -> Seen {
        let passes = passes_now();
        Seen { counting: passes || set() == Late::Check, passes, ..Seen::default() }
    }

    /// Whether the list's draws leave slots at all.
    #[inline]
    pub(crate) fn passes(&self) -> bool {
        self.passes
    }

    /// Whether a draw leaves slot `index` of the title heap at `start`, which it found changed, to the closing of its list
    /// or the submission: its record is at `handle`, mapped.
    #[inline]
    pub(crate) fn leaves(&mut self, start: u64, index: u32, handle: u64) -> bool {
        self.counting && self.told_of(start, index, handle)
    }

    #[inline(never)]
    fn told_of(&mut self, start: u64, index: u32, handle: u64) -> bool {
        let timed = (!self.passes && self.told.wrapping_add(self.untold) % TIMED == 0).then(Instant::now);
        let plain = super::metal::plain_buffer(handle);
        let told = plain && reports::marked(start, index);
        if plain {
            *(if told { &mut self.told } else { &mut self.untold }) += 1;
        }
        if let Some(from) = timed {
            self.timed[0] += 1;
            self.timed[1] += from.elapsed().as_nanos() as u64;
        }
        let leaves = told && self.passes;
        if leaves && self.told % LOOKED_AT == 0 {
            self.looked.push((start, index));
        }
        leaves
    }

    /// The list closes; whether its thread makes the slots told of.
    pub(crate) fn close(&mut self) -> bool {
        if !self.counting {
            return false;
        }
        let this = std::mem::take(self);
        for (n, more) in [(TOLD, u64::from(this.told)), (UNTOLD, u64::from(this.untold)), (TIMED_N, this.timed[0]), (TIMED_NS, this.timed[1])] {
            add(n, more);
        }
        if !this.looked.is_empty() {
            LOOKED.lock().unwrap_or_else(|e| e.into_inner()).extend(this.looked);
        }
        this.passes
    }
}

/// Slots passed by of lists that are closed, to look at once a submission has made what was told of: heap, slot.
static LOOKED: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// A submission has made the told slots of the heap at `start` (its lock held): each slot looked at shows its record, is
/// told of again, or lost its wrap since (the next submission's, `MetalHeap::sync_forgotten`).
pub(super) fn look(twin: &MetalHeap, start: u64, step: u64) {
    if !closes() {
        return;
    }
    let looked = std::mem::take(&mut *LOOKED.lock().unwrap_or_else(|e| e.into_inner()));
    for (heap, index) in looked {
        let handle = start + u64::from(index) * step;
        if heap != start || !crate::host::source_region(handle as usize).1 {
            continue;
        }
        add(LOOKS, 1);
        // (A store writes its record first and its mark after: one met between the two is told of in a moment.)
        let right = || !twin.unmade(index, handle) || twin.was_forgotten(index) || reports::marked(start, index);
        let spins = |_| {
            std::hint::spin_loop();
            right()
        };
        if right() || (0..4096).any(spins) {
            continue;
        }
        add(MISSED, 1);
        if !STOPPED.swap(true, Relaxed) {
            tracing::warn!(slot = index, "VICTORY_SLOT_LATE=close: a slot a draw left to the submission is not made after it: draws make their slots themselves from now on");
        }
    }
}

/// The wraps of slots made while lists closed or before submissions, of a frame.
type Kept = Arc<Mutex<Pins>>;

/// Those of the frame and of the one before it.
static HELD: Mutex<Option<(u64, [Kept; 2])>> = Mutex::new(None);

fn turned(frame: u64) -> [Kept; 2] {
    // (Let go once the lock is: the last holder of a frame's pins drops them.)
    let mut old = None;
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let (at, kept) = held.get_or_insert_with(|| (frame, Default::default()));
    // (Forward alone: a thread that read the frame before another turned to the next must not turn it back.)
    if frame > *at {
        *at = frame;
        kept.swap(0, 1);
        old = Some(std::mem::take(&mut kept[0]));
    }
    let now = kept.clone();
    drop(held);
    drop(old);
    now
}

/// Runs `make`, which makes slots no list has for its own: the wraps they show are held for the submissions ([`held`]).
/// Before a mark of theirs is let go.
pub(super) fn hold<R>(make: impl FnOnce() -> R) -> R {
    if !closes() {
        return make();
    }
    let (r, pins) = crate::metal::memory::collecting(make);
    let now = turned(crate::frame::current());
    let mut kept = now[0].lock().unwrap_or_else(|e| e.into_inner());
    let before = kept.held();
    kept.extend_from(pins);
    add(WRAPS, (kept.held() - before) as u64);
    r
}

/// What a submission holds until the GPU is done with it.
pub(crate) fn held() -> Vec<Kept> {
    if closes() { turned(crate::frame::current()).into() } else { Vec::new() }
}

const TOLD: usize = 0;
const UNTOLD: usize = 1;
const TIMED_N: usize = 2;
const TIMED_NS: usize = 3;
const LOOKS: usize = 4;
const MISSED: usize = 5;
const WRAPS: usize = 6;
const CLOSES: usize = 7;
const MADE: usize = 8;
const BUSY: usize = 9;
const CLOSE_NS: usize = 10;
const WAITS: usize = 11;
const WAIT_NS: usize = 12;
const LOCKS: usize = 13;
const SUBMITTED: usize = 14;
const COUNTERS: usize = 15;
static COUNTS: [AtomicU64; COUNTERS] = [const { AtomicU64::new(0) }; COUNTERS];

fn add(what: usize, n: u64) {
    if n != 0 {
        COUNTS[what].fetch_add(n, Relaxed);
    }
}

/// A submission makes `slots` changed slots, of all kinds.
pub(super) fn submitted(slots: usize) {
    if closes() {
        add(SUBMITTED, slots as u64);
    }
}

/// A closing list made `made` told slots, `locks` times taking a stripe's lock, and could not make `busy`: the next one
/// tries again (and counts them again), or the submission makes them.
pub(super) fn closed(made: u64, busy: u64, locks: u64, from: Instant) {
    for (what, n) in [(CLOSES, 1), (MADE, made), (BUSY, busy), (LOCKS, locks), (CLOSE_NS, from.elapsed().as_nanos() as u64)] {
        add(what, n);
    }
}

/// A submission waited for another's making of slots.
pub(super) fn waited(from: Instant) {
    add(WAITS, 1);
    add(WAIT_NS, from.elapsed().as_nanos() as u64);
}

/// The line with the frame summary; nothing without the switch.
pub(crate) fn log(frames: f64) {
    if set() == Late::Off {
        return;
    }
    let line = line(set(), COUNTS.each_ref().map(|n| n.swap(0, Relaxed)), frames.max(1.0));
    tracing::info!("{line}");
}

fn line(late: Late, n: [u64; COUNTERS], frames: f64) -> String {
    let per = |what: usize| n[what] as f64 / frames;
    let ms = |what: usize| n[what] as f64 / frames / 1e6;
    if late == Late::Check {
        let looks = (n[TOLD] + n[UNTOLD]) as f64;
        let cost = n[TIMED_NS] as f64 / n[TIMED_N].max(1) as f64 * looks / frames / 1e6;
        return format!(
            "VICTORY_SLOT_LATE=check per frame: draws made {:.0} changed slots of buffer views that were told of (=close would leave them), {:.0} that were not yet; \
             counting them took {cost:.3} ms at most, over all threads",
            per(TOLD),
            per(UNTOLD)
        );
    }
    let left = n[BUSY] as f64 * 100.0 / (n[MADE] + n[BUSY]).max(1) as f64;
    format!(
        "VICTORY_SLOT_LATE=close{} per frame: draws left {:.0} changed slots of buffer views, made {:.0} nothing had told of yet; {:.1} closing lists made {:.0} in {:.3} ms on their threads, {:.1} slots to a lock, \
         {:.0} times one could not be made as BUILDING was busy ({left:.0} % of the tries; the next closing list tries again); submissions made {:.0} of all kinds and waited {:.2} times for another, {:.3} ms; {:.1} wraps held for them; \
         since the last line {} slots looked at after a submission, {} not made (must be 0)",
        if STOPPED.load(Relaxed) {
            " (stopped: a slot was not made)"
        } else if late == Late::Halves {
            " (half the frames)"
        } else {
            ""
        },
        per(TOLD),
        per(UNTOLD),
        per(CLOSES),
        per(MADE),
        ms(CLOSE_NS),
        n[MADE] as f64 / n[LOCKS].max(1) as f64,
        per(BUSY),
        per(SUBMITTED),
        per(WAITS),
        ms(WAIT_NS),
        per(WRAPS),
        n[LOOKS],
        n[MISSED]
    )
}

#[cfg(test)]
pub(crate) mod tests;
