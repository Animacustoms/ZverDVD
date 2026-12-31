//! mac: `VICTORY_THREAD_CLASS` (off by default): the priority of this layer's own threads that a frame or the sound waits
//! for.
//!
//! macOS gives the cores of a busy machine out by priority. The submit and the completion worker run at Wine's highest
//! with `VICTORY_METAL_HIGH_PRIORITY=1` (40 on macOS, and lowered from there for the time they run), and the title's
//! recording threads with `VICTORY_THREAD_PRIORITY=record_fixed` at 41, which use does not lower: a submission that is
//! ready may then stand behind the recording of the next one. `SetThreadPriority` reaches nothing between 40 and 63;
//! `NtSetInformationThread` with `ThreadPriority` takes each of NT's 1 to 15, which Wine's server makes macOS's 0, 4, 9,
//! 13, 18, 22, 27, 31 (the normal one), 36, 40, 45, 49, 54, 58 and 63.
//!
//! `1` is [`BUILT_IN`]; a list such as `submit=49,xma=45` sets the kinds it names, by macOS's numbers, and leaves the
//! others where the other switches put them. The kinds: `submit` (`victory metal submit`: encodes and commits every
//! command buffer), `completion` (`victory metal completion`: tells the title what the GPU has finished) and `xma` (`victory
//! XMA decoder`: the title's compressed sound) and `apu` (`victory APU decoder`: the threads that decode Opus with
//! `VICTORY_APU_THREADS`; not among those `1` sets, and at 45 where the list does not name it). They run briefly and
//! sleep in between. Streaming's workers and the title's
//! own threads are not among them. Each thread is set once, as it starts, after the other two switches, and a line says
//! what it had and what it has.
//!
//! From HybridMac (`WINMAC_THREAD_CLASS`, `crates/winmac-gpu/src/thread_class.rs`, GPL-3.0-or-later), changed: only this
//! layer's threads named above. Theirs also lowers the title's job threads and sets the cores and the work group of each
//! kind; here `VICTORY_THREAD_PRIORITY` has the title's threads.

use std::sync::OnceLock;

/// The switch.
const SWITCH: &str = "VICTORY_THREAD_CLASS";

/// The kinds of threads the switch can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum OwnThread {
    Submit,
    Completion,
    Xma,
    Apu,
}

const NAMES: [(&str, OwnThread); 4] =
    [("submit", OwnThread::Submit), ("completion", OwnThread::Completion), ("xma", OwnThread::Xma), ("apu", OwnThread::Apu)];

/// What `1` sets: above the recording threads (41).
const BUILT_IN: &str = "submit=49,completion=49,xma=49";

/// NT's priority for each kind, where one is asked.
type Plan = [Option<u8>; NAMES.len()];

/// The macOS priority Wine's server makes of NT's `nt` (1 to 15): `get_mach_importance` in `server/thread.c`.
const fn mac(nt: u8) -> u8 {
    ((nt as u32 - 1) * 63 / 14) as u8
}

/// The switch's `text` as what each kind gets. An entry that does not read is left out, with a word to `complain`. `None`
/// where nothing is asked for.
fn parse(text: &str, mut complain: impl FnMut(&str)) -> Option<Plan> {
    let list = match text.trim() {
        "0" => "",
        "1" => BUILT_IN,
        list => list,
    };
    let mut plan = Plan::default();
    for entry in list.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let set = entry.split_once('=').and_then(|(name, value)| {
            let value = value.trim().parse::<u8>().ok()?;
            let kind = NAMES.iter().find(|(n, _)| *n == name.trim())?.1;
            Some((kind, (1..=15).find(|&nt| mac(nt) == value)?))
        });
        match set {
            Some((kind, nt)) => plan[kind as usize] = Some(nt),
            None => complain(entry),
        }
    }
    (plan != Plan::default()).then_some(plan)
}

fn plan() -> Option<&'static Plan> {
    static PLAN: OnceLock<Option<Plan>> = OnceLock::new();
    PLAN.get_or_init(|| {
        let plan = parse(&std::env::var(SWITCH).unwrap_or_default(), |entry| {
            tracing::warn!("{SWITCH}: {entry:?} is left out: the kinds are {:?}, the priorities {:?}", NAMES.map(|(n, _)| n), (1..=15).map(mac).collect::<Vec<_>>());
        });
        if let Some(plan) = &plan {
            let set: Vec<String> = NAMES.iter().filter_map(|&(name, kind)| Some(format!("{name}={}", mac(plan[kind as usize]?)))).collect();
            tracing::info!("{SWITCH}: this layer's threads get macOS's priorities {}", set.join(", "));
        }
        plan
    })
    .as_ref()
}

/// [`enter`], for a kind of thread that has a priority of its own where the switch names none for it: macOS's `without`
/// (one of Wine's fifteen; else nothing is set).
pub fn enter_or(kind: OwnThread, without: u8) {
    match plan().and_then(|plan| plan[kind as usize]) {
        Some(_) => enter(kind),
        None => {
            let Some(nt) = (1..=15).find(|&nt| mac(nt) == without) else { return };
            let (before, status, after) = set(nt);
            if status >= 0 && after == Some(nt) {
                tracing::info!(?kind, before = ?before.map(mac), now = mac(nt), "thread set to its own priority ({SWITCH} names none for it)");
            } else {
                tracing::warn!(?kind, before = ?before.map(mac), after = ?after.map(mac), status, "thread not set to its own priority");
            }
        }
    }
}

