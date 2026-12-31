//! mac: a probe of what a millisecond of work costs a frame (`VICTORY_BALLAST=<ms>`, off by default; the measurement Margaret asked for
//! in her plan of 30 December 2026). Not for play, and not a run to measure the speed by.
//!
//! A thread of ours works for so many milliseconds a frame and nobody waits for it. If no core is free and a frame is as long as
//! the whole process's work over the cores it has, the frame grows by the ballast over those cores (20 ms: about 2.4). If a chain
//! of jobs holds the frame, it grows by less. So it tells what any work taken off any thread is worth.
//!
//! **The work is time on a core**, by macOS's own count of the thread ([`crate::metal::thread_cpu_ns`]), not time by the clock: a
//! thread that waits for a core has not worked. Where macOS does not give that count the ballast does not run, and says so.
//!
//! **Its priority is that of the title's job pool** ([`LEVEL`]): 40, timeshared, what Wine makes of the highest the title gives its 13
//! pool threads, so macOS lowers it for the time it runs as it does them, and 20 ms a frame is about what one of them works (231 ms
//! over 13, 28 December). It is a fourteenth of them that brings nothing. At the normal 31 it would stand behind the pool and take
//! from it only what is left over: a small answer whatever the truth. At the recording threads' 41, not lowered, it would push
//! those off their cores, on which the frame may wait for its own reasons: a large answer that says nothing of the rest.
//!
//! A present in half B owes it a frame's work. What it has not done when the next comes it still owes, up to [`OWED`] frames; more is
//! left out and counted, and at half A it stops. With `VICTORY_METAL_AB=ballast` it works in every other 64 frames (half B; "ab
//! frames" has the times), else in all. The line every 5 s has what it really did: with less than was asked the answer is of less.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const SWITCH: &str = "VICTORY_BALLAST";
/// macOS's priority of the title's pool threads.
const LEVEL: u8 = 40;
/// Frames' work it may be behind with.
const OWED: u64 = 2;
/// Between two looks at the thread's time.
const PIECE: Duration = Duration::from_micros(100);
const EVERY: Duration = Duration::from_secs(5);

/// The switch's value: ms a frame, 1 to 200; `Err`: not a value of its.
fn parse(value: Option<&str>) -> Result<Option<u64>, ()> {
    match value.map(str::trim) {
        None | Some("" | "0") => Ok(None),
        Some(v) => v.parse().ok().filter(|ms| (1..=200).contains(ms)).map(Some).ok_or(()),
    }
}

/// What it owes, in ns, and what was left out.
#[derive(Default)]
struct Debt {
    ns: u64,
    left_out: u64,
}

impl Debt {
    /// A frame begins: `with` the ballast or not.
    fn frame(&mut self, with: bool, each: u64) {
        if !with {
            self.left_out += self.ns;
            self.ns = 0;
            return;
        }
        let all = self.ns + each;
        self.ns = all.min(OWED * each);
        self.left_out += all - self.ns;
    }
}

struct Ballast {
    debt: Mutex<Debt>,
    owes: Condvar,
    each: u64,
    halves: bool,
}

/// Of the window: time on a core, the clock's time it took, and frames with and without.
static WORKED: AtomicU64 = AtomicU64::new(0);
static TOOK: AtomicU64 = AtomicU64::new(0);
static FRAMES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

impl Ballast {
    /// Pays off what is owed at `clock`, the thread's time on a core in ns; `false`: the clock went silent.
    fn work(&self, clock: impl Fn() -> Option<u64>) -> bool {
        let Some(mut before) = clock() else { return false };
        loop {
            let mut debt = self.debt.lock().unwrap_or_else(|e| e.into_inner());
            if debt.ns == 0 {
                return true;
            }
            drop(debt);
            let began = Instant::now();
            while began.elapsed() < PIECE {
                std::hint::spin_loop();
            }
            let Some(now) = clock() else { return false };
            let did = now.saturating_sub(before);
            before = now;
            WORKED.fetch_add(did, Relaxed);
            TOOK.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
            debt = self.debt.lock().unwrap_or_else(|e| e.into_inner());
            debt.ns = debt.ns.saturating_sub(did);
        }
    }

