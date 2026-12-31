//! mac (`VICTORY_AREA_WATCH=1`, off by default; log only): the places the title's scripts ask it to load, frame by frame.
//!
//! Beside what stands round the camera the title loads what stands round places its scripts name. They put a place and a number
//! into a table of [`ROOM`] ([`QUEUE`]), and once a frame [`TAKE`] empties it into the table the loading goes by. A place that is named
//! for one frame, left out for some and named again has the title load and drop the same things over and over: Florida Driving
//! Sim's authors saw a script do that every 0.4 s, 300 m away, with 13 to 18 cars each time. Whether it does so here is what this tells.
//!
//! The function's beginning is noted (a thunk; its first [`MOVED`] bytes are whole instructions that run anywhere, and nothing jumps
//! into them), the table read before it is emptied, on the thread that empties it. Every 5 s one line: the frames, and of the places
//! those that came the most often, each with the frames it was named in, how often it came back, after how long, the longest stay in
//! frames, and how far it moved. A place that moves is one place while it goes less than [`STEP`] from one time to the next.
//!
//! The cameras' own places do not go through that table and are not seen. Nothing is changed for the title.
//!
//! What the places are and what goes wrong with them: Florida Driving Sim v1.5.1, `apps/fds-run/src/steady_areas.rs`
//! (`FDS_STEADY_AREAS`, GPL-3.0-or-later; there after recompdev/tequila). It holds such a place for a second; this only looks.
//!
//! The function is compared first, by its hash (no code of the title's is kept here), which has the addresses of the table in it
//! too; if a byte differs nothing is written, and the line at the start says so.

use std::time::Duration;

#[cfg(windows)]
use crate::hook_set::Hashed;

pub const SWITCH: &str = "VICTORY_AREA_WATCH";

/// The emptying of the table, from the image's base; the whole of it; and what a jump takes the place of.
#[cfg_attr(not(windows), allow(dead_code))]
const TAKE: usize = 0x275_ffe0;
#[cfg(windows)]
const TAKE_BYTES: Hashed = Hashed::new(105, "5052515678892cc5");
#[cfg(windows)]
const MOVED: usize = 9;
/// How many places are named (a word), and the table: four floats, then the number.
const NAMED: usize = 0xab5_9dd4;
const QUEUE: usize = 0xab5_9de0;
const EACH: usize = 0x7b0;
const ROOM: usize = 6;

/// Metres from one time a place is named to the next, for it to be the same.
const STEP: f32 = 5.0;
/// Places followed, and how many of them a line tells of.
const FOLLOWED: usize = 64;
const TOLD: usize = 5;
const EVERY: Duration = Duration::from_secs(5);
/// A place not named for so long is forgotten.
const FORGET: Duration = Duration::from_secs(30);

/// A place as the title has it: where, and its number.
type Place = ([f32; 3], u32);

struct Followed {
    at: Place,
    last: Duration,
    /// Whether the frame before had it, and for how many frames in a row by now.
    stays: bool,
    stay: u32,
    /// Of the window: frames named in, times it came back and after how long (the sum, the shortest, the longest), the longest
    /// stay, metres gone.
    frames: u32,
    back: u32,
    gaps: [Duration; 3],
    longest: u32,
    gone: f32,
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt()
}

/// The places of a run and the window's counts.
#[derive(Default)]
struct Areas {
    places: Vec<Followed>,
    since: Option<Duration>,
    frames: u32,
    /// Frames with no place, and places named in all.
    none: u32,
    named: u32,
}

