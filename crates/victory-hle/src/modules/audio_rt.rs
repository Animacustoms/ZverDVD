//! mac (`VICTORY_AUDIO_RT=1`, off by default): the title's sound mixer on
//! macOS's real-time policy.
//!
//! The mixer makes a block of 256 samples every 5.33 ms. On an ordinary
//! policy, even at Wine's highest priority (63 on macOS), it may get its core
//! late on a busy Mac; a block that is not ready is written as silence. The
//! real-time policy says how much it needs and by when: up to 4.8 ms of
//! processor in each 5.33 ms, done within 5.2 ms, preemptible.
//!
//! What it may cost: such a thread goes before every other of the title's, so
//! up to nine tenths of one core are the mixer's while it asks for them. It
//! asks for no more than it did before. The 4.8 ms are what it says it needs,
//! not a limit: a block that takes longer keeps the policy and loses its place
//! among threads of the same kind until the thread next sleeps. Only a thread
//! that runs for about a second without a sleep is taken off by macOS, and it
//! gets the policy back two seconds later (macOS's open kernel source, read by
//! Zlata). With Opus decoded on the mixer a block was seen to take 4.7 to 5.7 ms,
//! which no policy fits into 5.33; with `VICTORY_APU_THREADS=2` about 3.6. Use
//! it with that switch.
//!
//! The mixer is known by its call ([`mixer_call`], from
//! `XApuGetResultCount`). It is not the only thread to make it: the title's
//! thread that times the sound mixes a block itself where the mixer has not
//! begun it within 2 ms. So a thread is taken for the mixer when, in
//! [`WINDOW`], it made [`CALLS`] of those calls or more and over three
//! quarters of all there were. When the title makes a new mixer (another sound
//! device), that one gets the policy in the same way, whatever the one before
//! has; a thread gets it once, and [`THREADS`] of them at the most in a run. A
//! line says which thread, what it had and what it has.
//!
//! The title's `SetThreadPriority` on the thread takes the policy off, and so
//! may macOS for a while: looked at every [`LOOK_EVERY`] calls, and a line says
//! when it is off and when it is back. It is not set again from here.
//!
//! From WinMac 1e076848 (`WINMAC_AUDIO_RT`, `promote_audio_thread` in
//! `crates/winmac-hle/src/modules/apu.rs`, GPL-3.0-or-later), changed: the
//! mixer alone, not at its first call, through our bridge's `thread_level`,
//! and with the look afterwards. Theirs also raises the decoders: here
//! `VICTORY_THREAD_CLASS=xma=45` does, and `VICTORY_APU_THREADS`' are at 45.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Over how long a thread's calls are compared with everyone's.
const WINDOW: Duration = Duration::from_secs(3);
/// The fewest calls of a mixer in that time (it owes some 560 blocks, and made as few as 340 in runs where it stood).
const CALLS: u64 = 200;
/// The most threads that get the policy in a run.
const THREADS: u32 = 8;
/// Calls between two looks at a thread that has it.
const LOOK_EVERY: u32 = 4096;
/// macOS's priorities from here on are the real-time ones.
const REAL_TIME: u32 = 96;

/// Every thread's calls so far.
static ALL: AtomicU64 = AtomicU64::new(0);

/// Whether the switch's text asks for it.
fn asked(text: Option<&str>) -> Result<bool, ()> {
    match text.map(str::trim) {
        None | Some("" | "0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(()),
    }
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let text = std::env::var("VICTORY_AUDIO_RT").ok();
        asked(text.as_deref()).unwrap_or_else(|()| {
            tracing::warn!("VICTORY_AUDIO_RT={:?} is not 0 or 1: off", text.unwrap_or_default());
            false
        })
    })
}

/// What a thread's call calls for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    /// It is the mixer: the policy is to be set.
    Set,
    /// It was given the policy: whether it has it now.
    Look,
}

/// Where a thread is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No call yet.
    New,
    /// In a window: when it began, the thread's calls in it, everyone's before it.
    Counting { since: Instant, mine: u64, before: u64 },
    /// It was given the policy: calls since the last look, and whether it had it then.
    Has { calls: u32, real_time: bool },
    /// Refused, or one too many: left as it is.
    Done,
}

impl State {
    /// A call of the thread's at `now`, `all` of everyone's made with it.
    fn call(self, now: Instant, all: u64) -> (State, Step) {
        match self {
            State::New => (State::Counting { since: now, mine: 1, before: all.saturating_sub(1) }, Step::Nothing),
            State::Counting { since, mine, before } => {
                let mine = mine + 1;
                if now.saturating_duration_since(since) < WINDOW {
                    return (State::Counting { since, mine, before }, Step::Nothing);
                }
                if mine >= CALLS && mine * 4 > all.saturating_sub(before) * 3 {
                    (State::Done, Step::Set)
                } else {
                    // The next window begins with the call after this one.
                    (State::Counting { since: now, mine: 0, before: all }, Step::Nothing)
                }
            }
            State::Has { calls, real_time } if calls + 1 >= LOOK_EVERY => (State::Has { calls: 0, real_time }, Step::Look),
            State::Has { calls, real_time } => (State::Has { calls: calls + 1, real_time }, Step::Nothing),
            State::Done => (State::Done, Step::Nothing),
        }
    }
}

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State::New) };
}

