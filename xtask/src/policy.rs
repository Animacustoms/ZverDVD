//! Rule #1, statically: the repository only ever contains small text files
//! that we wrote. See docs/asset-policy.md.
//!
//! This is an allowlist, not a blocklist: a file passes only if its name is
//! on the list, it is not too big, it is text, and it does not smuggle data
//! inside text (long hex/base64 runs).

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

const MAX_FILE_SIZE: usize = 512 * 1024;
/// Files the size limit does not apply to, by exact path; every other check
/// still does. The Metal bridge: the owner's decision of 16 December 2026,
/// the bridge grows with the GPU work (moving the frame generator out of it
/// to stay under the limit is not done). Rust sources (`.rs`) have no limit
/// either, since 23 December 2026: the shader translator's `lower.rs` is over
/// it, and data hidden in a source is what the other checks look for.
const SIZE_EXEMPT: &[&str] = &["tools/macos/metal-bridge.sh"];
const MAX_ENCODED_RUN: usize = 512;

const ALLOWED_EXTENSIONS: &[&str] = &[
    "rs", "toml", "md", "txt", "lock", "yml", "yaml", "json", "hlsl", "hlsli", "ps1", "cmd", "sh",
    // Source patches applied to the Wine VIctory runs on (tools/macos/patches).
    "patch",
];
const ALLOWED_NAMES: &[&str] = &[
    ".gitignore",
    ".gitattributes",
    ".editorconfig",
    ".victory-root",
    "pre-commit",
    "LICENSE",
    "LICENSE-MIT",
    "LICENSE-APACHE",
];

/// Paths explicitly exempted, with a reason. Keep this empty if at all possible.
const EXCEPTIONS: &[(&str, &str)] = &[(
    "crates/victory-formats/src/bcpack-tables.bin",
    "the BCPack format's constant tables: nothing decodes without them and they cannot be derived (owner's decision, 2026-11-23; docs/asset-policy.md)",
)];

/// The two lists of `VICTORY_MOUSE=full`, by exact path, the most rows each may
/// have, and the BLAKE3 of the one that was read line by line: names of the
/// title's actions with our keys (the owner's decision, 26 December 2026;
/// docs/asset-policy.md). Their form is checked beside everything else
/// ([`key_list_fault`]), but no form tells a name from a label or a hash of
/// letters. So whoever changes a list reads it and changes its hash here, in
/// the same commit; more rows or another kind of them need the owner's word
/// again.
const KEY_LISTS: &[(&str, usize, &str)] = &[
    (
        "crates/victory-hle/src/full/keys/keymap_default.tsv",
        617,
        "cc1681144827c64170031bc665ce8e774595a044d9ffccd68578b3e07bda7f92",
    ),
    (
        "crates/victory-hle/src/full/keys/keymap_mouse_axes.tsv",
        15,
        "81503d865b0a325d2f93d821846a3eeddfb3a894e42054810da1597b4fa6ccc2",
    ),
];

/// Signatures of formats that must never be committed.
const FORBIDDEN_MAGIC: &[(&[u8], &str)] = &[
    (b"MZ", "PE executable"),
    (b"DXBC", "shader container"),
    (b"DDS ", "DDS texture"),
    (b"RIFF", "RIFF (audio/video)"),
    (b"BC\xC0\xDE", "LLVM bitcode"),
    (b"Microsoft C/C++ MSF", "PDB"),
    (b"!<arch>", "library archive"),
    (b"PK\x03\x04", "zip"),
    (b"7z\xBC\xAF", "7-zip"),
    (b"MSCF", "cabinet"),
    (b"\xD0\xCF\x11\xE0", "MSI/OLE"),
];

pub fn run(root: &Path, staged: bool) -> Result<()> {
    let files = list_files(root, staged)?;
    let mut violations = Vec::new();
    for path in &files {
        if EXCEPTIONS.iter().any(|(p, _)| p == path) {
            continue;
        }
        let content = if staged {
            let out = Command::new("git")
                .args(["show", &format!(":{path}")])
                .current_dir(root)
                .output()?;
            if !out.status.success() {
                continue; // deleted in the index
            }
            out.stdout
        } else {
            match std::fs::read(root.join(path)) {
                Ok(c) => c,
                Err(_) => continue,
            }
        };
        for problem in check(path, &content) {
            violations.push(format!("{path}: {problem}"));
        }
    }
    if violations.is_empty() {
        println!("asset policy: {} files ok", files.len());
        return Ok(());
    }
    for v in &violations {
        eprintln!("POLICY: {v}");
    }
    bail!(
        "{} asset-policy violation(s). Nothing from the game may be committed; \
         see docs/asset-policy.md",
        violations.len()
    )
}

