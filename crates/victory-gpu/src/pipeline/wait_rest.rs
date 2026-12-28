//! mac: `VICTORY_COMPUTE_WAIT_REST=1|<frames>|count|count:<frames>` (off by default, in no profile): after a wait for a
//! compute pipeline that ended without it, the next frames wait for none.
//!
//! A pipeline is waited for `VICTORY_COMPUTE_WAIT_MS` (100) in all, and each has that of its own: where the title asks
//! for several new ones in frames one after another, each of those frames may stand still for 100 ms (runs of 27
//! December: up to 375 ms in a row). With `=1` the first such wait is the last for [`FRAMES`] frames, or for as many as
//! the value says. A pipeline asked for meanwhile has had its turn, also one that was waited for a part of its time
//! before: it is not waited for later either, or the standing still would only come later. The title's first [`FIRST`]
//! frames wait as without the switch: while it loads such waits are many, and so is work it dispatches once.
//!
//! The price is a picture that may differ: the wait that ran out says nothing of the next program, which may have been
//! there in 40 ms. Its dispatch is left out then, and what it feeds is missing until it is made; what the title
//! dispatches once is missing for good.
//!
//! `=count` waits as before and says what `=1` would have done: how many waits got their pipeline in those frames, or
//! after them for one that was asked for in them, by the programs' names (what would have been lost), and how long those
//! frames were held (what would have been won, at least). Those of the first frames, where `=1` would lose nothing, are
//! a number of their own. `=1` only where a count has shown nothing lost.
//!
//! Both say how long frames were held for compute pipelines, by length. One load without the switch.
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The frames that rest with `=1` and `=count`.
const FRAMES: u64 = 8;
/// The title's frames before this one do not rest (as `burst_wait`'s).
const FIRST: u64 = 300;
/// The most the value may ask for.
const MOST: u64 = 600;
/// A frame held less than this is in the line's first group.
const LITTLE: Duration = Duration::from_millis(30);
/// The programs a line names.
const NAMED: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    frames: u64,
    count: bool,
}

/// The switch's value: `Ok(None)` is off, `Err` not understood.
fn parse(value: Option<&str>) -> Result<Option<Asked>, ()> {
    let value = value.map_or("", str::trim);
    let (count, frames) = match value.strip_prefix("count") {
        Some("") => return Ok(Some(Asked { frames: FRAMES, count: true })),
        Some(rest) => (true, rest.strip_prefix(':').ok_or(())?),
        None => (false, value),
    };
    match (frames, count) {
        ("" | "0", false) => return Ok(None),
        ("1", false) => return Ok(Some(Asked { frames: FRAMES, count })),
        _ => {}
    }
    let frames = frames.parse::<u64>().map_err(|_| ())?;
    (1..=MOST).contains(&frames).then_some(Some(Asked { frames, count })).ok_or(())
}

/// A wait for a compute pipeline that is over.
pub(super) struct Waited<'a> {
    /// Its program's hash.
    pub(super) program: &'a str,
    pub(super) frame: u64,
    /// How long this thread waited, and how long the frame was held for compute pipelines so far.
    pub(super) waited: Duration,
    pub(super) held: Duration,
    /// The waiting the frame was allowed.
    pub(super) allowed: Duration,
    /// The pipeline is there.
    pub(super) made: bool,
}

/// Since the line before.
#[derive(Debug, Default)]
struct Window {
    /// Frames held less than [`LITTLE`], less than all they were allowed, and that.
    held: [u64; 3],
    /// Waits that ended without their pipeline.
    ran_out: u64,
    /// `=count`: the waits for a pipeline that came in time in the frames that would rest, or later if it was asked for in
    /// them; and the time those frames were held.
    came: u64,
    won: Duration,
    /// `=count`: the same waits in the title's first frames, which do not rest.
    came_first: u64,
    /// Without `count`: the pipelines passed over in the frames that rest.
    passed: u64,
    /// The programs of `came` or `passed`.
    names: Vec<String>,
}

#[derive(Debug, Default)]
struct State {
    /// The frame a wait ran out in last, outside the frames that rest.
    ran_out: Option<u64>,
    /// The frame under way: how long it was held, was allowed to be, and whether it rests.
    frame: u64,
    held: Duration,
    allowed: Duration,
    rests: bool,
    /// `=count`: the programs asked for in a frame that would rest and not there after it: `=1` would never wait for them.
    turned: HashSet<String>,
    window: Window,
}

