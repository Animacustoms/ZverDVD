//! macOS port: the mouse taken straight to the camera, the menus and the map
//! (`VICTORY_MOUSE=direct`), for build 1.0.2.1 only.
//!
//! Without the switch nothing here runs: no code of the title's is changed,
//! the window's events are not watched, and the mouse is what it was, the
//! stand-in gamepad's right stick (`VICTORY_MOUSE` unset) or nothing (`0`).
//!
//! With it, `modules::gameinput` asks the Metal bridge for the mouse at every
//! poll (`victory_gpu::metal_poll_mouse`: a click in the picture takes it) and
//! hands it on by what the title shows:
//! - [`look`]: in the world the motion turns the camera itself, a point of the
//!   mouse a fixed angle, with no stick, dead zone or smoothing between;
//! - [`menu`]: in a menu the pointer is free; the row under it is chosen, a
//!   click takes it or switches the tab;
//! - [`map`]: on the map the title's own pointer follows, a drag moves the
//!   map, the wheel zooms at the pointer;
//! - [`screens`]: which of those it is, whether a wheel is open or the title
//!   has given the right stick to a mini-game (locks, wires, a safe,
//!   fishing), which then gets it as a stick; [`seat`]: whether the player
//!   drives, so that W and S are the pedals.
//!
//! All places of the title's this touches are known by the hash of their
//! bytes, and the executable by its own; if any is another, none is touched,
//! the start says which, and the mouse stays as without the switch.
//!
//! From Florida v0.10.2 (`apps/fds-run/src/camera_look.rs`, `map_mouse.rs`,
//! GPL-3.0-or-later), which names its own sources: the look from Darner by
//! TrustNo1, the map from Darner by way of larp, the menus and the mini-game
//! controls from vodka. The seat is larp's (`crates/larp-hle/src/vehicle.rs`,
//! GPL-3.0-or-later).

use std::sync::OnceLock;

pub(crate) mod actions;
pub(crate) mod layout;
pub(crate) mod look;
pub(crate) mod map;
pub(crate) mod memory;
pub(crate) mod menu;
pub(crate) mod screens;
pub(crate) mod seat;
#[cfg(test)]
mod test_title;

pub use seat::Seat;

/// The environment switch.
pub const SWITCH: &str = "VICTORY_MOUSE";
/// The first digits of the BLAKE3 of build 1.0.2.1's executable.
const BUILD: &str = "b99f876b74d4a77f";

/// Who has the mouse. There is one answer for the whole process, so that no
/// two of them ever do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Nobody.
    Off,
    /// The stand-in gamepad's right stick and triggers, as it always was.
    Stick,
    /// This module.
    Direct,
    /// The title itself, with the keyboard: `crate::full`.
    Full,
}

static MODE: OnceLock<Mode> = OnceLock::new();
/// [`Mode::Direct`] beside [`Mode::Full`], for as long as that one does not
/// play: its hooks are in, and those of the nine actions, or why not.
static SPARE: OnceLock<Spare> = OnceLock::new();
type Spare = Result<Result<(), String>, String>;

/// Who has the mouse, as [`at_start`] settled it. (Asked before that, or in a
/// program that never starts a title: [`Mode::Direct`] and [`Mode::Full`] need
/// their hooks, so they are not the answer.) [`Mode::Full`] waits for the
/// title's data and may end while the title runs (`crate::full::give_up`):
/// before and after that it is [`Mode::Direct`], or [`Mode::Stick`] where
/// that one's hooks could not go in.
pub fn mode() -> Mode {
    let settled =
        *MODE.get_or_init(
            || match decide(std::env::var(SWITCH).ok().as_deref(), false) {
                Mode::Direct | Mode::Full => Mode::Stick,
                other => other,
            },
        );
    let spare = SPARE.get().is_some_and(|s| s.is_ok());
    now(settled, crate::full::has_the_input(), spare)
}

fn now(settled: Mode, full_plays: bool, spare: bool) -> Mode {
    match settled {
        Mode::Full if !full_plays => without(spare),
        other => other,
    }
}

fn without(spare: bool) -> Mode {
    if spare { Mode::Direct } else { Mode::Stick }
}