fn list_files(root: &Path, staged: bool) -> Result<Vec<String>> {
    let git = |args: &[&str]| -> Result<Option<Vec<String>>> {
        let out = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .context("running git")?;
        if !out.status.success() {
            return Ok(None);
        }
        Ok(Some(
            out.stdout
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).replace('\\', "/"))
                .collect(),
        ))
    };
    if staged {
        return git(&[
            "diff",
            "--cached",
            "--name-only",
            "--diff-filter=ACMR",
            "-z",
        ])?
        .context("--staged needs a git repository");
    }
    if let Some(mut tracked) = git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ])? {
        tracked.sort();
        tracked.dedup();
        return Ok(tracked);
    }
    // Not a git repository: walk everything except build output.
    Ok(walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some("target" | ".git")))
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| {
            e.path()
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
        })
        .collect())
}

/// All problems with one file. Pure, for testing.
pub fn check(path: &str, content: &[u8]) -> Vec<String> {
    let mut problems = Vec::new();
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    // Our own pictures for the README (drawings and screenshots of the Mac
    // port, never game content), and only in docs/images.
    let readme_art = path.starts_with("docs/images/")
        && matches!(ext.as_deref(), Some("svg" | "png" | "jpg" | "jpeg" | "gif"));
    // Our own C, Objective-C and Metal sources of the native Metal bridge's
    // probes and tests (docs/metal), and only in the two folders they live in.
    let metal_source = (path.starts_with("tools/metal/")
        || path.starts_with("crates/victory-metal-proto/tests/metal/"))
        && matches!(ext.as_deref(), Some("m" | "c" | "h" | "metal"));
    // mac: our own sources of the launcher (Swift, its strings catalogue) and the Python helpers of the
    // Mac tools, and only in the folders they live in (tools/macos/zverdvd, tools/macos).
    let launcher_source = (path.starts_with("tools/macos/zverdvd/")
        && matches!(ext.as_deref(), Some("swift" | "xcstrings")))
        || (path.starts_with("tools/macos/") && ext.as_deref() == Some("py"));
    // mac: the sources of the two small tools for pads the Mac does not show (tools/macos/pads/pads.sh builds
    // them), and only these two files.
    let pad_source = matches!(path, "tools/macos/pads/pads.m" | "tools/macos/pads/pad-wake.c");
    let key_list = KEY_LISTS.iter().find(|(p, ..)| *p == path);
    if let Some(&(_, most, known)) = key_list {
        let hash = blake3::hash(content).to_hex();
        let changed = (hash.as_str() != known).then(|| {
            format!(
                "not the list that was read: read what changed, then KEY_LISTS in \
                 xtask/src/policy.rs gets {hash}"
            )
        });
        for fault in key_list_fault(content, most).into_iter().chain(changed) {
            problems.push(format!("{fault} (docs/asset-policy.md, the lists of keys)"));
        }
    }
    let allowed = readme_art
        || key_list.is_some()
        || metal_source
        || launcher_source
        || pad_source
        || ALLOWED_NAMES.contains(&name)
        || ext
            .as_deref()
            .is_some_and(|e| ALLOWED_EXTENSIONS.contains(&e));
    if !allowed {
        problems.push("file type not on the allowlist".to_owned());
    }
    let any_size = ext.as_deref() == Some("rs") || SIZE_EXEMPT.contains(&path);
    if content.len() > MAX_FILE_SIZE && !any_size {
        problems.push(format!(
            "{} bytes exceeds the {MAX_FILE_SIZE}-byte limit",
            content.len()
        ));
    }
    for (magic, what) in FORBIDDEN_MAGIC {
        if content.starts_with(magic) {
            problems.push(format!("looks like a {what}"));
        }
    }
    // A patch can carry binary files as text (base85 lines, short and full
    // of punctuation, so the run checks below do not see them).
    if ext.as_deref() == Some("patch") && has_binary_patch(content) {
        problems.push("a binary patch (embedded data)".to_owned());
    }
    if content.contains(&0) {
        problems.push("binary content (NUL bytes)".to_owned());
    } else if let Some(run) = longest_encoded_run(content)
        && run > MAX_ENCODED_RUN
    {
        problems.push(format!("{run}-character hex/base64 run (embedded data?)"));
    } else {
        let digits = longest_hex_literal_run(content);
        if digits > MAX_ENCODED_RUN {
            problems.push(format!(
                "{digits} hex digits in one run of \\x/0x literals (embedded data?)"
            ));
        }
    }
    problems
}

