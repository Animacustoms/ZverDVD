//! mac: the menu over the game (fn+F10, or View and Menu together on a pad)
//! and the choices made in it.
//!
//! [`load`] reads the choices once, ahead of everything that reads a switch,
//! and changes the environment by them: what is read once from it starts as
//! the menu says. [`input`] is asked at every poll of the keyboard and the
//! pads. While the menu is shut that is one lock and two comparisons, on the
//! input's own thread, and a frame does nothing more than without it.
//! `VICTORY_MENU=0` leaves all of it out, the file too; so does a scenario
//! run (`VICTORY_RUSH`).
//!
//! The base is WinMac's settings menu (`crates/winmac-hle/src/settings.rs`
//! and `settings/`, GPL-3.0-or-later).

mod choices;
mod menu;
mod options;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use choices::Choice;
use menu::{Menu, Seen};
use options::{Lang, ROWS, Target};
use victory_gpu::live::{self, Live};

pub(crate) use menu::{CLOSE, DOWN, Hand, LEFT, NEXT_PAGE, PREV_PAGE, RESET, RIGHT, TOGGLE, TURN, UP};

/// What the switches changed by [`load`] were before, for the title's next process.
const WAS: &str = "VICTORY_MENU_WAS";
/// Leaves the menu out with `0`.
pub const SWITCH: &str = "VICTORY_MENU";
/// A change is written when none came after it for this long, or the menu shuts.
const WRITE_AFTER: Duration = Duration::from_secs(1);

struct State {
    path: PathBuf,
    choices: Vec<Choice>,
    /// What the player turned in this run.
    turned: Vec<Option<f64>>,
    menu: Menu,
    lang: Lang,
    mode: Option<String>,
    /// What the live options said at the last look, to show a late answer.
    seen_live: [bool; ROWS.len()],
    unwritten: Option<Instant>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The mouse's speed as the menu has it (`f32` bits; 0: it says nothing).
static MOUSE_SPEED: AtomicU32 = AtomicU32::new(0);

/// The mouse's speed the menu gives this run, if any: in place of
/// `VICTORY_MOUSE_SENS`, and over the title's own slider in `VICTORY_MOUSE=full`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn mouse_speed() -> Option<f32> {
    match MOUSE_SPEED.load(Ordering::Relaxed) {
        0 => None,
        bits => Some(f32::from_bits(bits)),
    }
}

/// Whether this run has the menu ([`load`]).
pub(crate) fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}
static PRESENT: AtomicBool = AtomicBool::new(false);

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Whether this run has the menu.
fn wanted(menu: Option<&str>, rush: Option<&str>) -> bool {
    menu.map(str::trim) != Some("0") && rush.is_none_or(|r| matches!(r.trim(), "" | "0"))
}

/// The languages there are, by a tag such as `ru` or `en-GB`; English for any other.
fn lang_of(tag: &str) -> Lang {
    match tag.trim().to_ascii_lowercase().split(['-', '_', '.']).next() {
        Some("ru") => Lang::Ru,
        Some("uk") => Lang::Uk,
        Some("pt") => Lang::Pt,
        _ => Lang::En,
    }
}

/// The launcher's language (`VICTORY_LANG`), else the system's.
fn lang() -> Lang {
    if let Some(tag) = variable("VICTORY_LANG").filter(|t| !t.trim().is_empty()) {
        return lang_of(&tag);
    }
    #[cfg(windows)]
    {
        // SAFETY: a plain question. (The low ten bits: the language.)
        let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
        match id & 0x3FF {
            0x19 => return Lang::Ru,
            0x22 => return Lang::Uk,
            0x16 => return Lang::Pt,
            _ => {}
        }
    }
    Lang::En
}

