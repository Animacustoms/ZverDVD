//! mac: five faults of the title's own (build 1.0.2.1), each mended behind a switch of its own, all off by default:
//!
//! - `VICTORY_EARLY_CONSTANTS=1`: the function at +0x4E310F0 fills the constants of a draw; with a table and no buffer it
//!   takes the room from the second of the title's rings of memory. A loading screen can ask before the title has made its
//!   rings, and the taking ends in the title's own breakpoint at +0x31F50. Such an upload is left out until the ring is
//!   there. (Our log of 20 December 2026 has that end, called from +0x4D5A4E, with the ring's word read as 0.) None of the
//!   function's five callers looks at what it returns.
//! - `VICTORY_PATH_SECOND_LINK=1`: the function at +0x51B68D0 gives the node at the other end of one of a path node's two
//!   links. For one of the two it checks the region's number and the node's, for the other it checks neither and reads
//!   beside the table of regions. Three bytes send the second way into the first one's checks: where both numbers are good
//!   it gives the same.
//! - `VICTORY_NULL_ENTITY=1`: the walk over entities around +0x50E7329 asks for an entity's bounds; for one that is not
//!   there the title reads at address 0x70. It gets bounds that hold nothing, and the title's own test passes over it.
//! - `VICTORY_RAIN_RANGE=1`: the rain's prepare (+0x200E050) copies the view for the frame being drawn, but not the two
//!   heights that go with it (+0xF50 of the rain's object); the drawing reads them later (+0x359DEFD, +0x359DF10), when the
//!   next frame may have changed them, and the fog on the ground jumps. The two are copied with the view, and both reads
//!   get the same copy. Where the object asked for is not the one that was prepared, the title's own value is read.
//! - `VICTORY_LOAD_POOL_LOCK=1`: eight threads share the load at +0x5247960, whose table is not made for that. They go
//!   through it one after the other. That can make loading slower: the line says how long they waited.
//!
//! All the code a guard relies on is compared by its hash before anything is written; on another build nothing is. Each
//! has a start-up line, and [`watch`] one every 5 s when it has done something; the path's guard is three bytes in the
//! title's code and counts nothing.
//!
//! After Florida v0.10.2 (`apps/fds-run/src/title_guards.rs`, GPL-3.0-or-later), which has the first, the third, the fourth
//! and the fifth from WinMac and others, changed: a switch for each, the counts, the third without a call into our code,
//! the fourth's check of the object and one copy for both reads. Only offsets, hashes and a few bytes of the build are
//! stored here (docs/asset-policy.md).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// The switches, in the order of the guards.
pub const SWITCHES: [&str; 5] =
    ["VICTORY_EARLY_CONSTANTS", "VICTORY_PATH_SECOND_LINK", "VICTORY_NULL_ENTITY", "VICTORY_RAIN_RANGE", "VICTORY_LOAD_POOL_LOCK"];

/// Code of the title's: where, how long, and its [`fnv1a`] hash.
struct Code(usize, usize, u64);

/// What each guard relies on, in the same order.
const KNOWN: [&[Code]; 5] = [
    &[
        Code(0x4E3_10F0, 0x10, 0x891E_24CF_F233_7BA4),
        // No buffer; the room taken; from the second ring; what taking it reads.
        Code(0x4E3_11A3, 0x09, 0x700A_0817_071F_9A78),
        Code(0x4E3_11E6, 0x18, 0x7A2A_781E_D688_329F),
        Code(0x4E3_19C0, 0x21, 0x1A2C_DC24_3454_1638),
        Code(0x3_1E30, 0xC4, 0x7CEC_711B_E0CC_1A88),
    ],
    &[Code(0x51B_68D0, 0x10B, 0x596B_A4B9_E391_003E)],
    &[Code(0x50E_7314, 0xDC, 0x9252_78C9_25A7_7820), Code(0x50E_7610, 5, 0x8670_1411_C015_E3FC)],
    &[
        Code(0x200_E050, 0xA4, 0xD4F3_C944_F627_607E),
        Code(0x359_DED0, 0x4D, 0x7182_E456_AC78_3DDE),
        Code(0x11A_9430, 8, 0x45EF_2B49_3A8E_608E),
    ],
    &[Code(0x524_7960, 0x120, 0x3ADA_1BF3_EE29_5623)],
];

/// `push r14; push rsi; push rdi; push rbp; push rbx; sub rsp, 70h`.
const EARLY: usize = 0x4E3_10F0;
const EARLY_ENTRY: [u8; 10] = [0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x70];
/// The second ring: where its memory is, and its word; both 0 until it is made.
const RING: [usize; 2] = [0x77A_E318, 0x77A_E348];

