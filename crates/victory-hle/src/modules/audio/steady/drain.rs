//! mac (`VICTORY_AUDIO_DRAIN=1`, off by default, only with
//! `VICTORY_AUDIO_STEADY=1`): a spatial buffer that stays full is let down
//! by one period.
//!
//! Wine's driver ticks the title's event every 10 ms and gives the ticks it
//! was late with all at once. The title writes a period for each, so a late
//! tick leaves the buffer (three periods, 30 ms) full for good: from then on
//! every update waits for room, 4 to 8 ms of each 10, and the title's mixer
//! stands meanwhile (the logs of 27 and 28 December 2026: silence 29 to 41 %
//! of a run; where the driver missed a tick and gave no other for it, it
//! fell at once from 39-66 % to 2-17 %, 8 times of 8).
//!
//! With the switch, when [`ROW`] updates one after another waited longer
//! than the threshold (3 ms; `=2` to `=9` name another), the wrapper takes
//! the title's next tick itself, after the update that is under way has
//! ended: the title writes one period less and the buffer has room again. No
//! sample is dropped. The output thread is held for up to [`TAKE_FOR`] then,
//! once, where it would have waited for that same tick.
//!
//! The host does not say how much its buffer holds, so it is reckoned here:
//! an update that waited for room began with the buffer full but for one
//! period, and from there on the writes add and the clock takes away. If the
//! buffer would have run dry since a tick was taken, by no more than the
//! period taken, that is put down to the switch; [`DRY_MOST`] of those within
//! [`DRY_WITHIN`] pause it for [`PAUSE`], and the [`PAUSES`]th time it is off
//! until the title ends. (Reckoned on the cautious side: the device takes
//! 10.7 ms at a time, so not every one was heard.)
//!
//! Not together with `WINMAC_TON_TAKT=2` or `TON_POLSTER_MS`: they make the
//! driver's buffer larger than the three periods reckoned with here, and
//! what is said to have run dry would be wrong.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Updates one after another that waited past the threshold before a tick is taken.
const ROW: u32 = 3;
/// How many periods the host's buffer holds (`winecoreaudio.drv` of 11.23: 1440 frames of 480).
const PERIODS: u32 = 3;
/// How long the tick to take is waited for: a period of 10 ms and a little.
pub(super) const TAKE_FOR: Duration = Duration::from_millis(11);
const DRY_MOST: usize = 10;
const DRY_WITHIN: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_secs(60);
const PAUSES: u32 = 3;
const LINE_EVERY: Duration = Duration::from_secs(10);

/// The threshold the switch's `text` asks for: none without it, an error for what is not 1 to 9.
pub(super) fn parse(text: Option<&str>) -> Result<Option<Duration>, ()> {
    match text.map(str::trim) {
        None | Some("" | "0") => Ok(None),
        Some("1") => Ok(Some(Duration::from_millis(3))),
        Some(n) => match n.parse::<u64>() {
            Ok(ms @ 2..=9) => Ok(Some(Duration::from_millis(ms))),
            _ => Err(()),
        },
    }
}

/// What the switch did about a buffer that ran dry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GaveWay {
    /// Paused for [`PAUSE`].
    Paused,
    /// Off until the title ends.
    Off,
}

/// Since the last line.
#[derive(Default)]
struct Counts {
    updates: u32,
    waited: u32,
    taken: u32,
    missed: u32,
    dry_ours: u32,
    dry_other: u32,
    /// What the buffer held before a write: the least, and the sum over `known`.
    least: Option<Duration>,
    sum: Duration,
    known: u32,
}

