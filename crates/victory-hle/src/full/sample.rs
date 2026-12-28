//! larp's tables of what the title's data holds, to compare with what
//! [`crate::full::titledata`] reads. They are never in this repository: the
//! folder is named by `VICTORY_KEY_TABLES` for the check of a run, and by
//! `VICTORY_TEST_KEY_TABLES` for the tests, which say that they skip without.

use std::collections::HashMap;

/// One context as the tables have it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row {
    /// `Actions` + `AllowedActions` - `DisallowedActions`; `None`: not in that
    /// table.
    pub all: Option<(u32, Vec<u32>)>,
    /// Children, `Actions` - `DisallowedActions`, disallowed.
    pub tree: Option<[Vec<u32>; 3]>,
}

/// The tables' texts, as they are.
#[derive(Clone, Debug)]
pub(crate) struct Sample {
    #[cfg(test)]
    pub keys: &'static str,
    #[cfg(test)]
    pub axes: &'static str,
    #[cfg(test)]
    pub measured: &'static str,
    #[cfg(test)]
    pub pairs: &'static str,
    pub contexts: HashMap<u32, Row>,
    pub menus: Vec<u32>,
}

pub(crate) fn hash(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim(), 16).ok()
}

pub(crate) fn hashes(text: &str) -> Vec<u32> {
    text.split(',').filter_map(hash).collect()
}

/// The rows of a table: its lines without the remarks, by columns.
pub(crate) fn rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.split('\t').collect())
}

fn contexts(actions: &str, tree: &str) -> HashMap<u32, Row> {
    let mut out: HashMap<u32, Row> = HashMap::new();
    let cell = |f: &[&str], i: usize| f.get(i).map(|v| hashes(v)).unwrap_or_default();
    for f in rows(actions) {
        if let Some(h) = hash(f[0]) {
            let group = f.get(2).and_then(|g| hash(g)).unwrap_or(0);
            out.entry(h).or_default().all = Some((group, cell(&f, 4)));
        }
    }
    for f in rows(tree) {
        if let Some(h) = hash(f[0]) {
            out.entry(h).or_default().tree = Some([cell(&f, 2), cell(&f, 3), cell(&f, 4)]);
        }
    }
    out
}

/// The tables of `folder`.
pub(crate) fn read(folder: &std::path::Path) -> Result<Sample, String> {
    let text = |name: &str| crate::full::lists::text(folder, name);
    Ok(Sample {
        #[cfg(test)]
        keys: text("keymap_default.tsv")?.leak(),
        #[cfg(test)]
        axes: text("keymap_mouse_axes.tsv")?.leak(),
        #[cfg(test)]
        measured: text("keymap_contexts.tsv")?.leak(),
        #[cfg(test)]
        pairs: text("keymap_pairs.tsv")?.leak(),
        contexts: contexts(
            &text("keymap_context_actions.tsv")?,
            &text("keymap_context_tree.tsv")?,
        ),
        menus: rows(&text("keymap_ui_menu_contexts.tsv")?)
            .filter_map(|f| hash(f[0]))
            .collect(),
    })
}

/// The tests' sample; `None` where it is not named.
#[cfg(test)]
pub(crate) fn sample() -> Option<&'static Sample> {
    static SAMPLE: std::sync::LazyLock<Option<Sample>> = std::sync::LazyLock::new(|| {
        let folder = std::env::var_os("VICTORY_TEST_KEY_TABLES").filter(|p| !p.is_empty())?;
        Some(read(std::path::Path::new(&folder)).expect("VICTORY_TEST_KEY_TABLES"))
    });
    SAMPLE.as_ref()
}

/// A context or an action without a name, by the word the tests have for it;
/// what it is in the title is in the sample (`test_ids.tsv`), outside the
/// repository. Without the sample any number does.
#[cfg(test)]
pub(crate) fn id(word: &str) -> u32 {
    static IDS: std::sync::LazyLock<HashMap<String, u32>> = std::sync::LazyLock::new(|| {
        let Some(folder) = std::env::var_os("VICTORY_TEST_KEY_TABLES").filter(|p| !p.is_empty())
        else {
            return HashMap::new();
        };
        let text = crate::full::lists::text(std::path::Path::new(&folder), "test_ids.tsv");
        let text = text.expect("VICTORY_TEST_KEY_TABLES");
        let ids = rows(&text).filter_map(|f| Some((f[0].to_owned(), hash(f.get(1)?)?)));
        ids.collect()
    });
    match IDS.get(word) {
        Some(&id) => id,
        None => {
            assert!(IDS.is_empty(), "test_ids.tsv has no {word}");
            crate::full::namehash::joaat(word)
        }
    }
}

/// The same as a list of keys has it.
#[cfg(test)]
pub(crate) fn id_name(word: &str) -> String {
    format!("0x{:08X}", id(word))
}

/// Whether a test that needs the sample can run; says so when not.
#[cfg(test)]
macro_rules! needs_sample {
    () => {
        if $crate::full::sample::sample().is_none() {
            eprintln!("SKIPPED {}: no VICTORY_TEST_KEY_TABLES", module_path!());
            return;
        }
    };
}
#[cfg(test)]
pub(crate) use needs_sample;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_context_is_read_from_both_tables() {
        let got = contexts(
            "# x\n0000000A\tn\t0000000B\t\t1,2\n",
            "0000000A\tT\tC\t1\t3\t2\n",
        );
        let row = Row {
            all: Some((0xb, vec![1, 2])),
            tree: Some([vec![0xc], vec![1], vec![3]]),
        };
        assert_eq!(got, HashMap::from([(0xa, row)]));
    }
}