/// Reads the choices kept in `folder` and makes this run's switches of them.
/// Once, before anything reads a switch and before other threads run. What
/// the log is to say, if anything.
pub fn load(folder: &Path) -> Option<String> {
    if !wanted(variable(SWITCH).as_deref(), variable("VICTORY_RUSH").as_deref()) {
        return None;
    }
    let path = folder.join(choices::FILE);
    let file = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        // (Not ours to write over.)
        Err(e) => return Some(format!("{} not read ({e}): no menu in this run", choices::FILE)),
    };
    // (A title that started itself again got its switches from here: what they were before is said beside them.)
    let was = variable(WAS).unwrap_or_default();
    let begun = choices::begin(&file, |name| choices::before(&was, name).unwrap_or_else(|| variable(name)));
    let switches = choices::variables(&begun);
    let undone = choices::undone(&was, &switches, &begun);
    let had_was = !was.is_empty();
    let was = choices::note(&switches, &begun);
    let set = |name: &str, value: Option<&str>| {
        // SAFETY: no other thread of ours runs yet (the caller's promise in the words above).
        unsafe {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    };
    for (name, value) in &switches {
        set(name, Some(value));
    }
    for (name, value, _) in &undone {
        set(name, value.as_deref());
    }
    if had_was || !switches.is_empty() {
        set(WAS, Some(was.as_str()).filter(|w| !w.is_empty()));
    }
    let told: Vec<(&'static str, String)> = switches.iter().cloned().chain(undone.into_iter().map(|(name, _, told)| (name, told))).collect();
    live::start(&told);
    if let Some(i) = ROWS.iter().position(|r| r.target == Target::MouseSpeed).filter(|&i| begun[i].began != begun[i].mode) {
        MOUSE_SPEED.store((begun[i].began as f32).to_bits(), Ordering::Relaxed);
    }
    *state() = Some(State {
        path,
        turned: vec![None; begun.len()],
        choices: begun,
        menu: Menu::default(),
        lang: lang(),
        mode: variable("VICTORY_MODE_NAME").filter(|n| !n.trim().is_empty()),
        seen_live: [false; ROWS.len()],
        unwritten: None,
    });
    PRESENT.store(true, Ordering::Relaxed);
    let said: Vec<String> = switches.iter().map(|(name, value)| format!("{name}={value}")).collect();
    (!said.is_empty()).then(|| format!("{} (chosen in the menu over the game)", said.join(" ")))
}

/// For `victory translate --cache`, ahead of a run: those of the choices kept in `folder` that change the title's programs, made
/// switches of this process as [`load`] makes them of the run's, so that the run finds what it asks for. Nothing else of the menu
/// is there. Before anything reads a switch and before other threads run. What is to be said, if anything.
pub fn load_for_programs(folder: &Path) -> Option<String> {
    if !wanted(variable(SWITCH).as_deref(), variable("VICTORY_RUSH").as_deref()) {
        return None;
    }
    // (One that cannot be read gives the run no menu either.)
    let file = std::fs::read_to_string(folder.join(choices::FILE)).unwrap_or_default();
    let switches = in_programs(&file, variable);
    for (name, value) in &switches {
        // SAFETY: no other thread of ours runs yet (the caller's promise in the words above).
        unsafe { std::env::set_var(name, value) };
    }
    let said: Vec<String> = switches.iter().map(|(name, value)| format!("{name}={value}")).collect();
    (!said.is_empty()).then(|| format!("{} (chosen in the menu over the game)", said.join(" ")))
}

fn in_programs(file: &str, variable: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
    let mut switches = choices::variables(&choices::begin(file, variable));
    switches.retain(|(name, _)| options::IN_PROGRAMS.contains(name));
    switches
}

/// How many rows of the camera's page this title has: what `crate::first_person` could place.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn camera_rows(rows: usize) {
    if let Some(s) = state().as_mut() {
        s.menu.camera = rows;
    }
}

/// What this module's own process changes, at once and without the backend.
fn ours(target: Target) -> bool {
    matches!(target, Target::MouseSpeed | Target::FirstPerson | Target::FirstPersonAngle)
}