/// The second way: `movzx eax, dx`, and in its place `jmp short` to the first way's checks (+0x51B6966), `nop`.
const PATH: usize = 0x51B_69B6;
const PATH_WAS: [u8; 3] = [0x0F, 0xB7, 0xC2];
const PATH_NOW: [u8; 3] = [0xEB, 0xAE, 0x90];

/// `call +0x50E7610`, which is `lea rax, [rcx+70h]; ret`.
const BOUNDS: usize = 0x50E_7329;
const BOUNDS_WAS: [u8; 5] = [0xE8, 0xE2, 0x02, 0x00, 0x00];

/// `push rsi; push rdi; sub rsp, 38h`.
const RAIN: usize = 0x200_E050;
const RAIN_ENTRY: [u8; 6] = [0x56, 0x57, 0x48, 0x83, 0xEC, 0x38];
/// The two calls of the function that gives the rain's object, and it.
const RAIN_READS: [(usize, [u8; 5]); 2] =
    [(0x359_DEFD, [0xE8, 0x2E, 0xB5, 0xC0, 0xFD]), (0x359_DF10, [0xE8, 0x1B, 0xB5, 0xC0, 0xFD])];
const RAIN_OBJECT: usize = 0x11A_9430;
/// In the rain's object, the two heights.
const RANGE_AT: usize = 0xF50;

/// The shared load; its first instructions, which are pushes and the frame's subtraction.
const LOAD: usize = 0x524_7960;
const LOAD_ENTRY: crate::title_code::Code = crate::title_code::Code { at: LOAD, len: 16, hash: "472e86cc2138780c" };
/// The pointer that its next instruction reads (at +0x5247970, in the hashed code).
const LOAD_BITS_AT: usize = LOAD + 0x17 + 0x256_5361;

/// The FNV-1a hash of `bytes`.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The guards that are in the title's code.
static ON: [AtomicBool; 5] = [const { AtomicBool::new(false) }; 5];

/// Uploads left out as the ring was not made.
static EARLY_LEFT: AtomicU64 = AtomicU64::new(0);
static EARLY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static RING_AT: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static RING_MADE: AtomicBool = AtomicBool::new(false);

/// In place of the title's upload of a draw's constants.
///
/// # Safety
/// The title's call of it, or a test's with [`EARLY_ORIGINAL`] and [`RING_AT`] set.
unsafe extern "system" fn early_constants(context: usize, table: usize, buffer: usize) -> usize {
    if table != 0 && buffer == 0 && !RING_MADE.load(Acquire) {
        // SAFETY: two words of the title's data, there for as long as it is mapped.
        let made = RING_AT.iter().all(|at| unsafe { (*(at.load(Relaxed) as *const AtomicU64)).load(Acquire) } != 0);
        if !made {
            EARLY_LEFT.fetch_add(1, Relaxed);
            return 0;
        }
        RING_MADE.store(true, Release);
    }
    // SAFETY: the title's function as it was, stored before the first call can come here.
    unsafe {
        let original: unsafe extern "system" fn(usize, usize, usize) -> usize = std::mem::transmute(EARLY_ORIGINAL.load(Acquire));
        original(context, table, buffer)
    }
}

/// The bounds of an entity that is not there: they begin after they end, so nothing is in them; and how often they were
/// asked for, which [`null_bounds`] counts.
#[repr(C, align(16))]
struct NoBounds {
    from: [f32; 4],
    to: [f32; 4],
    met: AtomicU32,
}

const _: () = assert!(std::mem::offset_of!(NoBounds, to) == 0x10 && std::mem::offset_of!(NoBounds, met) == 0x20);

static NO_BOUNDS: NoBounds = NoBounds { from: [1.0; 4], to: [-1.0; 4], met: AtomicU32::new(0) };

/// The title's `lea rax, [rcx+70h]; ret`, and for a null in `rcx` the address `none` of a [`NoBounds`], with its count one
/// more. Like the title's it changes `rax` alone (and the flags).
fn null_bounds(none: usize) -> Vec<u8> {
    let mut code = vec![
        0x48, 0x85, 0xC9, // test rcx, rcx
        0x74, 0x05, // je +5
        0x48, 0x8D, 0x41, 0x70, // lea rax, [rcx+70h]
        0xC3, // ret
        0x48, 0xB8, // mov rax, none
    ];
    code.extend((none as u64).to_le_bytes());
    code.extend([0xF0, 0xFF, 0x40, 0x20, 0xC3]); // lock inc dword [rax+20h]; ret
    code
}

