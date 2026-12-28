//! mac: `VICTORY_METAL_INDIRECT_GONE=1` (off by default, log only): indirect
//! commands whose records or count word are in title memory that no wrap of
//! ours holds any more when the list is submitted.
//!
//! Such memory was there when the command was recorded
//! (`crate::list::metal`'s `indirect` leaves a command without it out, with
//! "metal: indirect dropped"). At submission every title address is resolved
//! again, and one that no wrap holds becomes our scratch buffer
//! (`super::memory::resolve`): the GPU then takes the group counts from
//! whatever is written there. This counts them, and says of the first ones
//! which programs they run and what the memory was.
//!
//! It does not say that a command with memory read the right values: pages
//! may have been given to other data at the same address, and a wrap that is
//! there but ends before the records do counts as memory (the GPU reads past
//! its end: `VICTORY_METAL_ERROR_DETAIL=1` says so, `memory::note_short`).
//!
//! What is counted is commands in the streams submitted, not the title's
//! calls: a draw repeated at parts of a pixel counts once a repeat, and a
//! list submitted again counts again.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use super::Handle;

/// Whether they are counted (read and said once).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_INDIRECT_GONE");
        if on {
            tracing::info!("VICTORY_METAL_INDIRECT_GONE=1: indirect commands without their memory at submission are counted (log only)");
        }
        on
    })
}

/// An indirect command as it was recorded.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Note {
    /// The word of its first operand in its stream (the stream sets it).
    pub(crate) op: usize,
    /// The first 8 bytes of its programs' hashes (0: no more).
    pub(crate) programs: [u64; 3],
    /// Its records' title address and length.
    pub(crate) records: (u64, u64),
    /// Its count word's title address, if it has one.
    pub(crate) count: Option<u64>,
    /// The title buffer the records are in: its address and size.
    pub(crate) buffer: (u64, u64),
    /// The frame it was recorded in.
    pub(crate) frame: u64,
}

/// Programs' hashes as they are logged, as numbers.
pub(crate) fn programs<'a>(hashes: impl Iterator<Item = &'a str>) -> [u64; 3] {
    let mut out = [0; 3];
    for (to, hash) in out.iter_mut().zip(hashes) {
        *to = u64::from_str_radix(hash, 16).unwrap_or(0);
    }
    out
}

/// mac: `VICTORY_METAL_INDIRECT_ZEROS=1` (off by default; from HybridMac
/// 17f0c32, its `WINMAC_IND_ZEROS`, GPL-3.0-or-later): an indirect command
/// whose counts are in memory nothing of ours holds any more at submission
/// reads zeros and so runs nothing. Without it, it reads our scratch, where
/// earlier writes to memory that was gone are, and the GPU takes those for a
/// number of groups or vertices. (Read and said once.)
pub(crate) fn zeros_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_METAL_INDIRECT_ZEROS");
        if on {
            tracing::info!("VICTORY_METAL_INDIRECT_ZEROS=1: an indirect command without its memory at submission runs nothing");
        }
        on
    })
}

/// The zeros' length ([`super::pages::zeros`]): records longer than that stay on the scratch.
const ZEROS_LEN: u64 = 1 << 16;

/// Where an indirect command reads `len` bytes of counts that `super::memory::resolve` finds at `offset` of
/// `handle` (`super::stream::Fix::Counts`): there, or, where it gave the scratch, the zeros.
pub(super) fn counts_place(handle: Handle, offset: u64, len: u64) -> (Handle, u64) {
    let scratch = super::pages::scratch().map_or(0, |(scratch, _)| scratch);
    if nowhere(handle, scratch) && len <= ZEROS_LEN { super::pages::zeros().map_or((handle, offset), |zeros| (zeros, 0)) } else { (handle, offset) }
}

/// Whether the lookup found no memory: it gave the scratch, or nothing.
fn nowhere(handle: Handle, scratch: Handle) -> bool {
    handle == 0 || handle == scratch
}