/// One stream's buffer as reckoned, and what is done about it. (Only
/// arithmetic: the clock and the event are the caller's.)
pub(super) struct Drain {
    threshold: Duration,
    /// Updates one after another that waited past the threshold.
    row: u32,
    /// When the buffer's content was last known, and what it was.
    held: Option<(Instant, Duration)>,
    /// A tick was taken and the buffer has not been full since.
    lowered: bool,
    /// When the buffer ran dry on the switch's account, within [`DRY_WITHIN`].
    dry: VecDeque<Instant>,
    paused_until: Option<Instant>,
    pauses: u32,
    off: bool,
    counts: Counts,
    said: Option<Instant>,
}

impl Drain {
    pub(super) fn new(threshold: Duration) -> Drain {
        Drain {
            threshold,
            row: 0,
            held: None,
            lowered: false,
            dry: VecDeque::new(),
            paused_until: None,
            pauses: 0,
            off: false,
            counts: Counts::default(),
            said: None,
        }
    }

    /// The stream was stopped or reset: nothing is known of its buffer.
    pub(super) fn forget(&mut self) {
        self.row = 0;
        self.held = None;
        self.lowered = false;
    }

    /// An update of one `period` went through at `now`, after waiting for
    /// room for `waited` (`None`: there was room at once).
    pub(super) fn began(&mut self, now: Instant, waited: Option<Duration>, period: Duration) -> Option<GaveWay> {
        self.counts.updates += 1;
        let mut gave_way = None;
        let long = waited.is_some_and(|w| w >= self.threshold);
        self.row = if long { self.row + 1 } else { 0 };
        if waited.is_some() {
            // Full but for the period there is room for now.
            self.held = Some((now, period * (PERIODS - 1)));
            self.lowered &= !long;
        } else if let Some((at, held)) = self.held {
            let gone = now.saturating_duration_since(at);
            self.held = Some((now, held.saturating_sub(gone)));
            if gone > held {
                if self.lowered && gone - held <= period {
                    self.counts.dry_ours += 1;
                    gave_way = self.ran_dry(now);
                } else {
                    self.counts.dry_other += 1;
                }
            }
        }
        if let Some((_, held)) = self.held {
            self.counts.least = Some(self.counts.least.map_or(held, |l| l.min(held)));
            self.counts.sum += held;
            self.counts.known += 1;
        }
        self.counts.waited += u32::from(long);
        gave_way
    }

    /// The buffer ran dry for want of the period taken.
    fn ran_dry(&mut self, now: Instant) -> Option<GaveWay> {
        if self.off || self.paused(now) {
            return None;
        }
        self.dry.push_back(now);
        while self.dry.front().is_some_and(|&t| now.saturating_duration_since(t) > DRY_WITHIN) {
            self.dry.pop_front();
        }
        if self.dry.len() < DRY_MOST {
            return None;
        }
        self.dry.clear();
        self.pauses += 1;
        if self.pauses >= PAUSES {
            self.off = true;
            return Some(GaveWay::Off);
        }
        self.paused_until = Some(now + PAUSE);
        Some(GaveWay::Paused)
    }

    fn paused(&self, now: Instant) -> bool {
        self.paused_until.is_some_and(|until| now < until)
    }

    /// The update of one `period` was written at `now`: whether the title's
    /// next tick is to be taken.
    pub(super) fn ended(&mut self, now: Instant, period: Duration) -> bool {
        if let Some((at, held)) = self.held {
            let held = held.saturating_sub(now.saturating_duration_since(at)) + period;
            self.held = Some((now, held.min(period * PERIODS)));
        }
        if self.row < ROW || self.off || self.paused(now) {
            return false;
        }
        self.row = 0;
        true
    }

    /// The tick was waited for: `got` it, or none came in time.
    pub(super) fn took(&mut self, got: bool) {
        if got {
            self.lowered = true;
            self.counts.taken += 1;
        } else {
            self.counts.missed += 1;
        }
    }

