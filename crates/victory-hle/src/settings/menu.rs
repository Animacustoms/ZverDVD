//! The menu itself: where the cursor is, what a press does, and the text the
//! bridge draws (`tools/macos/menu/draw.m` says how its lines are written).
//!
//! The way it is worked (one key opens and closes it, a held direction
//! repeats, the title gets nothing meanwhile) is from WinMac
//! (`crates/winmac-hle/src/settings/menu.rs`, GPL-3.0-or-later).

use std::time::{Duration, Instant};

use super::choices::Choice;
use super::options::{HDR, Kind, Lang, PAGES, Page, ROWS, Target};

pub(crate) const UP: u32 = 1;
pub(crate) const DOWN: u32 = 2;
pub(crate) const LEFT: u32 = 4;
pub(crate) const RIGHT: u32 = 8;
pub(crate) const TURN: u32 = 0x10;
pub(crate) const RESET: u32 = 0x20;
pub(crate) const CLOSE: u32 = 0x40;
pub(crate) const PREV_PAGE: u32 = 0x80;
pub(crate) const NEXT_PAGE: u32 = 0x100;
pub(crate) const TOGGLE: u32 = 0x200;
const DIRECTIONS: u32 = UP | DOWN | LEFT | RIGHT;

const REPEAT_AFTER: Duration = Duration::from_millis(350);
const REPEAT_EVERY: Duration = Duration::from_millis(90);

/// What the player holds: its signs are the ones shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Hand {
    #[default]
    Keyboard,
    Xbox,
    PlayStation,
}

#[derive(Debug, Default)]
pub(super) struct Menu {
    pub(super) open: bool,
    page: usize,
    /// The row of each page.
    rows: [usize; PAGES.len()],
    small: bool,
    held: u32,
    repeat: Option<(u32, Instant)>,
    hand: Hand,
    /// How many rows of the camera's page this title has (`super::camera_rows`).
    pub(super) camera: usize,
}

/// What a poll came to.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Did {
    /// The title gets no input of this poll.
    pub(super) taken: bool,
    /// The picture is another one now.
    pub(super) show: bool,
    /// Row `.0` was turned to `.1`; `None`: as the mode has it.
    pub(super) turned: Option<(usize, Option<f64>)>,
}

/// What the text is made of beside the menu's own state.
pub(super) struct Seen<'a> {
    pub(super) choices: &'a [Choice],
    /// Turned in this run.
    pub(super) turned: &'a [Option<f64>],
    /// The row's value can change while the title runs, by what is known now.
    pub(super) live: &'a dyn Fn(Target) -> bool,
    pub(super) lang: Lang,
    /// The mode's name, where the launcher said it.
    pub(super) mode: Option<&'a str>,
}

fn on_page(page: Page) -> impl Iterator<Item = usize> {
    (0..ROWS.len()).filter(move |&i| ROWS[i].page == page)
}

impl Menu {
    fn rows_of(&self, page: Page) -> impl Iterator<Item = usize> {
        on_page(page).take(if page == Page::Camera { self.camera } else { ROWS.len() })
    }

    fn pages(&self) -> usize {
        PAGES.len() - usize::from(self.camera == 0)
    }

    fn row(&self) -> usize {
        self.rows_of(PAGES[self.page]).nth(self.rows[self.page]).unwrap_or(0)
    }

    /// One poll: `held` is what is down now, `value` the value a row shows.
    pub(super) fn poll(&mut self, held: u32, hand: Option<Hand>, now: Instant, value: impl Fn(usize) -> f64) -> Did {
        let pressed = held & !std::mem::replace(&mut self.held, held);
        let mut did = Did { taken: self.open, ..Did::default() };
        if pressed & TOGGLE != 0 || self.open && pressed & CLOSE != 0 {
            self.open = !self.open;
            (self.small, self.repeat) = (false, None);
            self.hand = hand.unwrap_or(self.hand);
            return Did { taken: true, show: true, turned: None };
        }
        if !self.open {
            return did;
        }
        if let Some(hand) = hand.filter(|h| *h != self.hand) {
            self.hand = hand;
            did.show = true;
        }
        let mut act = pressed;
        match self.repeat {
            _ if pressed & DIRECTIONS != 0 => {
                let d = pressed & DIRECTIONS;
                self.repeat = Some((d & d.wrapping_neg(), now + REPEAT_AFTER));
            }
            Some((d, _)) if held & d == 0 => self.repeat = None,
            Some((d, at)) if now >= at => {
                self.repeat = Some((d, now + REPEAT_EVERY));
                // (A switch held would go on and off.)
                if d & (UP | DOWN) != 0 || matches!(ROWS[self.row()].kind, Kind::Bar { .. }) {
                    act |= d;
                }
            }
            _ => {}
        }
        self.act(act, &mut did, value);
        did
    }

