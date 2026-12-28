//! mac: the slot builders' lock (`metal::memory::BUILDING`), with `VICTORY_BUILDING_LANES=1` (off by default) in lanes, of
//! which each thread that reads it takes its own.
//!
//! Every thread that makes heap slots holds the lock shared, thousands of times a frame; it is taken alone when wraps come
//! or go, a few times a frame. All who read one lock write the same word twice, and its cache line goes from core to core
//! each time. In lanes a reader takes the lane of its thread, and who takes the lock alone takes all of them, one after the
//! other in their order: so it waits for every reader, and holds back those that come, as before. That is dearer for it by
//! as many locks as there are lanes, and the readers of the first lanes wait while it waits for the last: the line says how
//! often that was and how long the taking took.
//!
//! Without the switch all take the first lane: one lock, as it was.
//!
//! After HybridMac's `crates/winmac-gpu/src/metal/gate.rs` (GPL-3.0-or-later), changed: a switch of its own, the tries, and
//! the line. Others saw it get worse on an M5 Air.

#![cfg_attr(not(windows), allow(dead_code))]

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{LockResult, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError, TryLockResult};
use std::time::Instant;

/// The lanes; threads past as many share them.
const LANES: usize = 16;

/// A lock in cache lines of its own (128 bytes on Apple's cores).
#[repr(align(128))]
struct Lane(RwLock<()>);

pub(crate) struct Gate {
    lanes: [Lane; LANES],
    /// Tests: in lanes or not, whatever the switch says.
    #[cfg(test)]
    set: Option<bool>,
}

/// A hold shared with others.
pub(crate) struct GateRead<'a>(#[allow(dead_code)] RwLockReadGuard<'a, ()>);

/// A hold alone: on every lane in use.
pub(crate) struct GateWrite<'a>(#[allow(dead_code)] [Option<RwLockWriteGuard<'a, ()>>; LANES]);

/// `VICTORY_BUILDING_LANES=1`. Read once: a lock that changed its mind would let one in alone beside a reader.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_BUILDING_LANES");
        if on {
            tracing::info!("VICTORY_BUILDING_LANES=1: the threads that make heap slots hold BUILDING in {LANES} lanes, each its own");
        }
        on
    })
}

/// The threads that were given a lane.
static THREADS: AtomicUsize = AtomicUsize::new(0);
/// Since the last line: how often all lanes were taken, how long that took, the longest.
static TAKEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The calling thread's lane.
#[inline]
fn lane() -> usize {
    thread_local! {
        static MINE: Cell<usize> = const { Cell::new(usize::MAX) };
    }
    let mine = MINE.get();
    if mine != usize::MAX {
        return mine;
    }
    let mine = THREADS.fetch_add(1, Relaxed) % LANES;
    MINE.set(mine);
    mine
}

impl Gate {
    pub(crate) const fn new() -> Gate {
        Gate {
            lanes: [const { Lane(RwLock::new(())) }; LANES],
            #[cfg(test)]
            set: None,
        }
    }

    #[inline]
    fn spread(&self) -> bool {
        #[cfg(test)]
        if let Some(set) = self.set {
            return set;
        }
        on()
    }

    #[inline]
    fn mine(&self) -> &RwLock<()> {
        &self.lanes[if self.spread() { lane() } else { 0 }].0
    }

    #[inline]
    pub(crate) fn read(&self) -> LockResult<GateRead<'_>> {
        match self.mine().read() {
            Ok(held) => Ok(GateRead(held)),
            Err(e) => Err(PoisonError::new(GateRead(e.into_inner()))),
        }
    }

    #[inline]
    pub(crate) fn try_read(&self) -> TryLockResult<GateRead<'_>> {
        match self.mine().try_read() {
            Ok(held) => Ok(GateRead(held)),
            Err(TryLockError::Poisoned(e)) => Err(TryLockError::Poisoned(PoisonError::new(GateRead(e.into_inner())))),
            Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
        }
    }

    pub(crate) fn write(&self) -> LockResult<GateWrite<'_>> {
        let spread = self.spread();
        let from = spread.then(Instant::now);
        let mut poisoned = false;
        let held = std::array::from_fn(|k| {
            (k == 0 || spread).then(|| {
                self.lanes[k].0.write().unwrap_or_else(|e| {
                    poisoned = true;
                    e.into_inner()
                })
            })
        });
        if let Some(from) = from {
            let ns = from.elapsed().as_nanos() as u64;
            TAKEN[0].fetch_add(1, Relaxed);
            TAKEN[1].fetch_add(ns, Relaxed);
            TAKEN[2].fetch_max(ns, Relaxed);
        }
        if poisoned { Err(PoisonError::new(GateWrite(held))) } else { Ok(GateWrite(held)) }
    }

    /// Only tests ask so.
    #[cfg(test)]
    pub(crate) fn try_write(&self) -> TryLockResult<GateWrite<'_>> {
        let mut held = [const { None }; LANES];
        for (k, held) in held.iter_mut().enumerate().take(if self.spread() { LANES } else { 1 }) {
            *held = Some(match self.lanes[k].0.try_write() {
                Ok(guard) => guard,
                Err(TryLockError::Poisoned(e)) => e.into_inner(),
                Err(TryLockError::WouldBlock) => return Err(TryLockError::WouldBlock),
            });
        }
        Ok(GateWrite(held))
    }
}

