//! What the player chose, and the file it is kept in: `menu.ini` in the data
//! folder (`VICTORY_DATA_DIR`), beside the folder with the saved games, none
//! of whose files is touched. Lines of `key = value`; others stay as they
//! are, so that an older build does not lose a newer one's.
//!
//! Which wins: a variable given for this start, then the menu's choice, then
//! the profile's line. `VICTORY_GIVEN` names the first kind, with spaces
//! between; the start script writes it before it adds the profile. Without
//! it every variable set counts as given.

use super::options::{ROWS, Row};

/// The file's name.
pub(super) const FILE: &str = "menu.ini";
const HEAD: &str = "# What was chosen in the menu over the game (F10). A line taken out, or the whole file: as the mode has it.\n";

/// One row's value.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Choice {
    /// What it is without the menu, and the variable's text for that.
    pub(super) mode: f64,
    pub(super) text: Option<String>,
    /// The variable was given for this start.
    pub(super) given: bool,
    /// The player's, kept in the file.
    pub(super) chosen: Option<f64>,
    /// What this run began with.
    pub(super) began: f64,
}

impl Choice {
    /// What the row shows: the last word of the player in this run, else what it began with.
    pub(super) fn shown(&self, turned: Option<f64>) -> f64 {
        turned.unwrap_or(self.began)
    }
}

fn entry(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once('=')?;
    (!key.trim_start().starts_with('#')).then(|| (key.trim(), value.trim()))
}

/// The file's value of `row`; `None` too for one it cannot have.
fn chosen(file: &str, row: &Row) -> Option<f64> {
    let (_, value) = file.lines().filter_map(entry).filter(|(key, _)| *key == row.key).last()?;
    value.parse().ok().filter(|v| row.takes(*v))
}

/// All rows as this run begins.
pub(super) fn begin(file: &str, variable: impl Fn(&str) -> Option<String>) -> Vec<Choice> {
    let names = variable("VICTORY_GIVEN");
    ROWS.iter()
        .map(|row| {
            let text = variable(row.variable);
            let given = text.is_some() && names.as_ref().is_none_or(|n| n.split_whitespace().any(|n| n == row.variable));
            let (mode, chosen) = (row.read(text.as_deref()), chosen(file, row));
            Choice { mode, given, chosen, began: chosen.filter(|_| !given).unwrap_or(mode), text }
        })
        .collect()
}

/// The variables that this run gets from the menu, for the rows whose value is another than the mode's.
pub(super) fn variables(choices: &[Choice]) -> Vec<(&'static str, String)> {
    ROWS.iter()
        .zip(choices)
        .filter(|(_, c)| c.began != c.mode)
        .map(|(row, c)| (row.variable, row.write(c.began, c.text.as_deref())))
        .collect()
}

