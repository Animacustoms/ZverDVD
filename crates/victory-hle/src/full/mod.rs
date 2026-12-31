//! macOS port: the title's own keyboard and mouse (`VICTORY_MOUSE=full`), for
//! build 1.0.2.1 only. Keys and the mouse go to the title's actions through
//! its own input mapper, not through a stand-in pad.
//!
//! The mode is made of parts ([`Part`]) that rely on each other. Each names
//! the bytes it relies on and its hooks first, and they go in together or not
//! at all ([`victory_loader::hook_set::HookSet`]). One place decides who has
//! the mouse, `crate::mouse`; it asks [`install`]. Where that refuses, the
//! mouse goes straight to the title (`VICTORY_MOUSE=direct`), as it does when
//! the mode ends later ([`give_up`]) and until the title has loaded what our
//! keys go beside ([`plays`]); the log says why.
//!
//! - [`input`]: what the player does with the mouse, as the Metal bridge has
//!   it, for the title's threads; [`pads`]: whether a hand is on a pad.
//! - [`core`]: the title's keyboard and mouse device in its input mapper, and
//!   the events it sends there.
//! - [`titledata`]: the title's own input contexts, read as it loads them;
//!   [`lists`]: which key does what, a file of the player's.
//! - [`keymap`] and [`menumappings`]: which key does which of the title's
//!   actions, and those mappings beside the title's own of the pad.
//! - [`inputcontexts`], [`playerstate`], [`promptwatch`]: what is going on in
//!   the title, where one key has two uses; [`carryprobe`]: a key of its own
//!   for picking up, where the title's own action also loots.
//! - [`menucursor`], [`menupointer`], [`mapmouse`]: the free mouse in the
//!   title's menus, on the open weapon wheel and on the map.
//! - [`mousesens`], [`titletext`]: the title's own settings of the mouse's
//!   sensitivity, and the words of their rows.
//! - [`lastinput`], [`firstbinding`]: the title's own word on the device in
//!   use, and which binding of an action its prompts show.
//! - [`nativeprompts`]: the keys' pictures in the prompts
//!   (`crate::prompts::keys` draws and picks them).
//!
//! From larp-macos (7ee22266, GPL-3.0-or-later,
//! crates/larp-hle/src/nativekbm/install.rs), whose mode it is
//! (`VICTORY_MOUSE=full`). There the mouse comes from the window's messages.

use std::sync::atomic::{AtomicBool, Ordering};

use victory_loader::hook_set::HookSet;

mod carryprobe;
pub(crate) mod check;
mod core;
mod firstbinding;
mod fishing_mouse;
pub(crate) mod input;
mod input_state;
mod inputcontexts;
mod inputnames;
mod inputrules;
mod keymap;
mod lastinput;
mod lists;
mod mapmouse;
pub(crate) mod memcheck;
mod menucursor;
mod menumappings;
mod menupointer;
mod mouselook;
mod mousesens;
mod namehash;
mod nativeprompts;
pub(crate) mod pads;
mod playerstate;
mod promptwatch;
mod sample;
mod switch;
#[cfg(test)]
mod testtitle;
mod titledata;
mod titletext;
mod triggerpressure;
mod vehicle;

/// The mapped title image.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Image {
    pub base: usize,
    pub size: usize,
}

/// A module of the mode that needs the title's code.
pub(crate) struct Part {
    pub name: &'static str,
    /// Adds what the part relies on and its hooks to the set. Writes nothing
    /// to the title. An error keeps the whole mode off.
    pub plan: fn(&Image, &mut HookSet) -> Result<(), String>,
    /// Every hook of every part is in; no title thread runs yet.
    pub placed: fn(&Image),
}

/// Every part of the mode, in the order they learn that the hooks are in.
const PARTS: &[Part] = &[
    titledata::PART,
    inputcontexts::PART,
    core::PART,
    fishing_mouse::consumer::PART,
    lastinput::PART,
    menumappings::PART,
    mouselook::PART,
    mousesens::PART,
    titletext::PART,
    playerstate::PART,
    firstbinding::PART,
    promptwatch::PART,
    carryprobe::PART,
    menucursor::PART,
    nativeprompts::PART,
];

