//! mac: `VICTORY_METAL_COMPUTE_APART=1` (off by default; a probe for a measurement, in no profile): the lists of the
//! title's compute queues do not wait for its graphics, nor its graphics for them, but where the title has one wait for
//! the other.
//!
//! All queues of the title's go into one Metal queue, where every encoder waits for the one before by one fence. With the
//! switch the compute queues' encoders have a fence of their own (two *chains*; the bridge's `cfence`), in the same command
//! buffers and in the same order. Each chain is in order in itself, all the title's compute queues together. A *join* is
//! put where a list waits for what the other chain has not been known to finish:
//! - a wait for a value in memory that an unfinished list of the other chain writes at its end (every unfinished write is
//!   looked at, not only the last);
//! - a wait for a value none of our lists is known to write;
//! - a queue's `Wait` for a fence that had not reached the value when it was called.
//!
//! What we do of ourselves, unknown to the title (uploads, depth twins, the light's estimate, copies back into its memory,
//! the upscaler and what follows it), is behind and before both chains. A present is behind both and before graphics alone:
//! the title writes its next frame to another picture.
//!
//! A serial still means that everything up to it is done: see `cqa_last` in the bridge.
//!
//! It does something only while the title has compute queues: not with `VICTORY_RECORD_THREADS=6`, which turns them off.
//! With `VICTORY_METAL_AB=apart` every other 64 presents are as without it, with the same encoders.
//!
//! It is not to be switched on as it is: in one of two drives (29 December 2026) serials finished before one below them,
//! 23 times, and no gain was seen. Before it is taken up again,
//! `metal::tests::two_chains_run_beside_each_other_and_serials_finish_in_order` is to fail by its times again: it only
//! says CHAINS NOT BESIDE now.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use super::stream::Kind;

const SWITCH: &str = "VICTORY_METAL_COMPUTE_APART";

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var(SWITCH).ok().as_deref().map(str::trim) == Some("1");
        if on {
            tracing::info!("{SWITCH}=1: the title's compute queues and its graphics wait for each other only where the title has them wait");
        }
        on
    })
}

/// Whose work a list is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Chain {
    /// Graphics and copy queues.
    #[default]
    Graphics,
    Compute,
}

impl Chain {
    pub(crate) fn of(compute: bool) -> Chain {
        if compute { Chain::Compute } else { Chain::Graphics }
    }

    /// The bridge's mask.
    pub(crate) fn mask(self) -> u64 {
        self as u64 + 1
    }
}

/// The command that says whose work comes next, and whether it begins behind the other chain.
pub(crate) fn words(chain: Chain, join: bool) -> [u64; 3] {
    [Kind::Chain as u64 | 3 << 16, chain.mask(), u64::from(join)]
}

/// Why a list is behind the other chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Its wait is for a write of the other chain's.
    Write,
    /// Its wait is for a write none of ours is known to make.
    Unknown,
    /// Its queue waited for a fence.
    Fence,
}

/// Where a write at the end of a list stands: its chain, and its list's place among all that were sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) chain: Chain,
    pub(crate) at: u64,
}

/// What the lists sent so far leave for the next.
#[derive(Default)]
pub(crate) struct Order {
    sent: u64,
    /// By chain: up to which place it is behind the other one.
    behind: [u64; 2],
    /// By chain: a join its next list with commands is to begin with.
    owed: [bool; 2],
    /// Addresses our lists write.
    written: HashSet<u64>,
}

/// The most addresses kept; past it all are forgotten, and waits for them join once more than they need.
const MOST_WRITTEN: usize = 1 << 16;

impl Order {
    /// The place of the list sent next.
    pub(crate) fn next(&mut self, chain: Chain) -> Place {
        self.sent += 1;
        Place { chain, at: self.sent }
    }

    pub(crate) fn writes(&mut self, address: u64) {
        if self.written.len() >= MOST_WRITTEN {
            self.written.clear();
        }
        self.written.insert(address);
    }

    /// Whether a wait at `address` of a list of `chain` needs a join, where `unfinished` are the places of all writes to it
    /// not known to be finished.
    pub(crate) fn wait(&self, chain: Chain, address: u64, unfinished: impl IntoIterator<Item = Place>) -> Option<Why> {
        let mut any = false;
        for write in unfinished {
            any = true;
            if write.chain != chain && write.at > self.behind[chain as usize] {
                return Some(Why::Write);
            }
        }
        // (Written and finished: nothing to wait for.)
        (!any && !self.written.contains(&address)).then_some(Why::Unknown)
    }

    /// The next list of `chain` is to begin behind the other one: it, or the next with commands.
    pub(crate) fn owe(&mut self, chain: Chain, why: Why) {
        self.owed[chain as usize] = true;
        COUNT[why as usize].fetch_add(1, Relaxed);
    }