/// `VICTORY_METAL_INDIRECT_ZEROS=1`: counts' places written anew at a submission; of them those sent to the zeros;
/// those that have no memory and stay on the scratch, being too long.
static ANEW: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Notes one written anew: `found` by the lookup, `read` now. The first sent to the zeros is told at once, then each
/// time their number has doubled.
pub(super) fn counts_written(va: u64, len: u64, found: Handle, read: Handle) {
    ANEW[0].fetch_add(1, Relaxed);
    if found == read {
        let scratch = super::pages::scratch().map_or(0, |(scratch, _)| scratch);
        ANEW[2].fetch_add(u64::from(nowhere(found, scratch)), Relaxed);
        return;
    }
    let n = ANEW[1].fetch_add(1, Relaxed) + 1;
    if n.is_power_of_two() {
        tracing::warn!(
            n,
            va = format_args!("{va:#x}"),
            len,
            frame = crate::frame::current(),
            "metal: an indirect command's counts are gone at submission: it reads zeros (VICTORY_METAL_INDIRECT_ZEROS)"
        );
    }
}

/// Whether the command's records and its count word are in no wrap, in the
/// words the submission runs (`Stream::resolved`): then `resolve` gave the
/// scratch buffer, or none (0) without one; with
/// `VICTORY_METAL_INDIRECT_ZEROS=1` the zeros are there (`ours`: both).
pub(super) fn gone(note: &Note, words: &[u64], ours: [Handle; 2]) -> [bool; 2] {
    let nowhere = |operand: usize| words.get(note.op + operand).is_some_and(|&h| h == 0 || ours.contains(&h));
    [nowhere(1), note.count.is_some() && nowhere(5)]
}

/// Commands submitted, those without records, those without a count word.
static SEEN: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A submission's indirect commands; `words`: its words with the title
/// addresses written in anew, `None` where none has moved since it was
/// recorded (then all the memory is there).
pub(super) fn submitted(notes: &[Note], words: Option<&[u64]>) {
    if notes.is_empty() {
        return;
    }
    SEEN[0].fetch_add(notes.len() as u64, Relaxed);
    let Some(words) = words else { return };
    let scratch = super::pages::scratch().map_or(0, |(handle, _)| handle);
    let ours = [scratch, if zeros_on() { super::pages::zeros().unwrap_or(0) } else { 0 }];
    for note in notes {
        let [records, count] = gone(note, words, ours);
        if !(records || count) {
            continue;
        }
        SEEN[1].fetch_add(u64::from(records), Relaxed);
        SEEN[2].fetch_add(u64::from(count), Relaxed);
        static SAID: AtomicU64 = AtomicU64::new(0);
        let n = SAID.fetch_add(1, Relaxed) + 1;
        if n <= 32 || n.is_multiple_of(4096) {
            say(note, words, records, count, n);
        }
    }
}

fn say(note: &Note, words: &[u64], records: bool, count: bool, n: u64) {
    let what = match words.get(note.op) {
        Some(0) => "draw",
        Some(1) => "indexed draw",
        Some(2) => "dispatch",
        Some(3) => "mesh dispatch",
        Some(4 | 5) => "geometry draw",
        _ => "?",
    };
    let va = if records { note.records.0 } else { note.count.unwrap_or(0) };
    // The title's own words for that memory: protection and XMem flags.
    let kind = crate::memory_kinds::kind_of(va as usize)
        .map_or_else(|| "no XMemVirtualAlloc of the title's".to_owned(), |(protect, flags)| format!("protection {protect:#x}, XMem flags {flags:#x}"));
    let went = LEFT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find(|l| l.at <= va && va < l.at + l.len)
        .map_or_else(|| "not among those kept".to_owned(), |l| format!("frame {}, a wrap of {} KiB at {:#x}", l.frame, l.len >> 10, l.at));
    let programs: Vec<String> = note.programs.iter().filter(|&&p| p != 0).map(|p| format!("{p:016x}")).collect();
    tracing::warn!(
        n,
        what,
        programs = programs.join(" "),
        records_gone = records,
        count_gone = count,
        va = format_args!("{va:#x}"),
        len = note.records.1,
        buffer = format_args!("{:#x}, {} bytes", note.buffer.0, note.buffer.1),
        memory = kind,
        left = went,
        recorded = note.frame,
        frame = crate::frame::current(),
        "metal: an indirect command is submitted without its memory: it reads {}",
        if zeros_on() { "zeros (VICTORY_METAL_INDIRECT_ZEROS)" } else { "our scratch" }
    );
}