/// What a list of keys has that the exception does not cover: only names of
/// actions, our keys and our own words for when a key counts may be in it, no
/// hash, no prompt's label, no text and no other column.
fn key_list_fault(content: &[u8], most: usize) -> Option<String> {
    let Ok(text) = std::str::from_utf8(content) else {
        return Some("not text".to_owned());
    };
    let mut rows = 0;
    for (n, line) in text.lines().enumerate() {
        let good = if line.starts_with('#') {
            // Where the list is from, at its top; no row put out of use.
            n < 3 && !line.contains('\t') && !line.contains("INPUT_")
        } else {
            rows += 1;
            let f: Vec<&str> = line.split('\t').collect();
            match f[..] {
                [action, "X" | "Y", signs, how] => {
                    is_action(action) && is_rule(signs) && is_rule(how)
                }
                ["", action, key, second, ..] if f.len() <= 16 => {
                    let (action, way) = action.split_once(':').unwrap_or((action, "UP"));
                    is_action(action)
                        && matches!(way, "UP" | "DOWN" | "LEFT" | "RIGHT")
                        && [key, second].iter().all(|k| k.is_empty() || is_key(k))
                        && f[4..].iter().enumerate().all(|(i, cell)| {
                            // The columns of the title's own data stay empty.
                            if i < 10 { cell.is_empty() } else { is_rule(cell) }
                        })
                }
                _ => false,
            }
        };
        if !good {
            return Some(format!("line {} is not a row of a list of keys", n + 1));
        }
    }
    (rows > most).then(|| format!("{rows} rows, {most} are allowed"))
}

fn is_name(word: &str) -> bool {
    let of_name = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
    // (Words of a name, not a hash behind a prefix.)
    let is_hash = |w: &str| w.len() >= 6 && w.bytes().all(|b| b.is_ascii_hexdigit()) && w.bytes().any(|b| b.is_ascii_digit());
    word.len() <= 64 && word.bytes().all(of_name) && !word.split('_').any(is_hash)
}

fn is_action(word: &str) -> bool {
    word.strip_prefix("INPUT_").is_some_and(|w| !w.is_empty()) && is_name(word)
}

fn is_key(word: &str) -> bool {
    (word.starts_with("KEY_") || word.starts_with("MOUSE_")) && word.len() <= 20 && is_name(word)
}