/// What the player has while `VICTORY_MOUSE=full` does not play, for the log.
fn instead(spare: &Spare, actions: bool) -> String {
    const DIRECT: &str =
        "the mouse straight to the camera, the menus and the map, as with VICTORY_MOUSE=direct";
    match spare {
        Ok(Ok(())) if actions => format!("{DIRECT}, and nine actions of their own"),
        Ok(Err(why)) if actions => format!("{DIRECT}, without actions of their own: {why}"),
        Ok(_) => DIRECT.into(),
        Err(why) => format!(
            "the right stick and the stand-in pad, as without the switch (not straight to the camera either: {why})"
        ),
    }
}

/// The same while it waits for the title's data.
pub(crate) fn without_full() -> String {
    SPARE.get().map_or_else(String::new, |s| instead(s, false))
}

/// `VICTORY_MOUSE=full` ended for good: the nine actions start. What the
/// player has now, for the log.
pub(crate) fn full_ended() -> String {
    let Some(spare) = SPARE.get() else {
        return String::new();
    };
    if matches!(spare, Ok(Ok(()))) {
        actions::start_after_full();
    }
    instead(spare, true)
}

/// `VICTORY_MOUSE=full` was refused at the start: who has the mouse instead,
/// and the one line that says so.
fn refused(why: &str, spare: &Spare) -> (Mode, String) {
    let line = format!(
        "NOT the title's own (VICTORY_MOUSE=full): {why}; instead: {}",
        instead(spare, true)
    );
    (without(spare.is_ok()), line)
}

/// Who `value` asks for. The scenario run (`VICTORY_RUSH=1`) measures the
/// title with a pad of its own: beside it the title's code stays as it is and
/// the mouse is nobody's.
fn decide(value: Option<&str>, scenario: bool) -> Mode {
    match value.map(str::trim) {
        Some("0") => Mode::Off,
        Some("direct" | "full") if scenario => Mode::Off,
        Some("direct") => Mode::Direct,
        Some("full") => Mode::Full,
        _ => Mode::Stick,
    }
}

/// `VICTORY_MOUSE=full` is asked for, and no scenario run, beside which
/// nothing is changed for the mouse. Whether it gets the mouse is settled
/// later ([`at_start`]); the scenario itself starts later too, so its switch
/// is read.
pub(crate) fn full_asked() -> bool {
    let read = |name| std::env::var(name).ok();
    full_wanted(
        read(SWITCH).as_deref(),
        read(victory_loader::rush::SWITCH).as_deref(),
    )
}

fn full_wanted(mouse: Option<&str>, scenario: Option<&str>) -> bool {
    use victory_loader::rush;
    let drives = matches!(rush::wanted(scenario), Some(Ok(rush::Mode::Full)));
    decide(mouse, drives) == Mode::Full
}

/// Bytes of the title's: where, how many, and the first 16 digits of their
/// BLAKE3.
struct Place {
    name: &'static str,
    rva: usize,
    len: usize,
    hash: &'static str,
}

/// The title's bytes at `place` of the image of `size` bytes at `base`, if
/// they are the ones it names.
///
/// # Safety
/// The image is mapped and nobody writes it.
unsafe fn bytes(place: &Place, base: usize, size: usize) -> Result<Vec<u8>, String> {
    let Place {
        name,
        rva,
        len,
        hash,
    } = *place;
    if rva.checked_add(len).is_none_or(|end| end > size) {
        return Err(format!("{name}: +{rva:#x} is outside the image"));
    }
    // SAFETY: inside the mapped image.
    let found = unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) };
    if !blake3::hash(found).to_hex().starts_with(hash) {
        return Err(format!("{name}: the bytes at +{rva:#x} are other ones"));
    }
    Ok(found.to_vec())
}

