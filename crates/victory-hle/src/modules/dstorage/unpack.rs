//! mac: `VICTORY_BCPACK_FAST` (off by default; P1 of the 17 December bundle,
//! from WinMac #263, 5f2e861, GPL-3.0): how BCPack requests are unpacked.
//!
//! - `1`: by the `fast-bcpack` library (`victory_formats::bcpack::fast`). A
//!   stream it refuses is unpacked by ours, with a warning and counted, so
//!   that the switch can lose no texture.
//! - `check`: by both, each into memory of the worker's own, in turns which
//!   goes first; the title gets ours. The line says how many reads were
//!   compared and of how many places, what differed or was refused, and what
//!   each decoder made a second, by format. Reads take longer: a run with it
//!   is not one to measure. A third decoder is run on each read as well,
//!   HybridMac's with its wide lanes (`victory_formats::bcpack::hybrid`, whose
//!   head says where it is from): what it makes is compared with ours (with
//!   the library's where ours refuses) and its time is kept; the line then
//!   ends in what it made a second, how often it differed, refused a stream
//!   that ours took, or panicked. The title gets nothing of it, and a panic
//!   of it is caught and counted, after which it is run no more (the hook
//!   that tells of panics has written of that one: it is no crash of the
//!   title's). This is how it is measured on the title's own streams, in both
//!   builds, before anything is given to it. Which of the three goes first
//!   goes round, read by read.
//! - `wide` (27 December 2026; in no profile): by that third decoder, into the
//!   title's memory. A stream or a format it refuses is unpacked as with `1`
//!   (the library, then ours), so that the switch can lose no texture; a
//!   panic of it is caught, that read is unpacked as with `1`, and it is run
//!   no more in the process. The line says what it made a second and how
//!   many reads it left to the library. It is to be turned on where `check`
//!   on the title's own streams has shown no read that differs and a better
//!   speed, and not before. The store keeps its results apart from the
//!   others' (`super::store`).
//!
//! `VICTORY_BCPACK_SAMPLES=<folder>` with `check` writes streams there for the
//! `bcpack` benchmark of `victory-formats`: those that differ or are refused
//! by one (the first [`samples::BAD`] of a format), and of BC1, BC5 and BC7 a few that
//! are alike. They are the title's data: an absolute folder outside any
//! checkout, and nothing of it may go into git.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use victory_formats::bcpack::{self, Tables, fast, hybrid};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Ours,
    Fast,
    Check,
    Wide,
}

fn way_of(value: Option<&str>) -> Option<Way> {
    match value.map(str::trim) {
        None | Some("" | "0") => Some(Way::Ours),
        Some("1") => Some(Way::Fast),
        Some("check") => Some(Way::Check),
        Some("wide") => Some(Way::Wide),
        Some(_) => None,
    }
}

/// The switch, read and said once, and the library's tables; ours where they
/// do not parse.
fn way() -> (Way, Option<&'static fast::Tables>) {
    static SET: OnceLock<(Way, Option<fast::Tables>)> = OnceLock::new();
    let (way, tables) = SET.get_or_init(|| {
        let value = std::env::var("VICTORY_BCPACK_FAST").ok();
        let way = way_of(value.as_deref()).unwrap_or_else(|| {
            tracing::warn!(value, "VICTORY_BCPACK_FAST is neither 0, 1, check nor wide: off");
            Way::Ours
        });
        if way == Way::Ours {
            return (way, None);
        }
        match bcpack::table_file().and_then(|file| fast::Tables::parse(&file)) {
            Ok(tables) => {
                tracing::info!(avx2 = avx2(), "VICTORY_BCPACK_FAST={}: {}", match way {
                    Way::Fast => "1",
                    Way::Wide => "wide",
                    _ => "check",
                }, match way {
                    Way::Fast => "BCPack textures are unpacked by fast-bcpack",
                    Way::Wide => "BCPack textures are unpacked by HybridMac's decoder with wide lanes; what it refuses, by fast-bcpack",
                    _ => "BCPack textures are unpacked by both decoders and compared; the title gets ours (not a run to measure)",
                });
                (way, Some(tables))
            }
            Err(why) => {
                tracing::warn!("VICTORY_BCPACK_FAST: off: its tables: {why}");
                (Way::Ours, None)
            }
        }
    });
    (*way, tables.as_ref())
}

