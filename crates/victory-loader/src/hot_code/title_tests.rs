//! The four rewrites run as code, on the title's own bytes: read from the
//! user's copy of the image (`VICTORY_TEST_TITLE_IMAGE`: the executable, or
//! the prepared copy of it in the cache's `images` folder), skipped without
//! it. Each test runs the title's code as it was too, by the same measure:
//! a test that cannot tell a broken harness from broken code says little.
//!
//! The critical section is the whole of it: the title's lock, slow wait,
//! unlock and wake-up. Three calls in them go to stand-ins of ours, because
//! what they call needs the running title: the thread's number, and the
//! waiting and waking on the semaphore's kernel object.

use super::*;
use crate::detour::call_site;
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

const PAGE: usize = 0x1000;
/// The longest a test waits for its threads: a lock that never comes free
/// is a failure, not a test that never ends.
const LONGEST: Duration = Duration::from_secs(60);

/// The image's file, if one is named. A name that leads nowhere fails.
pub(crate) fn file() -> Option<Vec<u8>> {
    let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty()) else {
        eprintln!("SKIPPED: VICTORY_TEST_TITLE_IMAGE names no image");
        return None;
    };
    Some(std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// Room for the image with the pages asked for in it, writable and
/// executable, as the file has them. Never given back.
pub(crate) struct Copy<'a> {
    file: &'a [u8],
    pub(crate) base: usize,
}

impl<'a> Copy<'a> {
    pub(crate) fn new(file: &'a [u8]) -> Self {
        let size = u32_at(file, u32_at(file, 0x3c) as usize + 24 + 56) as usize;
        // SAFETY: a fresh reservation.
        let base = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0);
        Self { file, base }
    }

    /// The pages of `len` bytes at `rva` from the file (zeros where it has none).
    pub(crate) fn page_in(&self, rva: usize, len: usize) {
        let pe = u32_at(self.file, 0x3c) as usize;
        let sections = u16::from_le_bytes([self.file[pe + 6], self.file[pe + 7]]) as usize;
        let table = pe + 24 + u16::from_le_bytes([self.file[pe + 20], self.file[pe + 21]]) as usize;
        let (first, end) = (rva & !(PAGE - 1), (rva + len).next_multiple_of(PAGE));
        // SAFETY: pages of our reservation, committed here before they are written.
        unsafe {
            let at = VirtualAlloc((self.base + first) as *const c_void, end - first, MEM_COMMIT, PAGE_EXECUTE_READWRITE);
            assert!(!at.is_null());
            for s in 0..sections {
                let field = |o: usize| u32_at(self.file, table + 40 * s + o) as usize;
                let (va, raw_len, raw) = (field(12), field(16), field(20));
                let (from, to) = (first.max(va), end.min(va + raw_len));
                if from < to {
                    let bytes = &self.file[raw + from - va..raw + to - va];
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), (self.base + from) as *mut u8, bytes.len());
                }
            }
        }
    }

    /// The place's code paged in, and rewritten if `ours`.
    fn place(&self, name: &str, ours: bool) {
        let place = PLACES.iter().find(|p| p.name == name).unwrap();
        self.page_in(place.rva, place.len);
        if ours {
            // SAFETY: just paged in; nothing runs it yet.
            unsafe {
                put(self.base, place).unwrap();
                assert!(put(self.base, place).is_err(), "placed once only");
            }
        }
    }

    /// The call at `rva` made to `hook`.
    fn call(&self, rva: usize, hook: usize) {
        let at = self.base + rva;
        // SAFETY: a five-byte call of a page paged in, which nothing runs yet.
        unsafe {
            let old = (at as *const [u8; 5]).read_unaligned();
            call_site(at, &old, hook).unwrap();
        }
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// `work(0..threads)` on threads of their own; fails if they are not all
/// done in [`LONGEST`] (they are left behind then). Returns how long it took.
fn on_threads(what: &str, threads: usize, work: impl Fn(usize) + Send + Sync + 'static) -> Duration {
    let (work, (done, all)) = (Arc::new(work), mpsc::channel());
    let began = Instant::now();
    for id in 0..threads {
        let (work, done) = (work.clone(), done.clone());
        std::thread::spawn(move || {
            work(id);
            let _ = done.send(());
        });
    }
    drop(done);
    for n in 0..threads {
        let left = LONGEST.saturating_sub(began.elapsed());
        all.recv_timeout(left).unwrap_or_else(|e| panic!("{what}: {n} of {threads} threads done: {e}"));
    }
    began.elapsed()
}

// The critical section.

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateSemaphoreW(security: *const c_void, first: i32, most: i32, name: *const u16) -> *mut c_void;
    fn WaitForSingleObject(object: *mut c_void, ms: u32) -> u32;
    fn ReleaseSemaphore(object: *mut c_void, count: i32, before: *mut i32) -> i32;
}