/// Settles who has the mouse and, for [`Mode::Direct`] and [`Mode::Full`], hooks the title's
/// code: the image of `size` bytes at `base` of the executable whose BLAKE3
/// (hex) is `build`. The lines to log; none without the switch.
///
/// # Safety
/// The image is mapped at `base` for `size` bytes and stays so; no thread
/// runs its code yet.
pub unsafe fn at_start(
    build: &str,
    base: usize,
    size: usize,
    data: &std::path::Path,
) -> Vec<String> {
    let value = std::env::var(SWITCH).ok();
    let scenario = victory_loader::rush::phase().is_some();
    let asked = decide(value.as_deref(), scenario);
    let (mode, line) = match asked {
        Mode::Direct => {
            // SAFETY: the caller's promise.
            match unsafe { install(build, base, size) } {
                Ok(()) => (
                    Mode::Direct,
                    Some("straight to the camera, the menus and the map; a click in the picture takes it (VICTORY_MOUSE=direct)".to_string()),
                ),
                Err(why) => (
                    Mode::Stick,
                    Some(format!("NOT straight to the camera, the right stick as without the switch: {why}")),
                ),
            }
        }
        Mode::Full => {
            crate::full::data_is_in(data);
            // First: the other mode knows its places by their bytes too, and
            // none of them is one the full mode changes.
            // SAFETY: the caller's promise.
            let spare: Spare = unsafe { install(build, base, size) }
                // SAFETY: as above; the build is the known one.
                .map(|()| unsafe { actions::install(base, size) });
            let spare = SPARE.get_or_init(|| spare);
            // SAFETY: the caller's promise; the build is the known one.
            match known(build).and_then(|()| unsafe { crate::full::install(base, size) }) {
                Ok(hooks) => (
                    Mode::Full,
                    Some(format!("the title's own, with the keyboard, once its data is loaded: {hooks} places of its code are changed; a click in the picture takes it (VICTORY_MOUSE=full)")),
                ),
                Err(why) => {
                    if matches!(spare, Ok(Ok(()))) {
                        actions::start();
                    }
                    let (mode, line) = refused(&why, spare);
                    (mode, Some(line))
                }
            }
        }
        Mode::Off if matches!(value.as_deref().map(str::trim), Some("direct" | "full")) => (
            Mode::Off,
            Some("nobody's: the scenario run drives, no code of the title's is changed for the mouse".to_string()),
        ),
        other => (other, None),
    };
    let settled = *MODE.get_or_init(|| mode);
    if settled != mode {
        return vec![format!("asked for before the start; it stays {settled:?}")];
    }
    let mut lines: Vec<String> = line.into_iter().collect();
    if crate::full::check::asked() {
        crate::full::data_is_in(data);
        lines.push(match asked {
            Mode::Full => "NO check of the title's data (VICTORY_FULL_CHECK=1): it is for a run without VICTORY_MOUSE=full".into(),
            // SAFETY: the caller's promise; the build is the known one.
            _ => match known(build).and_then(|()| unsafe { crate::full::check::install(base, size) }) {
                Ok(hooks) => format!("the full mode's check only looks: {hooks} places of the title are watched, its numbers follow (VICTORY_FULL_CHECK=1)"),
                Err(why) => format!("NO check of the title's data (VICTORY_FULL_CHECK=1): {why}"),
            },
        });
    }
    // (`full` has them of itself, where it gives way to `direct`.)
    if asked != Mode::Full && std::env::var(actions::SWITCH).as_deref().map(str::trim) == Ok("1") {
        lines.push(match mode {
            // SAFETY: the caller's promise; the build is the known one.
            Mode::Direct => match unsafe { actions::install(base, size) } {
                Ok(()) => {
                    actions::start();
                    "nine actions of their own on keys and the mouse, bound in the title's memory (VICTORY_MOUSE_ACTIONS=1)".into()
                }
                Err(why) => format!("NO actions of their own (VICTORY_MOUSE_ACTIONS=1): {why}"),
            },
            _ => "NO actions of their own: VICTORY_MOUSE_ACTIONS=1 goes with VICTORY_MOUSE=direct only".into(),
        });
    }
    lines
}

/// Whether `build` is the one build whose places are known.
fn known(build: &str) -> Result<(), String> {
    if !build
        .get(..BUILD.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(BUILD))
    {
        return Err("another executable than 1.0.2.1's".into());
    }
    Ok(())
}

