//! mac: `VICTORY_METAL_BARRIER_FILTER=1|2|count` (off by default): barrier calls of the title's that order nothing.
//!
//! An enhanced barrier call is recorded as one barrier for everything (`list::metal::barrier_groups`). With the switch its
//! records are read:
//!
//! - `1`: a call all of whose records have reads, or no access, on both sides ([`barrier_classes::EMPTY`]) is not recorded,
//!   unless a clear waits for its pass on a resource it names;
//! - `2`: besides, a call each of whose records has on one side the work of a render pass alone is recorded as before (it
//!   ends the pass, the clears go as they went) but is no barrier within a compute encoder
//!   ([`Stream::BARRIER_NO_COMPUTE_BIT`]): against a pass the encoder's own end orders its dispatches;
//! - `count`: nothing changes, and the line says how many there would be of each.
//!
//! After WinMac's `WINMAC_METAL_BARRIER_FILTER` (417) and `WINMAC_METAL_SCOPED_BARRIERS` (418), GPL-3.0-or-later, by the
//! idea alone. They also leave out a record with no sync on a side; here that lost barriers the title needed on 10 December
//! (it takes a resource from a writer to a reader in two records, each with no sync on one side), so a record is empty by
//! its accesses alone, and a side is a pass's only where its sync says so and neither access is common or unordered. The
//! rest of 418, narrower scopes and stages, is not taken: on an M1 Max any barrier holds every dispatch behind it.
//!
//! What this side does in a compute encoder though the title does it in a pass (clears of a part, depth copies, our kernels
//! ahead of a pass) puts a barrier of its own before it, by what the encoder has written (`compute_dirty` in the bridge,
//! which a barrier left out leaves as it was), and all but one put one after it. The one is the clear of a target's part:
//! the title's barrier behind it says "from a pass", and a dispatch of the title's looks at nothing. In mode `2` that clear
//! ends with a whole barrier ([`after_a_part`]), with which the title's becomes one.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use crate::barrier_classes::{self, Call, Raw};
use crate::metal::stream::Stream;
use crate::object::This;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    Count,
    Empty,
    Passes,
}

fn mode_of(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") => Mode::Empty,
        Some("2") => Mode::Passes,
        Some("count") => Mode::Count,
        _ => Mode::Off,
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: the mode on this thread, whatever the process's is.
    pub(crate) static TEST_MODE: std::cell::Cell<Option<Mode>> = const { std::cell::Cell::new(None) };
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    #[cfg(test)]
    if let Some(mode) = TEST_MODE.get() {
        return mode;
    }
    *MODE.get_or_init(|| {
        let value = std::env::var("VICTORY_METAL_BARRIER_FILTER").ok();
        let mode = mode_of(value.as_deref());
        match mode {
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => {
                tracing::warn!(?value, "VICTORY_METAL_BARRIER_FILTER is 1, 2 or count: it does nothing")
            }
            Mode::Off => {}
            Mode::Count => tracing::info!("VICTORY_METAL_BARRIER_FILTER=count: the title's barrier calls that order nothing are counted, all are recorded"),
            Mode::Empty => tracing::info!("VICTORY_METAL_BARRIER_FILTER=1: a barrier call with reads alone on both sides is not recorded"),
            Mode::Passes => {
                tracing::info!("VICTORY_METAL_BARRIER_FILTER=2: as 1, and one that orders a render pass alone is no barrier within a compute encoder")
            }
        }
        mode
    })
}

/// Whether the calls are read for this.
pub(crate) fn on() -> bool {
    mode() != Mode::Off
}

/// Whether a clear of a target's part, which is a dispatch here, needs a barrier of ours behind it.
pub(crate) fn after_a_part() -> bool {
    mode() == Mode::Passes
}

/// What a call asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Needs {
    /// A barrier, as always.
    All,
    /// None within a compute encoder.
    NoCompute,
    /// None.
    Nothing,
}

/// Whether one side of the record is a render pass's work alone, and nothing in it may be a dispatch's.
fn of_a_pass(r: &Raw) -> bool {
    const UNORDERED: u32 = 0x10;
    let known = |access: u32| access != 0 && access & UNORDERED == 0;
    r.told && known(r.accesses.0) && known(r.accesses.1) && (barrier_classes::render_only(r.syncs.0) || barrier_classes::render_only(r.syncs.1))
}

fn needs(call: &Call) -> Needs {
    if call.raw.is_empty() {
        Needs::All
    } else if call.class == barrier_classes::EMPTY {
        Needs::Nothing
    } else if call.raw.iter().all(of_a_pass) {
        Needs::NoCompute
    } else {
        Needs::All
    }
}

fn decide(mode: Mode, needs: Needs, clear_waits: bool) -> Option<u64> {
    match (mode, needs) {
        (Mode::Empty | Mode::Passes, Needs::Nothing) if !clear_waits => None,
        (Mode::Passes, Needs::NoCompute) => Some(Stream::BARRIER_NO_COMPUTE_BIT),
        _ => Some(0),
    }
}