/// The title's lock with a value it guards, and a kernel object of ours for
/// its semaphore, whose own word (+8) stays the title's: free places above
/// bit 32, or, below 0, the threads that wait.
#[repr(C, align(64))]
struct Section {
    owner: AtomicU64,
    places: AtomicU64,
    held: AtomicU32,
    _flags: u32,
    _unknown: u32,
    spins: u32,
    // Ours.
    object: usize,
    waits: AtomicU64,
    guarded: UnsafeCell<u64>,
}

// SAFETY: `guarded` is touched under the lock alone; that is what is tested.
unsafe impl Sync for Section {}

const FREE: u64 = 0xffff_ffff_0000_0000;

impl Section {
    fn new(spins: u32, semaphore_spins: u64) -> Self {
        Self {
            owner: AtomicU64::new(FREE),
            places: AtomicU64::new(semaphore_spins << 7),
            held: AtomicU32::new(0),
            _flags: 0,
            _unknown: 0,
            spins,
            // SAFETY: a new object, nameless.
            object: unsafe { CreateSemaphoreW(std::ptr::null(), 0, i32::MAX, std::ptr::null()) } as usize,
            waits: AtomicU64::new(0),
            guarded: UnsafeCell::new(0),
        }
    }

    /// The section whose semaphore word is at `places`.
    unsafe fn of<'a>(places: *const AtomicU64) -> &'a Self {
        // SAFETY: the title hands on the address of the word of the section it was given.
        unsafe { &*places.byte_sub(std::mem::offset_of!(Section, places)).cast::<Self>() }
    }
}

extern "system" fn thread_number() -> u32 {
    // SAFETY: no arguments, no memory.
    unsafe { GetCurrentThreadId() }
}

/// In place of the title's wait on the semaphore: one place less if the word
/// is still `*seen` (and then a wait on the object), else what it is now.
unsafe extern "system" fn wait(places: *const AtomicU64, count: u32, seen: *mut u64) -> u8 {
    assert_eq!(count, 1);
    // SAFETY: the title's arguments: a section's word, and a word on its stack.
    unsafe {
        match (*places).compare_exchange(*seen, (*seen).wrapping_sub(1 << 32), SeqCst, SeqCst) {
            Ok(_) => {
                let section = Section::of(places);
                section.waits.fetch_add(1, Relaxed);
                assert_eq!(WaitForSingleObject(section.object as *mut c_void, 60_000), 0, "woken within a minute");
                1
            }
            Err(now) => {
                *seen = now;
                0
            }
        }
    }
}

/// In place of the title's wake-up of one that waits, likewise.
unsafe extern "system" fn wake(places: *const AtomicU64, count: u32, seen: *mut u64) -> u8 {
    assert_eq!(count, 1);
    // SAFETY: as above.
    unsafe {
        match (*places).compare_exchange(*seen, (*seen).wrapping_add(1 << 32), SeqCst, SeqCst) {
            Ok(_) => {
                assert_ne!(ReleaseSemaphore(Section::of(places).object as *mut c_void, 1, std::ptr::null_mut()), 0);
                1
            }
            Err(now) => {
                *seen = now;
                0
            }
        }
    }
}

type SectionFn = unsafe extern "system" fn(*const Section);

/// The title's lock and unlock, the lock rewritten if `ours`.
fn section_code(file: &[u8], ours: bool) -> (SectionFn, SectionFn) {
    const LOCK: usize = 0x4b40;
    const NUMBER: usize = 0x4b52;
    const NUMBER_END: usize = 0x4b67;
    const PAUSE: usize = 0x4f4_b620;
    const SLOW: usize = 0xa7_c330;
    const SLOW_WAITS: usize = 0xa7_c3ee;
    const UNLOCK: usize = 0x4d9_dab0;
    const RELEASE: usize = 0x1_9c50;
    const RELEASE_WAKES: usize = 0x1_9c84;
    let copy = Copy::new(file);
    copy.page_in(LOCK, 0x200);
    copy.place("lock", ours);
    for (rva, len) in [(PAUSE, 3), (SLOW, 0x110), (UNLOCK, 0x40), (RELEASE, 0x70)] {
        copy.page_in(rva, len);
    }
    // The thread's number, which the title keeps in its thread block: RSI the lock, EDI the number.
    let mut number = vec![0x48, 0x89, 0xce, 0xe8, 0, 0, 0, 0, 0x89, 0xc7]; // mov rsi, rcx; call; mov edi, eax
    number.resize(NUMBER_END - NUMBER, 0x90);
    // SAFETY: the pages are paged in, and nothing runs them yet; then functions of the signatures given.
    unsafe {
        std::ptr::copy_nonoverlapping(number.as_ptr(), (copy.base + NUMBER) as *mut u8, number.len());
        copy.call(NUMBER + 3, thread_number as *const () as usize);
        copy.call(SLOW_WAITS, wait as *const () as usize);
        copy.call(RELEASE_WAKES, wake as *const () as usize);
        (std::mem::transmute::<usize, SectionFn>(copy.base + LOCK), std::mem::transmute::<usize, SectionFn>(copy.base + UNLOCK))
    }
}