    /// Whether the list at `place`, which has commands, begins with a join.
    pub(crate) fn begins(&mut self, place: Place) -> bool {
        let i = place.chain as usize;
        LISTS[i].fetch_add(1, Relaxed);
        let join = std::mem::take(&mut self.owed[i]);
        if join {
            JOINS[i].fetch_add(1, Relaxed);
            self.behind[i] = place.at;
        }
        join
    }
}

/// (Taken with the queue's lock held, for a submission.)
pub(crate) fn order() -> std::sync::MutexGuard<'static, Order> {
    static ORDER: OnceLock<Mutex<Order>> = OnceLock::new();
    ORDER.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

static COUNT: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static LISTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static JOINS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static UPLOADS: AtomicU64 = AtomicU64::new(0);

/// Uploads were sent, which are behind and before both chains.
pub(crate) fn uploads() {
    if on() {
        UPLOADS.fetch_add(1, Relaxed);
    }
}

/// The frame lines; none without the switch.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let take = |n: &AtomicU64| n.swap(0, Relaxed);
    let per = |n: u64| n as f64 / frames.max(1.0);
    let [write, unknown, fence] = [0, 1, 2].map(|i: usize| per(take(&COUNT[i])));
    let [graphics, compute] = [0, 1].map(|i: usize| take(&LISTS[i]));
    let [behind_compute, behind_graphics] = [0, 1].map(|i: usize| per(take(&JOINS[i])));
    tracing::info!(
        "{SWITCH} per frame: lists' parts with commands {:.1} of compute queues, {:.1} of others; joins {behind_graphics:.1} of compute behind graphics, \
         {behind_compute:.1} of graphics behind compute; asked for by a write of the other's {write:.1}, by a wait for an unknown write {unknown:.1}, \
         by a fence {fence:.1}; uploads, behind both, {:.1}",
        per(compute),
        per(graphics),
        per(take(&UPLOADS)),
    );
    if compute == 0 && graphics != 0 {
        tracing::warn!("{SWITCH}=1 did nothing: the title sent no list to a compute queue (VICTORY_RECORD_THREADS=6 or VICTORY_TITLE_ASYNC_COMPUTE=0 turn them off)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_joins_behind_an_unfinished_write_of_the_other_chain_alone() {
        let mut o = Order::default();
        let draw = o.next(Chain::Graphics);
        let compute = o.next(Chain::Compute);
        o.writes(64);
        assert_eq!(o.wait(Chain::Compute, 64, [draw]), Some(Why::Write));
        assert_eq!(o.wait(Chain::Graphics, 64, [draw]), None, "its own chain is in order");
        assert_eq!(o.wait(Chain::Graphics, 64, [draw, compute]), Some(Why::Write));
        // (The other chain's write before the last one, too.)
        assert_eq!(o.wait(Chain::Graphics, 64, [compute, draw]), Some(Why::Write));
        assert_eq!(o.wait(Chain::Compute, 64, []), None, "written and finished");
        assert_eq!(o.wait(Chain::Compute, 128, []), Some(Why::Unknown));
    }

    #[test]
    fn a_join_holds_for_all_that_was_sent_before_it() {
        let mut o = Order::default();
        let first = o.next(Chain::Graphics);
        let second = o.next(Chain::Graphics);
        o.owe(Chain::Compute, Why::Write);
        let compute = o.next(Chain::Compute);
        assert!(o.begins(compute));
        assert_eq!(o.wait(Chain::Compute, 0, [first, second]), None, "it is behind them already");
        let third = o.next(Chain::Graphics);
        assert_eq!(o.wait(Chain::Compute, 0, [first, third]), Some(Why::Write));
        assert_eq!(o.wait(Chain::Graphics, 0, [compute]), Some(Why::Write), "the other way is another join");
    }

    #[test]
    fn a_join_owed_to_a_list_with_no_commands_goes_to_the_next_of_its_chain() {
        let mut o = Order::default();
        let draw = o.next(Chain::Graphics);
        o.owe(Chain::Compute, Why::Fence);
        // (An empty list: `begins` is not asked.)
        let _empty = o.next(Chain::Compute);
        assert_eq!(o.wait(Chain::Compute, 0, [draw]), Some(Why::Write), "nothing is behind it yet");
        let other = o.next(Chain::Graphics);
        assert!(!o.begins(other));
        let next = o.next(Chain::Compute);
        assert!(o.begins(next));
        let after = o.next(Chain::Compute);
        assert!(!o.begins(after));
    }

    #[test]
    fn the_command_is_a_stream_command() {
        assert_eq!(words(Chain::Compute, true), [34 | 3 << 16, 2, 1]);
        assert_eq!(words(Chain::Graphics, false), [34 | 3 << 16, 1, 0]);
    }
}
