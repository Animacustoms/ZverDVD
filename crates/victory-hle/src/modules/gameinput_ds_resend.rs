//! `VICTORY_DS_RESEND=1` (off by default): an output report of a PlayStation
//! pad that did not go out is sent again until it does. Without it the state
//! counts as sent before it is written, so a stop that was lost leaves the
//! motors running until the title asks for something else.
//!
//! From larp-macos e71c3325 (`crates/larp-hle/src/modules/gameinput/
//! playstation.rs`, `Output`, GPL-3.0-or-later).

use std::time::{Duration, Instant};

use super::Sony;
use super::effects::{self, Triggers};

/// The rest before the same state is tried again: a try can hold the pad's
/// reader up for `host::WRITE_MS`, and with it the pad's input. Counted from
/// the end of the failed try, doubled at each failure in a row.
const AFTER: Duration = Duration::from_millis(50);
const MOST: Duration = Duration::from_secs(5);

/// `VICTORY_DS_RESEND=1`.
pub(super) fn wanted() -> bool {
    // Read once a run: it is asked at every report of the pad.
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_DS_RESEND").is_ok_and(|v| v.trim() == "1"))
}

/// The motors, the trigger effects and the light bar.
pub(super) type State = ((u16, u16), Triggers, Option<[u8; 3]>);

/// What a pad was sent, and what it is still owed.
pub(super) struct Owed {
    pad: Sony,
    bluetooth: bool,
    /// The device's output report length.
    length: usize,
    /// The state of the last report that went out.
    sent: State,
    /// The reports in a row that did not go out, the state the last of them
    /// asked for, and when that state is tried again.
    failed: u32,
    tried: State,
    again: Option<Instant>,
    /// The reports of the connection that did not go out, and the states that
    /// went out at a later try: for the log.
    pub(super) lost: u32,
    pub(super) late: u32,
}

impl Owed {
    /// Trigger effects nobody knows: as if one were set, so that the next
    /// report releases both triggers by name.
    const UNKNOWN: Triggers = Triggers {
        left: [0xFF; 11],
        right: [0xFF; 11],
    };

    /// A new connection, its motors still. `released`: the report that
    /// releases both triggers went out.
    pub(super) fn new(pad: Sony, bluetooth: bool, length: usize, released: bool) -> Self {
        let triggers = if released {
            Triggers::default()
        } else {
            Self::UNKNOWN
        };
        let sent = ((0, 0), triggers, None);
        Owed {
            pad,
            bluetooth,
            length,
            sent,
            failed: 0,
            tried: sent,
            again: None,
            lost: 0,
            late: 0,
        }
    }