/// Checks every place first, then hooks them all.
///
/// # Safety
/// As [`at_start`].
unsafe fn install(build: &str, base: usize, size: usize) -> Result<(), String> {
    known(build)?;
    if screens::LAST_RVA > size {
        return Err("the image is too small".into());
    }
    // SAFETY: the caller's promise.
    unsafe { hook_all(base, size) }?;
    screens::found(base);
    Ok(())
}

/// Every hook but the actions'. One does nothing while `screens::BASE` is not
/// set, so that one placed before another failed leaves the title as it was.
///
/// # Safety
/// As [`at_start`], of build 1.0.2.1.
unsafe fn hook_all(base: usize, size: usize) -> Result<(), String> {
    // SAFETY: the caller's promise, for all of them.
    unsafe {
        let look = look::check(base, size)?;
        let menu = menu::check(base, size)?;
        let map = map::check(base, size)?;
        menu::hook(base, &menu)?;
        map::hook(base, &map)?;
        look::hook(base, &look)?;
    }
    Ok(())
}

/// The pages of the title these hooks are in, or know something of.
#[cfg(test)]
pub(crate) const PAGES: [std::ops::Range<usize>; 11] = [
    // The mouse's, then the actions'.
    0xe4e..0xe4f,
    0x108a..0x108b,
    0x2232..0x2233,
    0x22c9..0x2330,
    0x4..0x5,
    0x1d6..0x1d7,
    0xa75..0xa76,
    0x1405..0x1406,
    0x41c9..0x41ca,
    0x4d9c..0x4d9e,
    0x5091..0x5092,
];