    /// The line, every [`LINE_EVERY`].
    pub(super) fn line(&mut self, now: Instant) -> Option<String> {
        let since = *self.said.get_or_insert(now);
        if now.saturating_duration_since(since) < LINE_EVERY {
            return None;
        }
        self.said = Some(now);
        let c = std::mem::take(&mut self.counts);
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let held = match c.least {
            Some(least) => format!("{:.1} ms at the least and {:.1} on the mean", ms(least), ms(c.sum / c.known.max(1))),
            None => "not known (never full yet)".into(),
        };
        let state = if self.off {
            "off until the title ends"
        } else if self.paused(now) {
            "paused"
        } else {
            "on"
        };
        Some(format!(
            "spatial buffer (VICTORY_AUDIO_DRAIN, 10 s): {state}; ticks taken {}, not come in time {}; updates {}, of them waited {} ms or \
             more for room {}; held before a write {held}; ran dry by no more than what was taken {}, otherwise {}; pauses so far {}",
            c.taken,
            c.missed,
            c.updates,
            self.threshold.as_millis(),
            c.waited,
            c.dry_ours,
            c.dry_other,
            self.pauses,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERIOD: Duration = Duration::from_millis(10);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_switch_is_read() {
        for off in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert_eq!(parse(off), Ok(None));
        }
        assert_eq!(parse(Some("1")), Ok(Some(ms(3))));
        assert_eq!(parse(Some("2")), Ok(Some(ms(2))));
        assert_eq!(parse(Some("9")), Ok(Some(ms(9))));
        for bad in ["10", "-1", "on", "3.5"] {
            assert_eq!(parse(Some(bad)), Err(()));
        }
    }

    /// An update that waited, begun and written at `now`: whether a tick is taken.
    fn full(d: &mut Drain, now: Instant, waited: u64) -> bool {
        assert_eq!(d.began(now, Some(ms(waited)), PERIOD), None);
        d.ended(now, PERIOD)
    }

    #[test]
    fn a_tick_is_taken_after_three_long_waits_one_after_another() {
        let (mut d, t) = (Drain::new(ms(3)), Instant::now());
        // Two long, one short, one with room at once: the row begins anew each time.
        for (n, waited) in [Some(5), Some(5), Some(2), Some(5), Some(5), None, Some(5), Some(3)].into_iter().enumerate() {
            assert_eq!(d.began(t + ms(10 * n as u64), waited.map(ms), PERIOD), None);
            assert!(!d.ended(t + ms(10 * n as u64), PERIOD), "update {n}");
        }
        assert!(full(&mut d, t + ms(80), 5));
        // And after that one three more are needed.
        assert!(!full(&mut d, t + ms(90), 5));
        assert!(!full(&mut d, t + ms(100), 5));
        assert!(full(&mut d, t + ms(110), 5));
    }

    /// Lets the buffer down: full three times, a tick taken, the next update 20 ms after the last.
    fn lowered(d: &mut Drain, t: Instant) -> Instant {
        assert!(!full(d, t, 5));
        assert!(!full(d, t + ms(10), 5));
        assert!(full(d, t + ms(20), 5));
        d.took(true);
        let now = t + ms(40);
        // 30 ms were held at 20; 10 are left.
        assert_eq!(d.began(now, None, PERIOD), None);
        assert_eq!(d.held, Some((now, ms(10))));
        assert!(!d.ended(now, PERIOD));
        assert_eq!(d.held, Some((now, ms(20))));
        now
    }

    #[test]
    fn a_dry_buffer_is_put_down_to_the_switch_only_if_the_tick_taken_would_have_held() {
        let (mut d, t) = (Drain::new(ms(3)), Instant::now());
        // Nothing taken yet: 35 ms after a full one is not ours.
        assert!(!full(&mut d, t, 1));
        d.began(t + ms(35), None, PERIOD);
        assert_eq!((d.counts.dry_ours, d.counts.dry_other), (0, 1));
        // 20 ms held after the tick was taken: 25 is ours, 35 is not.
        let now = lowered(&mut d, t + ms(100));
        d.began(now + ms(25), None, PERIOD);
        assert_eq!((d.counts.dry_ours, d.counts.dry_other), (1, 1));
        d.ended(now + ms(25), PERIOD);
        // 10 ms held now.
        d.began(now + ms(25 + 21), None, PERIOD);
        assert_eq!((d.counts.dry_ours, d.counts.dry_other), (1, 2));
        // Full again by itself: what was taken has been made up for.
        d.ended(now + ms(46), PERIOD);
        assert!(!full(&mut d, now + ms(60), 5));
        d.began(now + ms(60 + 35), None, PERIOD);
        assert_eq!((d.counts.dry_ours, d.counts.dry_other), (1, 3));
    }

    /// Runs the buffer dry on the switch's account ten times, 12 ms after a write each.
    fn dry_ten_times(d: &mut Drain, from: Instant) -> (Instant, Option<GaveWay>) {
        let mut now = lowered(d, from);
        now += ms(25);
        let mut last = d.began(now, None, PERIOD);
        d.ended(now, PERIOD);
        for _ in 1..DRY_MOST {
            assert_eq!(last, None);
            now += ms(12);
            last = d.began(now, None, PERIOD);
            d.ended(now, PERIOD);
        }
        (now, last)
    }

    #[test]
    fn it_gives_way_for_a_minute_and_the_third_time_for_good() {
        let (mut d, mut t) = (Drain::new(ms(3)), Instant::now());
        for _ in 1..PAUSES {
            let (now, gave_way) = dry_ten_times(&mut d, t);
            assert_eq!(gave_way, Some(GaveWay::Paused));
            // Paused: full for as long as it likes, nothing is taken.
            for n in 1..10 {
                assert!(!full(&mut d, now + ms(10 * n), 8));
            }
            t = now + PAUSE;
            d.forget();
        }
        let (now, gave_way) = dry_ten_times(&mut d, t);
        assert_eq!(gave_way, Some(GaveWay::Off));
        for n in 1..10 {
            assert!(!full(&mut d, now + PAUSE * 2 + ms(10 * n), 8));
        }
    }

    #[test]
    fn dry_buffers_far_apart_do_not_pause_it() {
        let (mut d, mut t) = (Drain::new(ms(3)), Instant::now());
        for _ in 0..DRY_MOST * 2 {
            let now = lowered(&mut d, t);
            assert_eq!(d.began(now + ms(25), None, PERIOD), None);
            t = now + ms(2_000);
            d.forget();
        }
        assert_eq!(d.pauses, 0);
    }

    #[test]
    fn a_stream_stopped_is_begun_anew() {
        let (mut d, t) = (Drain::new(ms(3)), Instant::now());
        full(&mut d, t, 5);
        full(&mut d, t + ms(10), 5);
        d.forget();
        // The gap says nothing of the buffer, and the row begins anew.
        d.began(t + ms(5_000), None, PERIOD);
        assert_eq!((d.counts.dry_ours, d.counts.dry_other), (0, 0));
        assert!(!full(&mut d, t + ms(5_010), 5));
        assert!(!full(&mut d, t + ms(5_020), 5));
        assert!(full(&mut d, t + ms(5_030), 5));
    }

    #[test]
    fn the_line_says_what_was_done() {
        let (mut d, t) = (Drain::new(ms(3)), Instant::now());
        assert_eq!(d.line(t), None);
        lowered(&mut d, t);
        d.took(false);
        assert_eq!(d.line(t + ms(9_999)), None);
        assert_eq!(
            d.line(t + ms(10_000)).unwrap(),
            "spatial buffer (VICTORY_AUDIO_DRAIN, 10 s): on; ticks taken 1, not come in time 1; updates 4, of them waited 3 ms or \
             more for room 3; held before a write 10.0 ms at the least and 17.5 on the mean; ran dry by no more than what was taken 0, \
             otherwise 0; pauses so far 0"
        );
        assert!(d.line(t + ms(20_000)).unwrap().contains("not known (never full yet)"));
    }
}