/// A wrap that left the map.
#[derive(Clone, Copy)]
struct Left {
    at: u64,
    len: u64,
    frame: u64,
}

/// The last ones, oldest first. A leaf: taken under the map's lock, and
/// nothing is taken under it.
static LEFT: Mutex<VecDeque<Left>> = Mutex::new(VecDeque::new());
const KEPT: usize = 1 << 16;

/// The wrap of `len` bytes at `at` leaves the map.
pub(super) fn left(at: usize, len: usize) {
    if !on() {
        return;
    }
    let mut list = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    if list.len() == KEPT {
        list.pop_front();
    }
    list.push_back(Left { at: at as u64, len: len as u64, frame: crate::frame::current() });
}

/// The counts since the start, with the frame line.
pub(super) fn log() {
    if zeros_on() {
        let [anew, zeros, long] = [0, 1, 2].map(|i| ANEW[i].load(Relaxed));
        tracing::info!(
            "metal: indirect zeros (VICTORY_METAL_INDIRECT_ZEROS=1): since the start {anew} places of counts found anew at a \
             submission, {zeros} of them gone and read as zeros, {long} gone and too long for that (they read our scratch)"
        );
    }
    if !on() {
        return;
    }
    let [submitted, records, count] = [0, 1, 2].map(|i| SEEN[i].load(Relaxed));
    tracing::info!(submitted, without_records = records, without_count = count, "metal indirect commands since the start");
}

#[cfg(test)]
mod tests {
    use super::super::stream::{Indirect, Stream};
    use super::*;

    const SCRATCH: Handle = 99;

    fn stream(records: u64, count: Option<u64>) -> Stream {
        let mut s = Stream::default();
        s.indirect(Indirect::Draw { primitive: 3 }, (7, 0), 16, 1, count.map(|_| (8, 0)), 1);
        s.fix_place(1, 2, records, 16);
        if let Some(va) = count {
            s.fix_place(5, 6, va, 4);
        }
        s.note_indirect(Note { records: (records, 16), count, ..Note::default() });
        s
    }

    /// Resolves with nothing at the addresses `missing`; everything else
    /// where it was recorded.
    fn ask(s: &Stream, missing: &[u64]) -> Vec<[bool; 2]> {
        let words = s.resolved(|va, len, _| match (missing.contains(&va), len) {
            (true, _) => (SCRATCH, 0, 0, 0, None),
            (false, 4) => (8, 0, 0, 0, None),
            (false, _) => (7, 0, 0, 0, None),
        });
        let recorded = s.words().to_vec();
        let words = words.map_or(recorded, |(w, _)| w);
        s.indirects().iter().map(|n| gone(n, &words, [SCRATCH, 0])).collect()
    }

    #[test]
    fn what_is_gone_is_told_apart() {
        let s = stream(0x1000, Some(0x2000));
        assert_eq!(ask(&s, &[]), [[false, false]]);
        assert_eq!(ask(&s, &[0x1000]), [[true, false]]);
        assert_eq!(ask(&s, &[0x2000]), [[false, true]]);
        assert_eq!(ask(&s, &[0x1000, 0x2000]), [[true, true]]);
        // Without a count word its operand is 0, which is not "gone".
        assert_eq!(ask(&stream(0x1000, None), &[]), [[false, false]]);
    }

