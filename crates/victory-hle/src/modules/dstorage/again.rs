//! mac (`VICTORY_DSTORAGE_AGAIN=1` or `=<name>[,<name>]`, off by default; log only): how soon the title reads a place of its files again, and what
//! unpacking it again costs. One line every 5 s, without `VICTORY_DSTORAGE_STATS`.
//!
//! In a drive over half of what the title reads it has read before in the run (30 December 2026, from logs with
//! `VICTORY_DSTORAGE_STATS=1`). Whether a second ago or two minutes ago those lines tell of BCPack textures alone, and most of
//! it is of one file that has none. Here every read of a file counts, by the time since the same place (file, offset, size) was
//! last read ([`SOON`]); files that whoever turns this on names have sums of their own beside.
//!
//! And what a cache of unpacked reads would give, without one: eight empty ones run beside, of names and sizes alone ([`Ghost`]), of
//! [`SIZES`] MiB, each once keeping every read and once only places read before in the run, so that what is read once pushes nothing
//! out. The line has the MB/s each would have had. Only plain zlib from a file could be kept (BCPack textures are hardly read
//! again); the one read the longest ago goes first; as if kept from the first byte of the run, with no price of its own.
//!
//! The unpacking on our workers is timed by the clock around it alone, neither the disk nor the wait for a worker in it
//! ([`timed`]). Of what the helper of `VICTORY_DSTORAGE_UNPACK` unpacks (the large ones) there are only its two moments, with its
//! reading of the file between them: a sum of its own, which is more than the unpacking. A thread that loses its core
//! meanwhile counts longer than it worked.
//!
//! When on: two looks at the clock a read, and up to nine map entries under the scheduler's lock, which it holds already (the
//! test says how long: about a microsecond a read, with 1,000 to 3,500 reads a second); at most [`PLACES`] places of 24 bytes, and
//! some MB of the eight's names.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The switch, read once: the files to be told apart; none without the switch.
fn names() -> Option<&'static [String]> {
    static NAMES: OnceLock<Option<Vec<String>>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            let value = std::env::var("VICTORY_DSTORAGE_AGAIN").unwrap_or_default();
            let names = names_from(&value);
            if let Some(names) = &names {
                tracing::info!("VICTORY_DSTORAGE_AGAIN={}: every 5 s how soon the title reads the same places again (\"dstorage reread\"), {} files told apart; log only", value.trim(), names.len());
            }
            names
        })
        .as_deref()
}

/// `1`: all files together. Else the names, without folders, of those that have sums of their own ([`NAMED`] at most).
fn names_from(value: &str) -> Option<Vec<String>> {
    match value.trim() {
        "" | "0" => None,
        value => Some(value.split(',').map(str::trim).filter(|name| !matches!(*name, "" | "1")).take(NAMED).map(str::to_owned).collect()),
    }
}

/// Whether the switch is set.
pub(super) fn on() -> bool {
    names().is_some()
}

/// What a scheduler keeps for it.
pub(super) fn start() -> Option<Box<Again>> {
    names().map(|names| Box::new(Again::new(names.to_vec())))
}

/// Places kept: a place past them counts as read for the first time.
const PLACES: usize = 1 << 20;
/// Where the times since the last read end, in seconds; and the rest.
const SOON: [u64; 5] = [1, 3, 10, 30, 120];
/// What the empty caches would hold, in MiB.
const SIZES: [u64; 4] = [256, 512, 1024, 2048];
/// Files told apart at most.
const NAMED: usize = 8;
const EVERY: Duration = Duration::from_secs(5);

thread_local! {
    /// What the read this thread is at has taken so far, in nanoseconds: to unpack here, and at the helper.
    static TOOK: Cell<[u64; 2]> = const { Cell::new([0; 2]) };
}

/// `unpack`, its time added to the read's this thread is at (one load without the switch).
pub(super) fn timed<T>(unpack: impl FnOnce() -> T) -> T {
    if on() { measured(unpack) } else { unpack() }
}

fn measured<T>(unpack: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let got = unpack();
    let [here, helper] = TOOK.get();
    TOOK.set([here + began.elapsed().as_nanos() as u64, helper]);
    got
}

/// The read this thread is about to end was with the helper for `ns`.
pub(super) fn at_the_helper(ns: u64) {
    TOOK.set([0, ns]);
}

/// The read this thread was at has ended: what it took, in nanoseconds, to unpack here, and at the helper.
pub(super) fn take() -> [u64; 2] {
    TOOK.take()
}