static RAIN_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static RAIN_OBJECT_OF: AtomicUsize = AtomicUsize::new(0);
/// The two heights as the last prepare left them (bits), and of which object.
static RANGE: AtomicU64 = AtomicU64::new(0);
static RANGE_OF: AtomicUsize = AtomicUsize::new(0);
/// The heights read, those that had changed since the prepare, and those read from an object that was not prepared.
static RAIN_READ: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

thread_local! {
    /// What the first of the two reads took, for both.
    static HELD: Cell<Option<u64>> = const { Cell::new(None) };
    static HELD_RANGE: Cell<u64> = const { Cell::new(0) };
}

/// In place of the rain's prepare: as it was, and the heights copied after it.
///
/// # Safety
/// The title's call of it, or a test's with [`RAIN_ORIGINAL`] set.
unsafe extern "system" fn rain_prepare(object: usize) -> usize {
    // SAFETY: the title's function as it was, with its own argument; the heights lie in the object it is called for.
    unsafe {
        let original: unsafe extern "system" fn(usize) -> usize = std::mem::transmute(RAIN_ORIGINAL.load(Acquire));
        let result = original(object);
        RANGE.store(((object + RANGE_AT) as *const u64).read_unaligned(), Relaxed);
        RANGE_OF.store(object, Release);
        result
    }
}

/// The rain's object, as the title's function gives it.
///
/// # Safety
/// [`RAIN_OBJECT_OF`] is set.
unsafe fn rain_object() -> usize {
    // SAFETY: the title's function, which takes nothing.
    unsafe {
        let object: unsafe extern "system" fn() -> usize = std::mem::transmute(RAIN_OBJECT_OF.load(Relaxed));
        object()
    }
}

/// An address whose [`RANGE_AT`] is what this thread holds.
fn held_range(bits: u64) -> usize {
    HELD_RANGE.with(|held| {
        held.set(bits);
        (held.as_ptr() as usize).wrapping_sub(RANGE_AT)
    })
}

/// In place of the first of the two calls for the rain's object: the title reads the first height of what it gets.
///
/// # Safety
/// The title's call, or a test's with [`RAIN_OBJECT_OF`] set.
unsafe extern "system" fn rain_first() -> usize {
    // SAFETY: the caller's promise.
    let object = unsafe { rain_object() };
    RAIN_READ[0].fetch_add(1, Relaxed);
    if object == 0 || RANGE_OF.load(Acquire) != object {
        RAIN_READ[2].fetch_add(1, Relaxed);
        HELD.set(None);
        return object;
    }
    let copy = RANGE.load(Relaxed);
    // SAFETY: the object's heights, which the title reads here.
    if unsafe { ((object + RANGE_AT) as *const u64).read_unaligned() } != copy {
        RAIN_READ[1].fetch_add(1, Relaxed);
    }
    HELD.set(Some(copy));
    held_range(copy)
}

/// In place of the second, for the second height.
///
/// # Safety
/// As [`rain_first`].
unsafe extern "system" fn rain_second() -> usize {
    match HELD.take() {
        Some(copy) => held_range(copy),
        // SAFETY: the caller's promise.
        None => unsafe { rain_object() },
    }
}

static LOAD_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOAD_LOCK: Mutex<()> = Mutex::new(());
/// Where the title's pointer to its bits of what is to be loaded is; 0: not known (tests).
static LOAD_BITS: AtomicUsize = AtomicUsize::new(0);

/// Whether the bit of number `index` is set.
///
/// # Safety
/// `bits` is a pointer to bits that reach as far as `index`.
unsafe fn asked_for(bits: *const *const u32, index: u32) -> bool {
    // SAFETY: the caller's promise.
    unsafe { bits.read_volatile().add(index as usize / 32).read_volatile() >> (index % 32) & 1 != 0 }
}

/// Calls with something to load, those that waited, for how long, and the longest wait, in ns.
static LOADS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

thread_local! {
    static LOADING: Cell<bool> = const { Cell::new(false) };
}

