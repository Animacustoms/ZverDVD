//! mac: `VICTORY_DSTORAGE_INFLATE_CACHE=<MiB>[,check][,any]` (off by default): what the title reads again and again is
//! kept unpacked in memory, and written from there.
//!
//! The switch and the first cache are vodka-macos' (e64c6ae, `crates/larp-hle/src/modules/dstorage/inflate_cache.rs`,
//! GPL-3.0 like this crate). It had 4 % of the reads in the game: it kept every read, so that what is read once pushed out
//! what is read again; it left out reads into physical pages and those of a file opened anew; and it took all large reads
//! from the helper process (`VICTORY_DSTORAGE_UNPACK`). Empty caches run beside three drives of 30 December
//! ([`super::again`]) said what one of 1 GiB would have that keeps a place from its second read on: 57 to 59 % of the MB
//! read again at 5 to 40 s of the drive, 36 to 37 % at 110 to 130 s. This one is made after those.
//!
//! **What is kept.** Plain zlib requests from a file (no BCPack, no memory source), whole streams that unpacked without an
//! error, from the second time a place is read. A request of which nothing is kept goes its way as without the switch, to
//! the helper too; what the helper unpacked is copied from its memory by the cache's own thread, once the title has its
//! read ([`Cache::later`]; at most [`MOST_LATE`] bytes wait for that, more are not kept that time). What is kept is never read back from the title's
//! memory, where another thread may have written. Sixteen shards, each with a sixteenth of the budget; the oldest goes
//! first, one used since it last came round once later (vodka's clock).
//!
//! **The key**: the file (its path, size and time of writing, compared, not hashed), the offset, the packed and the unpacked
//! size. The way of packing is one, plain zlib. No byte of the data is hashed or compared at a hit: a lookup under one
//! shard's lock, and one copy outside it.
//!
//! **`check`**: a hit is read and unpacked as well and compared; the title gets what was unpacked now. Bytes that differ are said
//! loudly, and end the cache for the run. Not a run to measure.
//!
//! **Memory.** Not used on a Mac with less than [`LEAST_MAC`], whatever the switch says, unless it says `any`. Once a second
//! the cache's thread looks at the Mac's free memory, the files kept in it counted as free: under [`HOLD`] nothing more is
//! taken in; under [`GIVE_BACK`] all of it is given back, [`PORTION`] bytes at a time, by that thread and no read's, and it
//! begins anew no sooner than [`REST`] later and with room for the budget above [`HOLD`]. The blocks lie in a heap of their
//! own, gone when the last read that copies from one has ended. Where the count cannot be read the cache is off (with `any`:
//! on, and not watched). What the heap needs for itself is not in the budget.
//!
//! A line every 5 s ("dstorage kept reads"), with the Mac's free pages and its files in memory apart: those are of use to the
//! title too, and what is kept here may take their place. The time taken off is what the kept reads took when they were unpacked, their
//! reading from the disk in it: on our workers by the clock around it, at the helper by its own; copies are said beside it
//! and not taken from it. The line's end has what of our workers' time and of the copies was on a core: the clock's has the disk and
//! the waits for a core in it, and is no measure of work saved.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use victory_unpack::keeper::Settled;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Memory::{HEAP_ZERO_MEMORY, HeapAlloc, HeapCreate, HeapDestroy, HeapFree};

const SHARDS: usize = 16;
const MIB: usize = 1 << 20;
const GIB: u64 = 1 << 30;
const MOST_ENTRIES: usize = 4096;
/// The sizes kept, unpacked: under the first a lookup is no cheaper than the read; the other is a quarter of a shard of 1 GiB.
const SMALLEST: usize = 4096;
const LARGEST: usize = 16 * MIB;
/// The largest budget taken, in MiB.
const MOST_MIB: usize = 2048;
/// Places remembered as read, in a shard; full, they are forgotten all at once. (A run had some 180,000 in all.)
const MOST_SEEN: usize = 1 << 16;
const LEAST_MAC: u64 = 32 * GIB;
const HOLD: u64 = 3 * GIB;
const GIVE_BACK: u64 = 2 * GIB;
const REST: Duration = Duration::from_secs(30);
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Let go of in one go when all is given back; then a millisecond's rest, for whoever else wants memory of the system.
const PORTION: usize = 16 * MIB;
/// Bytes of the helper's memory that may wait to be copied: a small part of it, for the next reads need it.
const MOST_LATE: usize = 16 * MIB;
const LINE_EVERY: Duration = Duration::from_secs(5);

/// What a request reads and how much it inflates to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Key {
    /// [`file_number`]'s.
    pub(super) file: u64,
    pub(super) offset: u64,
    pub(super) source: u32,
    pub(super) size: u32,
}

impl Key {
    /// Whether a request inflating to `size` bytes may be kept at all.
    pub(super) fn fits(size: usize) -> bool {
        (SMALLEST..=LARGEST).contains(&size)
    }
}

