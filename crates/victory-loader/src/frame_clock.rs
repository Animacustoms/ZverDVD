//! mac: does the title's time keep to the clock when its frames are shorter
//! than the 33.3 ms it was made for (`VICTORY_FRAME_HZ`, `victory-gpu`'s
//! `frame`)? Log only, and only with that switch: a line every 5 s.
//!
//! The title advances its timers by the frame's real time, 1/15 s at most, and
//! by a least step: with the byte at [`LEAST_BYTE`] set that is the float at
//! [`LEAST_WITH`] (1/30 s in the file), without it the one at [`LEAST_WITHOUT`]
//! (1/3000 s): `time_step` has where that was read. Were the byte set, the
//! title's time would run ahead of the clock above 30 frames a second.
//! (The title writes the first of the two itself, one over a rate: at 60 frames
//! a second it may be 1/60, and then nothing runs ahead. An address is not to be
//! believed where the line has 0, no number or one far from 4 to 100 ms there, or
//! other than 0.33 ms for the second.) The line has what is needed to see it: how long the game timer (`rush::clock`) went in
//! 5 s of the clock, by how much it got ahead in all, the frames, and in how
//! many of the looks the byte was set.
//!
//! A thread of its own reads the title's memory every 20 ms, as `pause_watch`
//! does; nothing is written, and no thread of the title's runs any code of it.
//! In a pause, in loading and in slow motion the timer falls behind: that is the title's own.
//!
//! Only offsets of the build are stored here (docs/asset-policy.md).
#![cfg_attr(not(windows), allow(dead_code))]

/// The switch whose use this looks at.
pub const SWITCH: &str = "VICTORY_FRAME_HZ";

const LEAST_BYTE: usize = 0x0745_3cc0;
const LEAST_WITH: usize = 0x0684_9844;
const LEAST_WITHOUT: usize = 0x0684_7660;

const PERIOD_MS: u64 = 20;
/// Between two lines (s).
const EVERY: f64 = 5.;
/// The timer this much (ms) over the clock in a line's time, or less, is even:
/// the timer moves by whole frames.
const EVEN: f64 = 100.;

/// Whether the switch's value is one that `victory-gpu`'s `frame` takes.
pub fn wanted(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim().parse::<u32>().is_ok_and(|hz| (10..=240).contains(&hz)))
}

/// One look.
#[derive(Clone, Copy, Debug)]
struct Look {
    /// Seconds from the start of the looks.
    wall: f64,
    frame: u32,
    /// The game timer (ms).
    timer: u32,
    /// The byte at [`LEAST_BYTE`].
    byte: u8,
    /// The least steps (s) with the byte and without.
    least: [f32; 2],
}

#[derive(Default)]
struct Tracker {
    first: Option<Look>,
    looks: u32,
    set: u32,
    /// What the timer got ahead of the clock in all (ms), the lines in which it
    /// fell behind left out: a pause does not hide it.
    ahead: f64,
}

impl Tracker {
    /// The line, when it is time for one.
    fn look(&mut self, now: Look) -> Option<String> {
        let first = *self.first.get_or_insert(now);
        self.looks += 1;
        self.set += u32::from(now.byte != 0);
        let wall = (now.wall - first.wall) * 1e3;
        if wall < EVERY * 1e3 {
            return None;
        }
        // (A timer the title set anew goes back, or far on.)
        let made = f64::from(now.timer.wrapping_sub(first.timer) as i32);
        let went = if (0. ..=wall * 20.).contains(&made) {
            let over = made - wall;
            self.ahead += if over > EVEN { over } else { 0. };
            format!("the title's game timer went {made:.0} ms in {wall:.0} ms of the clock (x{:.3})", made / wall)
        } else {
            "the title's game timer was set anew".to_owned()
        };
        let frames = now.frame.wrapping_sub(first.frame);
        let line = format!(
            "frame clock: {went}; ahead of the clock in all {:.0} ms; {frames} frames, {:.1} a second; the least step's byte was {} at the last look, set in {} of {} looks (the least step with it {:.2} ms, without {:.2})",
            self.ahead,
            f64::from(frames) / wall * 1e3,
            now.byte,
            self.set,
            self.looks,
            now.least[0] * 1e3,
            now.least[1] * 1e3,
        );
        (self.first, self.looks, self.set) = (Some(now), 0, 0);
        Some(line)
    }
}