    /// Sends the state the title wants through `write` (`false`: the report
    /// did not go out) when the pad was not sent it yet. `None`: nothing was
    /// written; else whether the report went out.
    ///
    /// The pad may have taken a report that did not go out all the same, so
    /// the next state is owed even where it is the one sent before: a stop is
    /// never left out. The same state rests first, another goes at once.
    pub(super) fn sync(
        &mut self,
        wanted: State,
        clock: impl Fn() -> Instant,
        write: impl FnOnce(&[u8]) -> bool,
    ) -> Option<bool> {
        let (motors, triggers, lightbar) = wanted;
        let new_lightbar = lightbar.is_some() && lightbar != self.sent.2;
        let changed = motors != self.sent.0 || triggers != self.sent.1 || new_lightbar;
        match self.again {
            Some(at) if wanted == self.tried && clock() < at => return None,
            None if !changed => return None,
            _ => {}
        }
        let has = if self.again.is_some() {
            Self::UNKNOWN
        } else {
            self.sent.1
        };
        let outgoing = effects::transition(has, triggers);
        let report = effects::output_report(
            self.pad,
            self.bluetooth,
            self.length,
            motors,
            outgoing,
            lightbar,
        );
        let out = write(&report);
        if out {
            self.late += u32::from(self.again.is_some() && wanted == self.tried);
            self.sent = wanted;
            self.failed = 0;
            self.again = None;
        } else {
            self.lost = self.lost.saturating_add(1);
            let rest = AFTER.saturating_mul(1 << self.failed.min(16)).min(MOST);
            self.failed = self.failed.saturating_add(1);
            self.tried = wanted;
            self.again = Some(clock() + rest);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Triggers = Triggers {
        left: [0; 11],
        right: [0; 11],
    };

    fn ds4() -> Owed {
        Owed::new(Sony::DualShock4, false, 32, true)
    }

    /// One [`Owed::sync`] at `at`: what it returned and the report it wrote.
    fn sync(
        owed: &mut Owed,
        motors: (u16, u16),
        triggers: Triggers,
        at: Instant,
        works: bool,
    ) -> (Option<bool>, Option<Vec<u8>>) {
        let mut wrote = None;
        let went = owed.sync(
            (motors, triggers, None),
            || at,
            |report| {
                wrote = Some(report.to_vec());
                works
            },
        );
        (went, wrote)
    }

    /// The light and the heavy motor of a DualShock 4's USB report.
    fn motors(report: &Option<Vec<u8>>) -> Option<(u8, u8)> {
        report.as_ref().map(|r| (r[4], r[5]))
    }

    #[test]
    fn a_report_that_did_not_go_out_is_sent_again_after_a_rest() {
        let t0 = Instant::now();
        let mut owed = ds4();
        assert_eq!(sync(&mut owed, (0, 0), IDLE, t0, true), (None, None));
        let (went, first) = sync(&mut owed, (512, 0), IDLE, t0, false);
        assert_eq!((went, motors(&first)), (Some(false), Some((0, 2))));
        let early = t0 + AFTER / 2;
        assert_eq!(
            sync(&mut owed, (512, 0), IDLE, early, true),
            (None, None),
            "the pad's next input report is not held up"
        );
        let t1 = t0 + AFTER;
        let again = sync(&mut owed, (512, 0), IDLE, t1, false);
        assert_eq!(again.0, Some(false));
        assert_eq!(motors(&again.1), Some((0, 2)));
        assert_eq!(
            sync(&mut owed, (512, 0), IDLE, t1 + AFTER, true),
            (None, None),
            "the second rest is twice as long"
        );
        let last = sync(&mut owed, (512, 0), IDLE, t1 + AFTER * 2, true);
        assert_eq!((last.0, motors(&last.1)), (Some(true), Some((0, 2))));
        assert_eq!(
            sync(&mut owed, (512, 0), IDLE, t1 + MOST, true),
            (None, None),
            "sent once"
        );
        assert_eq!((owed.lost, owed.late), (2, 1), "for the log");
        // Another state after a lost one is no second try of it.
        sync(&mut owed, (0, 0), IDLE, t1 + MOST, false);
        sync(&mut owed, (512, 0), IDLE, t1 + MOST, true);
        assert_eq!((owed.lost, owed.late), (3, 1));
    }

    #[test]
    fn a_stop_is_never_left_out() {
        let t0 = Instant::now();
        for start_works in [true, false] {
            let mut owed = ds4();
            let start = sync(&mut owed, (512, 0), IDLE, t0, start_works);
            assert_eq!(start.0, Some(start_works));
            // At once, and even where the pad was last sent a stop.
            let stop = sync(&mut owed, (0, 0), IDLE, t0, false);
            assert_eq!(
                (stop.0, motors(&stop.1)),
                (Some(false), Some((0, 0))),
                "the start went out: {start_works}"
            );
            let later = t0 + MOST;
            let again = sync(&mut owed, (0, 0), IDLE, later, true);
            assert_eq!((again.0, motors(&again.1)), (Some(true), Some((0, 0))));
            let after = sync(&mut owed, (0, 0), IDLE, later + MOST, true);
            assert_eq!(after, (None, None));
        }
    }

    #[test]
    fn the_rest_starts_when_the_failed_write_ends() {
        const SLOW: Duration = Duration::from_millis(100);
        const TICK: Duration = Duration::from_millis(1);
        let clock = std::cell::Cell::new(Instant::now());
        let mut owed = ds4();
        let mut slow = |motors| {
            owed.sync(
                (motors, IDLE, None),
                || clock.get(),
                |_| {
                    clock.set(clock.get() + SLOW);
                    false
                },
            )
        };
        for rest in [AFTER, AFTER * 2] {
            assert_eq!(slow((512, 0)), Some(false));
            let ended = clock.get();
            assert_eq!(slow((512, 0)), None, "tried again with no rest");
            clock.set(ended + rest - TICK);
            assert_eq!(slow((512, 0)), None, "tried again before {rest:?}");
            clock.set(ended + rest);
        }
        assert_eq!(slow((512, 0)), Some(false));
        assert_eq!(slow((0, 0)), Some(false), "a stop does not rest");
    }

    #[test]
    fn a_trigger_effect_that_may_have_reached_the_pad_is_released() {
        let t0 = Instant::now();
        let mut pull = IDLE;
        pull.right = [0x21, 0xFF, 0x03, 1, 1, 1, 1, 0, 0, 0, 0];
        for works in [true, false] {
            let mut owed = Owed::new(Sony::DualSense, false, 48, true);
            let set = sync(&mut owed, (0, 0), pull, t0, works)
                .1
                .expect("a report");
            assert_eq!(set[11..22], pull.right);
            let (went, off) = sync(&mut owed, (0, 0), IDLE, t0, true);
            assert_eq!(went, Some(true));
            assert_eq!(
                off.expect("a report")[11..22],
                effects::effect_off(),
                "went out: {works}"
            );
        }
        // The release at the start that did not go out is owed too.
        let mut owed = Owed::new(Sony::DualSense, false, 48, false);
        let off = sync(&mut owed, (0, 0), IDLE, t0, true).1.expect("a report");
        assert_eq!(off[11..22], effects::effect_off());
    }

    #[test]
    fn a_pad_that_takes_no_report_is_tried_less_and_less_often() {
        let t0 = Instant::now();
        let mut owed = Owed::new(Sony::DualSense, false, 48, true);
        let mut tries = 0;
        for ms in (0..60_000).step_by(4) {
            let at = t0 + Duration::from_millis(ms);
            let went = owed.sync(((1, 1), IDLE, Some([1, 2, 3])), || at, |_| false);
            tries += u32::from(went.is_some());
        }
        assert!((15..=20).contains(&tries), "{tries} tries in a minute");
    }
}