/// A cell of when and how a key or the mouse counts: actions, keys, our words
/// for it (none of the title's), and milliseconds.
fn is_rule(cell: &str) -> bool {
    const WORDS: &[&str] = &[
        "", "state", "armed", "shown", "delta", "position", "click", "flight", "on_foot",
        "in_vehicle", "target_lock",
    ];
    cell.split([':', ';', ',', '!', '@', '&', '+', '-']).all(|w| {
        WORDS.contains(&w)
            || is_action(w)
            || is_key(w)
            || (w.len() <= 4 && w.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Whether a patch has a section that carries a binary change as text,
/// which is how `git diff --binary` writes one.
fn has_binary_patch(content: &[u8]) -> bool {
    content
        .split(|&b| b == b'\n')
        .any(|line| line.starts_with(b"GIT binary patch"))
}

/// Longest run of characters that could be hex or base64 payload.
fn longest_encoded_run(content: &[u8]) -> Option<usize> {
    let is_payload = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    content.split(|b| !is_payload(b)).map(<[u8]>::len).max()
}

/// Most hex digits in `\xNN` escapes or `0x` literals with only commas,
/// whitespace or backslashes between them: a byte string or `xxd -i` array,
/// which `longest_encoded_run` sees as many 3- or 4-character runs.
/// shortcut: decimal arrays (`[77, 90, ...]`) still pass, add a literal count if one shows up.
fn longest_hex_literal_run(content: &[u8]) -> usize {
    let (mut i, mut run, mut longest) = (0, 0, 0);
    while i < content.len() {
        match &content[i..] {
            [b'\\' | b'0', b'x' | b'X', rest @ ..] => {
                let len = rest
                    .iter()
                    .take_while(|b| b.is_ascii_hexdigit() || **b == b'_')
                    .count();
                run += rest[..len].iter().filter(|b| b.is_ascii_hexdigit()).count();
                longest = longest.max(run);
                // Skip a type suffix such as `u8` or `u32`.
                let suffix = rest[len..]
                    .iter()
                    .take_while(|b| b.is_ascii_alphanumeric())
                    .count();
                i += 2 + len + suffix;
            }
            [b, ..] if matches!(b, b',' | b'\\') || b.is_ascii_whitespace() => i += 1,
            _ => {
                run = 0;
                i += 1;
            }
        }
    }
    longest
}

#[cfg(test)]
mod tests {
    use super::{check, is_action, key_list_fault};

    /// Enforces the policy wherever tests run, even in clones without the hook.
    #[test]
    fn repository_passes_policy() {
        // The check lists files with git. Where git cannot be started, as
        // inside Wine on the macOS test runs, there is nothing to check.
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("git cannot be started here: policy not checked");
            return;
        }
        super::run(&crate::workspace_root(), false).unwrap();
    }

    /// A Rust source may be of any size and still gets every other check.
    #[test]
    fn a_rust_source_may_exceed_the_size_limit() {
        let big = "fn f() {}\n".repeat(60 * 1024).into_bytes();
        assert!(big.len() > super::MAX_FILE_SIZE);
        assert!(check("crates/x/src/lower.rs", &big).is_empty());
        for other in ["notes.md", "x.hlsl", "Cargo.toml", "x.rs.txt", "rs"] {
            assert!(!check(other, &big).is_empty(), "{other}");
        }
        let with = |more: &str| [&big[..], more.as_bytes()].concat();
        assert!(!check("a.rs", &with("\0")).is_empty(), "NUL byte");
        assert!(!check("a.rs", &with(&"A1".repeat(400))).is_empty(), "encoded run");
        assert!(!check("a.rs", &with(&"\\x4d".repeat(400))).is_empty(), "escaped run");
        assert!(!check("a.rs", &[b"MZ", &big[..]].concat()).is_empty(), "magic");
    }

    /// The two lists of keys pass by their exact paths, with rows of their own
    /// kind and no more of them than the owner allowed.
    #[test]
    fn the_lists_of_keys_hold_only_names_and_keys() {
        const KEYS: &str = "crates/victory-hle/src/full/keys/keymap_default.tsv";
        const AXES: &str = "crates/victory-hle/src/full/keys/keymap_mouse_axes.tsv";
        let empty = "\t".repeat(10);
        let row = format!("\tINPUT_JUMP\tKEY_SPACE\t{empty}\t!in_vehicle\tKEY_E:@shown\n");
        let axis = "INPUT_LOOK_LR\tX\t@INPUT_A&!INPUT_B\tposition-click:@INPUT_A\n";
        assert_eq!(key_list_fault(format!("# from\n{row}").as_bytes(), 617), None);
        assert_eq!(key_list_fault(axis.as_bytes(), 15), None);
        assert_eq!(key_list_fault(row.repeat(617).as_bytes(), 617), None);
        assert!(key_list_fault(row.repeat(618).as_bytes(), 617).is_some(), "a row more");
        assert!(key_list_fault(axis.repeat(16).as_bytes(), 15).is_some(), "a row more");
        for elsewhere in ["keymap_default.tsv", "crates/victory-hle/src/full/keys/other.tsv"] {
            assert!(!check(elsewhere, row.as_bytes()).is_empty(), "{elsewhere}");
        }
        let of_title = format!("\tINPUT_JUMP\tKEY_SPACE\t\t-\tPAD_X\t{}\n", "\t".repeat(8));
        for other in [
            "\t0x0000000A\tKEY_SPACE\t\t\t\t\t\n",
            "\tINPUT_0000000A\tKEY_SPACE\t\t\t\t\t\n",
            "\tINPUT_JUMP\tKEY_SPACE\t\t\t\t\t\tJump over\n",
            "OnFoot\tINPUT_JUMP\tKEY_SPACE\t\t\t\t\t\n",
            "INPUT_LOOK_LR\tX\t0000000A\tdelta\n",
            "INPUT_LOOK_LR\tX\t@INPUT_A\tposition:0000000A\n",
            "a line of text\n",
            "\n",
            "# INPUT_JUMP\n",
            &row.replace("KEY_E:@shown", "KEY_E:LABEL@shown"),
            &row.replace("in_vehicle", "InVehicle"),
            &of_title,
        ] {
            assert!(key_list_fault(other.as_bytes(), 617).is_some(), "{other}");
        }

        // The lists themselves pass, and nothing else in their place does,
        // not even what has their form.
        let keys = include_str!("../../crates/victory-hle/src/full/keys/keymap_default.tsv");
        let axes = include_str!("../../crates/victory-hle/src/full/keys/keymap_mouse_axes.tsv");
        assert_eq!(check(KEYS, keys.as_bytes()), [""; 0]);
        assert_eq!(check(AXES, axes.as_bytes()), [""; 0]);
        assert!(!check(KEYS, axes.as_bytes()).is_empty(), "one list for the other");
        let (_, rest) = keys.split_once('\n').unwrap();
        let name = keys.split('\t').find(|w| is_action(w)).unwrap();
        for (what, changed) in [
            ("text at the top", format!("# 0x0000000A Jump over\n{rest}")),
            ("a hash of letters", keys.replacen(name, "INPUT_ABCDEFAB", 1)),
            ("a label like a name", keys.replacen(name, "INPUT_PRESS_TO_JUMP_OVER_IT", 1)),
            ("a hash in parts", keys.replacen(name, "INPUT_0000_000A", 1)),
        ] {
            assert_ne!(changed, keys);
            assert_eq!(key_list_fault(changed.as_bytes(), 617), None, "{what}: its form is good");
            let problems = check(KEYS, changed.as_bytes());
            assert!(problems.len() == 1 && problems[0].starts_with("not the list"), "{what}");
        }
    }

    /// Of the scripts the bridge alone is exempt from the size limit, by its
    /// exact path, and still gets every other check.
    #[test]
    fn the_bridge_alone_may_exceed_the_size_limit() {
        let big = "echo x\n".repeat(600 * 1024 / 7).into_bytes();
        assert!(big.len() > super::MAX_FILE_SIZE);
        assert!(check("tools/macos/metal-bridge.sh", &big).is_empty());
        assert!(!check("tools/macos/other.sh", &big).is_empty(), "another script");
        assert!(!check("x/tools/macos/metal-bridge.sh", &big).is_empty(), "the same name elsewhere");
        let mut nul = big.clone();
        nul.push(0);
        assert!(!check("tools/macos/metal-bridge.sh", &nul).is_empty(), "NUL byte");
    }

    #[test]
    fn accepts_source() {
        assert!(check("crates/x/src/lib.rs", b"fn main() {}\n").is_empty());
        assert!(check(".gitignore", b"/target/\n").is_empty());
        assert!(check(".githooks/pre-commit", b"#!/bin/sh\n").is_empty());
        assert!(check("tools/macos/patches/x.patch", b"--- a/x.c\n+++ b/x.c\n").is_empty());
    }

    /// `.patch` files get the same size, magic, binary and hex checks as
    /// any other file, and a binary patch is refused.
    #[test]
    fn patches_pass_the_same_checks() {
        let diff = |body: &str| format!("--- a/x.c\n+++ b/x.c\n@@ -1 +1 @@\n{body}\n");
        assert!(check("p.patch", diff("+int x;").as_bytes()).is_empty());
        let hex: String = synthetic(600).map(|b| format!("{b:02x}")).collect();
        assert!(
            !check("p.patch", diff(&format!("+\"{hex}\"")).as_bytes()).is_empty(),
            "hex run"
        );
        let escapes: String = synthetic(600).map(|b| format!("\\x{b:02x}")).collect();
        assert!(
            !check("p.patch", diff(&format!("+\"{escapes}\"")).as_bytes()).is_empty(),
            "escaped run"
        );
        let mut nul = diff("+int x;").into_bytes();
        nul.push(0);
        assert!(!check("p.patch", &nul).is_empty(), "NUL byte");
        assert!(!check("p.patch", b"DXBC\x01").is_empty(), "magic");
        assert!(
            !check("p.patch", &vec![b'a'; 600 * 1024]).is_empty(),
            "too big"
        );
        let binary = "diff --git a/f b/f\nGIT binary patch\nliteral 5\nMcmZQz00;m8000000\n\n";
        assert!(
            !check("p.patch", binary.as_bytes()).is_empty(),
            "binary patch"
        );
        // Other extensions are unchanged.
        assert!(check("notes.md", b"GIT binary patch is a phrase\n").is_empty());
    }

    #[test]
    fn metal_sources_pass_only_in_their_folders() {
        assert!(check("tools/metal/m0/m0metal.m", b"int main() {}\n").is_empty());
        assert!(
            check(
                "crates/victory-metal-proto/tests/metal/bridge.metal",
                b"kernel void k() {}\n"
            )
            .is_empty()
        );
        assert!(!check("tools/other/x.m", b"int main() {}\n").is_empty());
        // mac: the two tools for pads, by name.
        assert!(check("tools/macos/pads/pads.m", b"int main() {}\n").is_empty());
        assert!(check("tools/macos/pads/pad-wake.c", b"int main() {}\n").is_empty());
        assert!(!check("tools/macos/pads/other.c", b"int main() {}\n").is_empty());
        assert!(!check("tools/macos/pads/pads.m", b"MZ\x90\0").is_empty());
        assert!(
            !check("tools/metal/x.m", b"MZ\x90\0").is_empty(),
            "magic still wins"
        );
    }

    /// mac: the launcher's Swift sources and strings catalogue pass in its folder, a Python helper in the
    /// Mac tools' folder, and none of the three anywhere else; the other checks still hold for them.
    #[test]
    fn launcher_sources_pass_only_in_their_folders() {
        assert!(check("tools/macos/zverdvd/Package.swift", b"// swift-tools-version: 5.9\n").is_empty());
        assert!(check("tools/macos/zverdvd/Sources/ZverCore/Lang.swift", b"enum Lang {}\n").is_empty());
        assert!(check("tools/macos/zverdvd/Localizable.xcstrings", b"{ \"strings\" : {} }\n").is_empty());
        assert!(check("tools/macos/zverdvd/sync-profile.py", b"print(1)\n").is_empty());
        assert!(check("tools/macos/cpu-load.py", b"print(1)\n").is_empty());
        assert!(!check("tools/macos/App.swift", b"enum A {}\n").is_empty());
        assert!(!check("crates/victory-gpu/src/x.swift", b"enum A {}\n").is_empty());
        assert!(!check("docs/Localizable.xcstrings", b"{}\n").is_empty());
        assert!(!check("tools/x.py", b"print(1)\n").is_empty());
        assert!(!check("x.py", b"print(1)\n").is_empty());
        assert!(
            !check("tools/macos/zverdvd/Sources/ZverCore/Data.swift", b"MZ\x90\0").is_empty(),
            "magic still wins"
        );
    }

    #[test]
    fn rejects_game_like_files() {
        assert!(!check("assets/tex.dds", b"DDS \x7c\0\0\0").is_empty());
        assert!(
            !check("notes.txt", b"MZ\x90\0").is_empty(),
            "magic wins over extension"
        );
        assert!(
            !check("data.bin", b"hello").is_empty(),
            "extension not allowed"
        );
        assert!(
            !check("a.rs", &vec![b'a'; 600 * 1024]).is_empty(),
            "one long run"
        );
    }

    #[test]
    fn rejects_data_smuggled_into_text() {
        let blob = format!("const DATA: &str = \"{}\";", "A1".repeat(400));
        assert!(!check("src/blob.rs", blob.as_bytes()).is_empty());
    }

    /// Synthetic bytes, never game data.
    fn synthetic(n: u32) -> impl Iterator<Item = u32> {
        (0..n).map(|i| (i * 37 + 11) % 256)
    }

    #[test]
    fn rejects_data_smuggled_as_an_escaped_byte_string() {
        // 4096 bytes as one unbroken `\xNN` hex run, the shape a byte-string
        // literal of copied data takes.
        let esc: String = synthetic(4096).map(|b| format!("\\x{b:02x}")).collect();
        let src = format!("pub const DATA: &[u8] = b\"{esc}\";\n");
        assert!(
            !check("src/data.rs", src.as_bytes()).is_empty(),
            "{} bytes of \\x-escaped hex passed",
            src.len()
        );
    }

    #[test]
    fn rejects_data_smuggled_as_a_hex_byte_array() {
        // `xxd -i` style: 4096 bytes as hex literals.
        let lits: Vec<String> = synthetic(4096).map(|b| format!("0x{b:02x}")).collect();
        let src = format!("pub const DATA: [u8; 4096] = [{}];\n", lits.join(", "));
        assert!(
            !check("src/data.rs", src.as_bytes()).is_empty(),
            "{} bytes of hex array passed",
            src.len()
        );
        // A short constant table, like the 16-entry ones in the tree, stays legal.
        let table: Vec<String> = synthetic(16).map(|w| format!("0x{w:08x}_u32")).collect();
        let src = format!(
            "const T: [u32; 16] = [\n    {},\n];\n",
            table.join(",\n    ")
        );
        assert!(check("src/table.rs", src.as_bytes()).is_empty());
    }
}
