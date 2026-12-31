//! mac: what the menu over the game changes while the title runs and which
//! was read once from the environment until now: the counter, frame
//! generation, HDR's brightness (the bridge's own; it is told ahead of the
//! next present, on the thread that presents: entry `menu_live`,
//! tools/macos/metal-bridge-menu.sh) and the open sky's light
//! (`crate::ambient_estimate`, from the next recording on). With nothing
//! asked a present reads one flag and all is as the environment says.
//!
//! After WinMac 9628ba74 (crates/winmac-gpu/src/live.rs; GPL-3.0-or-later),
//! with other options; [`look`] and the open sky's are ours.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// An option; the first [`BRIDGE`] by their numbers in the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Live {
    /// The frame-rate counter: 0 off, 1 on.
    FrameCounter = 0,
    /// Frame generation: 0 off, 1 on, the way `VICTORY_FRAMEGEN` names or
    /// `mvfg`. The switches beside it (`VICTORY_FRAMEGEN_PACE`, `_READY` and
    /// the others) are as the title was started with.
    FrameGeneration = 1,
    /// SDR white and the interface on an HDR10 layer, nits: 80 to 500.
    HdrPaperWhite = 2,
    /// What an HDR10 layer shows as bright as SDR white, nits: 80 to 203.
    HdrLayerWhite = 3,
    /// The dark parts of the title's HDR10 picture lifted, hundredths: 0 to
    /// 400; 0 is the picture as it is.
    HdrShadows = 4,
    /// The gain of the open sky's light (`VICTORY_AMBIENT_OPEN`),
    /// hundredths; 0 is none.
    SkyOpen = 5,
    /// The bound of that light (`VICTORY_AMBIENT_OPEN_CAP`), hundredths; 0
    /// is none.
    SkyOpenCap = 6,
}

/// So many options are the bridge's.
const BRIDGE: usize = 5;
/// Nothing asked.
const NONE: u64 = u64::MAX;
/// To be as the environment says.
const AS_SET: u64 = u64::MAX - 1;
/// To be looked at, and left as it is.
const LOOK: u64 = u64::MAX - 2;
/// What the bridge takes for "as the environment says".
const BRIDGE_AS_SET: u64 = u64::MAX;

/// What is asked and not yet given to the bridge.
static ASKED: [AtomicU64; BRIDGE] = [const { AtomicU64::new(NONE) }; BRIDGE];
/// The one thing a present reads while nothing is asked.
static PENDING: AtomicBool = AtomicBool::new(false);
/// What the bridge last answered: the value, and [`HAS`] where the option
/// can be had in this run.
static ANSWERED: [AtomicU64; BRIDGE] = [const { AtomicU64::new(NONE) }; BRIDGE];
const HAS: u64 = 1 << 32;

/// The open sky's gain and bound as asked, hundredths; `u32::MAX`: as set.
static SKY: [AtomicU32; 2] = [const { AtomicU32::new(u32::MAX) }; 2];

/// `NAME=value` of each switch the menu's file changed for this start.
static STARTED: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Tells the bridge of `switches` before it begins: it has an environment of
/// its own, which a change of the title's side does not reach. Before the
/// backend is made; later calls are ignored.
pub fn start(switches: &[(&'static str, String)]) {
    let _ = STARTED.set(switches.iter().map(|(name, value)| format!("{name}={value}")).collect());
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn started() -> &'static [String] {
    STARTED.get().map_or(&[], Vec::as_slice)
}

/// Asks for `option` to be `value` from the next present on; `None`: as the
/// title was started. From any thread.
pub fn ask(option: Live, value: Option<u32>) {
    match option {
        Live::SkyOpen => SKY[0].store(value.unwrap_or(u32::MAX), Ordering::Relaxed),
        Live::SkyOpenCap => SKY[1].store(value.unwrap_or(u32::MAX), Ordering::Relaxed),
        _ => {
            ASKED[option as usize].store(value.map_or(AS_SET, u64::from), Ordering::Release);
            PENDING.store(true, Ordering::Release);
        }
    }
}

/// Asks what each of the bridge's options is now, for [`state`] (the menu
/// opens). What is asked for already stays asked for.
pub fn look() {
    for asked in &ASKED {
        let _ = asked.compare_exchange(NONE, LOOK, Ordering::AcqRel, Ordering::Relaxed);
    }
    PENDING.store(true, Ordering::Release);
}

/// What `option` is now, and whether it can be had in this run (`false`:
/// only from another start on). `None` before the first present after
/// [`look`] or [`ask`].
pub fn state(option: Live) -> Option<(u32, bool)> {
    match option {
        Live::SkyOpen | Live::SkyOpenCap => Some(sky(option == Live::SkyOpenCap)),
        _ => match ANSWERED[option as usize].load(Ordering::Acquire) {
            NONE => None,
            v => Some((v as u32, v & HAS != 0)),
        },
    }
}

#[cfg(windows)]
fn sky(cap: bool) -> (u32, bool) {
    let now = crate::ambient_estimate::open_now()[usize::from(cap)];
    ((now * 100.0).round() as u32, crate::ambient_estimate::open_can_be())
}

#[cfg(not(windows))]
fn sky(_: bool) -> (u32, bool) {
    (0, false)
}

/// The open sky's settings with the menu's gain in place of `set`'s; the
/// others are `set`'s, or `usual` where the title was started without.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn sky_open(set: Option<[f32; 5]>, usual: [f32; 5]) -> Option<[f32; 5]> {
    match SKY[0].load(Ordering::Relaxed) {
        u32::MAX => set,
        0 => None,
        gain => {
            let [_, rest @ ..] = set.unwrap_or(usual);
            let [least, full, far, fall] = rest;
            Some([gain as f32 / 100.0, least, full, far, fall])
        }
    }
}

/// The bound of that light, as [`sky_open`]: 5 seconds down where the title
/// was started without one (`crate::ambient_set::open_cap`).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn sky_open_cap(set: Option<[f32; 2]>) -> Option<[f32; 2]> {
    match SKY[1].load(Ordering::Relaxed) {
        u32::MAX => set,
        0 => None,
        times => Some([times as f32 / 100.0, set.map_or(5.0, |cap| cap[1])]),
    }
}

