//! The two lists of the mode: which key does which action
//! (`keymap_default.tsv`) and where the mouse is a stick
//! (`keymap_mouse_axes.tsv`), in the form of larp-macos (7ee22266,
//! `docs/key-tables.md` there).
//!
//! Ours are in `keys`: names of actions and our keys only, by an exception
//! docs/asset-policy.md words; `cargo xtask policy` holds them to it. A
//! player's own go before ours: those of the folder `VICTORY_KEY_TABLES`, both
//! of them, else any of the two in `keys` in the title's data folder. The
//! columns that come from the title are not used, whatever a list says: they
//! are filled from the title itself (`crate::full::keymap::fit`).

use std::path::PathBuf;
use std::sync::OnceLock;

const KEYS: &str = "keymap_default.tsv";
const AXES: &str = "keymap_mouse_axes.tsv";
/// No list comes near this.
const LARGEST: u64 = 4 << 20;

/// The two lists' text.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lists {
    pub keys: &'static str,
    pub axes: &'static str,
}

/// This repository's.
const OURS: Lists = Lists {
    keys: include_str!("keys/keymap_default.tsv"),
    axes: include_str!("keys/keymap_mouse_axes.tsv"),
};

/// The data folder the start gave.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static LISTS: OnceLock<Lists> = OnceLock::new();

pub(crate) fn are_in(data: &std::path::Path) {
    let _ = FOLDER.set(data.join("keys"));
}

/// The folder the start names.
fn named() -> Option<PathBuf> {
    std::env::var_os("VICTORY_KEY_TABLES")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// The folder of a player's lists.
pub(crate) fn folder() -> Option<PathBuf> {
    named().or_else(|| FOLDER.get().cloned())
}

/// The lists as they are read: of `named` both; else those there are in
/// `data`, and ours.
fn find(named: Option<PathBuf>, data: Option<PathBuf>) -> Result<Lists, String> {
    let list = |name: &str, ours: &'static str| match (&named, &data) {
        (Some(folder), _) => text(folder, name).map(|t| &*t.leak()),
        (None, Some(folder)) if folder.join(name).exists() => {
            tracing::info!(
                name,
                "native keyboard and mouse: a list of the player's own"
            );
            text(folder, name).map(|t| &*t.leak())
        }
        _ => Ok(ours),
    };
    let lists = Lists {
        keys: list(KEYS, OURS.keys)?,
        axes: list(AXES, OURS.axes)?,
    };
    whole(lists.keys, lists.axes)?;
    Ok(lists)
}

/// A file of `folder` as text; the error is for the player.
pub(crate) fn text(folder: &std::path::Path, name: &str) -> Result<String, String> {
    let path = folder.join(name);
    let said = |why: String| format!("the list of keys {} {why}", path.display());
    let size = std::fs::metadata(&path)
        .map_err(|e| said(format!("cannot be read: {e}")))?
        .len();
    if size > LARGEST {
        return Err(said(format!("is {size} bytes, too large for one")));
    }
    std::fs::read_to_string(&path).map_err(|e| said(format!("cannot be read: {e}")))
}

/// Reads the lists, once: at the start, before the title runs.
pub(crate) fn load() -> Result<(), String> {
    // (The tests have the sample or none.)
    if cfg!(test) || LISTS.get().is_some() {
        return Ok(());
    }
    let _ = LISTS.set(find(named(), FOLDER.get().cloned())?);
    Ok(())
}

/// Every line can be read. One that cannot is not left out: a key without its
/// route would work where the list does not want it.
fn whole(keys: &str, axes: &str) -> Result<(), String> {
    let faults = [
        (KEYS, crate::full::keymap::keys_fault(keys)),
        (AXES, crate::full::inputrules::axes_fault(axes)),
    ];
    match faults.into_iter().find_map(|(name, f)| Some((name, f?))) {
        Some((name, fault)) => Err(format!("{name}, {fault}")),
        None => Ok(()),
    }
}

