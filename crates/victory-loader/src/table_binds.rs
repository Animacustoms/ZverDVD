//! mac: `VICTORY_TABLE_BINDS=count` (off by default, log only; build 1.0.2.1): how often the title's recording threads meet
//! at its shared tables of views.
//!
//! The title keeps a table of views for each of its 62 global shader blocks. The first bind of a block in a frame
//! (+0x4D5880 for graphics, +0x102830 for compute) writes the whole table anew and then sets the block's byte; a later one
//! finds the byte and binds the address alone. Nothing orders the threads: two that find the byte clear both write the
//! table. larp lets one thread at a time into all the tables (its `global_table_bound`), and with a switch one into each
//! (54abbad0). There is no such lock here, so there is nothing to wait for either; this counts what one would find:
//!
//! - first binds, and their time over all threads;
//! - twice: begun while another thread wrote the same table. The work is done two times, and a list may be recorded over a
//!   half-written table. (What the GPU reads is made at the submission, from the records as they are by then.)
//! - beside: begun while another thread wrote any table: with one lock for all of them these would wait, with a lock each
//!   the "twice" alone.
//!
//! A line every half minute with the counts since the last.
//!
//! The addresses are larp's (`crates/larp-game/src/hooks.rs`, `global_tables`, GPL-3.0-or-later); the code is not.

use crate::more_guards::Known;

/// The switch.
pub const SWITCH: &str = "VICTORY_TABLE_BINDS";

/// The two functions, each up to the first read of the thread's block.
pub(crate) const KNOWN: [Known; 2] = [(BINDS[0], 0x3E, 0x2213_68D8_0090_FD8B), (BINDS[1], 0x43, 0xF21E_92AA_54BD_24DE)];
/// Graphics, compute: `bind(context, block)`.
const BINDS: [usize; 2] = [0x4D_5880, 0x10_2830];
/// The four pushes each begins with.
const ENTRY: usize = 8;
/// A byte a block: bit 0, written in this frame.
const WRITTEN: usize = 0x765_1190;
const BLOCKS: usize = 62;

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// Who writes which table, and the counts.
struct Tables {
    inside: [AtomicU32; BLOCKS],
    /// Threads that write any.
    writing: AtomicU32,
    /// First binds, twice, beside; the nanoseconds of each.
    counts: [[AtomicU64; 2]; 3],
}

thread_local! {
    /// The blocks this thread is writing: a table's writing may bind another block.
    static OPEN: Cell<u64> = const { Cell::new(0) };
}

impl Tables {
    const fn new() -> Self {
        Self {
            inside: [const { AtomicU32::new(0) }; BLOCKS],
            writing: AtomicU32::new(0),
            counts: [const { [const { AtomicU64::new(0) }; 2] }; 3],
        }
    }

    /// `bind`, a first bind of `block` (below [`BLOCKS`]), counted.
    fn first(&self, block: usize, bind: impl FnOnce() -> u64) -> u64 {
        let (open, bit) = (OPEN.get(), 1u64 << block);
        // Inside a block it writes already, a thread meets none but itself.
        if open & bit != 0 {
            return bind();
        }
        let twice = self.inside[block].fetch_add(1, Relaxed) != 0;
        // One that is inside another block has the lock there would be.
        let beside = open == 0 && self.writing.fetch_add(1, Relaxed) != 0;
        OPEN.set(open | bit);
        let began = Instant::now();
        let result = bind();
        let ns = began.elapsed().as_nanos() as u64;
        OPEN.set(open);
        if open == 0 {
            self.writing.fetch_sub(1, Relaxed);
        }
        self.inside[block].fetch_sub(1, Relaxed);
        // (An inner bind's time is in the outer one's.)
        for (counts, (counted, ns)) in self.counts.iter().zip([(true, if open == 0 { ns } else { 0 }), (twice, ns), (beside, ns)]) {
            if counted {
                counts[0].fetch_add(1, Relaxed);
                counts[1].fetch_add(ns, Relaxed);
            }
        }
        result
    }

    /// The counts since the last call.
    fn take(&self) -> [[u64; 2]; 3] {
        self.counts.each_ref().map(|c| c.each_ref().map(|n| n.swap(0, Relaxed)))
    }
}

#[cfg(windows)]
pub use hook::at_start;