/// The parts without which nobody could play: the first reads what the keys
/// are made from, the second gives the title's menus their keys, so that they
/// can be left, the third the look, the fourth lets the pointer go in the
/// menus. The last tells which prompt is on the
/// screen: where a key goes with two actions of one button hangs on it.
const NEEDED: [&str; 5] = [
    "title contexts",
    "key mappings",
    "mouse look",
    "mouse in the menus",
    "prompts",
];

/// The mouse is to be let go now: a screen that reads it is up. Asked at
/// every poll of the Metal bridge.
pub(crate) fn pointer_wanted() -> bool {
    core::ui::free_reason().is_some() || crate::mouse::map::open()
}

/// The player's own keys are a file in the title's data folder.
pub(crate) fn data_is_in(folder: &std::path::Path) {
    keymap::data_is_in(folder);
    lists::are_in(folder);
}

/// The title's frame.
fn frame() -> u64 {
    victory_gpu::frame::number()
}

/// The hooks of the mode are in.
static ON: AtomicBool = AtomicBool::new(false);

/// The mode is on: asked for, every byte it relies on was found and every
/// hook is in.
#[allow(dead_code)] // The parts ask it.
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if ON_HERE.get() {
        return true;
    }
    ON.load(Ordering::Acquire)
}

/// Our keys are among the title's mappings: from then on the keyboard and the
/// mouse are the mode's, until then `crate::mouse::mode` has another answer.
static KEYS: AtomicBool = AtomicBool::new(false);

/// The mode has the keyboard and the mouse.
pub(crate) fn plays() -> bool {
    #[cfg(test)]
    if ON_HERE.get() {
        return KEYS_HERE.get();
    }
    on() && KEYS.load(Ordering::Acquire)
}

/// The same, and the title hears its keyboard device: before that the keys
/// would be nobody's.
pub(crate) fn has_the_input() -> bool {
    plays() && input_state::keyboard_attached()
}

/// Our keys are in, or not any more: the title made its mappings from data it
/// has not loaded yet, and makes them again once it has.
pub(crate) fn keys_are_in(now: bool) {
    #[cfg(test)]
    if ON_HERE.get() {
        KEYS_HERE.set(now);
        return;
    }
    if KEYS.swap(now, Ordering::AcqRel) != now {
        if now {
            tracing::info!("mouse and keyboard: the title's own from here on (VICTORY_MOUSE=full)");
        } else {
            core::end();
            tracing::info!(
                "mouse and keyboard: the title's mappings are without our keys; until they are in again: {}",
                crate::mouse::without_full()
            );
        }
    }
}

/// The title is not as the mode needs it, found out while it runs: every hook
/// passes on from here, the pad plays as ever, the mouse goes straight to the
/// title and the keyboard is the stand-in pad's again
/// (`crate::mouse::full_ended`), and the log says why, once.
pub(crate) fn give_up(why: &str) {
    #[cfg(test)]
    if ON_HERE.replace(false) {
        GAVE_UP.with_borrow_mut(|all| all.push(why.to_owned()));
        return;
    }
    if ON.swap(false, Ordering::AcqRel) {
        KEYS.store(false, Ordering::Release);
        core::end();
        let now = crate::mouse::full_ended();
        tracing::error!(
            "mouse and keyboard: VICTORY_MOUSE=full is off from here on: {why}; instead: {now}"
        );
    } else if check::on() {
        tracing::error!("full check: {why}");
    }
}