    fn wait(&self) {
        let debt = self.debt.lock().unwrap_or_else(|e| e.into_inner());
        drop(self.owes.wait_while(debt, |d| d.ns == 0).unwrap_or_else(|e| e.into_inner()));
    }

    fn frame(&self, b: bool) {
        let with = b || !self.halves;
        FRAMES[usize::from(with)].fetch_add(1, Relaxed);
        self.debt.lock().unwrap_or_else(|e| e.into_inner()).frame(with, self.each);
        if with {
            self.owes.notify_one();
        }
    }
}

fn line(secs: f64, each: u64, frames: [u64; 2], worked: u64, took: u64, left_out: u64) -> String {
    let ms = |ns: u64| ns as f64 / 1e6;
    let [without, with] = frames;
    format!(
        "{SWITCH}={} ({secs:.1} s): in {with} frames with it {:.2} ms of work a frame on a core, {:.2} by the clock; left out {:.1} ms; {without} frames without",
        each / 1_000_000,
        ms(worked) / with.max(1) as f64,
        ms(took) / with.max(1) as f64,
        ms(left_out),
    )
}

/// Made at the first present, with its thread.
fn ballast() -> Option<&'static Ballast> {
    static BALLAST: OnceLock<Option<Ballast>> = OnceLock::new();
    static STARTED: OnceLock<()> = OnceLock::new();
    let ballast = BALLAST
        .get_or_init(|| {
            let halves = std::env::var("VICTORY_METAL_AB").is_ok_and(|ab| ab.trim() == "ballast");
            let value = std::env::var(SWITCH).ok();
            let ms = match parse(value.as_deref()) {
                Ok(Some(ms)) => ms,
                Ok(None) => {
                    if halves {
                        tracing::warn!("VICTORY_METAL_AB=ballast does nothing: {SWITCH} is not set");
                    }
                    return None;
                }
                Err(()) => {
                    tracing::warn!(value, "{SWITCH}: not 1 to 200 (ms a frame); no ballast");
                    return None;
                }
            };
            Some(Ballast { debt: Mutex::default(), owes: Condvar::new(), each: ms * 1_000_000, halves })
        })
        .as_ref()?;
    STARTED.get_or_init(|| {
        if let Err(why) = std::thread::Builder::new().name("victory ballast".into()).spawn(move || run(ballast)) {
            tracing::warn!(%why, "{SWITCH}: no thread for it; no ballast");
        }
    });
    Some(ballast)
}

fn run(ballast: &'static Ballast) {
    let set = crate::thread_class::set_current(LEVEL);
    let known = crate::metal::thread_cpu();
    // (Each plus 1; 0 not known.)
    let level = known.map(|[_, base, now]| [base, now].map(|p| p as i64 - 1));
    if known.is_none() {
        tracing::warn!("{SWITCH}: macOS does not say how long the thread runs: NO BALLAST in this run");
        return;
    }
    tracing::info!(
        "{SWITCH}={}: a thread nobody waits for works so many ms a frame on a core{}; its priority: asked {LEVEL}, given {set}, macOS has {level:?} (base, now)",
        ballast.each / 1_000_000,
        if ballast.halves { ", in half B alone" } else { ", in every frame" }
    );
    loop {
        ballast.wait();
        if !ballast.work(crate::metal::thread_cpu_ns) {
            tracing::warn!("{SWITCH}: macOS no longer says how long the thread runs: NO BALLAST from here on");
            return;
        }
    }
}