impl State {
    /// The frame under way is over: it goes into the window.
    fn close(&mut self) {
        let held = std::mem::take(&mut self.held);
        if held.is_zero() {
            return;
        }
        let group = if held >= self.allowed { 2 } else { usize::from(held >= LITTLE) };
        self.window.held[group] += 1;
        if self.rests {
            self.window.won += held;
        }
    }
}

impl Window {
    fn nothing(&self) -> bool {
        self.held == [0; 3] && [self.ran_out, self.came, self.came_first, self.passed] == [0; 4]
    }

    fn name(&mut self, program: &str) {
        if self.names.len() < NAMED && !self.names.iter().any(|n| n == program) {
            self.names.push(program.to_owned());
        }
    }
}

/// The switch, on.
pub(super) struct Rest {
    asked: Asked,
    /// [`FIRST`]; tests have others.
    first: u64,
    state: Mutex<State>,
}

impl Rest {
    fn new(asked: Asked, first: u64) -> Rest {
        Rest { asked, first, state: Mutex::default() }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `frame` is one of those after a wait that ran out.
    fn follows(&self, state: &State, frame: u64) -> bool {
        state.ran_out.is_some_and(|at| frame > at && frame - at <= self.asked.frames)
    }

    fn rests(&self, state: &State, frame: u64) -> bool {
        frame >= self.first && self.follows(state, frame)
    }

    /// Whether a compute pipeline is not to be waited for in `frame`.
    pub(super) fn passes(&self, frame: u64) -> bool {
        !self.asked.count && self.rests(&self.state(), frame)
    }

    /// The pipeline of `program` was not waited for, by [`Rest::passes`]; once a pipeline.
    pub(super) fn passed(&self, program: &str) {
        let mut s = self.state();
        s.window.passed += 1;
        s.window.name(program);
    }

    /// The pipeline of `program` was asked for in `frame` and is not there, and there was no wait for it: the frame, or the
    /// pipeline, had none left.
    pub(super) fn not_waited(&self, program: &str, frame: u64) {
        let mut s = self.state();
        if self.asked.count && self.rests(&s, frame) && !s.turned.contains(program) {
            s.turned.insert(program.to_owned());
        }
    }

    /// A wait is over.
    pub(super) fn waited(&self, w: &Waited) {
        let mut s = self.state();
        let (rests, follows) = (self.rests(&s, w.frame), self.follows(&s, w.frame));
        if w.frame > s.frame {
            s.close();
            (s.frame, s.rests) = (w.frame, rests);
        }
        // (A thread's wait may end when a later frame's have: it is counted, its frame's time is not.)
        if w.frame == s.frame {
            s.held = s.held.max(w.held).max(w.waited);
            s.allowed = w.allowed;
        }
        if !w.made {
            s.window.ran_out += 1;
            // (With `=1` the frames that rest have no waits, so none of theirs makes the rest longer.)
            // Nor does a later wait for one that had its turn in them begin another: `=1` would not have waited for it.
            if !rests {
                if !s.turned.contains(w.program) {
                    s.ran_out = Some(s.ran_out.map_or(w.frame, |at| at.max(w.frame)));
                }
            } else if self.asked.count {
                s.turned.insert(w.program.to_owned());
            }
        } else if self.asked.count {
            if s.turned.remove(w.program) || rests {
                s.window.came += 1;
                s.window.name(w.program);
            } else if follows {
                s.window.came_first += 1;
            }
        }
    }

    /// The line of what there was since the one before, `frame` being under way; `None` if there was nothing.
    fn line(&self, frame: u64) -> Option<String> {
        let mut s = self.state();
        if s.frame < frame {
            s.close();
        }
        if s.window.nothing() {
            return None;
        }
        let Window { held, ran_out, came, won, came_first, passed, names } = std::mem::take(&mut s.window);
        let Asked { frames, count } = self.asked;
        let named = if names.is_empty() { String::new() } else { format!(" ({})", names.join(", ")) };
        let rest = if count {
            format!(
                "with =1 the {frames} frames after one would not have waited: {came} waits, there or later for what was asked for there, \
                 got their pipeline, which =1 would have left out{named}; those frames were held {} ms; {came_first} more such waits \
                 before frame {}, where =1 waits too",
                won.as_millis(),
                self.first
            )
        } else {
            format!("in the {frames} frames after one {passed} pipelines were not waited for{named}")
        };
        Some(format!(
            "frames held for compute pipelines, since the last line (VICTORY_COMPUTE_WAIT_REST): under {} ms {}, longer {}, all they \
             were allowed {}; waits that ran out {ran_out}; {rest}",
            LITTLE.as_millis(),
            held[0],
            held[1],
            held[2],
        ))
    }
}

/// The switch; `None` if it is off.
pub(super) fn rest() -> Option<&'static Rest> {
    static REST: OnceLock<Option<Rest>> = OnceLock::new();
    REST.get_or_init(|| {
        let value = std::env::var("VICTORY_COMPUTE_WAIT_REST").ok();
        let asked = parse(value.as_deref()).unwrap_or_else(|()| {
            tracing::warn!(
                "VICTORY_COMPUTE_WAIT_REST={}: not understood (1, count, a number of frames up to {MOST}, or count:<frames>), off",
                value.as_deref().unwrap_or("")
            );
            None
        })?;
        tracing::info!(
            "VICTORY_COMPUTE_WAIT_REST: after a wait for a compute pipeline that ran out, {} frames {}",
            asked.frames,
            if asked.count { "are counted, and wait as before" } else { "wait for none" }
        );
        Some(Rest::new(asked, FIRST))
    })
    .as_ref()
}