/// Bytes written, and nanoseconds: of unpacking here, and at the helper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sum {
    bytes: u64,
    ns: [u64; 2],
}

impl Sum {
    fn add(&mut self, bytes: u64, ns: [u64; 2]) {
        self.bytes += bytes;
        self.ns = [self.ns[0] + ns[0], self.ns[1] + ns[1]];
    }
}

/// A cache of names and sizes alone: what it would have held, the read the longest ago gone first.
#[derive(Default)]
struct Ghost {
    /// By place: its bytes, and its last turn in `order`.
    held: HashMap<u64, (u64, u64)>,
    /// The places in the order of their reads; one read again since stands further back too, with another turn.
    order: VecDeque<(u64, u64)>,
    turn: u64,
    used: u64,
}

impl Ghost {
    /// Whether it has `place`, of `bytes`; it is the newest now, if it was there or `keep`.
    fn read(&mut self, place: u64, bytes: u64, keep: bool, budget: u64) -> bool {
        let had = self.held.contains_key(&place);
        if (!had && !keep) || bytes > budget {
            return had;
        }
        self.turn += 1;
        self.order.push_back((place, self.turn));
        let was = self.held.insert(place, (bytes, self.turn)).map_or(0, |(bytes, _)| bytes);
        self.used = self.used + bytes - was;
        while self.used > budget
            && let Some((old, turn)) = self.order.pop_front()
        {
            if let Some(&(bytes, last)) = self.held.get(&old)
                && last == turn
            {
                self.held.remove(&old);
                self.used -= bytes;
            }
        }
        if self.order.len() > 2 * self.held.len() + 1024 {
            let held = &self.held;
            self.order.retain(|(place, turn)| held.get(place).is_some_and(|(_, last)| last == turn));
        }
        had
    }
}

/// A read that ended: its file, the place in it as a hash, the bytes it wrote, whether a cache could keep it, and what it took
/// ([`take`]).
pub(super) struct Read<'a> {
    pub(super) file: &'a str,
    pub(super) place: u64,
    pub(super) bytes: u64,
    pub(super) plain_zlib: bool,
    pub(super) ns: [u64; 2],
}

/// The sums of a file: of the places read for the first time, then by [`SOON`].
type Sums = [Sum; SOON.len() + 2];

/// The run's places and the window's sums.
pub(super) struct Again {
    /// The files told apart.
    names: Vec<String>,
    /// When each was last read.
    places: HashMap<u64, Instant>,
    since: Option<Instant>,
    /// By `names`, and at the end all others.
    files: Vec<Sums>,
    /// By [`SIZES`]: that keep every read, and only a place read before; and the bytes of the window each had.
    ghosts: [[Ghost; 2]; SIZES.len()],
    had: [[u64; 2]; SIZES.len()],
    reads: [u64; 2],
}

fn bucket(ends: &[u64], v: u64) -> usize {
    ends.iter().take_while(|&&end| v >= end).count()
}

impl Again {
    fn new(names: Vec<String>) -> Again {
        let files = vec![Sums::default(); names.len() + 1];
        Again { names, places: HashMap::new(), since: None, files, ghosts: Default::default(), had: Default::default(), reads: [0; 2] }
    }

    /// `read` ended at `now`; the line, if one is due.
    pub(super) fn read(&mut self, read: Read, now: Instant) -> Option<String> {
        let Read { file, place, bytes, plain_zlib, ns } = read;
        let since = *self.since.get_or_insert(now);
        let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
        let of = self.names.iter().position(|f| name.eq_ignore_ascii_case(f)).unwrap_or(self.names.len());
        let room = self.places.len() < PLACES;
        let last = match self.places.get_mut(&place) {
            Some(last) => Some(std::mem::replace(last, now)),
            None => {
                if room {
                    self.places.insert(place, now);
                }
                None
            }
        };
        let when = last.map_or(0, |at| 1 + bucket(&SOON, now.saturating_duration_since(at).as_secs()));
        if plain_zlib {
            for ((ghosts, had), mib) in self.ghosts.iter_mut().zip(&mut self.had).zip(SIZES) {
                for ((ghost, had), keep) in ghosts.iter_mut().zip(had).zip([true, last.is_some()]) {
                    *had += u64::from(ghost.read(place, bytes, keep, mib << 20)) * bytes;
                }
            }
        }
        self.reads[usize::from(last.is_some())] += 1;
        self.files[of][when].add(bytes, ns);
        let elapsed = now.saturating_duration_since(since);
        (elapsed >= EVERY).then(|| {
            let line = self.line(elapsed);
            self.since = Some(now);
            self.files.fill(Sums::default());
            self.had = Default::default();
            self.reads = [0; 2];
            line
        })
    }