/// Whether the title gets fast-bcpack's results (`VICTORY_BCPACK_FAST=1`
/// with its tables): what the store keys a decoder by (`super::store`).
pub(super) fn fast_way() -> bool {
    way().0 == Way::Fast
}

/// Whether the title gets the third decoder's results (`VICTORY_BCPACK_FAST=wide` with the library's tables; a read
/// it refuses is the library's then): kept apart in the store as well.
pub(super) fn wide_way() -> bool {
    way().0 == Way::Wide
}

fn avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    return std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    false
}

/// One format's reads so far in the run.
#[derive(Clone, Debug, Default, PartialEq)]
struct Format {
    reads: u64,
    places: HashSet<u64>,
    bytes: u64,
    /// Time spent by ours and by the library.
    took: [Duration; 2],
    differ: u64,
    /// Refused by ours alone, by the library alone, by both.
    refused: [u64; 3],
    /// The third decoder (`check`): reads it was run on and their bytes, its time, reads where its bytes were not
    /// those of ours (or of the library's, where ours refused), streams it refused that ours took, and panics.
    /// With `wide`: reads given to it, the bytes and the time of those it made, those it refused, and panics; the
    /// fields above are then of the reads it left to the library.
    third: Third,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Third {
    reads: u64,
    bytes: u64,
    took: Duration,
    differ: u64,
    refused: u64,
    panicked: u64,
    /// With `wide`: the time of the reads it refused or panicked in, which is in no speed.
    lost: Duration,
}

/// The third decoder's tables, where `check` or `wide` is on and they parse; said once.
fn third() -> Option<&'static hybrid::Tables> {
    static SET: OnceLock<Option<hybrid::Tables>> = OnceLock::new();
    SET.get_or_init(|| {
        let wide = match way().0 {
            Way::Check => false,
            Way::Wide => true,
            _ => return None,
        };
        // (`parse_with`, not `parse`: that one reads a switch of the port it is from, `WINMAC_BCPACK_OLD_BC7`, which
        // would give the title another BC7; nothing of that port's environment is read here. Nina's.)
        match bcpack::table_file().and_then(|file| hybrid::Tables::parse_with(&file, false).map_err(|e| e.to_string())) {
            Ok(tables) => {
                // (Its wide lanes' own tables are made at its first call: here, of nothing, and not within a read's time.)
                let _ = hybrid::decode_wide(1, &[], &mut [0; 8], &tables);
                if !wide {
                    tracing::info!("VICTORY_BCPACK_FAST=check: a third decoder is timed and compared on each read as well, HybridMac's with wide lanes; the title gets nothing of it");
                }
                Some(tables)
            }
            Err(why) if wide => {
                tracing::warn!("VICTORY_BCPACK_FAST=wide: HybridMac's decoder is not run, all is fast-bcpack's: its tables: {why}");
                None
            }
            Err(why) => {
                tracing::warn!("VICTORY_BCPACK_FAST=check: no third decoder: its tables: {why}");
                None
            }
        }
    })
    .as_ref()
}

/// By BC number.
static SEEN: Mutex<Option<([Format; 8], Instant)>> = Mutex::new(None);

/// Counts one read of `bc`, and says the line every 5 seconds.
fn count(bc: u8, add: impl FnOnce(&mut Format)) {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let (formats, said) = seen.get_or_insert_with(|| (Default::default(), Instant::now()));
    add(&mut formats[usize::from(bc & 7)]);
    if said.elapsed() >= Duration::from_secs(5) {
        *said = Instant::now();
        tracing::info!("{}", line(way().0, formats));
    }
}