fn live_of(target: Target) -> Option<Live> {
    Some(match target {
        Target::Counter => Live::FrameCounter,
        Target::FrameGeneration => Live::FrameGeneration,
        Target::HdrWhite => Live::HdrLayerWhite,
        Target::HdrShadows => Live::HdrShadows,
        Target::SkyOpen => Live::SkyOpen,
        Target::SkyCap => Live::SkyOpenCap,
        Target::MouseSpeed | Target::FirstPerson | Target::FirstPersonAngle | Target::Start => return None,
    })
}

/// Whether `target` can change while the title runs, by what the backend said.
fn is_live(target: Target) -> bool {
    ours(target) || live_of(target).and_then(live::state).is_some_and(|(_, can)| can)
}

/// Gives what runs the new value.
fn give(target: Target, value: f64) {
    match (target, live_of(target)) {
        (Target::MouseSpeed, _) => MOUSE_SPEED.store((value as f32).to_bits(), Ordering::Relaxed),
        (Target::FirstPerson, _) => crate::first_person::set(value != 0.0),
        (Target::FirstPersonAngle, _) => crate::first_person::set_angle(value as f32),
        (_, None) => {}
        (Target::Counter | Target::FrameGeneration | Target::HdrWhite, Some(option)) => live::ask(option, Some(value.round() as u32)),
        // (Hundredths.)
        (_, Some(option)) => live::ask(option, Some((value * 100.0).round() as u32)),
    }
}

impl State {
    fn show(&mut self) {
        self.seen_live = std::array::from_fn(|i| is_live(ROWS[i].target));
        let seen = Seen { choices: &self.choices, turned: &self.turned, live: &is_live, lang: self.lang, mode: self.mode.as_deref() };
        match self.menu.text(&seen) {
            Some(text) => victory_gpu::overlay_picture::show_menu(&text),
            None => victory_gpu::overlay_picture::hide_menu(),
        }
    }

    fn turn(&mut self, row: usize, to: Option<f64>, now: Instant) {
        let value = to.unwrap_or(self.choices[row].mode);
        // (Back at the mode's own value: nothing to keep.)
        self.choices[row].chosen = to.filter(|v| *v != self.choices[row].mode || self.choices[row].given);
        self.turned[row] = Some(value);
        give(ROWS[row].target, value);
        self.unwritten = Some(now);
    }

    fn write(&mut self) {
        self.unwritten = None;
        let (path, choices) = (self.path.clone(), self.choices.clone());
        // Beside the input's thread: a disk may take its time.
        std::thread::spawn(move || {
            static ONE: Mutex<()> = Mutex::new(());
            let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = write(&path, &choices) {
                tracing::warn!("menu: the choices were not kept ({e})");
            }
        });
    }
}