/// Whether anything asked waits for the bridge.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn pending() -> bool {
    PENDING.load(Ordering::Acquire)
}

/// What waits for the bridge: each option's number and what it is given,
/// `None` where it is only looked at.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn take() -> Vec<(u64, Option<u64>)> {
    PENDING.store(false, Ordering::Release);
    (0..BRIDGE)
        .filter_map(|i| match ASKED[i].swap(NONE, Ordering::AcqRel) {
            NONE => None,
            LOOK => Some((i as u64, None)),
            AS_SET => Some((i as u64, Some(BRIDGE_AS_SET))),
            v => Some((i as u64, Some(v))),
        })
        .collect()
}

/// The bridge's answer for option `slot`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn answered(slot: u64, value: u64, ok: bool) {
    if let Some(a) = ANSWERED.get(slot as usize) {
        a.store((value & 0xFFFF_FFFF) | if ok { HAS } else { 0 }, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_menu_asks_for_is_given_once_and_what_it_looks_at_is_left_alone() {
        // One test owns the bridge's statics.
        assert!(!pending());
        assert_eq!(state(Live::FrameGeneration), None);
        ask(Live::FrameGeneration, Some(1));
        ask(Live::HdrPaperWhite, None);
        look();
        ask(Live::FrameGeneration, Some(0));
        assert!(pending());
        assert_eq!(take(), vec![(0, None), (1, Some(0)), (2, Some(u64::MAX)), (3, None), (4, None)]);
        assert!(!pending() && take().is_empty());
        answered(1, 1, true);
        answered(4, 25, false);
        answered(9, 1, true);
        assert_eq!(state(Live::FrameGeneration), Some((1, true)));
        assert_eq!(state(Live::HdrShadows), Some((25, false)));
        assert_eq!(state(Live::FrameCounter), None);
    }

    #[test]
    fn the_open_sky_is_as_set_until_the_menu_says_otherwise() {
        // One test owns the sky's statics.
        let usual = [3.0, 0.02, 0.08, 40.0, 150.0];
        let set = Some([8.0, 0.1, 0.2, 30.0, 60.0]);
        assert_eq!((sky_open(set, usual), sky_open(None, usual)), (set, None));
        assert_eq!((sky_open_cap(Some([2.0, 9.0])), sky_open_cap(None)), (Some([2.0, 9.0]), None));
        ask(Live::SkyOpen, Some(450));
        ask(Live::SkyOpenCap, Some(150));
        assert_eq!(sky_open(set, usual), Some([4.5, 0.1, 0.2, 30.0, 60.0]));
        assert_eq!(sky_open(None, usual), Some([4.5, 0.02, 0.08, 40.0, 150.0]));
        assert_eq!((sky_open_cap(Some([2.0, 9.0])), sky_open_cap(None)), (Some([1.5, 9.0]), Some([1.5, 5.0])));
        ask(Live::SkyOpen, Some(0));
        ask(Live::SkyOpenCap, Some(0));
        assert_eq!((sky_open(set, usual), sky_open_cap(Some([2.0, 9.0]))), (None, None));
        ask(Live::SkyOpen, None);
        ask(Live::SkyOpenCap, None);
        assert_eq!((sky_open(set, usual), sky_open_cap(None)), (set, None));
    }
}