fn line(way: Way, formats: &[Format; 8]) -> String {
    let rate = |bytes: u64, took: Duration| bytes as f64 / 1e6 / took.as_secs_f64().max(1e-9);
    let each: Vec<String> = (1..8)
        .filter(|&bc| formats[bc].reads > 0 || formats[bc].third.reads > 0)
        .map(|bc| {
            let f = &formats[bc];
            let mb = f.bytes as f64 / 1e6;
            if way == Way::Wide {
                let t = &f.third;
                format!(
                    "BC{bc} {} reads: the wide one made {}, {:.1} MB, {:.1} MB/s, refused {}, panicked {} ({:.1} ms on those); left to the library {} reads, {mb:.1} MB, {:.1} MB/s, of them left to ours {}",
                    t.reads - t.refused - t.panicked + f.reads,
                    t.reads - t.refused - t.panicked,
                    t.bytes as f64 / 1e6,
                    rate(t.bytes, t.took),
                    t.refused,
                    t.panicked,
                    t.lost.as_secs_f64() * 1e3,
                    f.reads,
                    rate(f.bytes, f.took[1]),
                    f.refused[1]
                )
            } else if way == Way::Check {
                let third = if f.third.reads > 0 {
                    format!(
                        ", the wide one {:.1} over {} reads (differs {}, refuses what ours takes {}, panicked {})",
                        rate(f.third.bytes, f.third.took),
                        f.third.reads,
                        f.third.differ,
                        f.third.refused,
                        f.third.panicked
                    )
                } else {
                    String::new()
                };
                format!(
                    "BC{bc} {} reads of {} places, {mb:.1} MB: differ {}, refused by ours alone {}, by the library alone {}, by both {}; ours {:.1} MB/s, the library {:.1}{third}",
                    f.reads,
                    f.places.len(),
                    f.differ,
                    f.refused[0],
                    f.refused[1],
                    f.refused[2],
                    rate(f.bytes, f.took[0]),
                    rate(f.bytes, f.took[1]),
                )
            } else {
                format!("BC{bc} {} reads, {mb:.1} MB, {:.1} MB/s, refused and left to ours {}", f.reads, rate(f.bytes, f.took[1]), f.refused[1])
            }
        })
        .collect();
    let name = match way {
        Way::Check => "check",
        Way::Wide => "wide",
        _ => "fast",
    };
    format!("dstorage bcpack {name} (the run so far): {}", each.join(" | "))
}

thread_local! {
    /// What each decoder made of a request being checked: ours, the library's.
    static MADE: RefCell<[Vec<u8>; 2]> = const { RefCell::new([Vec::new(), Vec::new()]) };
    /// And the third decoder.
    static MADE_THIRD: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// The most of [`MADE`] a worker keeps between requests, each.
const KEEP: usize = 8 << 20;

/// Unpacks `packed`, of BC format `bc`, into `out`, as the switch says;
/// `tables` are our decoder's, `place` the read's as `Stats` counts it.
pub(super) fn unpack(bc: u8, packed: &[u8], out: &mut [u8], tables: &Tables, place: impl FnOnce() -> Option<u64>) -> Result<(), bcpack::Error> {
    match way() {
        (Way::Fast, Some(fast)) => unpack_fast(bc, packed, out, tables, fast),
        (Way::Check, Some(fast)) => unpack_both(bc, packed, out, tables, fast, third(), place()),
        (Way::Wide, Some(fast)) => unpack_wide(bc, packed, out, tables, fast, third()),
        _ => bcpack::decode(bc, packed, out, tables),
    }
}

fn unpack_fast(bc: u8, packed: &[u8], out: &mut [u8], tables: &Tables, fast: &fast::Tables) -> Result<(), bcpack::Error> {
    let started = Instant::now();
    let made = fast::decode(bc, packed, out, fast);
    let took = started.elapsed();
    count(bc, |f| {
        f.reads += 1;
        f.bytes += out.len() as u64;
        f.took[1] += took;
        f.refused[1] += u64::from(made.is_err());
    });
    made.or_else(|_| {
        tracing::warn!(bc, source = packed.len(), size = out.len(), "VICTORY_BCPACK_FAST: the library refuses a stream; unpacked by ours");
        bcpack::decode(bc, packed, out, tables)
    })
}

/// `VICTORY_BCPACK_FAST=wide`: the third decoder into the title's memory; a read it refuses, or panics in, and every
/// read after a panic or without its tables, as `VICTORY_BCPACK_FAST=1` has it ([`unpack_fast`]). The decoder that
/// takes the stream then writes all of `out` again; where the library and ours refuse it too, the request fails as
/// it would have, and `out` is left with what the wide one had written of its beginning (the two others write
/// nothing of a stream that ends early). The first [`SAID`] refusals of a format are said, the line counts all,
/// and the time the wide one spent on reads it did not make.
fn unpack_wide(bc: u8, packed: &[u8], out: &mut [u8], tables: &Tables, fast: &fast::Tables, wide: Option<&hybrid::Tables>) -> Result<(), bcpack::Error> {
    const SAID: u32 = 4;
    static REFUSED: [std::sync::atomic::AtomicU32; 8] = [const { std::sync::atomic::AtomicU32::new(0) }; 8];
    let Some(wide) = wide.filter(|_| !THIRD_OFF.load(std::sync::atomic::Ordering::Relaxed)) else {
        return unpack_fast(bc, packed, out, tables, fast);
    };
    let (took, made) = third_made(bc, packed, out, wide);
    count(bc, |f| {
        f.third.reads += 1;
        match made {
            Ok(true) => {
                f.third.bytes += out.len() as u64;
                f.third.took += took;
            }
            Ok(false) => {
                f.third.refused += 1;
                f.third.lost += took;
            }
            Err(()) => {
                f.third.panicked += 1;
                f.third.lost += took;
            }
        }
    });
    if made == Ok(true) {
        return Ok(());
    }
    if made == Ok(false) {
        let nth = REFUSED[usize::from(bc & 7)].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if nth < SAID {
            tracing::warn!(bc, source = packed.len(), size = out.len(), "VICTORY_BCPACK_FAST=wide: the wide decoder refuses a stream; unpacked by the library (the first {SAID} of a format are said)");
        }
    }
    unpack_fast(bc, packed, out, tables, fast)
}

/// Set by the third decoder's first panic: it is run no more in this process.
static THIRD_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The third decoder on one read: its time, and whether it gave bytes (`Ok(true)`), refused the stream (`Ok(false)`)
/// or panicked (`Err`). A panic is caught: nothing of this decoder may end a worker.
fn third_made(bc: u8, packed: &[u8], made: &mut [u8], tables: &hybrid::Tables) -> (Duration, Result<bool, ()>) {
    timed_and_caught(|| hybrid::decode_wide(bc, packed, made, tables).is_ok())
}

/// `decode`'s time and what it gave, or `Err` where it panicked; then [`THIRD_OFF`] is set and a line says so.
fn timed_and_caught(decode: impl FnOnce() -> bool) -> (Duration, Result<bool, ()>) {
    let started = Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode));
    let took = started.elapsed();
    if result.is_err() && !THIRD_OFF.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!("VICTORY_BCPACK_FAST: the third decoder (HybridMac's) panicked (what was written of a panic just now is its own, and no crash of the title's); it is run no more");
    }
    (took, result.map_err(|_| ()))
}