/// In place of the title's shared load: one thread at a time. Its caller gets what the function answered, though the
/// one that is known does not read it. Where there is nothing to load the function does not run, and the answer is 0.
///
/// # Safety
/// The title's call of it, or a test's with [`LOAD_ORIGINAL`] set.
unsafe extern "system" fn load_alone(index: u32) -> usize {
    // SAFETY: the title's function as it was.
    let original: unsafe extern "system" fn(u32) -> usize = unsafe { std::mem::transmute(LOAD_ORIGINAL.load(Acquire)) };
    if LOADING.get() {
        // SAFETY: the title's own argument; this thread has the lock.
        return unsafe { original(index) };
    }
    // The threads ask for every number in turn, and for most there is nothing to load: the function looks at a bit of the
    // number's and goes back. The same is done here, so that such a call waits for nobody.
    let bits = LOAD_BITS.load(Relaxed);
    // SAFETY: the title's pointer to its bits, read as the function reads it at once.
    if bits != 0 && unsafe { !asked_for(bits as *const *const u32, index) } {
        return 0;
    }
    LOADS[0].fetch_add(1, Relaxed);
    let _alone = match LOAD_LOCK.try_lock() {
        Ok(held) => held,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            let from = Instant::now();
            let held = LOAD_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
            let ns = from.elapsed().as_nanos() as u64;
            LOADS[1].fetch_add(1, Relaxed);
            LOADS[2].fetch_add(ns, Relaxed);
            LOADS[3].fetch_max(ns, Relaxed);
            held
        }
    };
    LOADING.set(true);
    // SAFETY: the title's own argument.
    let answer = unsafe { original(index) };
    LOADING.set(false);
    answer
}

/// Whether the mapped image of `size` bytes at `base` holds what guard `n` relies on; else the first that differs.
///
/// # Safety
/// `base` is mapped for `size` bytes.
#[cfg(windows)]
unsafe fn known(n: usize, base: usize, size: usize) -> Result<(), usize> {
    KNOWN[n].iter().try_for_each(|&Code(at, len, hash)| {
        // SAFETY: inside the image, checked first.
        let same = at + len <= size && fnv1a(unsafe { std::slice::from_raw_parts((base + at) as *const u8, len) }) == hash;
        if same { Ok(()) } else { Err(at) }
    })
}

/// Puts guard `n` into the title's code: what the start-up line says of it.
///
/// # Safety
/// `base` is the mapped title image, whose code [`known`] knows for `n`; no title thread runs yet.
#[cfg(windows)]
unsafe fn place(n: usize, base: usize) -> Result<&'static str, crate::detour::DetourError> {
    use crate::detour::{DetourError, call_site, call_stub, detour, patch};
    // SAFETY: the caller's promises; every site was compared with all around it, and the bytes a detour moves are whole
    // instructions without an address relative to them.
    unsafe {
        match n {
            0 => {
                for (at, rva) in RING_AT.iter().zip(RING) {
                    at.store(base + rva, Relaxed);
                }
                detour(base + EARLY, &EARLY_ENTRY, &[], early_constants as *const () as usize, &EARLY_ORIGINAL)?;
                Ok("on: constants asked for before the title has made its ring of memory are left out")
            }
            1 => {
                patch(base + PATH, &PATH_WAS, &PATH_NOW)?;
                Ok("on: a path node's second link is checked as its first is")
            }
            2 => {
                call_stub(base + BOUNDS, &BOUNDS_WAS, &null_bounds(&raw const NO_BOUNDS as usize))?;
                Ok("on: an entity that is not there has empty bounds")
            }
            3 => {
                RAIN_OBJECT_OF.store(base + RAIN_OBJECT, Relaxed);
                detour(base + RAIN, &RAIN_ENTRY, &[], rain_prepare as *const () as usize, &RAIN_ORIGINAL)?;
                // (Either call alone, should the other be refused, is right too: it finds nothing held.)
                let [(first, was_first), (second, was_second)] = RAIN_READS;
                call_site(base + second, &was_second, rain_second as *const () as usize)?;
                call_site(base + first, &was_first, rain_first as *const () as usize)?;
                Ok("on: the rain's heights are those of the frame being drawn")
            }
            _ => {
                LOAD_BITS.store(base + LOAD_BITS_AT, Relaxed);
                let entry = LOAD_ENTRY.bytes_in(base).ok_or(DetourError::OtherCode(base + LOAD))?;
                detour(base + LOAD, &entry, &[], load_alone as *const () as usize, &LOAD_ORIGINAL)?;
                Ok("on: the title's eight loading threads go through their shared table one at a time")
            }
        }
    }
}