    /// mac (`VICTORY_METAL_INDIRECT_ZEROS=1`): counts whose memory is gone are read from the zeros, a count word and
    /// records alike; counts that are somewhere are read there, also where that is another place than recorded; and
    /// records longer than the zeros stay on the scratch. Another operand never goes to the zeros.
    #[test]
    fn counts_that_are_gone_are_read_as_zeros() {
        let name = "counts_that_are_gone_are_read_as_zeros";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        }
        let (scratch, zeros) = (super::super::pages::scratch().expect("scratch").0, super::super::pages::zeros().expect("zeros"));
        let recorded = |len: u64| {
            let mut s = Stream::default();
            s.copy((7, 0x10), (8, 0x20), 32);
            s.fix_place(0, 1, 0x3000, 32);
            s.indirect(Indirect::Draw { primitive: 3 }, (7, 0x40), 16, 1, Some((8, 0x80)), 1);
            s.fix_counts(1, 2, 0x1000, len);
            s.fix_counts(5, 6, 0x2000, 4);
            s.note_indirect(Note { records: (0x1000, len), count: Some(0x2000), ..Note::default() });
            s
        };
        // The places (handle, offset) of the copy's source, the records and the count word, with nothing at `missing`.
        let places = |s: &Stream, missing: &[u64], elsewhere: u64| {
            let words = s.resolved(|va, _, _| match va {
                _ if missing.contains(&va) => (scratch, 0, 0, 0, None),
                0x3000 => (7, 0x10, 0, 0, None),
                0x1000 => (7, 0x40 + elsewhere, 0, 0, None),
                _ => (8, 0x80, 0, 0, None),
            });
            let words = words.map_or(s.words().to_vec(), |(w, _)| w);
            let op = s.indirects()[0].op;
            [(words[1], words[2]), (words[op + 1], words[op + 2]), (words[op + 5], words[op + 6])]
        };
        let s = recorded(16);
        assert_eq!(places(&s, &[], 0), [(7, 0x10), (7, 0x40), (8, 0x80)]);
        assert_eq!(places(&s, &[], 0x100), [(7, 0x10), (7, 0x140), (8, 0x80)]);
        assert_eq!(places(&s, &[0x1000], 0), [(7, 0x10), (zeros, 0), (8, 0x80)]);
        assert_eq!(places(&s, &[0x2000], 0), [(7, 0x10), (7, 0x40), (zeros, 0)]);
        assert_eq!(places(&s, &[0x3000, 0x1000, 0x2000], 0), [(scratch, 0), (zeros, 0), (zeros, 0)]);
        assert_eq!(places(&recorded(ZEROS_LEN + 1), &[0x1000], 0), [(7, 0x10), (scratch, 0), (8, 0x80)]);
        // Appended to another stream they keep their places.
        let mut first = recorded(16);
        first.append(&recorded(16));
        let words = first.resolved(|_, _, _| (scratch, 0, 0, 0, None)).expect("moved").0;
        for note in first.indirects() {
            assert_eq!((words[note.op + 1], words[note.op + 5]), (zeros, zeros));
            assert_eq!(gone(note, &words, [scratch, zeros]), [true, true]);
        }
    }

    #[test]
    fn an_appended_streams_commands_keep_their_places() {
        let mut first = stream(0x1000, None);
        first.append(&stream(0x3000, Some(0x4000)));
        assert_eq!(ask(&first, &[0x3000]), [[false, false], [true, false]]);
        assert_eq!(ask(&first, &[0x1000, 0x4000]), [[true, false], [false, true]]);
    }

    #[test]
    fn hashes_are_read_as_logged() {
        assert_eq!(programs(["d511f57ab09c0a90"].into_iter()), [0xd511_f57a_b09c_0a90, 0, 0]);
        assert_eq!(programs(["1", "2", "3", "4"].into_iter()), [1, 2, 3]);
    }
}