impl Areas {
    /// A frame at `now` in which `named` are named; the line, if one is due.
    fn frame(&mut self, named: &[Place], now: Duration) -> Option<String> {
        let since = *self.since.get_or_insert(now);
        self.frames += 1;
        self.none += u32::from(named.is_empty());
        self.named += named.len() as u32;
        self.places.retain(|p| now.saturating_sub(p.last) < FORGET);
        let mut had = [false; FOLLOWED];
        for &(at, number) in named {
            // The nearest of its number that no other of this frame's is.
            let near = (self.places.iter().enumerate())
                .filter(|(i, p)| !had[*i] && p.at.1 == number)
                .map(|(i, p)| (i, apart(p.at.0, at)))
                .filter(|&(_, far)| far < STEP)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, far)) = near {
                had[i] = true;
                let p = &mut self.places[i];
                if !p.stays {
                    let gap = now.saturating_sub(p.last);
                    let [sum, least, most] = p.gaps;
                    p.gaps = [sum + gap, if p.back == 0 { gap } else { least.min(gap) }, most.max(gap)];
                    p.back += 1;
                    p.stay = 0;
                }
                p.gone += far;
                p.at.0 = at;
                p.last = now;
                p.stay += 1;
                p.frames += 1;
                p.longest = p.longest.max(p.stay);
            } else if self.places.len() < FOLLOWED {
                had[self.places.len()] = true;
                self.places.push(Followed {
                    at: (at, number),
                    last: now,
                    stays: true,
                    stay: 1,
                    frames: 1,
                    back: 0,
                    gaps: [Duration::ZERO; 3],
                    longest: 1,
                    gone: 0.0,
                });
            }
        }
        self.places.iter_mut().zip(had).for_each(|(p, had)| p.stays = had);
        let elapsed = now.saturating_sub(since);
        (elapsed >= EVERY).then(|| {
            let line = self.line(elapsed);
            self.since = Some(now);
            (self.frames, self.none, self.named) = (0, 0, 0);
            for p in &mut self.places {
                (p.frames, p.back, p.gaps, p.gone) = (0, 0, [Duration::ZERO; 3], 0.0);
                p.longest = 0;
            }
            line
        })
    }

    fn line(&self, elapsed: Duration) -> String {
        let mut told: Vec<&Followed> = self.places.iter().filter(|p| p.frames > 0).collect();
        told.sort_by_key(|p| std::cmp::Reverse((p.back, p.frames)));
        let places: Vec<String> = (told.iter().take(TOLD))
            .map(|p| {
                let ([x, y, z], number) = p.at;
                let ms = |d: Duration| d.as_secs_f64() * 1e3;
                let back = match p.back {
                    0 => "never back".to_owned(),
                    n => format!("back {n} times, after {:.0} ms ({:.0} to {:.0})", ms(p.gaps[0]) / f64::from(n), ms(p.gaps[1]), ms(p.gaps[2])),
                };
                format!("({x:.0}, {y:.0}, {z:.0}) no {number}: in {} frames, {back}, the longest stay {}, moved {:.0} m", p.frames, p.longest, p.gone)
            })
            .collect();
        format!(
            "areas asked for ({:.1} s, {} frames): none in {}, {:.2} a frame; places {}: {}",
            elapsed.as_secs_f64(),
            self.frames,
            self.none,
            f64::from(self.named) / f64::from(self.frames.max(1)),
            told.len(),
            if places.is_empty() { "none".to_owned() } else { places.join("; ") },
        )
    }
}

/// Whether the switch is on.
fn wanted(value: Option<&str>) -> bool {
    value.is_some_and(|v| !matches!(v.trim(), "" | "0"))
}

#[cfg(windows)]
pub use placed::at_start;

#[cfg(windows)]
mod placed {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;

    use super::*;
    use crate::callhook::{Regs, hook_entry};

    static AREAS: Mutex<Option<Areas>> = Mutex::new(None);
    static NAMED_AT: AtomicUsize = AtomicUsize::new(0);
    static QUEUE_AT: AtomicUsize = AtomicUsize::new(0);

    /// What is in the table now.
    ///
    /// # Safety
    /// `named` is the word of how many there are, `queue` a table of [`ROOM`].
    unsafe fn read(named: usize, queue: usize) -> ([Place; ROOM], usize) {
        let mut places = [([0.0; 3], 0); ROOM];
        // SAFETY: the caller's promise.
        let n = (unsafe { (named as *const u32).read_volatile() } as usize).min(ROOM);
        for (i, place) in places.iter_mut().enumerate().take(n) {
            let at = queue + i * EACH;
            // SAFETY: the caller's promise.
            *place = unsafe { ((at as *const [f32; 3]).read_volatile(), ((at + 16) as *const u32).read_volatile()) };
        }
        (places, n)
    }