/// The line with the frame summary; nothing without the switch.
pub(crate) fn log(frames: f64) {
    if on() {
        tracing::info!("{}", line(THREADS.load(Relaxed), TAKEN.each_ref().map(|n| n.swap(0, Relaxed)), frames.max(1.0)));
    }
}

fn line(threads: usize, [taken, ns, longest]: [u64; 3], frames: f64) -> String {
    format!(
        "VICTORY_BUILDING_LANES=1: {threads} threads have held BUILDING shared since the start, in {LANES} lanes; it was taken alone {:.1} times a frame, \
         all lanes in {:.1} us each (the longest {:.3} ms)",
        taken as f64 / frames,
        ns as f64 / taken.max(1) as f64 / 1e3,
        longest as f64 / 1e6
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::SeqCst;

    const fn gate(spread: bool) -> Gate {
        Gate { lanes: [const { Lane(RwLock::new(())) }; LANES], set: Some(spread) }
    }

    /// Whoever takes it alone is alone, whatever lanes the readers have, in lanes and in one.
    #[test]
    fn who_takes_it_alone_is_alone() {
        static GATES: [Gate; 2] = [gate(false), gate(true)];
        for gate in &GATES {
            let (readers, writers) = (AtomicU64::new(0), AtomicU64::new(0));
            std::thread::scope(|s| {
                for t in 0..LANES + 3 {
                    let (readers, writers) = (&readers, &writers);
                    s.spawn(move || {
                        for k in 0..2000 {
                            let held = if (t + k) % 3 == 0 { gate.try_read().ok() } else { Some(gate.read().unwrap()) };
                            if held.is_some() {
                                readers.fetch_add(1, SeqCst);
                                assert_eq!(writers.load(SeqCst), 0);
                                readers.fetch_sub(1, SeqCst);
                            }
                        }
                    });
                }
                for t in 0..2 {
                    let (readers, writers) = (&readers, &writers);
                    s.spawn(move || {
                        for k in 0..200 {
                            let held = if (t + k) % 3 == 0 { gate.try_write().ok() } else { Some(gate.write().unwrap()) };
                            if held.is_some() {
                                assert_eq!(writers.fetch_add(1, SeqCst), 0);
                                assert_eq!(readers.load(SeqCst), 0);
                                writers.fetch_sub(1, SeqCst);
                            }
                        }
                    });
                }
            });
        }
    }

    /// Without the switch all threads read the first lane; with it a thread keeps its own, and one taken by it alone keeps
    /// out who wants the whole lock, not another thread.
    #[test]
    fn a_thread_keeps_its_lane() {
        let (one, lanes) = (gate(false), gate(true));
        std::thread::scope(|s| {
            for _ in 0..LANES {
                s.spawn(|| {
                    assert!(std::ptr::eq(one.mine(), &one.lanes[0].0));
                    let mine: *const RwLock<()> = lanes.mine();
                    assert!((0..100).all(|_| std::ptr::eq(lanes.mine(), mine)));
                });
            }
        });
        let held = lanes.read().unwrap();
        assert!(lanes.try_write().is_err(), "alone beside a reader");
        assert!(lanes.lanes.iter().all(|l| l.0.try_read().is_ok()), "a try that failed left a lane taken");
        drop(held);
        let alone = lanes.try_write().ok().expect("free");
        assert!(lanes.lanes.iter().all(|l| l.0.try_read().is_err()), "a lane is free under who is alone");
        drop(alone);
        assert!(lanes.try_read().is_ok());
    }

    #[test]
    fn the_line_says_how_often_it_was_taken_alone() {
        let said = line(11, [40, 80_000, 30_000], 10.0);
        assert!(said.contains("11 threads") && said.contains("4.0 times a frame, all lanes in 2.0 us each (the longest 0.030 ms)"), "{said}");
    }
}
