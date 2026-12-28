//! mac (`VICTORY_LEAVE_WAIT=1`, off by default; only with
//! `VICTORY_UNWRAP_BATCH=1`): a thread that needs the views that left to be
//! let go whole waits for another thread that is just doing it.
//!
//! What it is for: step 2 ([`leave_locked`]) takes the list of the leaving
//! views and sets their count to 0 first, and empties their slots after, all
//! under `BUILDING` taken alone. Another thread that asks in between
//! ([`leave_now`], [`leaving_over`]) reads 0 and goes on as if all were
//! done. A submission takes `BUILDING` shared next and so waits after all;
//! two others do not:
//!
//! - the heap sync before a submission: it finds no slot to make anew, the
//!   slots are emptied just after it, and the submission reads them empty
//!   (the next one's sync makes them);
//! - a view that enters where the old one is still being let go.
//!
//! With the switch step 2 says that it is at work before the count is 0 and
//! until the slots are empty, and who sees that takes `BUILDING` shared once
//! and lets it go: the one at work holds it alone.
//!
//! No new order of locks: [`leave_now`] takes `BUILDING` alone wherever the
//! count is not 0, at the same places, so none of its callers holds it. Nor
//! does the thread at work come here: nothing step 2 calls asks for either.
use super::*;
use std::sync::atomic::AtomicBool;

/// Whether the switch is on.
fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    #[cfg(test)]
    if let Some(on) = *TEST_ON.lock().unwrap_or_else(|e| e.into_inner()) {
        return on;
    }
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_LEAVE_WAIT");
        if on {
            tracing::info!(
                "VICTORY_LEAVE_WAIT=1: who needs the mapped views that went to be let go whole waits for a thread that is just \
                 doing it (only with VICTORY_UNWRAP_BATCH=1; the \"leave wait\" line counts the waits)"
            );
        }
        on
    })
}

/// Tests: the switch, whatever the process's is.
#[cfg(test)]
pub(crate) static TEST_ON: Mutex<Option<bool>> = Mutex::new(None);

/// Tests: called once by the step 2 that lets a view at this address go, between its count set to 0 and its first slot
/// emptied.
#[cfg(test)]
#[allow(clippy::type_complexity)]
pub(crate) static TEST_STOP: Mutex<Option<(usize, Box<dyn FnOnce() + Send>)>> = Mutex::new(None);

/// Tests: the waits begun.
#[cfg(test)]
pub(crate) static TEST_WAITING: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(super) fn stop(leaving: &[Leaving]) {
    let call = {
        let mut stop = TEST_STOP.lock().unwrap_or_else(|e| e.into_inner());
        if stop.as_ref().is_some_and(|(at, _)| leaving.iter().any(|l| l.at == *at)) { stop.take() } else { None }
    };
    if let Some((_, call)) = call {
        call();
    }
}

/// A step 2 is between its count set to 0 and its last slot emptied.
static AT_WORK: AtomicBool = AtomicBool::new(false);

/// Said for as long as it lives, by the one thread that holds `BUILDING` alone.
pub(super) struct AtWork(());

impl AtWork {
    /// Before [`LEAVING_N`] is set to 0: who reads that 0 reads this too, or finds the slots empty.
    pub(super) fn begin() -> Self {
        AT_WORK.store(true, Ordering::Release);
        Self(())
    }
}

impl Drop for AtWork {
    fn drop(&mut self) {
        AT_WORK.store(false, Ordering::Release);
    }
}

/// Whether views are just being let go, with the switch on (one load else). To be asked after [`LEAVING_N`] and the list.
#[inline]
pub(super) fn at_work() -> bool {
    AT_WORK.load(Ordering::Acquire) && on()
}

/// The waits, and their time in ns, by why ([`leave`]), since the last line.
static WAITS: [[AtomicU64; leave::COUNT]; 2] = [const { [const { AtomicU64::new(0) }; leave::COUNT] }; 2];
/// The waits since the start, and the longest of all, ns.
static ALL: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// For [`leave_now`] that found none leaving: waits for the thread that lets some go, if there is one.
#[inline]
pub(super) fn wait(why: usize) {
    if at_work() {
        wait_for_it(why);
    }
}

#[cold]
fn wait_for_it(why: usize) {
    let since = std::time::Instant::now();
    #[cfg(test)]
    TEST_WAITING.fetch_add(1, Ordering::Release);
    drop(BUILDING.read().unwrap_or_else(|e| e.into_inner()));
    let ns = since.elapsed().as_nanos() as u64;
    WAITS[0][why].fetch_add(1, Ordering::Relaxed);
    WAITS[1][why].fetch_add(ns, Ordering::Relaxed);
    ALL[0].fetch_add(1, Ordering::Relaxed);
    ALL[1].fetch_max(ns, Ordering::Relaxed);
}

/// The line after the frame summary, `None` without the switch.
pub(crate) fn line() -> Option<String> {
    if !on() {
        return None;
    }
    let [n, ns] = std::array::from_fn(|k| std::array::from_fn(|i| WAITS[k][i].swap(0, Ordering::Relaxed)));
    Some(words(n, ns, ALL[0].load(Ordering::Relaxed), ALL[1].load(Ordering::Relaxed)))
}

fn words(n: [u64; leave::COUNT], ns: [u64; leave::COUNT], all: u64, longest: u64) -> String {
    let ms = |ns: u64| ns as f64 / 1e6;
    let other = [leave::FULL, leave::FRAME];
    format!(
        "leave wait (VICTORY_LEAVE_WAIT=1): waited {} times for views another thread was letting go, {:.3} ms in all: before a heap sync \
         {} ({:.3} ms), with a view entering {} ({:.3} ms), before a submission {} ({:.3} ms; it would have waited anyway), else {} \
         ({:.3} ms); {all} since the start, the longest {:.3} ms",
        n.iter().sum::<u64>(),
        ms(ns.iter().sum()),
        n[leave::HEAP_SYNC],
        ms(ns[leave::HEAP_SYNC]),
        n[leave::ENTERING],
        ms(ns[leave::ENTERING]),
        n[leave::SUBMISSION],
        ms(ns[leave::SUBMISSION]),
        other.iter().map(|&i| n[i]).sum::<u64>(),
        ms(other.iter().map(|&i| ns[i]).sum()),
        ms(longest),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_has_the_waits_by_why() {
        let (mut n, mut ns) = ([0; leave::COUNT], [0; leave::COUNT]);
        (n[leave::HEAP_SYNC], ns[leave::HEAP_SYNC]) = (3, 1_500_000);
        (n[leave::ENTERING], ns[leave::ENTERING]) = (2, 250_000);
        (n[leave::SUBMISSION], ns[leave::SUBMISSION]) = (4, 1_000_000);
        (n[leave::FULL], n[leave::FRAME], ns[leave::FRAME]) = (1, 1, 2_000);
        assert_eq!(
            words(n, ns, 25, 900_000),
            "leave wait (VICTORY_LEAVE_WAIT=1): waited 11 times for views another thread was letting go, 2.752 ms in all: before a heap sync \
             3 (1.500 ms), with a view entering 2 (0.250 ms), before a submission 4 (1.000 ms; it would have waited anyway), else 2 \
             (0.002 ms); 25 since the start, the longest 0.900 ms"
        );
    }
}