/// Starts the looks if the switch is on; what to say at the start. `build`,
/// `base` and `size` are the title's image's.
#[cfg(windows)]
pub fn at_start(value: Option<&str>, build: &str, base: usize, size: u32) -> Option<String> {
    use crate::rush::clock::{GAME_TIMER, GAME_TIMER_SITE};
    if !wanted(value) {
        return None;
    }
    let (site, expected) = GAME_TIMER_SITE;
    // SAFETY: the image is mapped, and the site is inside it (looked at first).
    let known = build.eq_ignore_ascii_case(crate::pause_watch::KNOWN)
        && size as usize >= GAME_TIMER + 0x1000
        && unsafe { std::slice::from_raw_parts((base + site) as *const u8, expected.len()) } == expected;
    if !known {
        return Some("not started: its addresses are of another build of the title".to_owned());
    }
    let started = std::thread::Builder::new().name("victory frame clock".into()).spawn(move || {
        let mut reader = crate::pool_watch::Reader::default();
        let mut tracker = Tracker::default();
        let start = std::time::Instant::now();
        let mut forgot = 0;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(PERIOD_MS));
            let wall = start.elapsed();
            if wall.as_secs() != forgot {
                forgot = wall.as_secs();
                reader.forget();
            }
            let mut look = || {
                Some(Look {
                    wall: wall.as_secs_f64(),
                    frame: reader.dword(base + crate::pause_watch::FRAME_NUMBER)?,
                    timer: reader.dword(base + GAME_TIMER)?,
                    byte: reader.bytes::<1>(base + LEAST_BYTE)?[0],
                    least: [f32::from_bits(reader.dword(base + LEAST_WITH)?), f32::from_bits(reader.dword(base + LEAST_WITHOUT)?)],
                })
            };
            if let Some(line) = look().and_then(|now| tracker.look(now)) {
                tracing::info!("{line}");
            }
        }
    });
    Some(match started {
        Ok(_) => format!("{SWITCH}: the title's game timer against the clock, a line every {EVERY:.0} s; only read"),
        Err(_) => "not started: its thread did not start".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_looks_only_with_a_rate_that_is_taken() {
        assert!(wanted(Some("60")) && wanted(Some(" 40 ")));
        for off in [None, Some(""), Some("0"), Some("9"), Some("241"), Some("-60"), Some("on")] {
            assert!(!wanted(off), "{off:?}");
        }
    }

    /// Looks every 20 ms for `seconds`, frames of `ms`, the timer moving
    /// `step` ms a frame; the lines.
    fn run(tracker: &mut Tracker, from: f64, seconds: f64, ms: f64, step: f64, byte: u8) -> Vec<String> {
        (0..=(seconds * 50.) as u32)
            .filter_map(|i| {
                let wall = from + f64::from(i) * 0.02;
                let frame = (wall * 1e3 / ms) as u32;
                tracker.look(Look { wall, frame, timer: 7 + (f64::from(frame) * step) as u32, byte, least: [1. / 30., 1. / 3000.] })
            })
            .collect()
    }

    #[test]
    fn a_timer_that_keeps_to_the_clock_is_not_ahead() {
        let lines = run(&mut Tracker::default(), 0., 10.1, 20., 20., 0);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("(x1.000); ahead of the clock in all 0 ms;"), "{}", lines[1]);
        assert!(lines[1].contains("50.0 a second; the least step's byte was 0 at the last look, set in 0 of 250 looks (the least step with it 33.33 ms, without 0.33)"), "{}", lines[1]);
    }

    #[test]
    fn a_least_step_longer_than_the_frame_runs_ahead_and_a_pause_does_not_hide_it() {
        let mut tracker = Tracker::default();
        let lines = run(&mut tracker, 0., 5.1, 20., 40., 1);
        assert!(lines[0].contains("(x2.000); ahead of the clock in all 5000 ms;") && lines[0].contains("byte was 1"), "{}", lines[0]);
        // The timer stands from here on.
        let last = tracker.first.expect("a look");
        let line = (1..=251).find_map(|i| tracker.look(Look { wall: last.wall + f64::from(i) * 0.02, ..last })).expect("a line");
        assert!(line.contains("went 0 ms in 50") && line.contains("ahead of the clock in all 5000 ms"), "{line}");
    }

    #[test]
    fn a_timer_set_anew_is_said_as_such() {
        let mut tracker = Tracker::default();
        let look = |wall, timer| Look { wall, frame: 0, timer, byte: 0, least: [0.; 2] };
        assert!(tracker.look(look(0., 90_000)).is_none());
        assert!(tracker.look(look(5.1, 10)).is_some_and(|line| line.contains("was set anew; ahead of the clock in all 0 ms")));
        // Past the end of its 32 bits it goes on.
        tracker = Tracker::default();
        assert!(tracker.look(look(0., u32::MAX - 999)).is_none());
        assert!(tracker.look(look(5.1, 4100)).is_some_and(|line| line.contains("went 5100 ms in 5100 ms")));
    }
}