/// The file with the choices, by a new one put in its place.
fn write(path: &Path, choices: &[Choice]) -> std::io::Result<()> {
    let was = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let text = choices::text(&was, choices);
    if text == was || was.is_empty() && choices.iter().all(|c| c.chosen.is_none()) {
        return Ok(());
    }
    let new = path.with_extension("ini.new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

/// One poll: `held` of this module's keys, and by whose hand. `true`: the
/// title gets no input of it.
pub(crate) fn input(held: u32, hand: Option<Hand>) -> bool {
    let mut state = state();
    let Some(s) = state.as_mut() else { return false };
    let now = Instant::now();
    let was_open = s.menu.open;
    let (choices, turned) = (&s.choices, &s.turned);
    let did = s.menu.poll(held, hand, now, |i| choices[i].shown(turned[i]));
    if let Some((row, to)) = did.turned {
        s.turn(row, to, now);
    }
    if s.menu.open && !was_open {
        live::look();
    }
    // (The backend answers a picture or two later.)
    if did.show || s.menu.open && (0..ROWS.len()).any(|i| s.seen_live[i] != is_live(ROWS[i].target)) {
        s.show();
    }
    if s.unwritten.is_some_and(|at| !s.menu.open || now.duration_since(at) >= WRITE_AFTER) {
        s.write();
    }
    did.taken
}

/// The counter's own key (F9): the same as its row, and kept as it is.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn turn_counter() {
    let mut state = state();
    match state.as_mut() {
        Some(s) => {
            let row = ROWS.iter().position(|r| r.target == Target::Counter).unwrap_or(0);
            let shown = s.choices[row].shown(s.turned[row]);
            s.turn(row, Some(ROWS[row].step(shown, true)), Instant::now());
            if s.menu.open {
                s.show();
            }
        }
        // Without the menu: as the counter is.
        None => {
            let shown = live::state(Live::FrameCounter).map_or_else(|| variable("VICTORY_METAL_FPS_OVERLAY").as_deref() != Some("0"), |(v, _)| v != 0);
            live::ask(Live::FrameCounter, Some(u32::from(!shown)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_or_a_scenario_leaves_the_menu_out() {
        assert!(wanted(None, None) && wanted(Some("1"), Some("0")) && wanted(None, Some("")));
        assert!(!wanted(Some("0"), None) && !wanted(None, Some("1")));
    }

    /// The translation ahead of a run gets the run's own choices, by the same rule, and of them only what programs are made by.
    #[test]
    fn the_translation_ahead_gets_the_effects_alone() {
        let file = "hdr = 1\nmouse_speed = 2\ndepth_of_field = 0\nvignette = 0\ndark_edges = 1\nheat_haze = 1\naim_vignette = 0\n";
        let env = |name: &str| match name {
            "VICTORY_GIVEN" => Some("VICTORY_HDR VICTORY_POSTFX_VIGNETTE".to_owned()),
            "VICTORY_POSTFX_VIGNETTE" => Some("1".to_owned()),
            "VICTORY_POSTFX_DARK_EDGES" => Some("0".to_owned()),
            _ => None,
        };
        assert_eq!(in_programs(file, env), [("VICTORY_POSTFX_DOF", "0".to_owned()), ("VICTORY_POSTFX_DARK_EDGES", "1".to_owned())]);
        assert!(in_programs("", env).is_empty());
        // The start script's note of a finished translation goes by the same four.
        let script = include_str!("../../../../tools/macos/forjavi-play.sh");
        for name in options::IN_PROGRAMS {
            let row = ROWS.iter().find(|r| r.variable == name).expect("a row of the menu");
            assert_eq!((row.read(None), row.read(Some("0"))), (1.0, 0.0), "{name}: on unless 0");
            let pair = format!(" {}:{}", row.key, name.trim_start_matches("VICTORY_POSTFX_"));
            assert!(script.contains(&pair), "{pair}");
        }
    }

    #[test]
    fn four_languages_and_english_for_the_others() {
        assert_eq!(["ru", "ru-RU", "ru_RU.UTF-8"].map(lang_of), [Lang::Ru; 3]);
        assert_eq!(["uk", "uk-UA", "pt-BR", "pt_PT"].map(lang_of), [Lang::Uk, Lang::Uk, Lang::Pt, Lang::Pt]);
        assert_eq!(["en-GB", "fr", "", "run", "ptx"].map(lang_of), [Lang::En; 5]);
    }

    #[test]
    fn only_a_choice_makes_a_file_and_other_files_stay() {
        let folder = std::env::temp_dir().join(format!("zverdvd-menu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("saves")).unwrap();
        std::fs::write(folder.join("saves/a"), "kept").unwrap();
        let path = folder.join(choices::FILE);
        let mut c = choices::begin("", |_| None);
        write(&path, &c).unwrap();
        assert!(!path.exists());
        c[0].chosen = Some(0.0);
        write(&path, &c).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().ends_with("\nframe_counter = 0\n"));
        c[0].chosen = None;
        write(&path, &c).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("frame_counter"));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2, "no other file is left");
        assert_eq!(std::fs::read_to_string(folder.join("saves/a")).unwrap(), "kept");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
