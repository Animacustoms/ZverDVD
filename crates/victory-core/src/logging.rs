//! One tracing setup for every binary.
//!
//! Filter with `VICTORY_LOG` (falls back to `RUST_LOG`), e.g.
//! `VICTORY_LOG=victory_loader=trace,info`. Debug and trace output exist
//! only in builds with the `diagnostics` feature; a plain release build
//! logs info and above whatever the filter asks for.
//!
//! mac: the home folder is printed as `~`, in a Mac path and in Wine's name
//! for it (`Z:\Users\<name>\..`): it holds the account's name, and logs are
//! attached to bug reports. Only the text is changed, by the log's writer;
//! what is printed past it goes through [`tilde`].

use std::borrow::Cow;
use std::io::{self, Write};
use std::sync::LazyLock;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// The most verbose level this build can log.
const CAP: LevelFilter = if cfg!(feature = "diagnostics") {
    LevelFilter::TRACE
} else {
    LevelFilter::INFO
};

pub fn init(default_level: &str) {
    let filter = std::env::var("VICTORY_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .ok()
        .and_then(|v| EnvFilter::try_new(v).ok())
        .unwrap_or_else(|| EnvFilter::new(default_level));
    let _ = tracing_subscriber::registry()
        .with(CAP)
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_writer(|| Tilde(io::stderr())),
        )
        .try_init();
}

/// The home folder's parts (`Users`, `<name>`), none where it is not known.
/// Wine drops `HOME` and gives `WINEHOMEDIR` (`\??\Z:\Users\<name>`).
static HOME: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
    ["WINEHOMEDIR", "HOME", "USERPROFILE"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .map_or_else(Vec::new, |home| parts(&home))
});

fn separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

/// The folders of `home` after its drive. Fewer than two are no one's home
/// (`/`, `/root`), and nothing is replaced then.
fn parts(home: &str) -> Vec<Vec<u8>> {
    let home = home.trim_start_matches(r"\??\").trim_start_matches(r"\\?\");
    let home = match home.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => &home[2..],
        _ => home.strip_prefix("unix").unwrap_or(home),
    };
    let parts = home.as_bytes().split(|b| separator(*b));
    let parts: Vec<_> = parts
        .filter(|p| !p.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    if parts.len() < 2 { Vec::new() } else { parts }
}

/// Where the home folder that begins at `text[at]` ends: its parts, each
/// after separators of either kind (two of them where a path is quoted),
/// and then no more of the name.
fn home_at(text: &[u8], at: usize, home: &[Vec<u8>]) -> Option<usize> {
    let mut end = at;
    for part in home {
        let name = end + text[end..].iter().take_while(|b| separator(**b)).count();
        let after = name + part.len();
        if name == end || !text.get(name..after)?.eq_ignore_ascii_case(part) {
            return None;
        }
        end = after;
    }
    let more = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') || !b.is_ascii();
    (!home.is_empty() && !text.get(end).is_some_and(more)).then_some(end)
}

/// `text` with `~` for the folder `home`, and for Wine's drive before it.
fn replaced<'a>(text: &'a [u8], home: &[Vec<u8>]) -> Cow<'a, [u8]> {
    let mut out: Vec<u8> = Vec::new();
    // What of `text` is in `out`, and where to look on.
    let (mut taken, mut at) = (0, 0);
    while at < text.len() {
        if !separator(text[at]) {
            at += 1;
            continue;
        }
        let Some(end) = home_at(text, at, home) else {
            at += 1;
            continue;
        };
        out.extend_from_slice(&text[taken..at]);
        if out.ends_with(b"Z:") {
            out.truncate(out.len() - 2);
        }
        out.push(b'~');
        (taken, at) = (end, end);
    }
    if taken == 0 {
        return Cow::Borrowed(text);
    }
    out.extend_from_slice(&text[taken..]);
    Cow::Owned(out)
}