/// Puts each guard whose switch `value` gives as `1` into the image of `size` bytes at `base`: a start-up line for each.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: impl Fn(&str) -> Option<String>, base: usize, size: usize) -> Vec<String> {
    let asked = |n: &usize| value(SWITCHES[*n]).is_some_and(|v| v.trim() == "1");
    (0..SWITCHES.len())
        .filter(asked)
        .map(|n| {
            let name = SWITCHES[n];
            // SAFETY: the caller's promises.
            match unsafe { known(n, base, size) } {
                Err(at) => format!("{name}=1 not applied: title+{at:#x} is not the code expected (another build?)"),
                // SAFETY: as above, and the code is the one known.
                Ok(()) => match unsafe { place(n, base) } {
                    Ok(said) => {
                        ON[n].store(true, Relaxed);
                        format!("{name}=1 {said}")
                    }
                    Err(why) => format!("{name}=1 not applied: {why}"),
                },
            }
        })
        .collect()
}

/// Starts a thread that says every 5 s what the guards did, if one that counts is on.
pub fn watch() {
    if ![0, 2, 3, 4].iter().any(|&n: &usize| ON[n].load(Relaxed)) {
        return;
    }
    let _ = std::thread::Builder::new().name("victory title guards".into()).spawn(|| {
        let mut met = 0;
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let now = NO_BOUNDS.met.load(Relaxed);
            let nulls = now.wrapping_sub(std::mem::replace(&mut met, now));
            let rain = RAIN_READ.each_ref().map(|n| n.swap(0, Relaxed));
            let loads = LOADS.each_ref().map(|n| n.swap(0, Relaxed));
            for line in lines(EARLY_LEFT.swap(0, Relaxed), nulls, rain, loads) {
                tracing::info!("{line}");
            }
        }
    });
}