/// A file's number for [`Key`]: the same for every open of the same path with the same size and time of writing. (While one is
/// open nobody can write it: it is shared for reading alone.)
pub(super) fn file_number(path: &str, size: u64, time: u64) -> u64 {
    static FILES: Mutex<Vec<(String, u64, u64)>> = Mutex::new(Vec::new());
    let mut files = lock(&FILES);
    let path = path.to_lowercase();
    let at = files.iter().position(|(p, s, t)| (p, *s, *t) == (&path, size, time)).unwrap_or_else(|| {
        files.push((path, size, time));
        files.len() - 1
    });
    at as u64
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// A heap of the system's for the blocks alone, gone with the last of them.
struct Heap(HANDLE);

// SAFETY: a heap made without HEAP_NO_SERIALIZE may be used by every thread.
unsafe impl Send for Heap {}
// SAFETY: as above.
unsafe impl Sync for Heap {}

impl Drop for Heap {
    fn drop(&mut self) {
        // SAFETY: made by `HeapCreate`; every block holds the heap, so there is none left.
        unsafe { HeapDestroy(self.0) };
    }
}

/// The bytes a stream unpacked to, and what that took.
pub(super) struct Block {
    at: NonNull<u8>,
    /// What was asked for, and how much of it the stream filled.
    size: usize,
    len: usize,
    heap: Arc<Heap>,
    pub(super) took: Took,
}

/// The start of something this thread does.
pub(super) struct Began {
    core: Option<u64>,
    clock: Instant,
}

/// What it took, in nanoseconds: by the clock, waits for a core and for the disk in it, and of the thread's time on a core
/// (0 where macOS does not say it: no Metal bridge).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Spent {
    pub(super) clock: u64,
    pub(super) core: u64,
}

impl Began {
    pub(super) fn now() -> Began {
        let core = victory_gpu::metal_thread_cpu_ns();
        Began { core, clock: Instant::now() }
    }

    /// On the thread that began it.
    pub(super) fn spent(&self) -> Spent {
        let clock = self.clock.elapsed().as_nanos() as u64;
        let core = self.core.and_then(|from| Some(victory_gpu::metal_thread_cpu_ns()?.saturating_sub(from)));
        Spent { clock, core: core.unwrap_or(0) }
    }
}

/// Nanoseconds, and where; `core`: on a core, of our workers' alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Took {
    pub(super) ns: u64,
    pub(super) core: u64,
    pub(super) helper: bool,
}

// SAFETY: it owns its bytes, and gives them out shared only through `&self`.
unsafe impl Send for Block {}
// SAFETY: as above.
unsafe impl Sync for Block {}

impl Block {
    /// `size` bytes of 0; none where the heap has no room.
    fn new(heap: Arc<Heap>, size: usize) -> Option<Block> {
        // SAFETY: a live heap.
        let at = NonNull::new(unsafe { HeapAlloc(heap.0, HEAP_ZERO_MEMORY, size.max(1)) }.cast::<u8>())?;
        Some(Block { at, size, len: 0, heap, took: Took::default() })
    }

    /// All of it, to be written.
    pub(super) fn whole(&mut self) -> &mut [u8] {
        // SAFETY: `size` bytes of ours, written since `new`.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.size) }
    }

    /// Its first `len` bytes are the stream's.
    pub(super) fn filled(&mut self, len: usize, took: Took) {
        self.len = len.min(self.size);
        self.took = took;
    }

    pub(super) fn bytes(&self) -> &[u8] {
        // SAFETY: as `whole`.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.len) }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: of this heap, which it holds until after this.
        unsafe { HeapFree(self.heap.0, 0, self.at.as_ptr().cast()) };
    }
}

struct Shard<V> {
    used: usize,
    order: VecDeque<Key>,
    /// The value, its bytes, and whether it was used since it last came round.
    data: HashMap<Key, (V, usize, bool)>,
    /// Places read before, as hashes: two that share one keep a place from its first read on, no more.
    seen: HashSet<u64>,
}

impl<V> Default for Shard<V> {
    fn default() -> Self {
        Shard { used: 0, order: VecDeque::new(), data: HashMap::new(), seen: HashSet::new() }
    }
}

/// What the cache has for a request.
pub(super) enum Look<V> {
    Hit(V),
    /// Nothing, and the place was read before: to be kept.
    Again,
    First,
}

impl<V: Clone> Shard<V> {
    fn look(&mut self, key: &Key) -> Look<V> {
        if let Some((value, _, used)) = self.data.get_mut(key) {
            *used = true;
            return Look::Hit(value.clone());
        }
        let mut h = DefaultHasher::new();
        key.hash(&mut h);
        if self.seen.len() >= MOST_SEEN {
            self.seen.clear();
        }
        if self.seen.insert(h.finish()) { Look::First } else { Look::Again }
    }