/// Something to do for about `n` nanoseconds without a system call.
fn busy(n: u64) {
    let began = Instant::now();
    while (began.elapsed().as_nanos() as u64) < n {
        std::hint::spin_loop();
    }
}

#[test]
fn the_lock_lets_one_in_wakes_all_and_ends_free() {
    let Some(file) = file() else { return };
    for ours in [false, true] {
        let (lock, unlock) = section_code(&file, ours);
        // One thread, locks within locks.
        let one = Section::new(1000, 0);
        // SAFETY: the title's functions on a section that lives.
        unsafe {
            lock(&one);
            lock(&one);
            assert_eq!((one.held.load(SeqCst), one.owner.load(SeqCst)), (2, u64::from(thread_number()) << 32 | 1));
            unlock(&one);
            assert_eq!(one.held.load(SeqCst), 1);
            unlock(&one);
        }
        assert_eq!((one.held.load(SeqCst), one.owner.load(SeqCst), one.waits.load(SeqCst)), (0, FREE, 0));
        // Many, by how often the lock spins (0: straight to the slow wait) and how often its semaphore does.
        for (threads, spins, semaphore_spins) in [(8, 0, 0), (8, 1, 0), (8, 1000, 0), (8, 1000, 1000), (24, 1000, 0), (3, u32::MAX, 0)] {
            const TIMES: u64 = 2000;
            let what = format!("ours {ours}, {threads} threads, spins {spins}/{semaphore_spins}");
            let section = Arc::new(Section::new(spins, semaphore_spins));
            let inside = Arc::new(AtomicU32::new(0));
            let (s, i) = (section.clone(), inside.clone());
            on_threads(&what, threads, move |id| {
                for n in 0..TIMES {
                    let twice = (n + id as u64).is_multiple_of(7);
                    // SAFETY: the title's functions on a section that lives; the value is touched under the lock.
                    unsafe {
                        lock(&*s);
                        assert_eq!(i.fetch_add(1, SeqCst), 0, "alone inside");
                        if twice {
                            lock(&*s);
                        }
                        *s.guarded.get() += 1;
                        if n.is_multiple_of(64) {
                            busy(20_000);
                        }
                        if twice {
                            unlock(&*s);
                        }
                        i.fetch_sub(1, SeqCst);
                        unlock(&*s);
                    }
                }
            });
            // SAFETY: no thread is left.
            assert_eq!(unsafe { *section.guarded.get() }, threads as u64 * TIMES, "{what}");
            let ends = (section.owner.load(SeqCst), section.held.load(SeqCst), section.places.load(SeqCst));
            assert_eq!(ends, (FREE, 0, semaphore_spins << 7), "{what}: free, not held, nobody waiting");
            eprintln!("{what}: {} slow waits of {}", section.waits.load(SeqCst), threads as u64 * TIMES);
        }
    }
}

// The job queue.

/// The queue: where to push and where to pop, a number a slot, the jobs.
#[repr(C)]
struct Queue {
    push: AtomicU32,
    pop: AtomicU32,
    numbers: [AtomicU32; 2048],
    jobs: [AtomicU64; 2048],
}