/// Everything of `VICTORY_MOUSE=direct` in the copy of the title at `base`,
/// idle (`screens::found` is not called).
///
/// # Safety
/// As [`at_start`].
#[cfg(test)]
pub(crate) unsafe fn put_idle(base: usize, size: usize) -> Result<(), String> {
    // SAFETY: the caller's promise.
    unsafe {
        hook_all(base, size)?;
        actions::install(base, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The full mode leaves the player a mouse and a keyboard that work:
    /// while it waits for the title's data, and once it ended.
    #[test]
    fn without_the_full_mode_the_mouse_goes_straight_to_the_title() {
        for spare in [true, false] {
            assert_eq!(now(Mode::Full, true, spare), Mode::Full);
            for mode in [Mode::Off, Mode::Stick, Mode::Direct] {
                assert_eq!(now(mode, false, spare), mode);
            }
        }
        assert_eq!(now(Mode::Full, false, true), Mode::Direct);
        assert_eq!(now(Mode::Full, false, false), Mode::Stick);
    }

    #[test]
    fn beside_a_scenario_run_the_full_mode_asks_for_nothing() {
        assert!(full_wanted(Some("full"), None));
        for looks_on in ["check", "scene"] {
            assert!(full_wanted(Some(" full "), Some(looks_on)), "{looks_on}");
        }
        assert!(!full_wanted(Some("full"), Some("1")));
        assert!(!full_wanted(Some("direct"), None));
        assert!(!full_wanted(None, None));
    }

    /// Every reason to refuse at the start leaves the other mode, with its
    /// nine actions, and is said in the one line. (Those found out later are
    /// tested where they are found: they all end in `crate::full::give_up`.)
    #[test]
    fn a_refusal_at_the_start_leaves_the_other_mode() {
        let image = vec![0u8; 0x100];
        let other = known("00112233445566778899").unwrap_err();
        // SAFETY: the test's bytes; both sets are refused before they write.
        let bytes = unsafe { crate::full::install(image.as_ptr() as usize, image.len()) };
        for why in [&other, &bytes.unwrap_err()] {
            let (mode, line) = refused(why, &Ok(Ok(())));
            assert_eq!(mode, Mode::Direct);
            assert!(
                line.contains(why.as_str()) && line.contains("nine actions"),
                "{line}"
            );
            let (mode, line) = refused(why, &Ok(Err("no room".into())));
            assert_eq!(mode, Mode::Direct);
            assert!(
                line.contains("without actions") && line.contains("no room"),
                "{line}"
            );
            let (mode, line) = refused(why, &Err("other bytes".into()));
            assert_eq!(mode, Mode::Stick);
            assert!(
                line.contains(why.as_str()) && line.contains("other bytes"),
                "{line}"
            );
            assert!(!line.contains('\n'));
        }
    }

    #[test]
    fn one_answer_who_has_the_mouse() {
        // As it always was, for every value that is not new.
        assert_eq!(decide(None, false), Mode::Stick);
        assert_eq!(decide(Some("1"), false), Mode::Stick);
        assert_eq!(decide(Some("0"), false), Mode::Off);
        assert_eq!(decide(Some(" direct "), false), Mode::Direct);
        assert_eq!(decide(Some("full"), false), Mode::Full);
        // The scenario run is never measured with the title's code changed.
        assert_eq!(decide(Some("direct"), true), Mode::Off);
        assert_eq!(decide(Some("full"), true), Mode::Off);
        assert_eq!(decide(None, true), Mode::Stick);
    }

    #[test]
    fn another_executable_is_left_alone() {
        let image = vec![0u8; 0x100];
        // SAFETY: refused before a byte is read; then a range of the test's.
        unsafe {
            assert!(install("00112233445566778899", image.as_ptr() as usize, image.len()).is_err());
            assert!(install(BUILD, image.as_ptr() as usize, image.len()).is_err());
            let at = image.as_ptr() as usize;
            let mut place = Place {
                name: "a place",
                rva: 0x10,
                len: 8,
                hash: "0000000000000000",
            };
            assert!(
                bytes(&place, at, image.len())
                    .unwrap_err()
                    .contains("other ones")
            );
            let hash = blake3::hash(&[0; 8]).to_hex();
            let hash: &'static str = Box::leak(hash[..16].to_string().into_boxed_str());
            place.hash = hash;
            assert_eq!(bytes(&place, at, image.len()).unwrap(), [0; 8]);
            place.rva = 0xfc;
            assert!(
                bytes(&place, at, image.len())
                    .unwrap_err()
                    .contains("outside")
            );
        }
    }

    /// Every place in the user's own copy of the image, and every hook put
    /// into it (in a copy of its code, which nothing runs).
    #[test]
    fn every_hook_goes_into_the_titles_code() {
        const NAME: &str = "VICTORY_TEST_TITLE_IMAGE";
        let Some(path) = std::env::var_os(NAME).filter(|p| !p.is_empty()) else {
            println!("SKIPPED every_hook_goes_into_the_titles_code: {NAME} names no image");
            return;
        };
        const PAGE: usize = 0x1000;
        let file = std::fs::read(path).expect("the image");
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let table = pe + 24 + (word(pe + 20) & 0xffff);
        let sections: Vec<usize> = (0..word(pe + 6) & 0xffff).map(|i| table + 40 * i).collect();
        let mut title = test_title::Title::new();
        for pages in PAGES {
            for rva in pages.map(|page| page * PAGE) {
                let section = sections
                    .iter()
                    .find(|&&s| (word(s + 12)..word(s + 12) + word(s + 16)).contains(&rva))
                    .expect("a section");
                let at = rva - word(section + 12) + word(section + 20);
                title.put::<[u8; PAGE]>(rva, file[at..at + PAGE].try_into().unwrap());
            }
        }
        let (base, size) = (title.base, screens::LAST_RVA);
        let _alone = look::HOOKED.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the title's code in memory of this test's, which nothing
        // runs. (`screens::found` is not called: the hooks stay idle.)
        unsafe {
            let look = look::check(base, size).unwrap();
            let menu = menu::check(base, size).unwrap();
            let map = map::check(base, size).unwrap();
            menu::hook(base, &menu).unwrap();
            map::hook(base, &map).unwrap();
            look::hook(base, &look).unwrap();
            // Hooked once is not the title's code any more.
            assert!(look::check(base, size).is_err());
            assert!(menu::check(base, size).is_err());
            assert!(map::check(base, size).is_err());
            // (Not started: this hook is idle too.)
            actions::install(base, size).unwrap();
            assert!(actions::install(base, size).is_err());
        }
    }
}