    fn act(&mut self, act: u32, did: &mut Did, value: impl Fn(usize) -> f64) {
        // One thing a poll: the pages, then the rows, then the value.
        if act & (PREV_PAGE | NEXT_PAGE) != 0 {
            let by = if act & NEXT_PAGE != 0 { 1 } else { self.pages() - 1 };
            self.page = (self.page + by) % self.pages();
            self.small = false;
            did.show = true;
        } else if act & (UP | DOWN) != 0 {
            // From the small panel: back to the menu, on the same row.
            if !std::mem::take(&mut self.small) {
                let n = self.rows_of(PAGES[self.page]).count();
                let row = &mut self.rows[self.page];
                *row = (*row + if act & DOWN != 0 { 1 } else { n - 1 }) % n;
            }
            did.show = true;
        } else if act & (LEFT | RIGHT | TURN | RESET) != 0 {
            let (row, was) = (self.row(), value(self.row()));
            let bar = matches!(ROWS[row].kind, Kind::Bar { .. });
            if act & RESET != 0 {
                did.turned = Some((row, None));
            } else if act & (LEFT | RIGHT) != 0 || !bar {
                let to = ROWS[row].step(was, act & LEFT == 0);
                did.turned = (to != was).then_some((row, Some(to)));
            } else {
                return;
            }
            self.small |= ROWS[row].small;
            did.show = true;
        }
    }