    /// Keeps `value` of `cost` bytes under `key` within `budget`: entries come round oldest first, one used since goes to the
    /// back once, the others go to `out`. Whether it was kept.
    fn insert(&mut self, key: Key, value: V, cost: usize, budget: usize, out: &mut Vec<V>) -> bool {
        if cost > budget || self.data.contains_key(&key) {
            return false;
        }
        while self.used + cost > budget || self.order.len() >= MOST_ENTRIES {
            let Some(old) = self.order.pop_front() else {
                return false;
            };
            if let Some((_, _, used)) = self.data.get_mut(&old)
                && std::mem::take(used)
            {
                self.order.push_back(old);
                continue;
            }
            if let Some((value, cost, _)) = self.data.remove(&old) {
                self.used -= cost;
                out.push(value);
            }
        }
        self.order.push_back(key);
        self.used += cost;
        self.data.insert(key, (value, cost, false));
        true
    }

    /// Takes out the oldest until `portion` bytes or more are, or none is left; what was read before it still knows.
    fn take_out(&mut self, portion: usize) -> Vec<V> {
        let (mut out, mut bytes) = (Vec::new(), 0);
        while bytes < portion
            && let Some(old) = self.order.pop_front()
        {
            if let Some((value, cost, _)) = self.data.remove(&old) {
                self.used -= cost;
                bytes += cost;
                out.push(value);
            }
        }
        out
    }
}

/// The switch's value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Asked {
    mib: usize,
    check: bool,
    any: bool,
}

/// `<MiB>[,check][,any]`: a whole number up to [`MOST_MIB`], 0 for off; `None`: not a value of its.
fn asked(value: Option<&str>) -> Option<Asked> {
    let mut parts = value.unwrap_or_default().split(',').map(str::trim);
    let mut asked = Asked {
        mib: match parts.next() {
            None | Some("") => 0,
            Some(n) => n.parse::<usize>().ok()?.min(MOST_MIB),
        },
        ..Asked::default()
    };
    for part in parts {
        match part {
            "check" => asked.check = true,
            "any" => asked.any = true,
            _ => return None,
        }
    }
    Some(asked)
}

/// Why a Mac with `total` bytes of memory (`None`: not known) does not get the cache.
fn refused(asked: Asked, total: Option<u64>) -> Option<&'static str> {
    match total {
        _ if asked.any => None,
        None => Some("the Mac's free memory cannot be read"),
        Some(total) if total < LEAST_MAC => Some("this Mac has less than 32 GB"),
        Some(_) => None,
    }
}

/// What is taken in and kept, by the free memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Room {
    /// Everything as said.
    Open,
    /// Nothing more is taken in.
    Hold,
    /// All was given back.
    Gone,
}

/// The next one after `now`, with `free` bytes; `rested`: [`REST`] has passed since it was given back.
fn room(now: Room, free: u64, budget: u64, rested: bool) -> Room {
    match now {
        _ if free < GIVE_BACK => Room::Gone,
        Room::Gone if !rested || free < HOLD + budget => Room::Gone,
        _ if free < HOLD => Room::Hold,
        _ => Room::Open,
    }
}

/// The window's counts.
#[derive(Default)]
struct Counts {
    /// Requests asked about, and their bytes; those of them had from here.
    asked: [AtomicU64; 2],
    had: [AtomicU64; 2],
    /// What those had taken, on our workers and at the helper; and the copies made for the cache's sake, in nanoseconds.
    off: [AtomicU64; 2],
    copies: AtomicU64,
    /// Of `off` on our workers, and of `copies`, the time on a core.
    on_core: [AtomicU64; 2],
    kept: AtomicU64,
    pushed_out: AtomicU64,
    /// Reads of the helper's not copied, as too many waited.
    passed: AtomicU64,
    /// Over the run: hits compared with a new unpacking, and times all was given back.
    checked: AtomicU64,
    given_back: AtomicU64,
}

pub(super) struct Cache {
    shards: [Mutex<Shard<Arc<Block>>>; SHARDS],
    heap: Mutex<Option<Arc<Heap>>>,
    /// A shard's, in bytes.
    budget: usize,
    pub(super) check: bool,
    watched: bool,
    /// [`Room`].
    room: AtomicU8,
    /// `check` found other bytes.
    ended: AtomicBool,
    counts: Counts,
    /// The helper's reads to be copied, and their bytes.
    late: Mutex<(VecDeque<Late>, usize)>,
    come: Condvar,
}

/// A read the helper unpacked, to be kept: its bytes are the helper's until this is dropped.
struct Late {
    key: Key,
    ns: u64,
    bytes: Settled,
}

impl Cache {
    pub(super) fn new(mib: usize, check: bool, watched: bool) -> Cache {
        Cache {
            shards: std::array::from_fn(|_| Mutex::default()),
            heap: Mutex::new(None),
            budget: mib * MIB / SHARDS,
            check,
            watched,
            room: AtomicU8::new(Room::Open as u8),
            ended: AtomicBool::new(false),
            counts: Counts::default(),
            late: Mutex::default(),
            come: Condvar::new(),
        }
    }