/// `text` for the log: the home folder in it as `~`. For what is printed
/// without the log's writer.
pub fn tilde(text: &str) -> Cow<'_, str> {
    match replaced(text.as_bytes(), &HOME) {
        Cow::Borrowed(_) => Cow::Borrowed(text),
        // Whole parts of the text were replaced: it is still UTF-8.
        Cow::Owned(out) => Cow::Owned(String::from_utf8_lossy(&out).into_owned()),
    }
}

/// The log's writer: each line comes in one piece and leaves with `~`.
struct Tilde<W>(W);

impl<W: Write> Write for Tilde<W> {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        self.0.write_all(&replaced(line, &HOME))?;
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        let home = parts("/Users/ivan");
        String::from_utf8(replaced(text.as_bytes(), &home).into_owned()).unwrap()
    }

    #[test]
    fn the_home_folder_is_printed_as_a_tilde() {
        for (text, expected) in [
            ("/Users/ivan/game/x.log", "~/game/x.log"),
            (r"Z:\Users\ivan\game", r"~\game"),
            (r"root=Z:/Users/ivan/game/", "root=~/game/"),
            ("PATH=/opt/biz:/Users/ivan/bin", "PATH=/opt/biz:~/bin"),
            (r#"set="Z:\\Users\\ivan\\game""#, r#"set="~\\game""#),
            (r"\\?\Z:\Users\ivan\game", r"\\?\~\game"),
            (r"\??\unix\Users\ivan\x", r"\??\unix~\x"),
            ("A=/Users/ivan B=/Users/ivan/b", "A=~ B=~/b"),
            ("dlopen(/Users/Ivan, 5)", "dlopen(~, 5)"),
            ("\x1b[0mZ:\\Users\\ivan\\d\x1b[2m", "\x1b[0m~\\d\x1b[2m"),
        ] {
            assert_eq!(shown(text), expected);
        }
        // Another's folder, or none: as it was.
        for text in [
            "/Users/ivan2/game",
            "/Users/ivan-old/game",
            "/Users/иван/ivan",
            "/Users/Shared/ivan",
            r"C:\users\crossover\AppData",
            "/Users",
            "/Users/",
            "ivan and a / in a line",
            "",
        ] {
            assert_eq!(shown(text), text);
            assert!(matches!(
                replaced(text.as_bytes(), &parts("/Users/ivan")),
                Cow::Borrowed(_)
            ));
        }
    }

    #[test]
    fn the_home_folder_is_read_as_wine_gives_it() {
        let home = parts("/Users/ivan");
        for name in [
            r"\??\Z:\Users\ivan",
            r"\??\unix\Users\ivan",
            r"Z:\Users\ivan\",
            r"\\?\Z:\Users\ivan",
        ] {
            assert_eq!(parts(name), home, "{name}");
        }
        assert_eq!(parts("/Volumes/Disk/home/ivan").len(), 4);
        for name in ["", "/", "/root", r"C:\"] {
            assert!(parts(name).is_empty(), "{name}");
            assert_eq!(&*replaced(b"/root/x C:/", &parts(name)), b"/root/x C:/");
        }
    }

    /// Through the log's own writer, with this computer's home folder.
    #[test]
    fn the_writer_leaves_the_account_out() {
        let Some(home) = ["WINEHOMEDIR", "HOME", "USERPROFILE"]
            .iter()
            .find_map(|name| std::env::var(name).ok())
            .filter(|home| !parts(home).is_empty())
        else {
            return;
        };
        let line = format!("storage={home}/data\n");
        let mut writer = Tilde(Vec::new());
        writer.write_all(line.as_bytes()).unwrap();
        writer.flush().unwrap();
        let out = String::from_utf8(writer.0).unwrap();
        assert!(out.starts_with("storage=") && out.ends_with("~/data\n"));
        let account = parts(&home).pop().unwrap();
        assert!(!out.contains(std::str::from_utf8(&account).unwrap()));
        assert_eq!(tilde(&line), out);
    }
}