impl Queue {
    /// Empty, at position `at`.
    fn new(at: u32) -> Self {
        let first = at & !2047;
        let number = |i: usize| {
            let i = i as u32;
            // The slot's next position: this round's, or the next one's where it has gone by.
            AtomicU32::new(first.wrapping_add(i).wrapping_add(if i < at & 2047 { 2048 } else { 0 }))
        };
        Self {
            push: AtomicU32::new(at),
            pop: AtomicU32::new(at),
            numbers: std::array::from_fn(number),
            jobs: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    /// `false`: full.
    fn push(&self, job: u64) -> bool {
        loop {
            let at = self.push.load(Acquire);
            let slot = (at & 2047) as usize;
            let ahead = self.numbers[slot].load(Acquire).wrapping_sub(at) as i32;
            if ahead < 0 {
                return false;
            }
            if ahead == 0 && self.push.compare_exchange(at, at.wrapping_add(1), SeqCst, Relaxed).is_ok() {
                self.jobs[slot].store(job, Relaxed);
                self.numbers[slot].store(at.wrapping_add(1), Release);
                return true;
            }
            std::hint::spin_loop();
        }
    }
}

type Pop = unsafe extern "system" fn(*const Queue) -> u64;

fn pop_code(file: &[u8], ours: bool) -> Pop {
    let copy = Copy::new(file);
    copy.place("jobs", ours);
    // SAFETY: the title's leaf, a function of one pointer that returns the job or 0.
    unsafe { std::mem::transmute::<usize, Pop>(copy.base + 0x4d9_da60) }
}

#[test]
fn the_job_queue_gives_every_job_once() {
    const JOBS: usize = 400_000;
    let Some(file) = file() else { return };
    assert_eq!((std::mem::offset_of!(Queue, jobs), size_of::<Queue>()), (0x2008, 0x6008));
    for ours in [false, true] {
        let pop = pop_code(&file, ours);
        // In order for one thread, over the wrap of the positions, and empty at both ends.
        for at in [0, 2047, u32::MAX - 100, i32::MAX as u32 - 100] {
            let queue = Queue::new(at);
            // SAFETY: the queue lives.
            let pop = || unsafe { pop(&queue) };
            assert_eq!(pop(), 0, "empty at {at:#x}");
            for round in 0..4 {
                assert!((1..=2048).all(|job| queue.push(round * 4096 + job)) && !queue.push(1), "full");
                assert!((1..=2048).all(|job| pop() == round * 4096 + job) && pop() == 0, "round {round} at {at:#x}");
            }
        }
        // Every job once, for many that push and pop at a time.
        for (pushers, poppers) in [(1, 1), (4, 4), (2, 12)] {
            let queue = Arc::new(Queue::new(u32::MAX - JOBS as u32 / 2));
            let seen: Arc<Vec<AtomicU8>> = Arc::new((0..JOBS).map(|_| AtomicU8::new(0)).collect());
            let (next, taken) = (AtomicUsize::new(0), AtomicUsize::new(0));
            let (q, s) = (queue.clone(), seen.clone());
            let what = format!("ours {ours}, {pushers} push, {poppers} pop");
            let took = on_threads(&what, pushers + poppers, move |id| {
                if id < pushers {
                    loop {
                        let job = next.fetch_add(1, Relaxed);
                        if job >= JOBS {
                            break;
                        }
                        while !q.push(job as u64 + 1) {
                            std::thread::yield_now();
                        }
                    }
                } else {
                    while taken.load(Relaxed) < JOBS {
                        // SAFETY: the queue lives as long as its threads.
                        match unsafe { pop(&*q) } {
                            0 => std::thread::yield_now(),
                            job => {
                                s[job as usize - 1].fetch_add(1, Relaxed);
                                taken.fetch_add(1, Relaxed);
                            }
                        }
                    }
                }
            });
            assert!(seen.iter().all(|s| s.load(Relaxed) == 1), "{what}: each job once");
            assert_eq!(queue.pop.load(SeqCst), queue.push.load(SeqCst), "{what}: empty");
            eprintln!("{what}: {JOBS} jobs in {took:?}");
        }
    }
}

// The streaming mark.

const BUCKETS: usize = 503;
const BUCKET: usize = 160;
const NONE: u32 = 0x0fff_ffff;

/// The table the mark walks: a bitmap a bucket, and the one bit for "no object".
struct Marks {
    buckets: Vec<u8>,
    words: Vec<Vec<AtomicU32>>,
}

impl Marks {
    fn new() -> Self {
        let mut buckets = vec![0u8; BUCKETS * BUCKET + 0x60];
        let words: Vec<Vec<AtomicU32>> = (0..BUCKETS)
            // One bucket's bitmap is long enough for the bit of "no object" too.
            .map(|b| (0..if b == 189 { 0x10_4950 / 4 } else { 0x4200 }).map(|_| AtomicU32::new(0)).collect())
            .collect();
        for (b, words) in words.iter().enumerate() {
            buckets[b * BUCKET + 0x58..][..8].copy_from_slice(&(words.as_ptr() as u64).to_le_bytes());
        }
        Self { buckets, words }
    }

    fn read(&self) -> Vec<Vec<u32>> {
        self.words.iter().map(|w| w.iter().map(|w| w.load(SeqCst)).collect()).collect()
    }

    /// What marks of `objects` leave, worked out here.
    fn expected(objects: &[u32]) -> Vec<Vec<u32>> {
        let expected = Self::new();
        for &object in objects {
            let object = object & NONE;
            let (bucket, word, bit) = match object {
                NONE => (189, 0x10_4948 / 4, 14),
                _ => (object % 503, object / 503 / 32, object / 503 % 32),
            };
            expected.words[bucket as usize][word as usize].fetch_or(1 << bit, Relaxed);
        }
        expected.read()
    }
}

type Mark = unsafe extern "system" fn(*const u8, u32);

fn mark_code(file: &[u8], ours: bool) -> Mark {
    let copy = Copy::new(file);
    copy.place("stream", ours);
    // SAFETY: the title's leaf, a function of the table and an object.
    unsafe { std::mem::transmute::<usize, Mark>(copy.base + 0x4d9_edf0) }
}

#[test]
fn a_streaming_mark_sets_the_same_bit() {
    let Some(file) = file() else { return };
    let mut objects: Vec<u32> = (0..60_000u32).map(|i| i.wrapping_mul(0x9e37_79b1)).collect();
    objects.extend([0, 1, 31 * 503, 32 * 503, 502, 503, NONE - 1, NONE, u32::MAX]);
    let expected = Marks::expected(&objects);
    for ours in [false, true] {
        let mark = mark_code(&file, ours);
        let marks = Arc::new(Marks::new());
        for _ in 0..2 {
            for &object in &objects {
                // SAFETY: the title's leaf; what it writes lies in the table's bitmaps.
                unsafe { mark(marks.buckets.as_ptr(), object) };
            }
        }
        assert!(marks.read() == expected, "ours {ours}: one thread");
        // Eight threads over the same words, a few set over and over.
        let marks = Arc::new(Marks::new());
        let (m, o) = (marks.clone(), objects.clone());
        on_threads("the mark", 8, move |id| {
            for n in 0..o.len() * 4 {
                let object = if n % 4 == 0 { o[(n / 4 + id * 1000) % o.len()] } else { o[n % 16] };
                // SAFETY: as above.
                unsafe { mark(m.buckets.as_ptr(), object) };
            }
        });
        assert!(marks.read() == expected, "ours {ours}: eight threads");
    }
}

/// The mark as a full barrier. One thread writes a value and marks an object
/// whose bit is mostly set already; the other clears the bit and then reads
/// the value. When both have stopped and the bit is clear, the value read
/// last must be the one written last: else a mark was lost.
///
/// Our code without its barrier runs as well, for comparison: what it loses
/// is said and not judged, since a run may have none.
#[test]
fn a_mark_over_a_set_bit_does_not_overtake_the_write_before_it() {
    const ROUNDS: u64 = 300_000;
    const BARRIER: [u8; 5] = [0x0f, 0xae, 0xf0, 0x66, 0x90];
    const BARRIER_AT: usize = 0x4d9_edf0 + 0x3b;
    let Some(file) = file() else { return };
    for what in ["title", "ours", "ours without the barrier"] {
        let mark = mark_code(&file, what != "title");
        if what.ends_with("without the barrier") {
            let at = (mark as usize - 0x4d9_edf0 + BARRIER_AT) as *mut [u8; 5];
            // SAFETY: a whole instruction of ours made a no-op of its length, in code nothing runs yet.
            unsafe {
                assert_eq!(at.read_unaligned(), BARRIER);
                at.write_unaligned([0x0f, 0x1f, 0x44, 0x00, 0x00]);
            }
        }
        let marks = Arc::new(Marks::new());
        // The value, the last round the marker has done, the last one the reader has checked; 128 bytes apart, a line
        // of the Mac's each.
        let lines: Arc<[Section; 5]> = Arc::new(std::array::from_fn(|_| Section::new(0, 0)));
        let lost = Arc::new(AtomicU64::new(0));
        let (m, l, lost_in) = (marks.clone(), lines.clone(), lost.clone());
        on_threads(what, 2, move |id| {
            let [value, done, checked] = [&l[0].owner, &l[2].owner, &l[4].owner];
            let word = &m.words[7][0];
            if id == 0 {
                for n in 1..=ROUNDS {
                    // SAFETY: the title's leaf; object 7 is bit 0 of the seventh bucket's first word.
                    unsafe { mark(m.buckets.as_ptr(), 7) };
                    value.store(n, Relaxed);
                    // SAFETY: as above.
                    unsafe { mark(m.buckets.as_ptr(), 7) };
                    done.store(n, Release);
                    while checked.load(Acquire) != n {
                        std::hint::spin_loop();
                    }
                }
            } else {
                let mut seen = 0;
                for n in 1..=ROUNDS {
                    let mut last = false;
                    loop {
                        if word.swap(0, SeqCst) != 0 {
                            seen = value.load(Relaxed);
                        }
                        if last {
                            break;
                        }
                        last = done.load(Acquire) == n;
                    }
                    if seen != n {
                        lost_in.fetch_add(1, Relaxed);
                    }
                    checked.store(n, Release);
                }
            }
        });
        let lost = lost.load(SeqCst);
        eprintln!("the mark, {what}: {lost} of {ROUNDS} lost");
        assert!(lost == 0 || what.ends_with("without the barrier"), "{what}: {lost} marks lost");
    }
}

// The claim loop.

/// What the loop called: this, the object, the global's value, the record's number.
type Called = (usize, usize, u32, u64);
static CALLED: Mutex<Vec<Called>> = Mutex::new(Vec::new());

extern "system" fn drawn(this: usize, object: usize, global: u32, number: u64) {
    CALLED.lock().unwrap().push((this, object, global, number));
}

#[test]
fn every_draw_record_is_claimed_once_with_its_own_arguments() {
    const RECORDS: usize = 1000;
    const LOOP: usize = 0x4ee_a9a0;
    const RECORDS_AT: usize = 0x77a_e168;
    const GLOBAL_AT: usize = 0x77a_e494;
    let Some(file) = file() else { return };
    // The records end where the committed memory does: the prefetch of what lies behind them must not fault.
    let bytes = (RECORDS * 32).next_multiple_of(PAGE);
    // SAFETY: a fresh reservation, all of it but the last page committed.
    let records = unsafe {
        let at = VirtualAlloc(std::ptr::null(), bytes + PAGE, MEM_RESERVE, PAGE_READWRITE);
        assert!(!at.is_null() && !VirtualAlloc(at, bytes, MEM_COMMIT, PAGE_READWRITE).is_null());
        at as usize + bytes - RECORDS * 32
    };
    // A function table with ours third, an owner that has it, an object a record that has the owner.
    let table: &'static [usize; 3] = Box::leak(Box::new([0, 0, drawn as *const () as usize]));
    let owner: &'static [usize; 1] = Box::leak(Box::new([table.as_ptr() as usize]));
    let objects: &'static [[usize; 6]] = Box::leak(vec![[0, 0, 0, 0, 0, owner.as_ptr() as usize]; RECORDS].into_boxed_slice());
    for (n, object) in objects.iter().enumerate() {
        // SAFETY: inside the committed pages.
        unsafe {
            let record = (records + n * 32) as *mut u64;
            record.write(object.as_ptr() as u64);
            record.add(1).write(1 << 32); // +12, bit 0: the record has its object
            record.add(2).write((n as u64) << 8 | 0xab);
        }
    }
    for ours in [false, true] {
        let copy = Copy::new(&file);
        copy.place("prefetch", ours);
        copy.page_in(RECORDS_AT, GLOBAL_AT + 4 - RECORDS_AT);
        // SAFETY: the two globals' page is paged in; then a function of one pointer.
        let claim = unsafe {
            ((copy.base + RECORDS_AT) as *mut usize).write_unaligned(records);
            ((copy.base + GLOBAL_AT) as *mut u32).write_unaligned(0x1234_5678);
            std::mem::transmute::<usize, unsafe extern "system" fn(*const [AtomicU32; 2])>(copy.base + LOOP)
        };
        for threads in [1, 6] {
            CALLED.lock().unwrap().clear();
            let next = [AtomicU32::new(0), AtomicU32::new(RECORDS as u32)];
            on_threads("the claim loop", threads, move |_| {
                // One counter for all of them: the closure's.
                // SAFETY: the counter outlives the call.
                unsafe { claim(&next) }
            });
            let mut called = std::mem::take(&mut *CALLED.lock().unwrap());
            called.sort_by_key(|c| c.3);
            let expected = |n: usize| (owner.as_ptr() as usize, objects[n].as_ptr() as usize, 0x1234_5678, n as u64);
            assert!(called.iter().copied().eq((0..RECORDS).map(expected)), "ours {ours}, {threads} threads: {} calls", called.len());
        }
    }
}

// What it costs: by hand, on a Mac that does nothing else.
// `cargo test -p victory-loader --release hot_code -- --ignored --nocapture --test-threads=1`

/// Our lock's factor made `eighths` in code that nothing runs yet: the
/// `imul`'s byte, and the `shr`'s where the factor is more than that holds.
fn set_spin(lock: SectionFn, eighths: u16) {
    let at = |rva: usize| (lock as usize - 0x4b40 + rva) as *mut u8;
    let less = (0..=3).find(|less| eighths >> less <= 127).expect("a factor under 128");
    // SAFETY: bytes of the rewritten lock, in pages of ours that stay writable.
    unsafe {
        assert_eq!((at(0x4b98).read(), at(0x4b9b).read()), (SPIN_EIGHTHS, 3));
        at(0x4b98).write((eighths >> less) as u8);
        at(0x4b9b).write(3 - less);
    }
}

/// The title's lock (`None`) or ours with a factor, and its unlock.
fn section_code_with(file: &[u8], eighths: Option<u16>) -> (SectionFn, SectionFn) {
    let code = section_code(file, eighths.is_some());
    if let Some(eighths) = eighths {
        set_spin(code.0, eighths);
    }
    code
}

fn named(eighths: Option<u16>) -> String {
    eighths.map_or("title".into(), |e| format!("ours x{:.2}", f64::from(e) / 8.0))
}

/// The factors to try beside the title's own code: ours as it stands, and
/// those `VICTORY_TEST_HOT_SPIN` lists, in eighths.
fn factors() -> Vec<Option<u16>> {
    let list = std::env::var("VICTORY_TEST_HOT_SPIN").unwrap_or_default();
    let mut factors = vec![None, Some(SPIN_EIGHTHS.into())];
    factors.extend(list.split(',').filter(|e| !e.is_empty()).map(|e| Some(e.trim().parse().expect("eighths, 1 to 1023"))));
    factors
}

/// The lock: alone, and with eight threads that hold it for a while and stay
/// away for longer, the title's and ours in turn.
#[test]
#[ignore = "a measurement"]
fn price_of_the_lock() {
    let Some(file) = file() else { return };
    let code: Vec<_> = factors().into_iter().map(|f| (named(f), section_code_with(&file, f))).collect();
    for round in 0..3 {
        for (ours, (lock, unlock)) in code.clone() {
            let section = Section::new(1000, 0);
            let began = Instant::now();
            for _ in 0..2_000_000 {
                // SAFETY: the title's functions on a section that lives.
                unsafe {
                    lock(&section);
                    unlock(&section);
                }
            }
            println!("lock, alone, round {round}, {ours}: {:.1} ns", began.elapsed().as_nanos() as f64 / 2e6);
        }
        // Held for so many nanoseconds, by all of them together for so many hundredths of the time: from 100 on the
        // threads queue whatever the lock does.
        for (hold, share) in [1_000u64, 5_000, 20_000].into_iter().flat_map(|h| [(h, 10), (h, 25), (h, 50), (h, 150)]) {
            for (ours, (lock, unlock)) in code.clone() {
                const THREADS: usize = 8;
                let away = hold * (THREADS as u64 * 100 / share - 1);
                let times = (250_000_000 / (hold + away)).clamp(300, 20_000);
                let section = Arc::new(Section::new(1000, 0));
                let waited = Arc::new(AtomicU64::new(0));
                let (s, w) = (section.clone(), waited.clone());
                let took = on_threads("the price", THREADS, move |id| {
                    let mut random = 0x9e37_79b9_7f4a_7c15u64.wrapping_mul(id as u64 + 1);
                    for _ in 0..times {
                        let began = Instant::now();
                        // SAFETY: as above.
                        unsafe { lock(&*s) };
                        w.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
                        busy(hold);
                        // SAFETY: as above.
                        unsafe { unlock(&*s) };
                        // Away for a half to one and a half times the mean.
                        random ^= random << 13;
                        random ^= random >> 7;
                        random ^= random << 17;
                        busy(away / 2 + random % away);
                    }
                });
                let all = THREADS as u64 * times;
                println!(
                    "lock, 8 threads, held {hold} ns, {share} % of the time, round {round}, {ours}: {:.0} ms, {:.2} us to get it, {:.2} % slow waits",
                    took.as_secs_f64() * 1e3,
                    waited.load(Relaxed) as f64 / all as f64 / 1e3,
                    section.waits.load(Relaxed) as f64 * 100.0 / all as f64
                );
            }
        }
    }
}

/// The streaming mark on bits that are clear (ours: a barrier and a locked
/// `or` for the title's locked `or`) and then, the same objects again, on
/// bits that are set (the barrier alone). With eight threads each has a bit
/// of its own in the same words.
#[test]
#[ignore = "a measurement"]
fn price_of_the_mark() {
    const ROUNDS: usize = 9;
    const OBJECTS: usize = 30 * 16_000;
    let Some(file) = file() else { return };
    // Ours with other barriers of five bytes in the place of its own, and with none (which loses marks).
    let with = |barrier: [u8; 5]| {
        let mark = mark_code(&file, true);
        // SAFETY: a whole instruction of ours, in code nothing runs yet; EDX is free there, and the 32 bytes above the
        // return address are the callee's to use.
        unsafe { ((mark as usize + 0x3b) as *mut [u8; 5]).write_unaligned(barrier) };
        mark
    };
    let code = [
        ("title", mark_code(&file, false)),
        ("ours", mark_code(&file, true)),
        ("ours, lock or [rsp], 0", with([0xf0, 0x83, 0x0c, 0x24, 0x00])),
        ("ours, xchg [rsp + 8], edx", with([0x87, 0x54, 0x24, 0x08, 0x90])),
        ("ours, no barrier", with([0x0f, 0x1f, 0x44, 0x00, 0x00])),
    ];
    const CODES: usize = 5;
    for threads in [1usize, 8] {
        // By code, clear and set: nanoseconds a mark, a value a round.
        let mut times: [[Vec<f64>; 2]; CODES] = Default::default();
        for round in 0..CODES * ROUNDS {
            let (which, mark) = (round % CODES, code[round % CODES].1);
            let marks = Arc::new(Marks::new());
            let together = Arc::new(std::sync::Barrier::new(threads));
            let spent = Arc::new([AtomicU64::new(0), AtomicU64::new(0)]);
            let (m, t, s) = (marks.clone(), together.clone(), spent.clone());
            on_threads("the mark's price", threads, move |id| {
                let objects: Vec<u32> = (0..30u32).flat_map(|b| (0..16_000u32).map(move |w| b + 503 * (32 * w + id as u32))).collect();
                assert_eq!(objects.len(), OBJECTS);
                for spent in s.iter() {
                    t.wait();
                    let began = Instant::now();
                    for &object in &objects {
                        // SAFETY: the title's leaf; what it writes lies in the table's bitmaps.
                        unsafe { mark(m.buckets.as_ptr(), object) };
                    }
                    spent.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
                }
            });
            // Each word has a bit of every thread: the first pass found all of them clear, the second all set.
            assert!(marks.words[..30].iter().all(|w| w[..16_000].iter().all(|w| w.load(SeqCst) == (1 << threads) - 1)));
            for (times, spent) in times[which].iter_mut().zip(spent.iter()) {
                times.push(spent.load(Relaxed) as f64 / (threads * OBJECTS) as f64);
            }
        }
        for (bit, name) in ["clear", "set"].into_iter().enumerate() {
            for (which, (code, _)) in code.iter().enumerate() {
                let times = &mut times[which][bit];
                times.sort_by(f64::total_cmp);
                println!("mark, bit {name}, {threads} threads, {code}: {:.2} ns ({:.2} to {:.2})", times[ROUNDS / 2], times[0], times[ROUNDS - 1]);
            }
        }
    }
}

/// How long the spin phase lasts on a lock that never comes free, for one
/// thread and for more on the same lock: the time after which the title goes
/// to sleep. Says which factor ([`SPIN_EIGHTHS`]) makes ours last as long as
/// the title's, by the middle one of the rounds.
#[test]
#[ignore = "a measurement"]
fn price_of_the_spin() {
    static ARRIVED: AtomicU64 = AtomicU64::new(0);
    // The slow wait of this one says "taken" at once: the call is over when the spin is.
    extern "system" fn slow(_: usize, _: u32, _: u64) -> u8 {
        ARRIVED.fetch_add(1, Relaxed);
        1
    }
    const ROUNDS: usize = 5;
    let Some(file) = file() else { return };
    for threads in [1usize, 2, 4, 8] {
        let mut middle = Vec::new();
        for factor in factors() {
            let mut times = Vec::new();
            for _ in 0..ROUNDS {
                let (lock, _) = section_code_with(&file, factor);
                let section = Arc::new(Section::new(1000, 0));
                section.owner.store(9 << 32 | 1, SeqCst);
                // SAFETY: the code of `section_code`, which nothing runs yet: the call of its slow wait.
                unsafe {
                    let at = lock as usize - 0x4b40 + 0x4bd1;
                    let old = (at as *const [u8; 5]).read_unaligned();
                    call_site(at, &old, slow as *const () as usize).unwrap();
                }
                ARRIVED.store(0, Relaxed);
                let spent = Arc::new(AtomicU64::new(0));
                let (s, t) = (section.clone(), spent.clone());
                on_threads("the spin", threads, move |_| {
                    let began = Instant::now();
                    for _ in 0..200 {
                        // SAFETY: as above.
                        unsafe { lock(&*s) };
                    }
                    t.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
                });
                assert_eq!(ARRIVED.load(Relaxed), threads as u64 * 200);
                times.push(spent.load(Relaxed) as f64 / threads as f64 / 200.0 / 1e3);
            }
            times.sort_by(f64::total_cmp);
            println!("spin, {threads} threads, {}: {:.2} us ({:.2} to {:.2}) for a count of 1000", named(factor), times[ROUNDS / 2], times[0], times[ROUNDS - 1]);
            middle.push(times[ROUNDS / 2]);
        }
        // The first two of `factors`: the title's, and ours as it stands.
        let eighths = f64::from(SPIN_EIGHTHS) * middle[0] / middle[1];
        println!("spin, {threads} threads: as long as the title's at {eighths:.1} eighths");
    }
}