/// The switch's line for the frame summary (every 5 s), if there is anything to say.
pub(crate) fn line() -> Option<String> {
    rest()?.line(crate::frame::current())
}

/// Tests: the switch as `value` has it, apart from the environment's.
#[cfg(test)]
pub(super) fn of(value: &str) -> Rest {
    Rest::new(parse(Some(value)).unwrap().unwrap(), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn wait(rest: &Rest, program: &str, frame: u64, held: u32, made: bool) {
        rest.waited(&Waited { program, frame, waited: held * MS, held: held * MS, allowed: 100 * MS, made });
    }

    #[test]
    fn the_switch_as_written() {
        let on = |frames, count| Ok(Some(Asked { frames, count }));
        for (value, want) in [
            (None, Ok(None)),
            (Some(""), Ok(None)),
            (Some("0"), Ok(None)),
            (Some(" 1 "), on(FRAMES, false)),
            (Some("20"), on(20, false)),
            (Some("count"), on(FRAMES, true)),
            (Some("count:3"), on(3, true)),
            (Some("count:1"), on(1, true)),
            (Some("count:0"), Err(())),
            (Some("count3"), Err(())),
            (Some("count:"), Err(())),
            (Some("601"), Err(())),
            (Some("yes"), Err(())),
        ] {
            assert_eq!(parse(value), want, "{value:?}");
        }
    }

    /// The frames after one whose wait ran out rest, not that one, not those before, and no more than asked for.
    #[test]
    fn the_frames_after_a_wait_that_ran_out_rest() {
        let rest = of("3");
        wait(&rest, "a", 10, 60, true);
        assert!(!rest.passes(11), "that one got its pipeline");
        wait(&rest, "b", 20, 100, false);
        assert_eq!([19, 20, 21, 23, 24].map(|f| rest.passes(f)), [false, false, true, true, false]);
        // A thread of an earlier frame that ends late does not take the rest back.
        wait(&rest, "c", 18, 100, false);
        assert!(rest.passes(23));
        // The next one after the rest begins another.
        wait(&rest, "d", 24, 100, false);
        assert!(rest.passes(27) && !rest.passes(28));
    }

    /// `=count` never passes a wait over, and names what `=1` would have lost: the programs that came in time in the
    /// frames that would have rested, those alone. A wait that runs out there makes the rest no longer, as with `=1` it
    /// would not have been.
    #[test]
    fn the_count_says_what_would_have_been_lost() {
        let rest = of("count:3");
        wait(&rest, "before", 9, 40, true);
        wait(&rest, "stuck", 10, 100, false);
        assert!(!rest.passes(11));
        wait(&rest, "lost", 11, 45, true);
        wait(&rest, "stuck too", 12, 100, false);
        wait(&rest, "after", 14, 20, true);
        let line = rest.line(15).unwrap();
        assert!(line.contains(": under 30 ms 1, longer 2, all they were allowed 2; waits that ran out 2; "), "{line}");
        assert!(line.contains(" 1 waits, there or later for what was asked for there, got their pipeline, which =1 would have left out (lost); "), "{line}");
        assert!(line.ends_with("; those frames were held 145 ms; 0 more such waits before frame 0, where =1 waits too"), "{line}");
        assert_eq!(rest.line(15), None, "said");
    }

    /// A line asked for while a frame that would rest is under way says what came in it: it is not lost with the frame's
    /// time, which the next line has.
    #[test]
    fn a_loss_is_said_while_its_frame_is_under_way() {
        let rest = of("count");
        wait(&rest, "stuck", 10, 100, false);
        assert!(rest.line(11).is_some());
        wait(&rest, "lost", 12, 45, true);
        let line = rest.line(12).unwrap();
        assert!(line.contains("(lost)"), "{line}");
        let line = rest.line(13).unwrap();
        assert!(line.contains("those frames were held 45 ms;") && !line.contains("(lost)"), "{line}");
    }

    /// What was asked for in a frame that would rest and came by a wait after it is lost too, once: with no wait there
    /// (the frame had none left), or with one that ended without it.
    #[test]
    fn what_comes_after_the_rest_counts_where_it_was_asked_for_in_it() {
        let rest = of("count:3");
        rest.not_waited("before", 9);
        wait(&rest, "stuck", 10, 100, false);
        rest.not_waited("none left", 11);
        wait(&rest, "a part", 12, 60, false);
        for program in ["before", "none left", "a part"] {
            wait(&rest, program, 20, 40, true);
            wait(&rest, program, 21, 1, true);
        }
        let line = rest.line(22).unwrap();
        assert!(line.contains(" 2 waits, there or later") && line.contains("(none left, a part)"), "{line}");
    }

    /// A second wait, after the rest, for what had its turn in it begins no other rest, ended without it or not: `=1`
    /// would not have waited, so what comes in the frames after it is no loss.
    #[test]
    fn what_had_its_turn_begins_no_other_rest() {
        let rest = of("count:3");
        wait(&rest, "stuck", 10, 100, false);
        wait(&rest, "a part", 12, 60, false);
        wait(&rest, "a part", 20, 40, false);
        wait(&rest, "x", 21, 30, true);
        let line = rest.line(22).unwrap();
        assert!(line.contains(" 0 waits, there or later") && line.contains("those frames were held 60 ms;"), "{line}");
        // One that had no turn does.
        wait(&rest, "another", 30, 100, false);
        wait(&rest, "y", 31, 30, true);
        let line = rest.line(32).unwrap();
        assert!(line.contains(" 1 waits, there or later") && line.contains("(y)"), "{line}");
    }

    /// The title's first frames do not rest, and what came in them is counted apart, without names.
    #[test]
    fn the_first_frames_do_not_rest() {
        for value in ["1", "count"] {
            let rest = Rest::new(parse(Some(value)).unwrap().unwrap(), 15);
            wait(&rest, "stuck", 10, 100, false);
            assert!(!rest.passes(14));
            assert_eq!(rest.passes(15), value == "1", "it rests from there on, for what ran out before too");
            wait(&rest, "early", 14, 20, true);
            let line = rest.line(15).unwrap();
            assert!(!line.contains("early"), "{line}");
            assert_eq!(line.ends_with("; 1 more such waits before frame 15, where =1 waits too"), value == "count", "{line}");
        }
    }

    /// Threads side by side hold a frame once, and the frame under way waits for the next line.
    #[test]
    fn a_frame_is_counted_once_when_it_is_over() {
        let rest = of("1");
        wait(&rest, "a", 5, 10, true);
        wait(&rest, "b", 5, 35, true);
        assert_eq!(rest.line(5), None);
        rest.passed("c");
        rest.passed("c");
        let line = rest.line(6).unwrap();
        assert!(line.contains(": under 30 ms 0, longer 1, all they were allowed 0; "), "{line}");
        assert!(line.ends_with("in the 8 frames after one 2 pipelines were not waited for (c)"), "{line}");
        assert_eq!(rest.line(7), None);
    }
}