/// The lists; empty before [`load`].
pub(crate) fn get() -> Lists {
    #[cfg(test)]
    if let Some(sample) = crate::full::sample::sample() {
        return Lists {
            keys: sample.keys,
            axes: sample.axes,
        };
    }
    LISTS.get().copied().unwrap_or(Lists { keys: "", axes: "" })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Before, a route with a slip let its key work everywhere, and one of two
    /// contexts got lost without a word.
    #[test]
    fn a_slip_in_a_list_is_refused_with_its_line() {
        let row = |route: &str, prompt: &str| {
            format!(
                "# keys\nOnFoot\tINPUT_JUMP\tKEY_SPACE\t\t-\t\tOnFoot\t\t0\t\t\t\t\t\t{route}\t{prompt}\n"
            )
        };
        let axes = "INPUT_LOOK_LR\tX\t\tdelta\n";
        for (route, prompt) in [
            ("", ""),
            ("InVehicle", ""),
            ("!OnFoot,@INPUT_A&!INPUT_B", ""),
            ("KEY_SPACE:state:armed;OnFoot", "KEY_SPACE:"),
            ("", "+KEY_SPACE:A|B@ctx=OnFoot,0000000A"),
            ("", "KEY_SPACE:@shown"),
            ("", "KEY_SPACE:X@1200"),
        ] {
            assert_eq!(whole(&row(route, prompt), axes), Ok(()), "{route} {prompt}");
        }
        for (route, prompt) in [
            ("inVehicle", ""),
            ("OnFoot,@typo", ""),
            ("!OnFoot,@typo", ""),
            ("KEY_SPACES:OnFoot", ""),
            ("state:armd", ""),
            ("", "KEY_SPACES:"),
            ("", "A|B"),
            ("", "KEY_SPACE:@show"),
            ("", "KEY_SPACE:@ctx=onFoot"),
            ("", "KEY_SPACE:@ctx=@INPUT_A"),
        ] {
            let why = whole(&row(route, prompt), axes).expect_err("a slip");
            assert!(
                why.starts_with("keymap_default.tsv, line 2: route"),
                "{why}"
            );
        }
        let why = whole(&row("", ""), "INPUT_LOOK_LR\tX\tonFoot\n").expect_err("a slip");
        assert!(why.starts_with("keymap_mouse_axes.tsv, line 1: "), "{why}");
        if let Some(s) = crate::full::sample::sample() {
            assert_eq!(whole(s.keys, s.axes), Ok(()));
        }
    }

    /// Ours can be read whole and hold what the exception of
    /// docs/asset-policy.md lets them, no row more.
    #[test]
    fn our_lists_are_whole_and_no_longer_than_allowed() {
        let lists = find(None, None).expect("ours");
        let rows = |text| crate::full::sample::rows(text).count();
        assert_eq!((rows(lists.keys), rows(lists.axes)), (617, 15));
    }

    /// Every key of ours is larp-macos' for that action.
    #[test]
    fn our_keys_are_the_samples() {
        crate::full::sample::needs_sample!();
        let keys = |text| -> std::collections::HashMap<String, [String; 2]> {
            crate::full::sample::rows(text)
                .map(|f| (f[1].to_owned(), [f[2].to_owned(), f[3].to_owned()]))
                .collect()
        };
        let theirs = keys(get().keys);
        for (action, ours) in keys(OURS.keys) {
            assert_eq!(theirs.get(&action), Some(&ours), "{action}");
        }
    }

    /// A list of the player's goes before ours, the other one stays ours; a
    /// folder that is named must have both.
    #[test]
    fn a_list_of_the_players_goes_before_ours() {
        let folder = std::env::temp_dir().join(format!("victory-keys-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        let axes = "INPUT_LOOK_LR\tX\t\tdelta\n";
        std::fs::write(folder.join(AXES), axes).expect("a list for the test");
        let own = find(None, Some(folder.clone()));
        let named = find(Some(folder.clone()), None);
        std::fs::remove_dir_all(&folder).expect("the test's folder");
        let own = own.expect("one of each");
        assert_eq!((own.keys, own.axes), (OURS.keys, axes));
        assert!(named.expect_err("no keys there").contains(KEYS));
    }

    #[test]
    fn a_missing_list_is_named() {
        let folder = std::env::temp_dir().join("victory-no-such-folder-of-keys");
        let why = text(&folder, KEYS).expect_err("there is none");
        assert!(
            why.contains(KEYS) && why.contains("cannot be read"),
            "{why}"
        );
    }
}