/// The lines for what was counted since the last ones; none for a guard that did nothing.
fn lines(early: u64, nulls: u32, [read, changed, other]: [u64; 3], [loads, waited, ns, longest]: [u64; 4]) -> Vec<String> {
    let mut lines = Vec::new();
    if early != 0 {
        lines.push(format!("{}=1: {early} uploads of constants left out since the last line: the title's ring was not made yet", SWITCHES[0]));
    }
    if nulls != 0 {
        lines.push(format!("{}=1: {nulls} times since the last line the title asked for the bounds of an entity that is not there", SWITCHES[2]));
    }
    if read != 0 {
        lines.push(format!(
            "{}=1: the rain's heights read {read} times since the last line, {changed} of them had changed since the frame was prepared (the fog \
             would have jumped), {other} of an object that was not prepared and left as they are",
            SWITCHES[3]
        ));
    }
    if loads != 0 {
        lines.push(format!(
            "{}=1: {loads} shared loads since the last line, {waited} waited for another thread, {:.1} ms in all, the longest {:.2} ms",
            SWITCHES[4],
            ns as f64 / 1e6,
            longest as f64 / 1e6
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_only_for_what_was_done() {
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
        assert!(lines(0, 0, [0; 3], [0; 4]).is_empty());
        let said = lines(3, 2, [40, 5, 1], [100, 10, 2_500_000, 1_000_000]);
        assert_eq!(said.len(), 4);
        assert!(said[0].starts_with("VICTORY_EARLY_CONSTANTS=1: 3 uploads"), "{said:?}");
        assert!(said[1].starts_with("VICTORY_NULL_ENTITY=1: 2 times"), "{said:?}");
        assert!(said[2].contains("read 40 times since the last line, 5 of them had changed") && said[2].contains(" 1 of an object"), "{said:?}");
        assert!(said[3].contains("100 shared loads since the last line, 10 waited for another thread, 2.5 ms in all, the longest 1.00 ms"), "{said:?}");
    }

    /// The jump of the path's guard leads to the first way's checks.
    #[test]
    fn the_second_link_goes_to_the_checks() {
        let next = PATH as i64 + 2;
        assert_eq!((PATH_NOW[0], PATH_NOW[2]), (0xEB, 0x90));
        assert_eq!(next + i64::from(PATH_NOW[1] as i8), 0x51B_6966);
        let call = |(at, was): (usize, [u8; 5])| (at as i64 + 5 + i64::from(i32::from_le_bytes(was[1..].try_into().unwrap()))) as usize;
        assert_eq!(RAIN_READS.map(call), [RAIN_OBJECT; 2]);
        assert_eq!(call((BOUNDS, BOUNDS_WAS)), 0x50E_7610);
    }

    /// Uploads are left out until both words of the ring are there, and only those that would take from it.
    #[test]
    fn constants_wait_for_the_ring() {
        static WORDS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
        static CALLED: AtomicU64 = AtomicU64::new(0);
        unsafe extern "system" fn title(context: usize, table: usize, buffer: usize) -> usize {
            CALLED.fetch_add(1, Relaxed);
            context + table + buffer
        }
        EARLY_ORIGINAL.store(title as *const () as usize, Release);
        for (at, word) in RING_AT.iter().zip(&WORDS) {
            at.store(word.as_ptr() as usize, Relaxed);
        }
        // SAFETY: the function in the title's place, and the ring's words, are ours.
        let upload = |table, buffer| (unsafe { early_constants(100, table, buffer) }, CALLED.swap(0, Relaxed));
        assert_eq!(upload(10, 0), (0, 0), "no ring");
        assert_eq!(upload(10, 1), (111, 1), "a buffer of its own needs none");
        assert_eq!(upload(0, 0), (100, 1), "no table needs none");
        WORDS[0].store(5, Relaxed);
        assert_eq!(upload(10, 0), (0, 0), "half a ring");
        WORDS[1].store(5, Relaxed);
        assert_eq!(upload(10, 0), (110, 1));
        // (The title's word can be 0 again for a moment later: the ring is there.)
        WORDS[1].store(0, Relaxed);
        assert_eq!(upload(10, 0), (110, 1));
        assert_eq!(EARLY_LEFT.load(Relaxed), 2);
    }

    /// Both reads get the pair of the last prepare, whatever the object holds by then; another object is read as it is.
    #[test]
    fn the_rain_keeps_the_heights_of_its_frame() {
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "system" fn title(object: usize) -> usize {
            object ^ 1
        }
        unsafe extern "system" fn object() -> usize {
            ASKED.load(Relaxed)
        }
        RAIN_ORIGINAL.store(title as *const () as usize, Release);
        RAIN_OBJECT_OF.store(object as *const () as usize, Relaxed);
        let make = || vec![0f32; RANGE_AT / 4 + 2];
        let (mut rain, mut other) = (make(), make());
        let at = RANGE_AT / 4;
        (rain[at], rain[at + 1]) = (7.0, -3.0);
        (other[at], other[at + 1]) = (70.0, -30.0);
        let of = |v: &mut Vec<f32>| v.as_mut_ptr() as usize;
        let put = |rain: usize, k: usize, v: f32| {
            // SAFETY: a height of the object above.
            unsafe { ((rain + RANGE_AT) as *mut f32).add(k).write_volatile(v) }
        };
        // As the title reads: the first height of what the first call gives, the second of what the second gives.
        // SAFETY: the functions above, and objects long enough.
        let first = || unsafe { *((rain_first().wrapping_add(RANGE_AT)) as *const f32) };
        // SAFETY: as above.
        let second = || unsafe { *((rain_second().wrapping_add(RANGE_AT + 4)) as *const f32) };
        let (rain, other) = (of(&mut rain), of(&mut other));

        ASKED.store(rain, Relaxed);
        assert_eq!((first(), second()), (7.0, -3.0), "nothing prepared: the object's own");
        // SAFETY: as above.
        assert_eq!(unsafe { rain_prepare(rain) }, rain ^ 1);
        assert_eq!((first(), second()), (7.0, -3.0));
        put(rain, 0, 9.0);
        put(rain, 1, -9.0);
        assert_eq!((first(), second()), (7.0, -3.0), "the next frame's heights were read");
        // A prepare between the two reads: both are of the first one's frame.
        let one = first();
        // SAFETY: as above.
        unsafe { rain_prepare(rain) };
        assert_eq!((one, second()), (7.0, -3.0));
        assert_eq!((first(), second()), (9.0, -9.0));
        ASKED.store(other, Relaxed);
        assert_eq!((first(), second()), (70.0, -30.0), "an object that was not prepared");
        assert_eq!(RAIN_READ.each_ref().map(|n| n.load(Relaxed)), [6, 2, 2]);
    }

    /// One thread at a time, and a load within a load goes on; each caller gets the function's answer. (The hook is called
    /// through the type it has in the title, so that an answer it does not give is found here and not only by the compiler.)
    #[test]
    fn loads_go_one_at_a_time() {
        static INSIDE: AtomicU32 = AtomicU32::new(0);
        static DONE: AtomicU32 = AtomicU32::new(0);
        const ANSWER: usize = 0xA5A5_0003_0000_0000;
        fn load(index: u32) -> usize {
            // SAFETY: the hook, with the signature of the title's function, over the one below.
            unsafe {
                let hook: unsafe extern "system" fn(u32) -> usize = std::mem::transmute(load_alone as *const ());
                hook(index)
            }
        }
        unsafe extern "system" fn title(index: u32) -> usize {
            if index >= 1000 {
                assert_eq!(INSIDE.load(Acquire), 1);
                DONE.fetch_add(1, Relaxed);
                return ANSWER + index as usize;
            }
            assert_eq!(INSIDE.fetch_add(1, Acquire), 0, "two at once");
            std::thread::yield_now();
            assert_eq!(load(1000 + index), ANSWER + 1000 + index as usize, "a load within a load");
            INSIDE.fetch_sub(1, Release);
            ANSWER + index as usize
        }
        LOAD_ORIGINAL.store(title as *const () as usize, Release);
        std::thread::scope(|s| {
            for t in 0..8 {
                s.spawn(move || (0..100).for_each(|k| assert_eq!(load(8 * k + t), ANSWER + (8 * k + t) as usize)));
            }
        });
        assert_eq!(DONE.load(Relaxed), 800);
        assert_eq!(LOADS[0].load(Relaxed), 800);

        // With the title's bits: a number whose bit is not set goes back at once, not counted.
        assert_eq!(LOAD_BITS_AT, 0x77A_CCD8);
        let words = [0u32, 1 << 5 | 1 << 31];
        let bits = words.as_ptr();
        LOAD_BITS.store(&raw const bits as usize, Relaxed);
        // (The bits are up to 63.)
        (0..64).for_each(|index| assert_eq!(load(index), if matches!(index, 37 | 63) { ANSWER + index as usize } else { 0 }));
        LOAD_BITS.store(0, Relaxed);
        assert_eq!((DONE.load(Relaxed), LOADS[0].load(Relaxed)), (802, 802));
    }

    /// Under Wine: the title's call and the function it calls, laid out as they are, with the stub in between.
    #[cfg(windows)]
    #[test]
    fn an_entity_that_is_not_there_has_empty_bounds() {
        static NONE: NoBounds = NoBounds { from: [1.0; 4], to: [-1.0; 4], met: AtomicU32::new(0) };
        // sub rsp, 28h; call the function; add rsp, 28h; ret; the function.
        let mut code = vec![0x48, 0x83, 0xEC, 0x28, 0xE8, 0x07, 0, 0, 0, 0x48, 0x83, 0xC4, 0x28, 0xC3, 0xCC, 0xCC];
        code.extend([0x48, 0x8D, 0x41, 0x70, 0xC3]);
        let at = crate::callhook::place(null_bounds as *const () as usize, &code).expect("a page");
        // SAFETY: the code just written.
        let run: unsafe extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(at) };
        // SAFETY: as above; our own code, which no thread runs while it is changed.
        unsafe {
            assert_eq!((run(0), run(0x1000)), (0x70, 0x1070));
            crate::detour::call_stub(at + 4, &[0xE8, 0x07, 0, 0, 0], &null_bounds(&raw const NONE as usize)).expect("placed");
            assert_eq!((run(0x1000), NONE.met.load(Relaxed)), (0x1070, 0));
            let none = &*(run(0) as *const NoBounds);
            assert!(std::ptr::eq(none, &NONE) && none.from.iter().zip(&none.to).all(|(from, to)| from > to));
        }
        assert_eq!(NONE.met.load(Relaxed), 1);
    }

    #[cfg(target_arch = "x86_64")]
    /// The user's copy of the image (`VICTORY_TEST_TITLE_IMAGE`; skipped without it): each guard's code is in it, and the
    /// title's own function for a path node's links gives the same with the second way checked, and nothing where the
    /// link leads to no region or no node.
    #[cfg(windows)]
    #[test]
    fn the_guards_know_the_title_and_a_bad_second_link_leads_nowhere() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty()) else {
            println!("SKIPPED the_guards_know_the_title_and_a_bad_second_link_leads_nowhere: VICTORY_TEST_TITLE_IMAGE names no image");
            return;
        };
        let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let u16_at = |at: usize| usize::from(u16::from_le_bytes(file[at..at + 2].try_into().unwrap()));
        let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = u32_at(0x3c);
        let (sections, table) = (u16_at(pe + 6), pe + 24 + u16_at(pe + 20));
        let code = |rva: usize, len: usize| {
            (0..sections)
                .map(|i| table + 40 * i)
                .find_map(|s| {
                    let (size, va, raw) = (u32_at(s + 16), u32_at(s + 12), u32_at(s + 20));
                    (va..va + size).contains(&rva).then(|| &file[raw + rva - va..][..len])
                })
                .expect("a section")
        };
        for (name, known) in SWITCHES.iter().zip(KNOWN) {
            for &Code(at, len, hash) in known {
                assert_eq!(fnv1a(code(at, len)), hash, "{name}: title+{at:#x}");
            }
        }
        assert!(code(EARLY, 10) == EARLY_ENTRY && code(PATH, 3) == PATH_WAS && code(BOUNDS, 5) == BOUNDS_WAS);
        assert!(code(RAIN, 6) == RAIN_ENTRY);
        LOAD_ENTRY.is_only(code(LOAD, 16));
        assert!(RAIN_READS.iter().all(|(at, was)| code(*at, 5) == was));
        crate::descriptor_sites::known_in(code);
        crate::detail::known_in(code);
        crate::map_budget::known_in(code);
        crate::map_evict::known_in(code);
        crate::pool_watch::known_in(code);
        crate::range_allocator::known_in(code);
        crate::rush::known_in(code);
        crate::resolution::known_in(code);
        crate::record_pool::known_in(code);
        crate::instance_list::known_in(code);
        crate::silent_lock::known_in(code);
        crate::shadow_drawing::known_in(code);
        crate::more_guards::known_in(code);

        // The function (it calls nothing and holds no address), as it is and with the guard.
        const FUNCTION: usize = 0x51B_68D0;
        const LEN: usize = 0x110;
        type Other = unsafe extern "system" fn(*const u64, u32, u32) -> usize;
        let [was, now] = [false, true].map(|guard| {
            // SAFETY: fresh memory, written inside it.
            unsafe {
                let at = VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE).cast::<u8>();
                assert!(!at.is_null());
                at.copy_from_nonoverlapping(code(FUNCTION, LEN).as_ptr(), LEN);
                if guard {
                    at.add(PATH - FUNCTION).copy_from_nonoverlapping(PATH_NOW.as_ptr(), 3);
                }
                std::mem::transmute::<*mut u8, Other>(at)
            }
        });
        // The table of regions, and two regions: in the first a node with two links, in the second five nodes. Past the
        // regions' end the table names the second too: read, it would be taken for a region.
        let (mut nodes, links) = (vec![0u8; 0x34 * 5], std::cell::RefCell::new(vec![0u32; 16]));
        nodes[0x14] = 3;
        nodes[0x26] = 0;
        nodes[0x2C] = 2;
        let region = |links: *mut u32| {
            let mut r = vec![0u64; 10];
            (r[0], r[1], r[2]) = (nodes.as_ptr() as u64, 5, links as u64);
            r[9] = 1;
            r
        };
        let (own, far) = (region(links.borrow_mut().as_mut_ptr()), region(std::ptr::null_mut()));
        let mut paths = vec![0u64; 0xC30 / 8 + 0x1_0000];
        paths[0xC30 / 8 + 3] = own.as_ptr() as u64;
        for at in [9, 0x12BF, 0x12C0, 0x22D5] {
            paths[0xC30 / 8 + at] = far.as_ptr() as u64;
        }
        let id = |region: u32, node: u32| node << 16 | region;
        let node = |k: usize| nodes.as_ptr() as usize + 0x34 * k;
        let ask = |f: Other, [first, second]: [u32; 2], from: u32| {
            links.borrow_mut()[1] = first;
            links.borrow_mut()[9] = second;
            // SAFETY: the function of the title's, or with the guard, on tables laid out as the title's.
            unsafe { f(paths.as_ptr(), id(3, 0), from) }
        };
        let back = id(9, 1);
        for (links, from, to) in [
            // The first link, where one comes from the second's end, and the other way about.
            ([id(9, 4), back], back, node(4)),
            ([back, id(9, 4)], back, node(4)),
            ([back, id(0x12BF, 2)], back, node(2)),
            ([back, id(7, 2)], back, 0),
        ] {
            assert_eq!((ask(was, links, from), ask(now, links, from)), (to, to), "{links:x?}");
        }
        // No region has such a number; the region has no such node; no link.
        for bad in [id(0x12C0, 1), id(0x22D5, 1), id(9, 5), id(9, 0x8080), id(0xFFFF, 0)] {
            assert_eq!(ask(now, [bad, back], back), 0, "the first link, {bad:#x}");
            assert_eq!(ask(now, [back, bad], back), 0, "the second link, {bad:#x}");
        }
        assert_eq!(ask(was, [back, id(9, 5)], back), node(5), "without the guard a node past the region's end is given");
    }
}