    fn line(&self, elapsed: Duration) -> String {
        let secs = elapsed.as_secs_f64().max(1e-3);
        let mut whole = Sums::default();
        self.files.iter().flat_map(|f| f.iter().enumerate()).for_each(|(i, s)| whole[i].add(s.bytes, s.ns));
        let mb = |bytes: u64| format!("{:.1}", bytes as f64 / 1e6 / secs);
        let ms = |ns: u64| format!("{:.1}", ns as f64 / 1e6 / secs);
        let sum = |sums: &[Sum]| {
            let mut all = Sum::default();
            sums.iter().for_each(|s| all.add(s.bytes, s.ns));
            all
        };
        let took = |i: usize| {
            let by: Vec<String> = whole[1..].iter().map(|s| ms(s.ns[i])).collect();
            format!("read again {} ({}), read first {}", ms(sum(&whole[1..]).ns[i]), by.join("/"), ms(whole[0].ns[i]))
        };
        let row = |sums: &[Sum]| sums[1..].iter().map(|s| mb(s.bytes)).collect::<Vec<_>>().join("/");
        // (None named: all of them are the others.)
        let named = if self.names.is_empty() { &[][..] } else { &self.files[..] };
        let files: String = (self.names.iter().map(String::as_str).chain(["others"]).zip(named))
            .map(|(name, f)| format!("; {name} {} of {} ({})", mb(sum(&f[1..]).bytes), mb(sum(f).bytes), row(f)))
            .collect();
        format!(
            "dstorage reread ({secs:.1} s): MB/s written of places read before, of all; in brackets by the time since: under 1 s/1-3/3-10/10-30/30-120/more: \
             all {} of {} ({}){files}; a cache of 256/512/1024/2048 MiB would have had {}, \
             keeping only what was read before {}; ms a second of unpacking on our workers: {}; \
             at the helper, its reading of the file with it: {}; reads again {}, first {}; places {}{}",
            mb(sum(&whole[1..]).bytes),
            mb(sum(&whole).bytes),
            row(&whole),
            self.had.map(|[every, _]| mb(every)).join("/"),
            self.had.map(|[_, second]| mb(second)).join("/"),
            took(0),
            took(1),
            self.reads[1],
            self.reads[0],
            self.places.len(),
            if self.places.len() >= PLACES { " (no more are kept)" } else { "" },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    #[test]
    fn a_place_read_again_is_told_by_the_time_since_and_by_file() {
        let mut a = Again::new(vec!["Big.bin".into(), "small.bin".into()]);
        let t0 = Instant::now();
        let read = |a: &mut Again, file, place, mb: u64, ns, ms| a.read(Read { file, place, bytes: mb * MB, plain_zlib: true, ns }, t0 + Duration::from_millis(ms));
        // Place 1 again after 0.4 s, then after 2 s, with 300 MB of place 2 before the second.
        assert_eq!(read(&mut a, "G:\\one\\big.bin", 1, 10, [4_000_000, 0], 0), None);
        assert_eq!(read(&mut a, "G:\\one\\BIG.bin", 1, 10, [5_000_000, 0], 400), None);
        assert_eq!(read(&mut a, "x/other.bin", 2, 300, [0, 9_000_000], 500), None);
        assert_eq!(read(&mut a, "G:\\one\\big.bin", 1, 10, [0, 6_000_000], 2400), None);
        let line = read(&mut a, "x/small.bin", 3, 20, [1_000_000, 0], 5000).unwrap();
        assert!(line.contains("all 4.0 of 70.0 (2.0/2.0/0.0/0.0/0.0/0.0); Big.bin 4.0 of 6.0 (2.0/2.0/0.0/0.0/0.0/0.0); small.bin 0.0 of 4.0 (0.0/0.0/0.0/0.0/0.0/0.0); others 0.0 of 60.0"), "{line}");
        // (The 300 MB push place 1 out of the smallest, or are too large for it: of the first kind it is still there.)
        assert!(line.contains("would have had 4.0/4.0/4.0/4.0, keeping only what was read before 2.0/2.0/2.0/2.0; ms"), "{line}");
        assert!(line.contains("on our workers: read again 1.0 (1.0/0.0/0.0/0.0/0.0/0.0), read first 1.0; at the helper, its reading of the file with it: read again 1.2 (0.0/1.2/0.0/0.0/0.0/0.0), read first 1.8; reads again 2, first 3; places 3"), "{line}");
        // The next window begins empty; the places stay.
        assert_eq!(read(&mut a, "big.bin", 1, 5, [0; 2], 9000), None);
        let line = read(&mut a, "big.bin", 2, 5, [0; 2], 200_000).unwrap();
        assert!(line.contains("reads again 2, first 0; places 3"), "{line}");
        assert_eq!(a.files, [Sums::default(); 3]);
        assert_eq!([0, 1, 2, 3, 119, 120].map(|s| bucket(&SOON, s)), [0, 1, 1, 2, 4, 5]);
    }

    /// Without names the line has all files together alone.
    #[test]
    fn whoever_turns_it_on_names_the_files() {
        assert_eq!(["", " ", "0"].map(names_from), [None, None, None]);
        assert_eq!(names_from(" 1 "), Some(vec![]));
        assert_eq!(names_from("1, a.bin,,B.bin "), Some(vec!["a.bin".to_owned(), "B.bin".to_owned()]));
        assert_eq!(names_from("a,b,c,d,e,f,g,h,i").map(|names| names.len()), Some(NAMED));
        let mut a = Again::new(vec![]);
        let t0 = Instant::now();
        let read = |ms| (Read { file: "x/a.bin", place: 1, bytes: MB, plain_zlib: true, ns: [0; 2] }, t0 + Duration::from_millis(ms));
        let (first, second) = (read(0), read(5000));
        assert_eq!(a.read(first.0, first.1), None);
        let line = a.read(second.0, second.1).unwrap();
        assert!(line.contains("all 0.2 of 0.4 (0.0/0.0/0.2/0.0/0.0/0.0); a cache of") && !line.contains("others"), "{line}");
    }

    #[test]
    fn an_empty_cache_holds_what_a_full_one_would() {
        let mut g = Ghost::default();
        // Room for three of 10: the one read the longest ago goes.
        let mut read = |place, bytes, keep| g.read(place, bytes, keep, 30);
        assert_eq!([1, 2, 3].map(|p| read(p, 10, true)), [false; 3]);
        assert!(read(1, 10, true));
        assert!(!read(4, 10, true));
        assert_eq!([1, 3, 4].map(|p| read(p, 10, false)), [true; 3]);
        assert!(!read(2, 10, false) && !read(2, 10, true), "not kept unless asked");
        assert!(!read(5, 31, true) && !read(5, 31, true), "larger than all of it");
        assert_eq!([1, 2, 3, 4].map(|p| read(p, 10, false)), [false, true, true, true]);
        // Read over and over the order does not grow without end, and the sum stays right.
        (0..50_000).for_each(|n| _ = g.read(n % 4, 10, true, 30));
        assert!(g.order.len() < 2_000 && g.used == 30 && g.held.len() == 3, "{} {} {}", g.order.len(), g.used, g.held.len());
    }

    /// What a read costs with the places of a long run: as many as one had, a third of the reads new.
    #[test]
    fn what_a_read_costs() {
        let mut a = Again::new(["one.bin", "two.bin", "big.bin"].map(str::to_owned).to_vec());
        let t0 = Instant::now();
        let read = |place: u64| Read { file: "G:\\one\\big.bin", place: place.wrapping_mul(0x9E37_79B9_7F4A_7C15), bytes: 60_000, plain_zlib: true, ns: [0; 2] };
        (0..180_000).for_each(|n| _ = a.read(read(n), t0));
        let began = Instant::now();
        (0..30_000u64).for_each(|n| _ = a.read(read(if n % 3 == 0 { 200_000 + n } else { 180_000 - n * 5 }), t0));
        let ns = began.elapsed().as_nanos() / 30_000;
        println!("a read costs {ns} ns under the lock; {} places", a.places.len());
        assert!(ns > 0 && a.reads[1] == 20_000, "{:?}", a.reads);
    }

    /// The clock around an unpacking, on whatever processor this runs.
    #[test]
    fn an_unpacking_has_a_time() {
        assert_eq!(take(), [0; 2]);
        at_the_helper(1_234);
        assert_eq!((take(), take()), ([0, 1_234], [0; 2]));
        let whole = Instant::now();
        for _ in 0..2 {
            measured(|| {
                let began = Instant::now();
                while began.elapsed() < Duration::from_millis(3) {
                    std::hint::spin_loop();
                }
            });
        }
        let [here, helper] = take();
        println!("two unpackings of 3 ms were timed at {here} ns");
        assert!(here >= 6_000_000 && here <= whole.elapsed().as_nanos() as u64 && helper == 0, "{here} {helper}");
    }
}