    fn shard(&self, key: &Key) -> &Mutex<Shard<Arc<Block>>> {
        let seed = key.offset ^ key.file.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        &self.shards[(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 60) as usize]
    }

    /// Whether it has `key` now (not counted, and no use of it).
    pub(super) fn has(&self, key: &Key) -> bool {
        !self.ended.load(Relaxed) && lock(self.shard(key)).data.contains_key(key)
    }

    /// What it has for a read of `key` that is about to be made or was just made: once for each.
    pub(super) fn look(&self, key: &Key) -> Look<Arc<Block>> {
        if self.ended.load(Relaxed) {
            return Look::First;
        }
        add(&self.counts.asked, u64::from(key.size));
        lock(self.shard(key)).look(key)
    }

    /// `block` was written for a read, which took `copy`.
    pub(super) fn had(&self, block: &Block, copy: Spent) {
        add(&self.counts.had, block.len as u64);
        self.counts.off[usize::from(block.took.helper)].fetch_add(block.took.ns, Relaxed);
        self.counts.on_core[0].fetch_add(block.took.core, Relaxed);
        self.copied(copy);
    }

    fn copied(&self, copy: Spent) {
        self.counts.copies.fetch_add(copy.clock, Relaxed);
        self.counts.on_core[1].fetch_add(copy.core, Relaxed);
    }

    /// Memory for `size` bytes to be kept; none while nothing more is taken in.
    pub(super) fn block(&self, size: usize) -> Option<Block> {
        if self.room.load(Relaxed) != Room::Open as u8 || self.ended.load(Relaxed) {
            return None;
        }
        let heap = {
            let mut heap = lock(&self.heap);
            match &*heap {
                Some(heap) => heap.clone(),
                None => {
                    // SAFETY: no flags: a heap for every thread, that grows.
                    let made = unsafe { HeapCreate(0, 0, 0) };
                    if made.is_null() {
                        return None;
                    }
                    heap.insert(Arc::new(Heap(made))).clone()
                }
            }
        };
        Block::new(heap, size)
    }

    /// Keeps `block` under `key`; `copy`: what a copy made for that alone took.
    pub(super) fn keep(&self, key: Key, block: Block, copy: Spent) {
        self.copied(copy);
        let (len, size) = (block.len as u64, block.size);
        let mut out = Vec::new();
        let kept = {
            let mut shard = lock(self.shard(&key));
            // (Asked under the lock `empty` takes: what is given back stays so.)
            self.room.load(Relaxed) == Room::Open as u8 && !self.ended.load(Relaxed) && shard.insert(key, Arc::new(block), size, self.budget, &mut out)
        };
        if kept {
            self.counts.kept.fetch_add(len, Relaxed);
        }
        self.counts.pushed_out.fetch_add(out.iter().map(|b| b.len as u64).sum(), Relaxed);
    }

    /// Whether the `len` bytes the helper unpacked for `key` are to be kept: the place was read before, the stream was as long
    /// as was asked for, and there is room. Once for each such read, as [`Cache::look`].
    pub(super) fn wants(&self, key: &Key, len: usize) -> bool {
        matches!(self.look(key), Look::Again) && len == key.size as usize && self.room.load(Relaxed) == Room::Open as u8
    }

    /// Leaves them to the cache's thread to copy; `ns`: what they took the helper. Not kept where too many wait.
    pub(super) fn later(&self, key: Key, ns: u64, bytes: Settled) {
        let size = key.size as usize;
        let mut late = lock(&self.late);
        // (Ended: its thread has emptied this for the last time, or is about to.)
        if self.ended.load(Relaxed) || late.1 + size > MOST_LATE {
            drop(late);
            self.counts.passed.fetch_add(1, Relaxed);
            return;
        }
        late.1 += size;
        late.0.push_back(Late { key, ns, bytes });
        drop(late);
        self.come.notify_one();
    }

    /// Copies `bytes` to be kept under `key`.
    pub(super) fn copy_in(&self, key: Key, bytes: &[u8], ns: u64) {
        if bytes.len() != key.size as usize {
            return;
        }
        let began = Began::now();
        let Some(mut block) = self.block(key.size as usize) else { return };
        block.whole()[..bytes.len()].copy_from_slice(bytes);
        block.filled(bytes.len(), Took { ns, core: 0, helper: true });
        self.keep(key, block, began.spent());
    }

    /// A hit unpacked to other bytes than were kept (`check`): the cache's end for this run.
    pub(super) fn differs(&self, key: &Key, kept: &[u8], now: &[u8]) {
        self.ended.store(true, Relaxed);
        tracing::error!(
            ?key,
            kept = kept.len(),
            now = now.len(),
            first_difference = ?kept.iter().zip(now).position(|(a, b)| a != b),
            "VICTORY_DSTORAGE_INFLATE_CACHE (check): THE KEPT BYTES DIFFER FROM THE FILE'S; the file's are written, and nothing is kept in this run any more"
        );
        // (Its thread gives all back.)
        self.come.notify_one();
    }

