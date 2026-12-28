//! The player's file (`keymappings.xml`): only the keys that differ from the
//! table's, two slots per binding.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::table::{Binding, is_bindable, parse_key};

/// One entry of the file as it is written there.
pub(super) type Entry = (String, [Option<String>; 2]);

/// The folder of the title's data, where the player's file is looked for.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn is_in(folder: &Path) {
    let _ = FOLDER.set(folder.to_path_buf());
}

/// The player's file: `VICTORY_KEYMAP_FILE`, else `keymappings.xml` in the
/// data folder (`VICTORY_DATA_DIR`).
pub(super) fn path() -> Option<PathBuf> {
    let named = std::env::var_os("VICTORY_KEYMAP_FILE").filter(|p| !p.is_empty());
    named
        .map(PathBuf::from)
        .or_else(|| Some(FOLDER.get()?.join("keymappings.xml")))
}

/// The `<Item key="...">` entries of a `CustomMappings` file: id -> two slots.
pub(super) fn parse_user(text: &str) -> Result<Vec<Entry>, String> {
    /// The tags and texts of the file (no entities: what a `CustomMappings` file holds).
    #[derive(Debug, PartialEq)]
    enum Tok {
        Open(String, Option<String>),
        Empty(String),
        Close(String),
        Text(String),
    }
    let mut toks = Vec::new();
    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        let txt = rest[..lt].trim();
        if !txt.is_empty() {
            toks.push(Tok::Text(txt.to_owned()));
        }
        // A player leaves whole entries out this way: nothing in it counts.
        if let Some(comment) = rest[lt..].strip_prefix("<!--") {
            let end = comment.find("-->").ok_or("unterminated comment")?;
            rest = &comment[end + 3..];
            continue;
        }
        let gt = rest[lt..].find('>').ok_or("unterminated tag")? + lt;
        let tag = rest[lt + 1..gt].trim();
        rest = &rest[gt + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            toks.push(Tok::Close(name.trim().to_owned()));
            continue;
        }
        let (body, empty) = match tag.strip_suffix('/') {
            Some(b) => (b.trim(), true),
            None => (tag, false),
        };
        let name = body.split_whitespace().next().unwrap_or("").to_owned();
        let key = body
            .find("key=\"")
            .and_then(|at| body[at + 5..].split('"').next())
            .map(str::to_owned);
        toks.push(if empty {
            Tok::Empty(name)
        } else {
            Tok::Open(name, key)
        });
    }
    let start = toks
        .iter()
        .position(|t| matches!(t, Tok::Open(n, _) | Tok::Empty(n) if n == "Actions"))
        .ok_or("no <Actions>")?;
    if matches!(toks[start], Tok::Empty(_)) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut i = start + 1;
    let item = |t: Option<&Tok>| matches!(t, Some(Tok::Open(n, None)) if n == "Item");
    let close = |t: Option<&Tok>| matches!(t, Some(Tok::Close(n)) if n == "Item");
    loop {
        let id = match toks.get(i) {
            Some(Tok::Close(n)) if n == "Actions" => break,
            Some(Tok::Open(n, Some(key))) if n == "Item" => key.clone(),
            Some(other) => return Err(format!("unexpected {other:?} in <Actions>")),
            None => return Err("cut off: no </Actions>".into()),
        };
        i += 1;
        let mut slots: [Option<String>; 2] = [None, None];
        for slot in &mut slots {
            match toks.get(i) {
                Some(Tok::Empty(n)) if n == "Item" => i += 1,
                t if item(t) => {
                    i += 1;
                    // `<Item>KEY</Item>` entries; the first is the key (more = a chord).
                    while item(toks.get(i)) {
                        if let (Some(Tok::Text(k)), true) =
                            (toks.get(i + 1), close(toks.get(i + 2)))
                        {
                            if slot.is_none() {
                                *slot = Some(k.clone());
                            }
                            i += 3;
                        } else {
                            return Err(format!("{id}: a key is not <Item>KEY</Item>"));
                        }
                    }
                    if !close(toks.get(i)) {
                        return Err(format!("{id}: slot not closed"));
                    }
                    i += 1;
                }
                other => return Err(format!("{id}: slot is {other:?}")),
            }
        }
        if !close(toks.get(i)) {
            return Err(format!("{id}: not two slots"));
        }
        i += 1;
        out.push((id, slots));
    }
    Ok(out)
}

/// The file's entries into the bindings, by id: how many were used, and the
/// ids of those with an action or a key this version does not know. Those
/// change nothing: a misspelt key does not take the action's key away.
pub(super) fn apply_user(bindings: &mut [Binding], entries: Vec<Entry>) -> (usize, Vec<String>) {
    let mut used = 0;
    let mut unknown = Vec::new();
    for (id, slots) in entries {
        let keys = slots.map(|s| match s {
            None => Some(None),
            Some(name) => parse_key(&name).filter(|&k| is_bindable(k)).map(Some),
        });
        match (bindings.iter_mut().find(|b| b.id == id), keys) {
            (Some(b), [Some(first), Some(second)]) => {
                b.keys = [first, second];
                used += 1;
            }
            _ => unknown.push(id),
        }
    }
    (used, unknown)
}