#[cfg(test)]
thread_local! {
    static ON_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static KEYS_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Why the mode ended on this thread.
    static GAVE_UP: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `f` with the mode on, which it must end; the one reason given.
#[cfg(test)]
pub(crate) fn ended_by(f: impl FnOnce()) -> String {
    let on = on_in_this_test();
    f();
    assert!(!self::on() && !plays(), "the mode is still on");
    drop(on);
    let mut all = GAVE_UP.take();
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

/// The mode is on for this thread until the value goes.
#[cfg(test)]
pub(crate) struct OnHere;

#[cfg(test)]
impl Drop for OnHere {
    fn drop(&mut self) {
        ON_HERE.set(false);
        KEYS_HERE.set(false);
    }
}

/// Turns the mode on for this thread alone, with the keys in.
#[cfg(test)]
pub(crate) fn on_in_this_test() -> OnHere {
    ON_HERE.set(true);
    KEYS_HERE.set(true);
    OnHere
}

/// A part of [`NEEDED`] that `parts` lacks.
fn lacks(parts: &[Part]) -> Option<&'static str> {
    NEEDED
        .into_iter()
        .find(|name| !parts.iter().any(|p| p.name == *name))
}

/// The set of every part of `parts`.
fn plan(parts: &[Part], image: &Image) -> Result<HookSet, String> {
    let mut set = HookSet::new();
    for part in parts {
        (part.plan)(image, &mut set).map_err(|why| format!("{}: {why}", part.name))?;
    }
    Ok(set)
}

/// Puts the mode in; how many hooks it has. On an error no hook stays.
///
/// # Safety
/// The image of build 1.0.2.1 is mapped at `base` for `size` bytes and stays
/// so; no thread runs its code yet.
pub(crate) unsafe fn install(base: usize, size: usize) -> Result<usize, String> {
    can_show_keys(crate::prompts::hook::placed())?;
    // SAFETY: the caller's promise.
    unsafe { install_parts(PARTS, &Image { base, size }) }
}

/// Refuses without the hook of the icon movie, which goes in before the mode
/// (its own line in the log says why it did not): every prompt would show a
/// pad's button.
fn can_show_keys(hooked: bool) -> Result<(), String> {
    if hooked {
        return Ok(());
    }
    Err("the icon movie is not hooked, so no prompt could show a key".into())
}

/// [`install`] with the parts `parts`.
///
/// # Safety
/// As [`install`], for the bytes `parts` name.
unsafe fn install_parts(parts: &[Part], image: &Image) -> Result<usize, String> {
    if let Some(name) = lacks(parts) {
        return Err(format!("this version has no {name} yet"));
    }
    let set = plan(parts, image)?;
    let hooks = set.len();
    // SAFETY: the mapped image before any title thread, by contract; each
    // part gives whole instructions of build 1.0.2.1 and hooks of the
    // replaced functions' signatures.
    let placed = unsafe { set.place(image.base, image.size) }.map_err(|e| e.to_string())?;
    // They stay for the whole run.
    drop(placed);
    ON.store(true, Ordering::Release);
    for part in parts {
        (part.placed)(image);
    }
    Ok(hooks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nothing(_: &Image, _: &mut HookSet) -> Result<(), String> {
        Ok(())
    }

    fn part(name: &'static str) -> Part {
        Part {
            name,
            plan: nothing,
            placed: |_| {},
        }
    }

    #[test]
    fn without_the_needed_parts_it_stays_off() {
        assert_eq!(lacks(&[]), Some("title contexts"));
        assert_eq!(lacks(&[part("title contexts")]), Some("key mappings"));
        assert_eq!(lacks(&NEEDED.map(part)), None);
        let image = Image { base: 0, size: 0 };
        // SAFETY: refused before a byte is read.
        let refused = unsafe { install_parts(&[part("title contexts")], &image) };
        assert_eq!(refused, Err("this version has no key mappings yet".into()));
        assert!(!on());
        assert_eq!(lacks(PARTS), None, "this version has them all");
    }

    #[test]
    fn without_the_icon_movies_hook_it_is_refused() {
        assert_eq!(can_show_keys(true), Ok(()));
        let why = can_show_keys(false).unwrap_err();
        assert!(why.contains("icon movie is not hooked"), "{why}");
    }

    /// The real parts in the user's own copy of the image, with the hooks of
    /// `VICTORY_MOUSE=direct` in it before, as at a start: every place is what
    /// its hash says, and both sets go in.
    #[test]
    fn the_parts_go_into_the_titles_code_beside_the_other_mode() {
        const NAME: &str = "VICTORY_TEST_TITLE_IMAGE";
        let Some(path) = std::env::var_os(NAME).filter(|p| !p.is_empty()) else {
            println!(
                "SKIPPED the_parts_go_into_the_titles_code_beside_the_other_mode: {NAME} names no image"
            );
            return;
        };
        // The hooks write where every part keeps the title's function.
        let _lock = testtitle::test_lock();
        let file = std::fs::read(path).expect("the image");
        let title = testtitle::Title::new();
        let image = Image {
            base: title.base,
            size: testtitle::Title::SIZE,
        };
        let set = plan(PARTS, &image).unwrap();
        let mut pages: Vec<std::ops::Range<usize>> = crate::mouse::PAGES.to_vec();
        pages.extend(
            set.places()
                .map(|(at, len)| at >> 12..((at + len - 1) >> 12) + 1),
        );
        title.put_pages(&file, &pages);
        core::put_device_table(&title);
        menupointer::put_slots(&title);
        nativeprompts::put_slots(&title);
        mousesens::put_pointers(&title);
        crate::mouse::map::put_clicks(title.base, |at, value| title.put(at, value));
        // SAFETY: a copy of the title's code, which nothing runs.
        unsafe {
            crate::mouse::put_idle(image.base, image.size).unwrap();
            let count = set.len();
            let mut placed = set.place(image.base, image.size).unwrap();
            assert_eq!(placed.len(), count);
            assert_eq!(placed.take_out(), 0);
        }
        // One byte of one place is another: the reason names it.
        let set = plan(PARTS, &image).unwrap();
        let (at, _) = set.places().next().unwrap();
        // SAFETY: the test's own page.
        let was = unsafe { ((image.base + at) as *const u8).read() };
        title.put(at, !was);
        // SAFETY: as above; refused before anything is written.
        let why = unsafe { set.place(image.base, image.size) }.err().unwrap();
        assert!(why.to_string().contains(&format!("{at:#x}")), "{why}");
    }

    #[test]
    fn it_plays_once_the_keys_are_in() {
        let on = on_in_this_test();
        keys_are_in(false);
        assert!(self::on() && !plays() && !has_the_input());
        keys_are_in(true);
        assert!(plays());
        drop(on);
        assert!(!self::on() && !plays());
    }

    #[test]
    fn a_part_that_refuses_keeps_the_others_out() {
        let image = Image { base: 0, size: 0 };
        let good = Part {
            plan: |_, set| {
                set.patch("a patch", 0, &[1], &[2]);
                Ok(())
            },
            ..part("good")
        };
        let bad = Part {
            plan: |_, _| Err("no".into()),
            ..part("bad")
        };
        let one = plan(std::slice::from_ref(&good), &image).map(|s| s.len());
        assert_eq!(one, Ok(1));
        let both = plan(&[good, bad], &image).err();
        assert_eq!(both.as_deref(), Some("bad: no"));
    }

    /// One wrong byte of one part: nothing of the others is written, and the
    /// reason says where.
    #[test]
    fn other_bytes_leave_the_image_as_it_was() {
        let image = [1u8, 2, 3, 4];
        let at = Image {
            base: image.as_ptr() as usize,
            size: image.len(),
        };
        let keys = Part {
            plan: |_, set| {
                set.patch("the first", 0, &[1], &[9]);
                Ok(())
            },
            ..part("key mappings")
        };
        let look = Part {
            plan: |_, set| {
                set.expect("the last", 3, &[5]);
                Ok(())
            },
            ..part("mouse look")
        };
        // SAFETY: the test's bytes; the set is refused before it writes.
        let refused = unsafe {
            install_parts(
                &[
                    part("title contexts"),
                    keys,
                    look,
                    part("prompts"),
                    part("mouse in the menus"),
                ],
                &at,
            )
        }
        .unwrap_err();
        assert!(refused.contains("the last at 0x3"), "{refused}");
        assert_eq!(image, [1, 2, 3, 4]);
        assert!(!on());
    }

    /// Every hook of the real parts lies apart from the others, and no two
    /// parts expect different bytes at one place.
    #[test]
    fn the_parts_fit_together() {
        let image = Image {
            base: 0x1_4000_0000,
            size: usize::MAX / 2,
        };
        let set = plan(PARTS, &image).unwrap();
        assert_eq!(set.conflicts(), Vec::<String>::new());
    }
}