    /// Before the table is emptied, on the thread that does it.
    unsafe extern "C" fn takes(_: *mut Regs) {
        static BEGAN: OnceLock<Instant> = OnceLock::new();
        let now = Instant::now();
        let now = now.saturating_duration_since(*BEGAN.get_or_init(|| now));
        // SAFETY: both of the image (or a test's), set before the hook was.
        let (places, n) = unsafe { read(NAMED_AT.load(Relaxed), QUEUE_AT.load(Relaxed)) };
        let line = AREAS.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|a| a.frame(&places[..n], now));
        if let Some(line) = line {
            tracing::info!("{line}");
        }
    }

    /// Has the function at `at` say when it begins, if all of it is `expected`.
    ///
    /// # Safety
    /// Mapped code of that length that no thread runs, its first [`MOVED`] bytes whole instructions that run anywhere; `named` and
    /// `queue` as [`read`] has them, for as long as the code runs.
    unsafe fn put(at: usize, expected: Hashed, named: usize, queue: usize) -> anyhow::Result<()> {
        // SAFETY: the caller's mapped code.
        let found = unsafe { std::slice::from_raw_parts(at as *const u8, expected.len()) }.to_vec();
        // (Not what is there: that would be the title's code in the log.)
        anyhow::ensure!(expected.is(&found), "the {} bytes at {at:#x} are not the ones expected", found.len());
        NAMED_AT.store(named, Relaxed);
        QUEUE_AT.store(queue, Relaxed);
        *AREAS.lock().unwrap_or_else(|e| e.into_inner()) = Some(Areas::default());
        // SAFETY: the caller's promise.
        unsafe { hook_entry(at, &found[..MOVED], takes) }
    }

    /// The switch at the title's start; the line to print, if it is on. `build`, `base` and `size` are the title's image's.
    ///
    /// # Safety
    /// The image is mapped as `base` and `size` say, and no thread of the title's runs yet.
    pub unsafe fn at_start(value: Option<&str>, build: &str, base: usize, size: u32) -> Option<String> {
        if !wanted(value) {
            return None;
        }
        if !build.eq_ignore_ascii_case(crate::pool_wait::KNOWN) || size as usize <= QUEUE + ROOM * EACH {
            return Some(format!("{SWITCH}=1: NOT placed, nothing written: its place is of another build of the title"));
        }
        // SAFETY: the caller's promise; inside the image, just checked.
        Some(match unsafe { put(base + TAKE, TAKE_BYTES, base + NAMED, base + QUEUE) } {
            Ok(()) => format!("{SWITCH}=1: placed (+{TAKE:#x}): the places the title's scripts ask it to load are noted; log only (the lines \"areas asked for\")"),
            Err(why) => format!("{SWITCH}=1: NOT placed, nothing written: {why:#}"),
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The thunk in code of ours, over a table of ours: what stands in it is read before the code runs, and by the clock.
        #[test]
        fn a_place_named_every_other_time_is_seen_through_the_thunk() {
            // Of our own: lea rax, [rcx + rcx + 1]; four of nothing; ret.
            let code = [0x48, 0x8D, 0x44, 0x09, 1, 0x0F, 0x1F, 0x40, 0, 0xC3];
            let at = crate::callhook::place(takes as *const () as usize, &code).unwrap();
            // SAFETY: the code above.
            let run: unsafe extern "C" fn(usize) -> usize = unsafe { std::mem::transmute(at) };
            let mut table = vec![0u32; ROOM * EACH / 4];
            for (i, x) in [(0, 100.0f32), (1, -900.0)] {
                table[i * EACH / 4] = x.to_bits();
                table[i * EACH / 4 + 4] = 7 + i as u32;
            }
            let named = AtomicUsize::new(0);
            // SAFETY: code and a table of ours; no other thread runs or writes them.
            unsafe {
                assert!(put(at, TAKE_BYTES_OF_TEN, &raw const named as usize, table.as_ptr() as usize).is_err());
                put(at, Hashed::of(&code), &raw const named as usize, table.as_ptr() as usize).unwrap();
                // The first in every frame, the second in every fourth, 2 ms a frame.
                for frame in 0..12 {
                    named.store(if frame % 4 == 0 { 2 } else { 1 }, Relaxed);
                    assert_eq!(run(5), 11);
                    let from = Instant::now();
                    while from.elapsed() < Duration::from_millis(2) {
                        std::hint::spin_loop();
                    }
                }
            }
            let areas = AREAS.lock().unwrap().take().unwrap();
            println!("{}", areas.line(Duration::from_millis(24)));
            let [first, second] = &areas.places[..] else { panic!("{} places", areas.places.len()) };
            assert_eq!((first.at, first.frames, first.back), (([100.0, 0.0, 0.0], 7), 12, 0));
            assert_eq!((second.at, second.frames, second.back, second.longest), (([-900.0, 0.0, 0.0], 8), 3, 2, 1));
            assert!(second.gaps[1] >= Duration::from_millis(8), "{:?}", second.gaps);
        }

        /// As long as the test's code, and not its hash.
        const TAKE_BYTES_OF_TEN: Hashed = Hashed::new(10, "5052515678892cc5");

        #[test]
        fn another_build_is_left_alone() {
            // SAFETY: refused before anything is read.
            unsafe {
                assert_eq!(at_start(None, crate::pool_wait::KNOWN, 0, u32::MAX), None);
                assert!(at_start(Some("1"), "00", 0, u32::MAX).is_some_and(|line| line.contains("nothing written")));
                assert!(at_start(Some("1"), crate::pool_wait::KNOWN, 0, 4096).is_some_and(|line| line.contains("nothing written")));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: Place = ([-1151.5, 394.7, -2.3], 0);

    #[test]
    fn off_unless_asked() {
        assert_eq!([None, Some(""), Some(" 0 "), Some("1")].map(wanted), [false, false, false, true]);
    }

    /// Florida's case at 40 frames a second: named in one frame of 16.
    #[test]
    fn a_place_that_comes_and_goes_is_told_from_one_that_stays_and_one_that_moves() {
        let mut areas = Areas::default();
        let mut line = None;
        for n in 0..=200u32 {
            let mut named = vec![([5.0, 5.0, 5.0], 1), ([n as f32, 0.0, 0.0], 2)];
            if n % 16 == 0 {
                named.push(FAR);
            }
            line = areas.frame(&named, Duration::from_millis(25) * n);
            assert_eq!(line.is_some(), n == 200, "{n}");
        }
        let line = line.unwrap();
        assert!(line.contains("(5.0 s, 201 frames): none in 0, 2.06 a frame; places 3: (-1152, 395, -2) no 0: in 13 frames, back 12 times, after 400 ms (400 to 400), the longest stay 1, moved 0 m;"), "{line}");
        assert!(line.contains("(5, 5, 5) no 1: in 201 frames, never back, the longest stay 201, moved 0 m"), "{line}");
        assert!(line.contains("no 2: in 201 frames, never back, the longest stay 201, moved 200 m"), "{line}");
        // The next window counts anew; the place is still known, and forgotten after a while.
        assert_eq!(areas.frame(&[FAR], Duration::from_millis(5200)), None);
        assert_eq!((areas.places[2].back, areas.frames), (1, 1));
        areas.frame(&[], Duration::from_secs(60));
        assert!(areas.places.is_empty());
    }

    #[test]
    fn no_more_places_are_followed_than_there_is_room_for() {
        let mut areas = Areas::default();
        for n in 0..200u32 {
            areas.frame(&[([n as f32 * 50.0, 0.0, 0.0], n)], Duration::from_millis(10) * n);
        }
        assert_eq!(areas.places.len(), FOLLOWED);
        assert_eq!(areas.frame(&[], Duration::from_millis(4999)), None);
        assert!(areas.frame(&[], Duration::from_secs(5)).unwrap().contains("none in 2,"));
    }
}