/// Lines of `NAME` (it was not set) or `NAME=text`: what the changed variables were.
pub(super) fn note(switches: &[(&'static str, String)], choices: &[Choice]) -> String {
    let lines: Vec<String> = ROWS
        .iter()
        .zip(choices)
        .filter(|(row, _)| switches.iter().any(|(name, _)| *name == row.variable))
        .map(|(row, c)| c.text.as_ref().map_or(row.variable.to_owned(), |t| format!("{}={t}", row.variable)))
        .collect();
    lines.join("\n")
}

/// What `name` was by [`note`]; `None`: it says nothing of it.
pub(super) fn before(note: &str, name: &str) -> Option<Option<String>> {
    note.lines().find_map(|line| match line.split_once('=') {
        Some((n, text)) => (n == name).then(|| Some(text.to_owned())),
        None => (line == name).then_some(None),
    })
}

/// A title that started itself again, after a choice went back to the mode's: the variables the process before had from
/// the menu ([`note`]) and this one has not. The text each had without the menu (`None`: it was not set), and what the
/// bridge is told in its place, which can set a variable and not take one away.
pub(super) fn undone(note: &str, switches: &[(&'static str, String)], choices: &[Choice]) -> Vec<(&'static str, Option<String>, String)> {
    ROWS.iter()
        .zip(choices)
        .filter(|(row, _)| before(note, row.variable).is_some() && !switches.iter().any(|(name, _)| *name == row.variable))
        .map(|(row, c)| (row.variable, c.text.clone(), c.text.clone().unwrap_or_else(|| row.write(c.mode, None))))
        .collect()
}

/// `file` with the choices as they are now.
pub(super) fn text(file: &str, choices: &[Choice]) -> String {
    let ours = |line: &str| entry(line).and_then(|(key, _)| ROWS.iter().position(|r| r.key == key));
    let mut out = String::from(if file.trim().is_empty() { HEAD } else { "" });
    for line in file.lines().filter(|l| ours(l).is_none()) {
        out.push_str(line);
        out.push('\n');
    }
    for (row, choice) in ROWS.iter().zip(choices) {
        if let Some(value) = choice.chosen {
            out.push_str(&format!("{} = {value}\n", row.key));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(key: &str) -> usize {
        ROWS.iter().position(|r| r.key == key).unwrap()
    }

    #[test]
    fn a_given_variable_wins_over_the_menu_and_the_menu_over_the_profile() {
        let file = "# x\nhdr = 1\nsky_light=2\nframe_generation = 0\nmouse_speed = 99\nlater_row = 7\n";
        let env = |given: Option<&'static str>| {
            move |name: &str| match name {
                "VICTORY_GIVEN" => given.map(String::from),
                "VICTORY_HDR" => Some("0".into()),
                "VICTORY_AMBIENT_OPEN" => Some("3,0.02,0.08".into()),
                "VICTORY_FRAMEGEN" => Some("metalfx".into()),
                _ => None,
            }
        };
        let c = begin(file, env(Some("VICTORY_X VICTORY_HDR")));
        assert_eq!((c[at("hdr")].began, c[at("hdr")].given, c[at("hdr")].chosen), (0.0, true, Some(1.0)));
        assert_eq!((c[at("sky_light")].began, c[at("sky_light")].mode), (2.0, 3.0));
        assert_eq!(c[at("mouse_speed")].chosen, None, "out of range");
        assert_eq!(
            variables(&c),
            [("VICTORY_FRAMEGEN", "0".to_owned()), ("VICTORY_AMBIENT_OPEN", "2,0.02,0.08".to_owned())]
        );
        // The title's next process sees what they were.
        let note = note(&variables(&c), &c);
        assert_eq!(before(&note, "VICTORY_AMBIENT_OPEN"), Some(Some("3,0.02,0.08".into())));
        assert_eq!((before(&note, "VICTORY_HDR"), before("VICTORY_HDR", "VICTORY_HDR")), (None, Some(None)));
        // Without the list all that is set was given.
        assert!(variables(&begin(file, env(None))).is_empty());
        // Without a file nothing is touched.
        assert!(variables(&begin("", env(Some("")))).is_empty());
    }

    /// Chosen, taken back, and the title starts itself again with what it has of the process before.
    #[test]
    fn what_was_taken_back_is_gone_in_the_titles_next_process() {
        let first = |name: &str| match name {
            "VICTORY_GIVEN" => Some(String::new()),
            "VICTORY_AMBIENT_OPEN" => Some("3,0.02,0.08".to_owned()),
            _ => None,
        };
        let c = begin("hdr = 1\nsky_light = 2\nmouse_speed = 2\n", first);
        let (switches, said) = (variables(&c), note(&variables(&c), &c));
        assert_eq!(switches.len(), 3);
        assert!(undone("", &switches, &c).is_empty(), "a first start");
        // What the next one finds: the menu's values, and beside them what was there before.
        let next = |name: &str| {
            let left = switches.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone());
            before(&said, name).unwrap_or_else(|| left.or_else(|| first(name)))
        };
        let c = begin("mouse_speed = 2\n", next);
        assert_eq!((c[at("hdr")].began, c[at("sky_light")].began), (0.0, 3.0));
        let again = variables(&c);
        assert_eq!(again, [("VICTORY_MOUSE_SENS", "2".to_owned())]);
        let was = Some("3,0.02,0.08".to_owned());
        assert_eq!(undone(&said, &again, &c), [("VICTORY_HDR", None, "0".to_owned()), ("VICTORY_AMBIENT_OPEN", was.clone(), was.unwrap())]);
        // Then nothing is left to note.
        let c = begin("", next);
        assert!(variables(&c).is_empty() && note(&[], &c).is_empty());
        assert_eq!(undone(&said, &[], &c).len(), 3);
    }

    #[test]
    fn the_file_keeps_what_is_not_ours_and_comes_back() {
        let mut c = begin("", |_| None);
        assert_eq!(text("", &c), HEAD);
        c[at("hdr")].chosen = Some(1.0);
        c[at("sky_light")].chosen = Some(1.5);
        let one = text("# mine\nlater_row = 7\nhdr = 0\n", &c);
        assert_eq!(one, "# mine\nlater_row = 7\nhdr = 1\nsky_light = 1.5\n");
        let back = begin(&one, |_| None);
        assert_eq!((back[at("hdr")].began, back[at("sky_light")].began), (1.0, 1.5));
        assert_eq!(text(&one, &back), one);
        c[at("hdr")].chosen = None;
        assert_eq!(text(&one, &c), "# mine\nlater_row = 7\nsky_light = 1.5\n");
    }
}