fn unpack_both(
    bc: u8,
    packed: &[u8],
    out: &mut [u8],
    tables: &Tables,
    fast: &fast::Tables,
    third: Option<&hybrid::Tables>,
    place: Option<u64>,
) -> Result<(), bcpack::Error> {
    static TURN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // (With the third: which of the three goes first goes round, read by read, and the two others follow in their
    // order, 0 1 2, 1 2 0, 2 0 1: what runs first finds the stream cold, and each is first, second and third as often.)
    static ROUND: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let third = third.filter(|_| !THIRD_OFF.load(std::sync::atomic::Ordering::Relaxed));
    MADE.with_borrow_mut(|made| {
        let order: [usize; 3] = match third {
            Some(_) => {
                let first = ROUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 3;
                [first, (first + 1) % 3, (first + 2) % 3]
            }
            None => {
                let first = usize::from(TURN.fetch_xor(true, std::sync::atomic::Ordering::Relaxed));
                [first, 1 - first, 2]
            }
        };
        let (mut took, mut results) = ([Duration::ZERO; 2], [Ok(()), Ok(())]);
        for m in made.iter_mut() {
            m.clear();
            m.resize(out.len(), 0);
        }
        let mut of_third = None;
        MADE_THIRD.with_borrow_mut(|made_third| {
            if third.is_some() {
                made_third.clear();
                made_third.resize(out.len(), 0);
            }
            for which in order {
                if which == 2 {
                    if let Some(third) = third {
                        of_third = Some(third_made(bc, packed, made_third, third));
                    }
                    continue;
                }
                let started = Instant::now();
                results[which] = if which == 0 { bcpack::decode(bc, packed, &mut made[0], tables) } else { fast::decode(bc, packed, &mut made[1], fast) };
                took[which] = started.elapsed();
            }
            // What it is held against: ours, or the library's where ours refused; nothing where both did.
            let against = if results[0].is_ok() { Some(&made[0]) } else if results[1].is_ok() { Some(&made[1]) } else { None };
            if let Some((third_took, result)) = of_third {
                let differs = result == Ok(true) && against.is_some_and(|a| a != &*made_third);
                if differs {
                    let at = against.and_then(|a| a.iter().zip(made_third.iter()).position(|(a, b)| a != b)).unwrap_or(0);
                    tracing::warn!(bc, source = packed.len(), size = out.len(), at, "VICTORY_BCPACK_FAST=check: the third decoder differs");
                }
                count(bc, |f| {
                    f.third.reads += 1;
                    f.third.bytes += out.len() as u64;
                    f.third.took += third_took;
                    f.third.differ += u64::from(differs);
                    f.third.refused += u64::from(result == Ok(false) && results[0].is_ok());
                    f.third.panicked += u64::from(result.is_err());
                });
            }
            if made_third.capacity() > KEEP {
                *made_third = Vec::new();
            }
        });
        let differ = results == [Ok(()), Ok(())] && made[0] != made[1];
        let refused = match results.map(|r| r.is_err()) {
            [true, false] => Some(0),
            [false, true] => Some(1),
            [true, true] => Some(2),
            _ => None,
        };
        count(bc, |f| {
            f.reads += 1;
            f.places.extend(place);
            f.bytes += out.len() as u64;
            f.took[0] += took[0];
            f.took[1] += took[1];
            f.differ += u64::from(differ);
            if let Some(how) = refused {
                f.refused[how] += 1;
            }
        });
        if differ {
            let at = made[0].iter().zip(&made[1]).position(|(a, b)| a != b).unwrap_or(0);
            tracing::warn!(bc, source = packed.len(), size = out.len(), at, "VICTORY_BCPACK_FAST=check: the decoders differ");
        }
        samples::keep(bc, packed, out.len(), match (differ, refused) {
            (true, _) => "differ",
            (_, Some(0)) => "ours-refuses",
            (_, Some(1)) => "library-refuses",
            (_, Some(_)) => "both-refuse",
            _ => "alike",
        });
        out.copy_from_slice(&made[0]);
        for m in made.iter_mut().filter(|m| m.capacity() > KEEP) {
            *m = Vec::new();
        }
        results[0]
    })
}