    pub(super) fn checked(&self) {
        self.counts.checked.fetch_add(1, Relaxed);
    }

    /// Lets go of every block, a portion at a time, and of the heap with the last of them. (What a read has in hand is not kept
    /// after this: [`Cache::keep`] asks for the room under the shard's lock.)
    fn give_back(&self) {
        *lock(&self.heap) = None;
        for shard in &self.shards {
            loop {
                let gone = lock(shard).take_out(PORTION);
                if gone.is_empty() {
                    break;
                }
                // (Let go of behind the lock.)
                drop(gone);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.counts.given_back.fetch_add(1, Relaxed);
    }

    fn held(&self) -> (u64, usize) {
        self.shards.iter().map(lock).fold((0, 0), |(used, n), s| (used + s.used as u64, n + s.data.len()))
    }

    /// With `free` bytes of memory now.
    fn memory(&self, free: u64, rested: bool) -> bool {
        let was = match self.room.load(Relaxed) {
            r if r == Room::Open as u8 => Room::Open,
            r if r == Room::Hold as u8 => Room::Hold,
            _ => Room::Gone,
        };
        let now = room(was, free, (self.budget * SHARDS) as u64, rested);
        self.room.store(now as u8, Relaxed);
        if now == Room::Gone && was != Room::Gone {
            self.give_back();
            return true;
        }
        false
    }

    /// The next read to copy, waited for until `until`.
    fn next(&self, until: Instant) -> Option<Late> {
        let mut late = lock(&self.late);
        loop {
            if let Some(next) = late.0.pop_front() {
                late.1 -= next.key.size as usize;
                return Some(next);
            }
            let left = until.saturating_duration_since(Instant::now());
            // (Woken with nothing to copy: `check` found other bytes.)
            if left.is_zero() || self.ended.load(Relaxed) {
                return None;
            }
            late = self.come.wait_timeout(late, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// The cache's thread: the copies of what the helper unpacked, once a second the memory, every 5 s the line. Ends with the
    /// cache (`check`).
    fn run(&self) {
        let (mut looked, mut said, mut gone) = (None::<Instant>, Instant::now(), None::<Instant>);
        loop {
            let now = Instant::now();
            if self.watched && looked.is_none_or(|at| now.duration_since(at) >= LOOK_EVERY) {
                looked = Some(now);
                // (A count that cannot be read any more is no reason to go on.)
                let free = victory_gpu::mac_memory().map_or(0, |m| m.free + m.files);
                let rested = gone.is_none_or(|at| now.duration_since(at) >= REST);
                if self.memory(free, rested) {
                    gone = Some(now);
                    tracing::info!("dstorage kept reads: all given back in {} ms, the Mac had {} MiB free, its files among them", now.elapsed().as_millis(), free >> 20);
                }
            }
            let secs = now.duration_since(said).as_secs_f64();
            if secs >= LINE_EVERY.as_secs_f64() {
                said = now;
                tracing::info!("{}{}", self.line(secs), mac_line());
            }
            if self.ended.load(Relaxed) {
                self.give_back();
                *lock(&self.late) = Default::default();
                tracing::info!("{}{}", self.line(secs.max(0.001)), mac_line());
                return;
            }
            if let Some(late) = self.next(now + LOOK_EVERY)
                && let Some(bytes) = late.bytes.bytes()
            {
                self.copy_in(late.key, bytes, late.ns);
            }
        }
    }

    fn line(&self, secs: f64) -> String {
        let c = &self.counts;
        let take = |n: &AtomicU64| n.swap(0, Relaxed) as f64;
        let [asked, asked_bytes] = [&c.asked[0], &c.asked[1]].map(take);
        let [had, had_bytes] = [&c.had[0], &c.had[1]].map(take);
        let [here, helper] = [&c.off[0], &c.off[1]].map(take);
        let [here_core, copies_core] = [&c.on_core[0], &c.on_core[1]].map(take);
        let (held, entries) = self.held();
        let checked = c.checked.load(Relaxed);
        format!(
            "dstorage kept reads ({secs:.1} s): {:.1} MB/s of {:.1} written from memory ({:.0} %; {had} reads of {asked}); taken off, ms a second: our workers {:.1}, the helper {:.1}; \
             copies {:.1}; kept {:.1} MB/s, pushed out {:.1}, not copied as too many waited {}; held {} of {} MiB, {entries} reads; given back for the memory {} times{}{}{}; the times before are by the clock (the helper's its own), on a core of them, ms a second: our workers {:.1}, copies {:.1}",
            had_bytes / 1e6 / secs,
            asked_bytes / 1e6 / secs,
            had_bytes * 100.0 / asked_bytes.max(1.0),
            here / 1e6 / secs,
            helper / 1e6 / secs,
            take(&c.copies) / 1e6 / secs,
            take(&c.kept) / 1e6 / secs,
            take(&c.pushed_out) / 1e6 / secs,
            c.passed.swap(0, Relaxed),
            held >> 20,
            self.budget * SHARDS / MIB,
            c.given_back.load(Relaxed),
            match self.room.load(Relaxed) {
                r if r == Room::Open as u8 => "",
                r if r == Room::Hold as u8 => "; nothing more is taken in, the memory is low",
                _ => "; it waits for memory",
            },
            if self.ended.load(Relaxed) { "; ENDED, bytes differed" } else { "" },
            if self.check { format!("; checked {checked} (not a run to measure)") } else { String::new() },
            here_core / 1e6 / secs,
            copies_core / 1e6 / secs
        )
    }
}

fn add(to: &[AtomicU64; 2], bytes: u64) {
    to[0].fetch_add(1, Relaxed);
    to[1].fetch_add(bytes, Relaxed);
}

/// The line's end: the Mac's memory now.
fn mac_line() -> String {
    victory_gpu::mac_memory().map_or(String::new(), |m| format!("; the Mac has {} MiB free: {} of nobody's, {} of files", (m.free + m.files) >> 20, m.free >> 20, m.files >> 20))
}

/// The run's cache, if there is one (the switch is read and said once), and its thread with it.
pub(super) fn cache() -> Option<&'static Cache> {
    static CACHE: OnceLock<Option<&'static Cache>> = OnceLock::new();
    *CACHE
        .get_or_init(|| {
            let value = std::env::var("VICTORY_DSTORAGE_INFLATE_CACHE").ok();
            let Some(asked) = asked(value.as_deref()) else {
                tracing::warn!("VICTORY_DSTORAGE_INFLATE_CACHE={}: not <MiB>[,check][,any]; off", value.unwrap_or_default());
                return None;
            };
            if asked.mib == 0 {
                return None;
            }
            let memory = victory_gpu::mac_memory();
            if let Some(why) = refused(asked, memory.map(|m| m.total)) {
                tracing::info!("VICTORY_DSTORAGE_INFLATE_CACHE={}: off, {why} (\",any\" behind the number: on all the same)", asked.mib);
                return None;
            }
            tracing::info!(
                mib = asked.mib,
                check = asked.check,
                watched = memory.is_some(),
                "VICTORY_DSTORAGE_INFLATE_CACHE: zlib reads of files are kept unpacked from the second time they are read; a line every 5 s (\"dstorage kept reads\")"
            );
            let cache: &'static Cache = Box::leak(Box::new(Cache::new(asked.mib, asked.check, memory.is_some())));
            // (Without it nobody would look at the memory.)
            if let Err(error) = std::thread::Builder::new().name("dstorage kept reads".into()).spawn(move || cache.run()) {
                tracing::warn!(%error, "VICTORY_DSTORAGE_INFLATE_CACHE: off, no thread for it");
                return None;
            }
            Some(cache)
        })
}

/// mac (`VICTORY_MEMORY_LEDGER`): the bytes kept now, in every shard.
pub(super) fn held() -> u64 {
    cache().map_or(0, |c| c.held().0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(i: u64) -> Key {
        Key { file: i, offset: 0, source: 4, size: 8 }
    }

    #[test]
    fn the_switch_takes_a_budget_and_two_words() {
        let of = |v| asked(Some(v));
        assert_eq!([None, Some(""), Some("0")].map(asked), [Some(Asked::default()); 3]);
        assert_eq!(of(" 1024 "), Some(Asked { mib: 1024, ..Asked::default() }));
        assert_eq!(of("99999"), Some(Asked { mib: MOST_MIB, ..Asked::default() }));
        assert_eq!(of("256, check,any"), Some(Asked { mib: 256, check: true, any: true }));
        assert_eq!(["x", "-1", "1024,chek", "check"].map(of), [None; 4]);
    }

    #[test]
    fn a_small_mac_gets_it_only_when_told() {
        let asked = |any| Asked { mib: 1024, check: false, any };
        assert!(refused(asked(false), Some(16 * GIB)).is_some() && refused(asked(false), None).is_some());
        assert!(refused(asked(false), Some(32 * GIB)).is_none());
        assert!(refused(asked(true), Some(16 * GIB)).is_none() && refused(asked(true), None).is_none());
    }

    #[test]
    fn low_memory_stops_it_and_lower_empties_it() {
        let next = |now, free, rested| room(now, free, GIB, rested);
        assert_eq!(next(Room::Open, 3 * GIB, true), Room::Open);
        assert_eq!(next(Room::Open, 3 * GIB - 1, true), Room::Hold);
        assert_eq!(next(Room::Hold, 3 * GIB, true), Room::Open);
        assert_eq!([Room::Open, Room::Hold, Room::Gone].map(|r| next(r, 2 * GIB - 1, true)), [Room::Gone; 3]);
        // Back only with room for all of it, and not at once.
        assert_eq!(next(Room::Gone, 4 * GIB - 1, true), Room::Gone);
        assert_eq!(next(Room::Gone, 9 * GIB, false), Room::Gone);
        assert_eq!(next(Room::Gone, 4 * GIB, true), Room::Open);
    }

    #[test]
    fn only_requests_of_4_kib_to_16_mib_are_kept() {
        assert_eq!([4095, 4096, 16 * MIB, 16 * MIB + 1].map(Key::fits), [false, true, true, false]);
    }

    #[test]
    fn a_file_is_its_path_size_and_time() {
        let one = file_number("G:\\a\\Big.bin", 10, 20);
        assert_eq!(file_number("g:\\A\\big.BIN", 10, 20), one);
        let others = [file_number("g:\\a\\big.bin", 11, 20), file_number("g:\\a\\big.bin", 10, 21), file_number("g:\\b\\big.bin", 10, 20)];
        assert!(others.iter().all(|&n| n != one) && others[0] != others[1] && others[1] != others[2]);
    }

    /// A shard of plain values, with what it let go of left out.
    fn insert(s: &mut Shard<u64>, i: u64, cost: usize, budget: usize) -> bool {
        s.insert(key(i), i, cost, budget, &mut Vec::new())
    }

    fn has(s: &mut Shard<u64>, key: &Key) -> bool {
        matches!(s.look(key), Look::Hit(_))
    }

    #[test]
    fn the_clock_keeps_entries_used_since() {
        let mut s = Shard::default();
        assert!(insert(&mut s, 0, 8, 16) && insert(&mut s, 1, 8, 16));
        assert!(has(&mut s, &key(0)));
        let mut out = Vec::new();
        assert!(s.insert(key(2), 2, 8, 16, &mut out));
        assert_eq!(out, [1], "the one not used since goes");
        assert!(has(&mut s, &key(0)), "the one used since stays");
        (3..9).for_each(|i| assert!(insert(&mut s, i, 8, 16)));
        assert_eq!((s.used, s.data.len(), s.order.len()), (16, 2, 2));
    }

    #[test]
    fn a_key_is_charged_once_and_too_large_a_value_is_not_kept() {
        let mut s = Shard::default();
        assert!(insert(&mut s, 1, 8, 8));
        assert!(!insert(&mut s, 1, 8, 8));
        assert_eq!((s.used, s.order.len()), (8, 1));
        for other in [key(2), Key { size: 7, ..key(1) }, Key { offset: 65536, ..key(1) }, Key { source: 5, ..key(1) }] {
            assert!(!has(&mut s, &other), "{other:?}");
        }
        assert!(!insert(&mut s, 3, 9, 8));
        assert!(has(&mut s, &key(1)) && !has(&mut s, &key(3)));
    }

    #[test]
    fn a_place_is_to_be_kept_from_its_second_read_on() {
        let mut s = Shard::<u64>::default();
        assert!(matches!(s.look(&key(1)), Look::First));
        assert!(matches!(s.look(&key(1)), Look::Again));
        assert!(matches!(s.look(&key(2)), Look::First));
        assert!(insert(&mut s, 1, 8, 8));
        assert_eq!(s.take_out(1), [1]);
        assert_eq!((s.used, s.data.len(), s.order.len()), (0, 0, 0));
        assert!(matches!(s.look(&key(1)), Look::Again), "what was read before is still known");
    }

    #[test]
    fn all_is_taken_out_a_portion_at_a_time() {
        let mut s = Shard::default();
        (0..5).for_each(|i| assert!(insert(&mut s, i, 8, 40)));
        assert!(has(&mut s, &key(0)));
        assert_eq!(s.take_out(16), [0, 1], "the oldest first, used or not");
        assert_eq!((s.used, s.data.len()), (24, 3));
        assert_eq!((s.take_out(17), s.take_out(17).len(), s.used), (vec![2, 3, 4], 0, 0));
    }

    fn filled(cache: &Cache, byte: u8, len: usize) -> Block {
        let mut block = cache.block(8192).expect("room");
        assert!(block.whole().iter().all(|&b| b == 0));
        block.whole().fill(byte);
        block.filled(len, Took { ns: 2_000_000, core: 1_000_000, helper: false });
        block
    }

    #[test]
    fn what_a_read_copies_from_outlives_what_is_given_back() {
        let cache = Cache::new(16, false, false);
        let key = Key { size: 8192, ..key(1) };
        cache.keep(key, filled(&cache, 7, 5000), Spent::default());
        let Look::Hit(held) = cache.look(&key) else { panic!("kept") };
        assert_eq!(cache.held(), (8192, 1));
        // Low: nothing more is taken in, what is there is still had.
        assert!(!cache.memory(HOLD - 1, true));
        assert!(cache.block(8192).is_none() && cache.has(&key));
        // Lower: all goes, but for the block in use.
        let late = {
            assert!(!cache.memory(HOLD, true));
            filled(&cache, 9, 8192)
        };
        assert!(cache.memory(GIVE_BACK - 1, true));
        assert!(!cache.memory(GIVE_BACK - 1, true), "said once");
        cache.keep(key, late, Spent::default());
        assert_eq!(cache.held(), (0, 0), "a block made before it is not kept after it");
        assert_eq!(held.bytes(), [7; 5000]);
        assert!(cache.line(5.0).contains("it waits for memory"));
        assert!(!cache.memory(HOLD + 16 * MIB as u64, true));
        cache.keep(key, filled(&cache, 3, 8192), Spent::default());
        assert!(cache.has(&key));
    }

    #[test]
    fn the_line_says_what_was_had() {
        let cache = Cache::new(16, false, false);
        let key = Key { size: 8192, ..key(1) };
        assert!(!cache.wants(&key, 8192), "the first read of it");
        assert!(cache.wants(&key, 8192) && !cache.wants(&key, 8191), "a short stream is not kept");
        cache.copy_in(key, &[1; 8191], 4_000_000);
        assert!(!cache.has(&key));
        cache.copy_in(key, &[1; 8192], 4_000_000);
        let Look::Hit(block) = cache.look(&key) else { panic!("kept") };
        cache.had(&block, Spent { clock: 1_000_000, core: 250_000 });
        let line = cache.line(1.0);
        assert!(line.contains("(25 %; 1 reads of 4); taken off, ms a second: our workers 0.0, the helper 4.0"), "{line}");
        assert!(line.contains("held 0 of 16 MiB, 1 reads; given back for the memory 0 times"), "{line}");
        assert!(line.contains("our workers 0.0, copies ") && line.ends_with(char::is_numeric), "{line}");
        // One our workers unpacked: by the clock and on a core.
        let own = Key { size: 8192, ..self::key(2) };
        cache.keep(own, filled(&cache, 7, 8192), Spent { clock: 3_000_000, core: 500_000 });
        let Look::Hit(block) = cache.look(&own) else { panic!("kept") };
        cache.had(&block, Spent { clock: 1_000_000, core: 250_000 });
        let line = cache.line(1.0);
        assert!(line.contains("our workers 2.0, the helper 0.0; copies 4.0;"), "{line}");
        assert!(line.ends_with("on a core of them, ms a second: our workers 1.0, copies 0.8"), "{line}");
        assert!(cache.line(1.0).contains("0 reads of 0"), "the next window begins empty");
    }

    #[test]
    fn other_bytes_end_it() {
        let cache = Cache::new(16, true, false);
        let key = Key { size: 8192, ..key(1) };
        cache.keep(key, filled(&cache, 7, 8192), Spent::default());
        cache.differs(&key, &[7; 4], &[8; 4]);
        assert!(!cache.has(&key) && cache.block(8192).is_none() && matches!(cache.look(&key), Look::First));
        assert!(cache.line(5.0).contains("ENDED"));
        // Its thread gives back what there is, and ends.
        cache.run();
        assert_eq!(cache.held(), (0, 0));
    }

    /// What a hit costs beside unpacking: `cargo test ... -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn what_a_hit_costs() {
        for size in [4 << 10, 16 << 10, 64 << 10, 256 << 10, MIB] {
            let cache = Cache::new(256, false, false);
            let plain: Vec<u8> = (0..size as u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 27) as u8 ^ (i >> 9) as u8).collect();
            let packed = miniz_oxide::deflate::compress_to_vec_zlib(&plain, 6);
            let mut out = vec![0u8; size];
            let keys: Vec<Key> = (0..100u64).map(|i| Key { file: 0, offset: i << 20, source: 1, size: size as u32 }).collect();
            for &key in &keys {
                let mut block = cache.block(size).unwrap();
                block.whole().copy_from_slice(&plain);
                block.filled(size, Took::default());
                cache.keep(key, block, Spent::default());
            }
            let mut time = |f: &mut dyn FnMut(&Key, &mut [u8])| {
                let began = Instant::now();
                (0..5).for_each(|_| keys.iter().for_each(|k| f(k, &mut out)));
                began.elapsed().as_secs_f64() * 1e6 / 500.0
            };
            let hit = time(&mut |k, out| {
                if let Look::Hit(b) = cache.look(k) {
                    out.copy_from_slice(b.bytes());
                }
            });
            let options = victory_formats::zlib::Options { inflater: victory_formats::zlib::Inflater::Libdeflate, ..Default::default() };
            let unpacked = time(&mut |_, out| _ = victory_formats::zlib::inflate(&packed, out, options));
            println!("{} KiB packed to {}: a hit {hit:.1} us, unpacking {unpacked:.1} us", size >> 10, packed.len() >> 10);
        }
    }
}