/// The calling thread asked for the Opus decoder's results, as the title's
/// mixer does. (One load where the switch is off.)
pub(crate) fn mixer_call() {
    if !on() {
        return;
    }
    let all = ALL.fetch_add(1, Relaxed) + 1;
    let (next, step) = STATE.get().call(Instant::now(), all);
    STATE.set(next);
    match step {
        Step::Nothing => {}
        Step::Set => {
            if set() {
                STATE.set(State::Has { calls: 0, real_time: true });
            }
        }
        Step::Look => {
            let Some(now) = victory_gpu::metal_thread_port().and_then(|port| port.look()) else { return };
            let is = now[0] >= REAL_TIME;
            if let State::Has { real_time, .. } = next
                && real_time != is
            {
                STATE.set(State::Has { calls: 0, real_time: is });
                let thread = thread_number();
                if is {
                    tracing::info!(thread, ?now, "VICTORY_AUDIO_RT: the mixer is on the real-time policy again");
                } else {
                    tracing::warn!(thread, ?now, "VICTORY_AUDIO_RT: the mixer is not on the real-time policy now");
                }
            }
        }
    }
}

/// Windows' number of the calling thread.
fn thread_number() -> u32 {
    // SAFETY: a plain question about the calling thread.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// Puts the calling thread on the policy: whether it is.
fn set() -> bool {
    static GIVEN: AtomicU32 = AtomicU32::new(0);
    let thread = thread_number();
    if GIVEN.fetch_add(1, Relaxed) >= THREADS {
        tracing::warn!(thread, "VICTORY_AUDIO_RT: {THREADS} threads had the policy in this run: this one is left as it is");
        return false;
    }
    // (The port is given back at once: this thread asks for itself alone.)
    let Some(port) = victory_gpu::metal_thread_port() else {
        tracing::warn!("VICTORY_AUDIO_RT does nothing without the Metal bridge");
        return false;
    };
    let before = port.look();
    match port.set_real_time() {
        Some(now) => {
            tracing::info!(
                thread,
                ?before,
                ?now,
                "VICTORY_AUDIO_RT: the title's mixer is on macOS's real-time policy (4.8 ms of processor asked for in each 5.33 ms)"
            );
            true
        }
        None => {
            tracing::warn!(thread, ?before, "VICTORY_AUDIO_RT: macOS refused the real-time policy, or the bridge does not know it");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_read() {
        for off in [None, Some(""), Some(" 0 ")] {
            assert_eq!(asked(off), Ok(false));
        }
        assert_eq!(asked(Some("1")), Ok(true));
        assert_eq!(asked(Some("on")), Err(()));
    }

    /// Two threads for `seconds`, a block every 5 ms: of every `of` blocks the
    /// second makes one. When each was to be set, in seconds.
    fn two(first: &mut State, second: &mut State, all: &mut u64, from: Instant, seconds: u64, of: u64) -> [Option<u64>; 2] {
        let mut set = [None, None];
        for block in 0..seconds * 200 {
            let now = from + Duration::from_millis(block * 5);
            let at = usize::from(block % of == of - 1);
            let state = if at == 1 { &mut *second } else { &mut *first };
            *all += 1;
            let (next, step) = state.call(now, *all);
            *state = next;
            if step == Step::Set {
                assert_eq!(set[at].replace(block / 200), None, "once");
            }
        }
        set
    }

    #[test]
    fn the_mixer_is_taken_and_the_thread_that_steps_in_never() {
        let (mut mixer, mut timer, mut all) = (State::New, State::New, 0);
        // Ten minutes, the timing thread making every fifth block.
        let set = two(&mut mixer, &mut timer, &mut all, Instant::now(), 600, 5);
        assert_eq!(set, [Some(3), None]);
        assert_eq!(mixer, State::Done);
        assert!(matches!(timer, State::Counting { .. }));
    }

    #[test]
    fn a_new_mixer_is_taken_too() {
        let (mut old, mut timer, mut all) = (State::New, State::New, 0);
        let start = Instant::now();
        assert_eq!(two(&mut old, &mut timer, &mut all, start, 60, 10), [Some(3), None]);
        // The old one is gone; the timing thread goes on.
        let mut new = State::New;
        let [set, other] = two(&mut new, &mut timer, &mut all, start + Duration::from_secs(60), 60, 10);
        assert!(set.is_some_and(|s| s <= 3) && other.is_none());
    }

    #[test]
    fn few_calls_are_not_a_mixers() {
        // Alone, but one call in 20 ms: 150 in the window.
        let (mut state, start) = (State::New, Instant::now());
        for n in 0..3000u64 {
            let (next, step) = state.call(start + Duration::from_millis(n * 20), n + 1);
            assert_eq!(step, Step::Nothing);
            state = next;
        }
    }

    #[test]
    fn a_thread_that_has_it_is_looked_at_now_and_then() {
        let (mut state, mut looks, now) = (State::Has { calls: 0, real_time: true }, 0, Instant::now());
        for all in 0..3 * u64::from(LOOK_EVERY) {
            let (next, step) = state.call(now, all);
            looks += u32::from(step == Step::Look);
            assert!(matches!(next, State::Has { real_time: true, .. }) && step != Step::Set);
            state = next;
        }
        assert_eq!(looks, 3);
        assert_eq!(State::Done.call(now, 1), (State::Done, Step::Nothing));
    }
}