/// Calls; those with nothing to order; those of them recorded for a clear that waits; those against a pass alone.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The hints the call's barrier is recorded with (0: as always); `None`: it is not recorded. `clear_waits`: whether a clear
/// not yet recorded is of the resource.
pub(crate) fn hints(call: &Call, clear_waits: impl Fn(This) -> bool) -> Option<u64> {
    let needs = needs(call);
    let waits = needs == Needs::Nothing && call.named.iter().any(|&r| clear_waits(r));
    COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add(u64::from(needs == Needs::Nothing), Relaxed);
    COUNTS[2].fetch_add(u64::from(waits), Relaxed);
    COUNTS[3].fetch_add(u64::from(needs == Needs::NoCompute), Relaxed);
    say();
    decide(mode(), needs, waits)
}

fn say() {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(5);
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs();
    let next = NEXT.load(Relaxed);
    if now < next || NEXT.compare_exchange(next, now + 5, Relaxed, Relaxed).is_err() {
        return;
    }
    let [calls, empty, waited, pass] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    tracing::info!(
        "barrier calls that order nothing (5 s; VICTORY_METAL_BARRIER_FILTER, {:?}): of {calls} calls {empty} with reads alone on both sides \
         ({waited} of them recorded for a clear that waits), {pass} against a render pass alone",
        mode()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ: u32 = 0x80;
    const TARGET: u32 = 0x8;
    const UNORDERED: u32 = 0x10;
    const NO_ACCESS: u32 = 0x8000_0000;
    const PIXELS: u32 = 0x10;
    const TARGETS: u32 = 0x40;
    const COMPUTE: u32 = 0x80;

    fn raw(syncs: (u32, u32), accesses: (u32, u32)) -> Raw {
        Raw { resource: 0x1000, syncs, accesses, told: true }
    }

    fn call(records: &[Raw]) -> Call {
        let class = records.iter().map(|r| barrier_classes::class_of(r.accesses.0, r.accesses.1)).max().unwrap_or(barrier_classes::EMPTY);
        Call { class, raw: records.to_vec(), named: vec![0x1000 as This], ..Call::default() }
    }

    #[test]
    fn only_reads_on_both_sides_order_nothing() {
        assert_eq!(needs(&call(&[raw((COMPUTE, PIXELS), (READ, READ))])), Needs::Nothing);
        assert_eq!(needs(&call(&[raw((0, COMPUTE), (NO_ACCESS, READ))])), Needs::Nothing);
        // The two records of a resource that goes through no access: the first has the writer.
        assert_eq!(needs(&call(&[raw((COMPUTE, 0), (UNORDERED, NO_ACCESS))])), Needs::All);
        // One such record among reads, and a call that says nothing.
        assert_eq!(needs(&call(&[raw((COMPUTE, PIXELS), (READ, READ)), raw((COMPUTE, COMPUTE), (UNORDERED, READ))])), Needs::All);
        assert_eq!(needs(&call(&[])), Needs::All);
    }

    #[test]
    fn a_pass_on_one_side_is_no_barrier_between_dispatches() {
        assert_eq!(needs(&call(&[raw((TARGETS, COMPUTE), (TARGET, READ))])), Needs::NoCompute);
        assert_eq!(needs(&call(&[raw((COMPUTE, TARGETS), (READ, TARGET))])), Needs::NoCompute);
        // What a dispatch may have written, whatever the sync; common access; no sync; a sync with more in it; a group of
        // a kind not known.
        assert_eq!(needs(&call(&[raw((COMPUTE, PIXELS), (UNORDERED, READ))])), Needs::All);
        assert_eq!(needs(&call(&[raw((TARGETS, COMPUTE), (TARGET, UNORDERED))])), Needs::All);
        assert_eq!(needs(&call(&[raw((TARGETS, COMPUTE), (0, READ))])), Needs::All);
        assert_eq!(needs(&call(&[raw((0, COMPUTE), (TARGET, READ))])), Needs::All);
        assert_eq!(needs(&call(&[raw((TARGETS | COMPUTE, COMPUTE), (TARGET, READ))])), Needs::All);
        assert_eq!(needs(&Call { class: barrier_classes::GENERAL, raw: vec![Raw::default()], ..Call::default() }), Needs::All);
        // Every record must be so.
        assert_eq!(needs(&call(&[raw((TARGETS, COMPUTE), (TARGET, READ)), raw((COMPUTE, COMPUTE), (UNORDERED, READ))])), Needs::All);
    }

    #[test]
    fn each_mode_leaves_out_its_own_alone() {
        for needs in [Needs::All, Needs::NoCompute, Needs::Nothing] {
            assert_eq!(decide(Mode::Count, needs, false), Some(0));
            assert!(decide(Mode::Passes, needs, true).is_some(), "a clear that waits");
        }
        assert_eq!(decide(Mode::Empty, Needs::Nothing, false), None);
        assert_eq!(decide(Mode::Empty, Needs::NoCompute, false), Some(0));
        assert_eq!(decide(Mode::Passes, Needs::Nothing, false), None);
        assert_eq!(decide(Mode::Passes, Needs::NoCompute, false), Some(Stream::BARRIER_NO_COMPUTE_BIT));
        assert_eq!(decide(Mode::Passes, Needs::All, false), Some(0));
        assert_eq!([None, Some("0"), Some("1"), Some("2"), Some("count"), Some("yes")].map(mode_of), [Mode::Off, Mode::Off, Mode::Empty, Mode::Passes, Mode::Count, Mode::Off]);
    }
}