mod samples {
    use super::*;

    /// Streams written of a format that differ or are refused, and alike ones
    /// of BC1, BC5 and BC7 of each of the two sizes (1 and 4 MiB unpacked, or
    /// more); and the most bytes written.
    pub(super) const BAD: u32 = 4;
    const ALIKE: u32 = 3;
    const MOST: u64 = 128 << 20;

    fn folder() -> Option<&'static Path> {
        static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
        FOLDER
            .get_or_init(|| {
                let given = std::env::var("VICTORY_BCPACK_SAMPLES").ok().filter(|v| !v.trim().is_empty())?;
                // A macOS path, as a launcher passes it: Wine's drive Z: is `/`.
                let folder = PathBuf::from(if cfg!(windows) && given.starts_with('/') { format!("Z:{given}") } else { given });
                if let Err(why) = usable(&folder) {
                    tracing::warn!(folder = %folder.display(), "VICTORY_BCPACK_SAMPLES refused: {why}");
                    return None;
                }
                tracing::info!(folder = %folder.display(), "VICTORY_BCPACK_SAMPLES: a few of the title's BCPack streams are written there");
                Some(folder)
            })
            .as_deref()
    }

    /// Whether `folder` may have the title's streams: absolute, there or to be
    /// made, and in no VIctory checkout.
    pub(super) fn usable(folder: &Path) -> Result<(), String> {
        if !folder.is_absolute() {
            return Err("not an absolute path".into());
        }
        if let Some(root) = folder.ancestors().find(|a| a.join(".victory-root").exists()) {
            return Err(format!("inside the checkout {}", root.display()));
        }
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())
    }

    /// Streams written, by format and kind (bad, alike from 1 MiB, from 4 MiB).
    #[derive(Default)]
    pub(super) struct Kept {
        files: [[u32; 3]; 8],
        bytes: u64,
    }

    impl Kept {
        /// Whether to write one more stream; counted if so.
        pub(super) fn take(&mut self, bc: u8, packed: usize, size: usize, alike: bool) -> bool {
            let (kind, most) = match (alike, size) {
                (false, _) => (0, BAD),
                (true, s) if matches!(bc, 1 | 5 | 7) && s >= 4 << 20 => (2, ALIKE),
                (true, s) if matches!(bc, 1 | 5 | 7) && s >= 1 << 20 => (1, ALIKE),
                _ => return false,
            };
            let files = &mut self.files[usize::from(bc & 7)][kind];
            if *files >= most || self.bytes + packed as u64 > MOST {
                return false;
            }
            *files += 1;
            self.bytes += packed as u64;
            true
        }
    }

    pub(super) fn keep(bc: u8, packed: &[u8], size: usize, what: &str) {
        let Some(folder) = folder() else { return };
        static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
        let number = {
            let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            let kept = kept.get_or_insert_with(Kept::default);
            if !kept.take(bc, packed.len(), size, what == "alike") {
                return;
            }
            kept.files.as_flattened().iter().sum::<u32>()
        };
        // (Beside those of earlier runs: the process is in the name.)
        let path = folder.join(format!("bc{bc}_{size}_{what}_{}_{number}.bcpack", std::process::id()));
        if let Err(e) = std::fs::write(&path, packed) {
            tracing::warn!(path = %path.display(), "VICTORY_BCPACK_SAMPLES: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_one_check_wide_or_off() {
        assert_eq!([None, Some(""), Some("0"), Some("1"), Some(" check "), Some("wide"), Some("on")].map(way_of), [
            Some(Way::Ours),
            Some(Way::Ours),
            Some(Way::Ours),
            Some(Way::Fast),
            Some(Way::Check),
            Some(Way::Wide),
            None
        ]);
    }

    /// The tests that run the third decoder, one at a time: one of them turns it off for a while.
    static THIRD_TEST: Mutex<()> = Mutex::new(());

    /// A packed stream of 16 blocks (the console SDK's packer's, from WinMac's
    /// tests), through either way: ours' bytes; and one cut short is refused.
    #[test]
    fn both_ways_give_our_decoders_bytes() {
        let _one = THIRD_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let packed: Vec<u8> = "1f1f1f1f1f1f1f1f03830303030303030101010101010101083fa6a6222222221dff2e2e0a0a0a0a20f18080c0c0c0c0131f1f1f1fe20303030301010101222222220a0a0a0ac0c0c0c013d213c213b213a2139213821372136213521342133213221312130212f212e212d212c212b212a2129212821272126212521242123212221212120211f211e211d211c211b211a2119211821172116211521142113211221112110210f210e210d210c210b210a210921082107210621052104210321022101210021001"
            .as_bytes()
            .chunks(2)
            .map(|h| u8::from_str_radix(std::str::from_utf8(h).unwrap(), 16).unwrap())
            .collect();
        let (ours, library) = (Tables::builtin().unwrap(), fast::Tables::builtin().unwrap());
        let mut want = vec![0; 1024];
        bcpack::decode(5, &packed, &mut want, &ours).unwrap();
        for _ in 0..2 {
            let (mut a, mut b) = (vec![7; 1024], vec![7; 1024]);
            unpack_fast(5, &packed, &mut a, &ours, &library).unwrap();
            unpack_both(5, &packed, &mut b, &ours, &library, None, Some(1)).unwrap();
            assert!(a == want && b == want);
        }
        let cut = &packed[..packed.len() / 2];
        assert!(unpack_fast(5, cut, &mut vec![0; 1024], &ours, &library).is_err());
        assert!(unpack_both(5, cut, &mut vec![0; 1024], &ours, &library, None, Some(2)).is_err());
        {
            let seen = SEEN.lock().unwrap();
            let f = &seen.as_ref().unwrap().0[5];
            assert_eq!((f.reads, f.places.len(), f.differ, f.refused), (6, 2, 0, [0, 1, 1]));
            assert_eq!(f.third, Third::default());
            let said = line(Way::Check, &seen.as_ref().unwrap().0);
            assert!(said.contains("BC5 6 reads of 2 places, 0.0 MB: differ 0, refused by ours alone 0, by the library alone 1, by both 1; ours "));
            assert!(!said.contains("the wide one"));
        }
        // With the third decoder: the title's bytes are ours still, and the third's are counted beside.
        let wide = hybrid::Tables::builtin().unwrap();
        let mut c = vec![7; 1024];
        unpack_both(5, &packed, &mut c, &ours, &library, Some(&wide), Some(1)).unwrap();
        unpack_both(5, &packed, &mut c, &ours, &library, Some(&wide), Some(1)).unwrap();
        assert!(c == want);
        // (A stream cut short: ours refuses, so a refusal of the third's is not one "that ours took".)
        assert!(unpack_both(5, cut, &mut vec![0; 1024], &ours, &library, Some(&wide), Some(2)).is_err());
        let seen = SEEN.lock().unwrap();
        let f = &seen.as_ref().unwrap().0[5];
        assert_eq!((f.third.reads, f.third.bytes, f.third.differ, f.third.refused, f.third.panicked), (3, 3072, 0, 0, 0));
        assert!(line(Way::Check, &seen.as_ref().unwrap().0).contains(" over 3 reads (differs 0, refuses what ours takes 0, panicked 0)"));
        drop(seen);
        // `wide`: the title's bytes are the third decoder's, which are ours; a stream it refuses goes the way of `1`
        // (here the library and ours refuse it too), and so does every read where its tables are not there.
        let mut d = vec![7; 1024];
        unpack_wide(5, &packed, &mut d, &ours, &library, Some(&wide)).unwrap();
        assert!(d == want);
        assert!(unpack_wide(5, cut, &mut vec![0; 1024], &ours, &library, Some(&wide)).is_err());
        let mut e = vec![7; 1024];
        unpack_wide(5, &packed, &mut e, &ours, &library, None).unwrap();
        assert!(e == want);
        let seen = SEEN.lock().unwrap();
        let f = &seen.as_ref().unwrap().0[5];
        assert_eq!((f.third.reads, f.third.bytes, f.third.refused, f.third.panicked), (5, 4096, 1, 0));
        assert_eq!((f.reads, f.refused), (11, [0, 2, 2]));
        let said = line(Way::Wide, &seen.as_ref().unwrap().0);
        // (Another test's reads of BC1 may stand before.)
        assert!(said.starts_with("dstorage bcpack wide (the run so far): ") && said.contains("BC5 15 reads: the wide one made 4, 0.0 MB, "), "{said}");
        assert!(said.contains(" MB/s, refused 1, panicked 0 (") && said.contains(" ms on those); left to the library 11 reads, "), "{said}");
        assert!(f.third.lost > Duration::ZERO);
        assert!(said.ends_with(", of them left to ours 2"), "{said}");
    }

    /// A panic of the third decoder is caught, in this build too (the native ARM64 one unwinds by its own tables),
    /// and after it the third is run no more.
    #[test]
    fn a_panic_of_the_third_decoder_is_caught_and_ends_it() {
        let _one = THIRD_TEST.lock().unwrap_or_else(|e| e.into_inner());
        THIRD_OFF.store(false, std::sync::atomic::Ordering::Relaxed);
        let fell = |on: bool| -> bool {
            if on {
                panic!("a panic made by the test: it is meant, and is caught");
            }
            true
        };
        assert_eq!(timed_and_caught(|| fell(false)).1, Ok(true));
        assert!(!THIRD_OFF.load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(timed_and_caught(|| fell(true)).1, Err(()));
        assert!(THIRD_OFF.load(std::sync::atomic::Ordering::Relaxed));
        // (Off: a read is unpacked by the two alone, and nothing is counted for the third.)
        let (ours, library, wide) = (Tables::builtin().unwrap(), fast::Tables::builtin().unwrap(), hybrid::Tables::builtin().unwrap());
        let before = SEEN.lock().unwrap().as_ref().map_or(0, |s| s.0[1].third.reads);
        let _ = unpack_both(1, &[0; 64], &mut vec![0; 64], &ours, &library, Some(&wide), None);
        let _ = unpack_wide(1, &[0; 64], &mut vec![0; 64], &ours, &library, Some(&wide));
        assert_eq!(SEEN.lock().unwrap().as_ref().map_or(0, |s| s.0[1].third.reads), before);
        THIRD_OFF.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn a_few_streams_of_each_kind_are_kept() {
        let mut kept = samples::Kept::default();
        let mut taken = |bc, size, alike| (0..10).filter(|_| kept.take(bc, 1000, size, alike)).count();
        assert_eq!((taken(7, 1 << 20, true), taken(7, 4 << 20, true), taken(7, 65536, true)), (3, 3, 0));
        assert_eq!((taken(7, 65536, false), taken(3, 1 << 20, true), taken(3, 16, false)), (samples::BAD as usize, 0, samples::BAD as usize));
        assert!(!kept.take(1, 1 << 30, 4 << 20, true), "past the most bytes");
        assert!(samples::usable(Path::new("relative")).is_err());
    }
}