    /// What the bridge draws; `None`: nothing is shown.
    pub(super) fn text(&self, seen: &Seen) -> Option<String> {
        if !self.open {
            return None;
        }
        let (l, lang) = (seen.lang as usize, seen.lang);
        let mut out = String::from(if self.small { "S\n" } else { "" });
        let names = [["SCREEN", "ЭКРАН", "ЕКРАН", "TELA"], ["EFFECTS", "ЭФФЕКТЫ", "ЕФЕКТИ", "EFEITOS"], ["CONTROLS", "УПРАВЛЕНИЕ", "КЕРУВАННЯ", "CONTROLES"], ["CAMERA", "КАМЕРА", "КАМЕРА", "CÂMERA"]];
        for (i, name) in names.iter().enumerate().take(self.pages()) {
            out += &format!("P\t{}\t{}\n", name[l], u8::from(i == self.page));
        }
        let value = |i: usize| seen.choices[i].shown(seen.turned[i]);
        // (HDR is as this run began; turned over, it is for the next one.)
        let idle = |i: usize| ROWS[i].hdr && seen.choices[HDR].began == 0.0;
        let now = |i: usize| ROWS[i].target != Target::Start && !idle(i) && (seen.live)(ROWS[i].target);
        let at = self.row();
        for i in self.rows_of(PAGES[self.page]) {
            let kind = if matches!(ROWS[i].kind, Kind::Switch { .. }) { 's' } else { 'b' };
            out += &format!(
                "R\t{}\t{kind}\t{}\t{:.3}\t{}\t{}\n",
                ROWS[i].name[l],
                ROWS[i].words(value(i), lang),
                ROWS[i].part(value(i)),
                if now(i) { 'n' } else { 'l' },
                u8::from(i == at)
            );
        }
        for about in ROWS[at].about.iter().filter(|a| !a[l].is_empty()) {
            out += &format!("A\t{}\n", about[l]);
        }
        let choice = &seen.choices[at];
        let when = if idle(at) {
            ["Only while HDR is on", "Только при включённом HDR", "Лише з увімкненим HDR", "Só com o HDR ligado"]
        } else if now(at) {
            ["Changes at once", "Меняется сразу", "Змінюється одразу", "Muda na hora"]
        } else {
            ["From the next start of the game", "Со следующего запуска игры", "З наступного запуску гри", "Na próxima vez que abrir o jogo"]
        };
        let mode = ROWS[at].words(choice.mode, lang);
        let back = match (choice.given, seen.mode) {
            // The next start takes the variable again.
            (true, _) if value(at) != choice.mode => format!("{}: {mode}", ["Set for this start", "Задано при запуске", "Задано під час запуску", "Definido ao abrir"][l]),
            (false, Some(name)) if value(at) != choice.mode => format!("{} {name}: {mode}", ["In", "В режиме", "У режимі", "No modo"][l]),
            (false, None) if value(at) != choice.mode => format!("{}: {mode}", ["After a reset", "После сброса", "Після скидання", "Ao redefinir"][l]),
            _ => String::new(),
        };
        out += &format!("W\t{}\t{}\t{back}\n", if now(at) { 'n' } else { 'l' }, when[l]);
        let (page, reset, close) = match self.hand {
            Hand::Keyboard => ("Tab", "⌫", "fn+F10"),
            Hand::Xbox => ("LB RB", "X", "B"),
            Hand::PlayStation => ("L1 R1", "□", "○"),
        };
        let mut hint = |key: &str, does: [&str; 4]| out += &format!("H\t{key}\t{}\n", does[l]);
        if self.small {
            hint("←→", ["value", "значение", "значення", "valor"]);
            hint("↑↓", ["back to the menu", "назад в меню", "назад до меню", "voltar ao menu"]);
        } else {
            hint("↑↓", ["row", "строка", "рядок", "linha"]);
            hint("←→", ["value", "значение", "значення", "valor"]);
            hint(page, ["page", "страница", "сторінка", "página"]);
        }
        hint(reset, ["reset", "сбросить", "скинути", "redefinir"]);
        hint(close, ["close", "закрыть", "закрити", "fechar"]);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::choices::begin;
    use super::*;

    fn row(key: &str) -> usize {
        ROWS.iter().position(|r| r.key == key).unwrap()
    }

    struct Played {
        menu: Menu,
        choices: Vec<Choice>,
        turned: Vec<Option<f64>>,
        now: Instant,
    }

    impl Played {
        fn new() -> Played {
            let choices = begin("", |n| (n == "VICTORY_HDR").then(|| "1".into()));
            Played { menu: Menu::default(), turned: vec![None; choices.len()], choices, now: Instant::now() }
        }

        fn poll(&mut self, held: u32, ms: u64) -> Did {
            self.now += Duration::from_millis(ms);
            let (choices, turned) = (&self.choices, &self.turned);
            let did = self.menu.poll(held, None, self.now, |i| choices[i].shown(turned[i]));
            if let Some((i, to)) = did.turned {
                self.turned[i] = Some(to.unwrap_or(self.choices[i].mode));
            }
            did
        }

        fn press(&mut self, key: u32) -> Did {
            let did = self.poll(key, 8);
            self.poll(0, 8);
            did
        }

        fn text(&self, lang: Lang) -> Option<String> {
            self.menu.text(&Seen { choices: &self.choices, turned: &self.turned, live: &|_| true, lang, mode: Some("Ultra") })
        }
    }

    #[test]
    fn closed_it_takes_nothing_and_shows_nothing() {
        let mut p = Played::new();
        for held in [UP, RIGHT | TURN, RESET, CLOSE, NEXT_PAGE] {
            assert_eq!(p.press(held), Did::default());
        }
        assert_eq!(p.text(Lang::En), None);
        // The polls that open and close it are the menu's as well.
        assert_eq!(p.poll(TOGGLE, 8), Did { taken: true, show: true, turned: None });
        assert_eq!(p.poll(TOGGLE, 500), Did { taken: true, ..Did::default() }, "held: once");
        assert!(p.press(0).taken);
        assert_eq!(p.press(CLOSE), Did { taken: true, show: true, turned: None });
        assert_eq!(p.press(0), Did::default());
    }

    #[test]
    fn a_picture_value_makes_the_panel_small_and_a_row_key_brings_the_menu_back() {
        let mut p = Played::new();
        p.press(TOGGLE);
        for _ in 0..row("hdr_brightness") {
            p.press(DOWN);
        }
        assert_eq!(p.press(LEFT).turned, Some((row("hdr_brightness"), Some(190.0))));
        let text = p.text(Lang::Ru).unwrap();
        assert!(text.starts_with("S\n") && text.contains("\tb\t190 нит\t") && text.contains("В режиме Ultra: 203 нит"), "{text}");
        // Held: again after a while, then faster.
        assert_eq!(p.poll(LEFT, 8).turned.unwrap().1, Some(180.0));
        assert_eq!(p.poll(LEFT, 340).turned, None);
        assert_eq!(p.poll(LEFT, 20).turned.unwrap().1, Some(170.0));
        assert_eq!(p.poll(LEFT, 95).turned.unwrap().1, Some(160.0));
        p.poll(0, 8);
        p.press(DOWN);
        let text = p.text(Lang::Ru).unwrap();
        assert!(!text.starts_with('S') && text.contains("Яркость HDR\tb\t160 нит\t0.667\tn\t1"), "{text}");
        assert_eq!(p.press(RESET).turned, Some((row("hdr_brightness"), None)));
        assert!(!p.text(Lang::Ru).unwrap().contains("203 нит\n"), "nothing to go back to");
        // At its end a value stays.
        assert_eq!(p.press(RIGHT).turned, None);
    }

    #[test]
    fn a_held_switch_turns_once_and_the_pages_go_round() {
        let mut p = Played::new();
        p.press(TOGGLE);
        assert_eq!(p.poll(RIGHT, 8).turned, Some((row("frame_counter"), Some(0.0))));
        assert_eq!(p.poll(RIGHT, 900).turned, None);
        assert_eq!(p.poll(0, 8).turned, None);
        assert_eq!(p.press(TURN).turned, Some((row("frame_counter"), Some(1.0))));
        p.press(PREV_PAGE);
        assert!(p.text(Lang::En).unwrap().contains("P\tCONTROLS\t1"));
        p.press(NEXT_PAGE);
        p.press(NEXT_PAGE);
        let text = p.text(Lang::En).unwrap();
        assert!(text.contains("P\tEFFECTS\t1") && text.contains("W\tl\tFrom the next start"), "{text}");
        p.press(UP);
        assert!(p.text(Lang::En).unwrap().contains("Vignette while aiming or speeding\ts\ton\t1.000\tl\t1"));
    }

    #[test]
    fn the_cameras_page_is_there_with_its_hooks_alone() {
        let mut p = Played::new();
        p.press(TOGGLE);
        p.press(PREV_PAGE);
        assert!(!p.text(Lang::En).unwrap().contains("CAMERA"));
        p.press(NEXT_PAGE);
        // Its switch without the angle, then both.
        p.menu.camera = 1;
        p.press(PREV_PAGE);
        let text = p.text(Lang::Ru).unwrap();
        assert!(text.contains("P\tКАМЕРА\t1") && text.contains("Вид от первого лица\ts\tвыкл.\t0.000\tn\t1") && !text.contains("Угол"), "{text}");
        p.press(DOWN);
        assert_eq!(p.press(RIGHT).turned, Some((row("first_person"), Some(1.0))));
        p.menu.camera = 2;
        p.press(DOWN);
        assert_eq!(p.press(RIGHT).turned, Some((row("first_person_angle"), Some(70.0))));
        assert!(p.text(Lang::Ru).unwrap().contains("\t70°\t"));
    }

    #[test]
    fn every_row_and_word_fits_the_panel() {
        for r in &ROWS {
            for l in 0..4 {
                assert!(r.name[l].chars().count() <= 40, "{}", r.name[l]);
                assert!(r.about.iter().all(|a| a[l].chars().count() <= 78), "{}", r.key);
                assert!(!r.name[l].contains(['\t', '\n']));
            }
            if let Kind::Bar { values, .. } = r.kind {
                assert!(values.is_sorted() && values.iter().all(|&v| r.takes(v) && [Lang::En, Lang::Ru, Lang::Uk, Lang::Pt].iter().all(|&l| r.words(v, l).chars().count() <= 8)), "{}", r.key);
            }
        }
        for page in PAGES {
            assert!((1..=7).contains(&on_page(page).count()));
        }
    }
}