/// To be called by a thread of `kind` as it starts, after what else sets its priority: gives it the switch's. Nothing
/// without the switch.
pub fn enter(kind: OwnThread) {
    if let Some(nt) = plan().and_then(|plan| plan[kind as usize]) {
        let (before, status, after) = set(nt);
        if status >= 0 && after == Some(nt) {
            tracing::info!(?kind, before = ?before.map(mac), now = mac(nt), "{SWITCH}: thread set");
        } else {
            tracing::warn!(?kind, before = ?before.map(mac), after = ?after.map(mac), status, "{SWITCH}: thread not set");
        }
    }
}

/// For `victory_hle`'s `VICTORY_ORDERER_PRIORITY`: whether `level` is one of the fifteen macOS priorities a thread can be
/// given here.
pub fn is_level(level: u8) -> bool {
    (1..=15).any(|nt| mac(nt) == level)
}

/// Gives the calling thread macOS's priority `level`, one of Wine's fifteen ([`is_level`]); whether it has it. The next
/// `SetThreadPriority` of the thread undoes it.
pub fn set_current(level: u8) -> bool {
    let Some(nt) = (1..=15).find(|&nt| mac(nt) == level) else { return false };
    let (_, status, after) = set(nt);
    status >= 0 && after == Some(nt)
}

/// Gives the calling thread NT's priority `nt`: the one it had, the call's status, the one it has.
#[cfg(windows)]
fn set(nt: u8) -> (Option<u8>, i32, Option<u8>) {
    use windows_sys::Wdk::System::Threading::{NtSetInformationThread, ThreadPriority};
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    let before = current();
    let priority = i32::from(nt);
    // SAFETY: the class takes one KPRIORITY, of the calling thread.
    let status = unsafe { NtSetInformationThread(GetCurrentThread(), ThreadPriority, (&raw const priority).cast(), size_of::<i32>() as u32) };
    (before, status, current())
}

#[cfg(not(windows))]
fn set(_: u8) -> (Option<u8>, i32, Option<u8>) {
    (None, -1, None)
}

/// The priority the calling thread runs at, 1 to 15 in a process that is not of the realtime class.
#[cfg(windows)]
fn current() -> Option<u8> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationThread, ThreadBasicInformation};
    use windows_sys::Win32::System::Threading::GetCurrentThread;
    /// `THREAD_BASIC_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct Basic {
        exit_status: i32,
        teb: usize,
        process: usize,
        thread: usize,
        affinity: usize,
        priority: i32,
        base_priority: i32,
    }
    let mut basic = Basic::default();
    // SAFETY: `basic` has the class's layout and its own size.
    let status = unsafe {
        NtQueryInformationThread(GetCurrentThread(), ThreadBasicInformation, (&raw mut basic).cast(), size_of::<Basic>() as u32, std::ptr::null_mut())
    };
    (status >= 0).then_some(basic.priority).and_then(|p| u8::try_from(p).ok()).filter(|p| (1..=15).contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_of(text: &str) -> (Option<Plan>, Vec<String>) {
        let mut bad = Vec::new();
        let plan = parse(text, |e| bad.push(e.to_owned()));
        (plan, bad)
    }

    #[test]
    fn unset_and_off_leave_every_thread() {
        for text in ["", " ", "0", ","] {
            assert_eq!(plan_of(text), (None, vec![]), "{text:?}");
        }
    }

    #[test]
    fn wines_fifteen_priorities() {
        let all: Vec<u8> = (1..=15).map(mac).collect();
        assert_eq!(all, [0, 4, 9, 13, 18, 22, 27, 31, 36, 40, 45, 49, 54, 58, 63]);
    }

    #[test]
    fn a_list_sets_what_it_names_and_the_rest_is_said() {
        assert_eq!(plan_of("1"), (Some([Some(12), Some(12), Some(12), None]), vec![]));
        assert_eq!(plan_of(" submit = 63, xma=45 ,"), (Some([Some(15), None, Some(11), None]), vec![]));
        assert_eq!(plan_of("apu=45"), (Some([None, None, None, Some(11)]), vec![]));
        let (plan, bad) = plan_of("submit=47,completion,job=31,xma=x,completion=54");
        assert_eq!(plan, Some([None, Some(13), None, None]));
        assert_eq!(bad, ["submit=47", "completion", "job=31", "xma=x"]);
        assert_eq!(plan_of("on").0, None);
        for (at, (_, kind)) in NAMES.iter().enumerate() {
            assert_eq!(at, *kind as usize);
        }
    }

    /// Under Wine: a thread that `SetThreadPriority` made highest, as `VICTORY_METAL_HIGH_PRIORITY=1` does, takes the
    /// priority above it.
    #[cfg(windows)]
    #[test]
    fn a_thread_at_highest_goes_above_it() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
        std::thread::spawn(|| {
            assert_eq!(current(), Some(8));
            // SAFETY: a plain call on the calling thread.
            assert_ne!(unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) }, 0);
            assert_eq!(set(12), (Some(10), 0, Some(12)));
        })
        .join()
        .unwrap();
    }
}