/// A frame was presented; it is of half B or not. (One load without the switch.)
pub(crate) fn presented(b: bool) {
    let Some(ballast) = ballast() else { return };
    ballast.frame(b);
    static SAID: Mutex<Option<Instant>> = Mutex::new(None);
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let since = now.duration_since(*said.get_or_insert(now));
    if since < EVERY {
        return;
    }
    *said = Some(now);
    drop(said);
    let left_out = std::mem::take(&mut ballast.debt.lock().unwrap_or_else(|e| e.into_inner()).left_out);
    let frames = FRAMES.each_ref().map(|n| n.swap(0, Relaxed));
    tracing::info!("{}", line(since.as_secs_f64(), ballast.each, frames, WORKED.swap(0, Relaxed), TOOK.swap(0, Relaxed), left_out));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn milliseconds_turn_it_on() {
        assert_eq!([None, Some(""), Some("0"), Some(" 20 ")].map(parse), [Ok(None), Ok(None), Ok(None), Ok(Some(20))]);
        assert_eq!([Some("201"), Some("on"), Some("-1")].map(parse), [Err(()); 3]);
    }

    #[test]
    fn a_thread_that_is_behind_owes_two_frames_at_most_and_none_in_half_a() {
        let mut debt = Debt::default();
        (0..3).for_each(|_| debt.frame(true, 20));
        assert_eq!((debt.ns, debt.left_out), (40, 20));
        debt.frame(false, 20);
        assert_eq!((debt.ns, debt.left_out), (0, 60));
        debt.frame(true, 20);
        assert_eq!((debt.ns, debt.left_out), (20, 60));
    }

    #[test]
    fn the_line_has_the_work_of_the_frames_with_it() {
        let line = line(5.0, 20_000_000, [50, 50], 1_000_000_000, 1_250_000_000, 3_000_000);
        assert!(line.contains("=20 (5.0 s): in 50 frames with it 20.00 ms of work a frame on a core, 25.00 by the clock; left out 3.0 ms; 50 frames without"), "{line}");
    }

    /// A thread that got a core half of the time works till it has had what is owed, twice as long by the clock.
    #[test]
    fn what_is_owed_is_time_on_a_core() {
        let ballast = Ballast { debt: Mutex::new(Debt { ns: 3_000_000, left_out: 0 }), owes: Condvar::new(), each: 3_000_000, halves: false };
        let began = Instant::now();
        assert!(ballast.work(|| Some(began.elapsed().as_nanos() as u64 / 2)));
        assert!(began.elapsed() >= Duration::from_micros(5_900), "{:?}", began.elapsed());
        assert!(!ballast.work(|| None));
    }

    /// With the Metal bridge, on whatever processor this runs: ten frames' work by macOS's own count, at the pool's level.
    #[test]
    fn it_works_on_a_core_for_what_was_asked() {
        std::thread::spawn(|| {
            let set = crate::thread_class::set_current(LEVEL);
            let (Some([before, base, _]), true) = (crate::metal::thread_cpu(), crate::metal::on()) else {
                println!("SKIPPED it_works_on_a_core_for_what_was_asked: no Metal bridge");
                return;
            };
            let ballast = Ballast { debt: Mutex::default(), owes: Condvar::new(), each: 20_000_000, halves: true };
            let began = Instant::now();
            for _ in 0..10 {
                ballast.frame(true);
                ballast.wait();
                assert!(ballast.work(crate::metal::thread_cpu_ns));
            }
            ballast.frame(false);
            let clock = began.elapsed().as_secs_f64() * 1e3;
            let worked = (crate::metal::thread_cpu().unwrap()[0] - before) as f64 / 1e6;
            println!("RAN it_works_on_a_core_for_what_was_asked: 10 frames of 20 ms: {worked:.1} ms on a core, {clock:.1} by the clock; level set {set}, macOS's base {}", base as i64 - 1);
            assert!((200.0..230.0).contains(&worked), "{worked}");
            assert!(set && base == u64::from(LEVEL) + 1, "{base}");
        })
        .join()
        .unwrap();
    }
}