#[cfg(windows)]
mod hook {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::{Acquire, Relaxed}};
    use std::time::{Duration, Instant};

    use super::{BINDS, BLOCKS, ENTRY, KNOWN, SWITCH, Tables, WRITTEN};
    use crate::detour::detour;
    use crate::more_guards::{bytes, holds};

    static TABLES: Tables = Tables::new();
    static WAS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
    static WRITTEN_AT: AtomicUsize = AtomicUsize::new(0);
    const LINE_EVERY: Duration = Duration::from_secs(30);

    fn bound(which: usize, context: u64, block: u64) -> u64 {
        // SAFETY: the function as it was, with its own arguments.
        let bind = || unsafe {
            let bind: extern "system" fn(u64, u64) -> u64 = std::mem::transmute(WAS[which].load(Acquire));
            bind(context, block)
        };
        let index = block as u32 as usize;
        if index >= BLOCKS {
            return bind();
        }
        // SAFETY: the title's byte for the block, in its image.
        let written = unsafe { AtomicU8::from_ptr((WRITTEN_AT.load(Relaxed) + index) as *mut u8) };
        if written.load(Relaxed) & 1 != 0 {
            return bind();
        }
        let result = TABLES.first(index, bind);
        say();
        result
    }

    extern "system" fn graphics(context: u64, block: u64) -> u64 {
        bound(0, context, block)
    }

    extern "system" fn compute(context: u64, block: u64) -> u64 {
        bound(1, context, block)
    }

    fn say() {
        static SAID: Mutex<Option<Instant>> = Mutex::new(None);
        // (Another thread that is here says it.)
        let Ok(mut said) = SAID.try_lock() else { return };
        let last = said.get_or_insert_with(Instant::now);
        let seconds = last.elapsed();
        if seconds < LINE_EVERY {
            return;
        }
        *last = Instant::now();
        drop(said);
        let [first, twice, beside] = TABLES.take().map(|[n, ns]| format!("{n} ({:.2} ms)", ns as f64 / 1e6));
        tracing::info!(
            "{SWITCH}: in {:.1} s, over all threads: first binds of a shared table {first}; begun while another thread wrote the same \
             table {twice}; while one wrote any {beside}",
            seconds.as_secs_f64()
        );
    }

    /// Puts it in place in the image of `size` bytes at `base` for the switch's `value`: the start-up line, `None` without
    /// the switch.
    ///
    /// # Safety
    /// `base` is the mapped title image; no title thread runs yet.
    pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
        if value.map(str::trim) != Some("count") {
            return None;
        }
        // SAFETY: the caller's promise.
        if let Err(why) = unsafe { holds(&KNOWN, base, size) } {
            return Some(format!("not applied: {why}"));
        }
        WRITTEN_AT.store(base + WRITTEN, Relaxed);
        for ((at, hook), was) in BINDS.into_iter().zip([graphics as *const () as usize, compute as *const () as usize]).zip(&WAS) {
            // SAFETY: the code just compared begins with these whole instructions, with no operand relative to where they
            // stand; the hook has the function's signature.
            if let Err(why) = unsafe { detour(base + at, &bytes::<ENTRY>(base + at), &[], hook, was) } {
                // (One of the two alone counts its own binds and changes nothing.)
                return Some(format!("not whole: +{at:#x}: {why}"));
            }
        }
        Some("on: first binds of the shared tables are counted (log only)".into())
    }
}

/// Both, in an image's code (`VICTORY_TEST_TITLE_IMAGE`), for the test of all guards: four pushes first, and the byte's
/// address where it is taken to be.
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: &impl Fn(usize, usize) -> &'a [u8]) {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};
    crate::more_guards::same(&KNOWN, code);
    for (at, len, _) in KNOWN {
        let all: Vec<_> = Decoder::with_ip(64, code(at, len), at as u64, DecoderOptions::NONE).into_iter().collect();
        assert!(all[..4].iter().all(|i| i.mnemonic() == Mnemonic::Push), "{at:#x}");
        assert_eq!(all[3].next_ip() as usize, at + ENTRY, "{at:#x}");
        assert!(all.iter().any(|i| i.is_ip_rel_memory_operand() && i.ip_rel_memory_address() as usize == WRITTEN), "{at:#x}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    fn numbers(t: &Tables) -> [u64; 3] {
        t.take().map(|c| c[0])
    }

    #[test]
    fn a_thread_meets_none_but_others() {
        let t = Tables::new();
        // Block 1 binds block 2 while it is written, and that one block 1 again.
        assert_eq!(t.first(1, || t.first(2, || t.first(1, || 7))), 7);
        assert_eq!(numbers(&t), [2, 0, 0], "the third is inside its own block");
        assert_eq!((OPEN.get(), t.writing.load(Relaxed)), (0, 0));
        assert!(t.inside.iter().all(|n| n.load(Relaxed) == 0));
    }

    #[test]
    fn threads_at_one_table_are_told_from_those_at_two() {
        let t = Tables::new();
        for (other, met) in [(3, [2, 1, 1]), (4, [2, 0, 1])] {
            let (inside, done) = (Barrier::new(2), Barrier::new(2));
            std::thread::scope(|s| {
                s.spawn(|| {
                    t.first(3, || {
                        inside.wait();
                        done.wait();
                        0
                    })
                });
                inside.wait();
                t.first(other, || 0);
                done.wait();
            });
            assert_eq!(numbers(&t), met, "blocks 3 and {other}");
        }
    }
}
