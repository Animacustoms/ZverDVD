//! mac: `VICTORY_DISK_ROOM_MS=<ms>` (off by default): how long the title waits at most for what a disk has free.
//!
//! Wine 12 asks macOS for it (`kCFURLVolumeAvailableCapacityForImportantUsageKey`) and waits. Mostly that takes less than a
//! millisecond, but WinMac's pull request 908 has seen it take more than a minute; the title draws nothing until the answer
//! is there. There the fix is in Wine. Here the question is asked on a thread of its own, and the title gets the answer if
//! it comes in time, else the last one to the same question, else [`GUESS`]. The idea is theirs (GPL-3.0-or-later), the
//! code is not.
//!
//! `VICTORY_DISK_ROOM_SLOW=<ms>`, for tests: the host's answer takes that much longer, with the switch and without it.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// What the host said: its return value, the last error, and what it wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Answer {
    pub ok: i32,
    pub error: u32,
    pub values: [u64; 4],
}

/// What is said to be free where the host has said nothing yet, in bytes, and the size of the disk with it.
pub(crate) const GUESS: [u64; 2] = [32 << 30, 512 << 30];

/// A question: which function, and the path.
type Key = (u8, Vec<u16>);

#[derive(Default)]
struct Asked {
    /// The last answer that was one (`ok`).
    last: Option<Answer>,
    /// The newest answer, and how many there have been.
    newest: Option<Answer>,
    answers: u64,
    /// Whether a thread waits for the host now, and since when.
    asking: bool,
    since: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Room {
    asked: Mutex<HashMap<Key, Asked>>,
    answered: Condvar,
}

/// Where an answer is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum From {
    Host,
    Last,
    Guess,
}

impl Room {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Asked>> {
        self.asked.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The host's answer to `key` if it is there within `most`, or the last one, or `guess`. One thread asks at a time for
    /// each question; whoever asks meanwhile waits for the same answer.
    pub(crate) fn ask(self: &Arc<Self>, key: Key, most: Duration, guess: [u64; 4], host: impl FnOnce() -> Answer + Send + 'static) -> (Answer, From) {
        let mut until = Instant::now() + most;
        let mut all = self.lock();
        let entry = all.entry(key.clone()).or_default();
        let before = entry.answers;
        if !entry.asking {
            entry.asking = true;
            entry.since = Some(Instant::now());
            let (room, of) = (Arc::clone(self), key.clone());
            drop(all);
            let asker = std::thread::Builder::new().name("victory disk room".into()).spawn(move || {
                let answer = host();
                let mut all = room.lock();
                let entry = all.entry(of).or_default();
                entry.asking = false;
                entry.answers += 1;
                entry.newest = Some(answer);
                if answer.ok != 0 {
                    entry.last = Some(answer);
                }
                drop(all);
                room.answered.notify_all();
            });
            all = self.lock();
            if asker.is_err() {
                all.entry(key.clone()).or_default().asking = false;
            }
        } else if let Some(since) = entry.since {
            // The host is late as it is: nobody waits the whole time for it again.
            until = since + most;
        }
        loop {
            let entry = all.entry(key.clone()).or_default();
            if entry.answers != before
                && let Some(newest) = entry.newest
            {
                return (newest, From::Host);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || !entry.asking {
                return match entry.last {
                    Some(last) => (last, From::Last),
                    None => (Answer { ok: 1, error: 0, values: guess }, From::Guess),
                };
            }
            all = self.answered.wait_timeout(all, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse().ok().filter(|&n| n > 0)
}

/// The most a question waits, where the switch is on.
fn most() -> Option<Duration> {
    static MOST: OnceLock<Option<Duration>> = OnceLock::new();
    *MOST.get_or_init(|| {
        let ms = number("VICTORY_DISK_ROOM_MS")?;
        tracing::info!("VICTORY_DISK_ROOM_MS={ms}: the title waits that long at most for what a disk has free");
        Some(Duration::from_millis(ms))
    })
}

/// `VICTORY_DISK_ROOM_SLOW`.
fn slow() {
    static SLOW: OnceLock<Option<u64>> = OnceLock::new();
    if let Some(ms) = *SLOW.get_or_init(|| number("VICTORY_DISK_ROOM_SLOW")) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

/// `host` answers the question `which` about `path`, within the time the switch gives it; without the switch, whenever it
/// does.
pub(crate) fn within(which: u8, path: &[u16], guess: [u64; 4], host: impl FnOnce() -> Answer + Send + 'static) -> Answer {
    static ROOM: OnceLock<Arc<Room>> = OnceLock::new();
    static LATE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let host = move || {
        slow();
        host()
    };
    let Some(most) = most() else { return host() };
    let began = Instant::now();
    let (answer, from) = ROOM.get_or_init(Default::default).ask((which, path.to_vec()), most, guess, host);
    if from != From::Host {
        let late = LATE.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if late.is_power_of_two() {
            tracing::info!(late, ?from, values = ?answer.values, "VICTORY_DISK_ROOM_MS: macOS had not said what the disk has free after {:.0} ms; the title goes on", began.elapsed().as_secs_f64() * 1e3);
        }
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(n: u64) -> Answer {
        Answer { ok: 1, error: 0, values: [n; 4] }
    }

    #[test]
    fn an_answer_in_time_is_the_hosts() {
        let room = Arc::new(Room::default());
        let most = Duration::from_secs(5);
        assert_eq!(room.ask((0, vec![1]), most, [9; 4], || said(3)), (said(3), From::Host));
        // Each question is asked anew, and a refusal is passed on.
        assert_eq!(room.ask((0, vec![1]), most, [9; 4], || said(4)), (said(4), From::Host));
        let no = Answer { ok: 0, error: 3, values: [0; 4] };
        assert_eq!(room.ask((0, vec![1]), most, [9; 4], move || no), (no, From::Host));
    }

    #[test]
    fn a_late_answer_holds_nobody_up_and_is_there_for_the_next() {
        let room = Arc::new(Room::default());
        let (short, long) = (Duration::from_millis(30), Duration::from_millis(400));
        let began = Instant::now();
        let slow = move || {
            std::thread::sleep(long);
            said(5)
        };
        assert_eq!(room.ask((0, vec![1]), short, [9; 4], slow), (said(9), From::Guess));
        // While that one is asked no second thread is.
        assert_eq!(room.ask((0, vec![1]), short, [9; 4], || panic!("asked twice")), (said(9), From::Guess));
        assert!(began.elapsed() < long, "{:?}", began.elapsed());
        // Another question does not wait for it.
        assert_eq!(room.ask((1, vec![1]), long, [9; 4], || said(6)), (said(6), From::Host));
        std::thread::sleep(long);
        assert_eq!(room.ask((0, vec![1]), short, [9; 4], slow), (said(5), From::Last));
    }

    #[test]
    fn many_at_once_get_one_answer() {
        let room = Arc::new(Room::default());
        let asked = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let all: Vec<_> = (0..16)
            .map(|_| {
                let (room, asked) = (Arc::clone(&room), Arc::clone(&asked));
                std::thread::spawn(move || {
                    room.ask((0, vec![]), Duration::from_secs(5), [9; 4], move || {
                        asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(200));
                        said(7)
                    })
                })
            })
            .collect();
        assert!(all.into_iter().all(|t| t.join().unwrap() == (said(7), From::Host)));
        assert!(asked.load(std::sync::atomic::Ordering::Relaxed) <= 2);
    }
}
