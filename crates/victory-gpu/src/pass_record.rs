//! mac: `VICTORY_RECORD_PASS=<hash>[,<hash>…]` with
//! `VICTORY_RECORD_DIR=<folder>` (off by default): one compute dispatch of a
//! title program named (16 digits) kept whole, everything it reads and what it
//! wrote, so that it can be run again outside the game
//! (`metal::replay_tests`): as it was, or translated anew with other switches,
//! and compared with what the game's GPU wrote. For judging a change of the
//! translator on the title's own inputs; it measures no time.
//!
//! After Florida Driving Sim's dispatch capture (b47366f, RobinWithoutBatman,
//! GPL-3.0-or-later), written anew for this tree.
//!
//! Nothing is recorded until a file `go` is made in the folder (looked for
//! every 16th present; it is removed): then the next `VICTORY_RECORD_MOST`
//! dispatches (1) of each program named are, each into a folder
//! `<hash>-<n>` of its own:
//!
//! - `index.txt`, lines of words and `name=value` ([`Line`]): `pass` (the
//!   groups, the argument bytes), `user`, `param` and `sampler` (what the
//!   arguments are, [`Shape`]), `bind` (each descriptor it reads: its place in
//!   the heap, the entry there, what that names), `in` and `out` (each resource
//!   before and after, a texture by its subresources) and `end`, without which
//!   the record is not whole;
//! - `form.dxil`, the translation that ran, with its root signature, and
//!   `title.cdxil`, the title's program;
//! - the bytes, a file each.
//!
//! **What is recorded is the title's data: never put it into a repository.**
//!
//! Taken only is a program that has every descriptor from its tables. One that
//! reads title memory, indexes the heap, or has root views is left
//! out, as are multisampled textures and the formats [`block`] does not have:
//! the log says why, once for each program and reason. A slot the title writes
//! between the recording of the dispatch and its run is read by the GPU as
//! written last: a slot found changed when the copies are back has a `rewritten`
//! line (it may have changed after the run as well). With `VICTORY_METAL_AB`
//! the bridge may run another form than the one recorded: record without.
//!
//! Three limits more. Nothing in a container says that a program indexes an array
//! of views in a table: of one that does only the first is kept. Where it reads
//! others its record does not give its own bytes; what it writes through others is
//! in no file, and nothing says so. A dispatch by `ExecuteIndirect` is not recorded: of a
//! program that is only run so nothing comes, and nothing is said. And a list
//! the title submits again copies into the same buffers, perhaps while they are
//! being written out: the log says that it ran again, and the record as it was
//! must then be made anew if it does not give its own bytes.

use std::path::PathBuf;

/// Bytes of a block of Metal pixel format `format`, as a texture copy moves
/// it, and the block's side in texels; none for one not recorded (depth with
/// stencil: a copy of it needs a plane named).
pub(crate) fn block(format: u64) -> Option<(u64, u32)> {
    Some(match format {
        // A8, R8 (unorm, snorm, uint, sint), stencil
        1 | 10 | 12..=14 | 253 => (1, 1),
        // R16, RG8, B5G6R5, ABGR4, BGR5A1, depth 16
        20 | 22..=25 | 30 | 32..=34 | 40 | 42 | 43 | 250 => (2, 1),
        // R32, RG16, RGBA8, BGRA8, RGB10A2, RG11B10, RGB9E5, depth 32
        53..=55 | 60 | 62..=65 | 70..=74 | 80 | 81 | 90..=93 | 252 => (4, 1),
        // RG32, RGBA16
        103..=105 | 110 | 112..=115 => (8, 1),
        // RGBA32
        123..=125 => (16, 1),
        // BC1, BC4
        130 | 131 | 140 | 141 => (8, 4),
        // BC2, BC3, BC5, BC6H, BC7
        132..=135 | 142 | 143 | 150..=153 => (16, 4),
        _ => return None,
    })
}

/// A texture as Metal has it (levels the port leaves out are not there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Texture {
    pub(crate) format: u64,
    /// `MTLTextureType`.
    pub(crate) kind: u64,
    pub(crate) usage: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Of a 3D texture its depth, else its slices.
    pub(crate) depth: u32,
    pub(crate) levels: u32,
}

/// `MTLTextureType3D`.
pub(crate) const THREE: u64 = 7;

/// A subresource: its level and slice, its size in texels, its rows of blocks
/// and the bytes from one to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sub {
    pub(crate) level: u32,
    pub(crate) slice: u32,
    pub(crate) size: [u32; 3],
    pub(crate) rows: u32,
    pub(crate) pitch: u64,
}

impl Sub {
    pub(crate) fn bytes(&self) -> u64 {
        self.pitch * u64::from(self.rows) * u64::from(self.size[2])
    }
}

impl Texture {
    pub(crate) fn numbers(&self) -> Vec<u64> {
        vec![self.format, self.kind, self.usage, self.width.into(), self.height.into(), self.depth.into(), self.levels.into()]
    }

    pub(crate) fn of(n: &[u64]) -> Option<Texture> {
        let &[format, kind, usage, width, height, depth, levels] = n else { return None };
        let small = |v: u64| u32::try_from(v).ok();
        Some(Texture { format, kind, usage, width: small(width)?, height: small(height)?, depth: small(depth)?, levels: small(levels)? })
    }

    /// Every subresource; none for a format [`block`] does not have.
    pub(crate) fn subs(&self) -> Vec<Sub> {
        let Some((bytes, side)) = block(self.format) else { return Vec::new() };
        let three = self.kind == THREE;
        let mut out = Vec::new();
        for level in 0..self.levels {
            let at = |v: u32| v.checked_shr(level).unwrap_or(0).max(1);
            let size = [at(self.width), at(self.height), if three { at(self.depth) } else { 1 }];
            let pitch = (u64::from(size[0].div_ceil(side)) * bytes).next_multiple_of(256);
            for slice in 0..if three { 1 } else { self.depth } {
                out.push(Sub { level, slice, size, rows: size[1].div_ceil(side), pitch });
            }
        }
        out
    }
}

/// What every record says of itself, in the log and ([`caution`]) in its
/// index: a program that indexes an array of views in a table cannot be told
/// from one that does not (by what its container has; the translator could
/// tell, with `Options::light_sets`), so the slot it works out is not looked
/// for. A tool that is silent of what it leaves out is worse than one that
/// refuses.
pub(crate) const ARRAYS: &str = "arrays of views in a table are neither recorded nor told: if the program indexes one, the record is incomplete";

/// [`ARRAYS`] as a line of `index.txt`.
pub(crate) fn caution() -> Line {
    Line::new("caution").with("arrays_of_views", "neither_recorded_nor_told").with("if_the_program_indexes_one", "the_record_is_incomplete")
}

/// A line of `index.txt`: a word, then `name=value` with no space in either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) what: String,
    fields: Vec<(String, String)>,
}

impl Line {
    pub(crate) fn new(what: &str) -> Line {
        Line { what: what.to_owned(), fields: Vec::new() }
    }

    pub(crate) fn with(mut self, name: &str, value: impl std::fmt::Display) -> Line {
        let value = value.to_string();
        debug_assert!(!value.contains(char::is_whitespace), "{name}: {value}");
        self.fields.push((name.to_owned(), value));
        self
    }

    pub(crate) fn with_all(self, name: &str, values: impl IntoIterator<Item = u64>) -> Line {
        let all: Vec<String> = values.into_iter().map(|v| v.to_string()).collect();
        self.with(name, all.join(","))
    }

    pub(crate) fn text(&self) -> String {
        let fields: String = self.fields.iter().map(|(n, v)| format!(" {n}={v}")).collect();
        format!("{}{fields}", self.what)
    }

    pub(crate) fn read(text: &str) -> Option<Line> {
        let mut words = text.split_whitespace();
        let mut line = Line::new(words.next()?);
        for w in words {
            let (name, value) = w.split_once('=')?;
            line.fields.push((name.to_owned(), value.to_owned()));
        }
        Some(line)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    pub(crate) fn number(&self, name: &str) -> Option<u64> {
        self.get(name)?.parse().ok()
    }

    pub(crate) fn numbers(&self, name: &str) -> Option<Vec<u64>> {
        let v = self.get(name)?;
        if v.is_empty() { Some(Vec::new()) } else { v.split(',').map(|n| n.parse().ok()).collect() }
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// The programs `VICTORY_RECORD_PASS` names; the word that is none, if one is
/// not.
pub(crate) fn programs(value: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for word in value.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        if word.len() != 16 || !word.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(word.to_owned());
        }
        let hash = word.to_ascii_lowercase();
        if !out.contains(&hash) {
            out.push(hash);
        }
    }
    Ok(out)
}

/// The folder of `VICTORY_RECORD_DIR` as a Windows program finds it: a Mac's
/// path is on Wine's drive Z.
pub(crate) fn folder_of(value: &str) -> Option<PathBuf> {
    let v = value.trim();
    match v {
        "" => None,
        _ if v.starts_with('/') => Some(PathBuf::from(format!("Z:{v}"))),
        _ => Some(PathBuf::from(v)),
    }
}

/// The feature bit a translation's container has when its module makes a
/// sampler from the sampler heap by a number
/// (`D3D_SHADER_FEATURE_SAMPLER_DESCRIPTOR_HEAP_INDEXING`): the translator sets
/// it for what the written module uses (`victory-shader` `emit/shader.rs`,
/// `flags::SAMPLER_HEAP`), and [`victory_shader::emit::HostShader`] has no field
/// for it.
const SAMPLER_HEAP_FEATURE: u64 = 0x400_0000;

/// Whether the translation `dxil` takes samplers from the sampler heap by
/// indices of its own: by the feature flags of its container (`SFI0`). `None`:
/// it has none to tell by.
fn sampler_heap(dxil: &[u8]) -> Option<bool> {
    let container = victory_shader::Container::parse(dxil).ok()?;
    let features: [u8; 8] = container.part(victory_shader::FourCC::SFI0)?.data.get(..8)?.try_into().ok()?;
    Some(u64::from_le_bytes(features) & SAMPLER_HEAP_FEATURE != 0)
}

/// What of a program's arguments and tables cannot be recorded, if anything.
/// (An entry's stride is the size of a buffer's element, and 4 for every
/// texture: it does not say that the program indexes an array in the table.)
pub(crate) fn refused(host: &victory_shader::emit::HostShader, used: &[victory_shader::UsedResource]) -> Option<&'static str> {
    use victory_shader::RootType;
    if host.memory || host.memory_writes {
        return Some("it reads title memory");
    }
    // (A program that only asks a texture for its size has this, too.)
    if host.view_addresses {
        return Some("it reads its views' addresses or sizes from their descriptors");
    }
    if host.heap {
        return Some("it takes views from the heap by indices of its own");
    }
    // (What the sampler heap holds at a number the program works out is not in
    // a record: run again it could be another sampler.)
    match sampler_heap(&host.dxil) {
        Some(false) => {}
        Some(true) => return Some("it takes samplers from the heap by indices of its own"),
        // (Not taken for it, then: a record with the wrong sampler would be
        // read as a fault of the translator's.)
        None => return Some("its translation has no feature flags to tell by whether it takes samplers from the heap"),
    }
    if !host.root_cbvs.is_empty()
        || !host.root_uavs.is_empty()
        || host.root_srvs.iter().any(|&s| s != victory_shader::emit::VIEW_STRIDES)
        || host.user_data.iter().any(|u| u.root == RootType::Descriptor)
    {
        return Some("it has root views");
    }
    used.iter().find_map(|u| match u.root {
        RootType::ImmediateSampler | RootType::Constants => None,
        RootType::Table if !matches!(u.kind, victory_shader::ResourceType::Srv | victory_shader::ResourceType::Uav | victory_shader::ResourceType::Cbv) => {
            Some("it has a sampler from a table")
        }
        RootType::Table => None,
        _ => Some("it has a root argument other than tables and constants"),
    })
}

#[cfg(windows)]
pub(crate) use switch::{asked, asked_again, given_up, next_folder, presented, room};

#[cfg(windows)]
mod switch {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};

    struct Settings {
        programs: Vec<String>,
        folder: PathBuf,
        most: u32,
        mib: u64,
    }

    fn settings() -> Option<&'static Settings> {
        static SETTINGS: OnceLock<Option<Settings>> = OnceLock::new();
        SETTINGS
            .get_or_init(|| {
                let (pass, dir) = (std::env::var("VICTORY_RECORD_PASS").ok(), std::env::var("VICTORY_RECORD_DIR").ok());
                let value = pass.filter(|p| !p.trim().is_empty() && p.trim() != "0")?;
                let programs = match super::programs(&value) {
                    Ok(p) if !p.is_empty() => p,
                    other => {
                        tracing::warn!(?other, "VICTORY_RECORD_PASS is not a list of 16-digit hashes: off");
                        return None;
                    }
                };
                let Some(folder) = dir.as_deref().and_then(super::folder_of).filter(|f| f.is_dir()) else {
                    tracing::warn!("VICTORY_RECORD_PASS needs VICTORY_RECORD_DIR, a folder that is there: off");
                    return None;
                };
                let number = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).filter(|&n| n > 0).unwrap_or(or);
                let (most, mib) = (number("VICTORY_RECORD_MOST", 1) as u32, number("VICTORY_RECORD_MIB", 512));
                tracing::info!(
                    programs = programs.join(","),
                    // (Its name alone: the path has the user's.)
                    folder = folder.file_name().map(|n| n.to_string_lossy().into_owned()),
                    most,
                    mib,
                    "VICTORY_RECORD_PASS: dispatches of these programs are recorded once a file \"go\" is made in the folder"
                );
                Some(Settings { programs, folder, most, mib })
            })
            .as_ref()
    }

    /// Whether any is asked for now: the one load a dispatch costs.
    static ARMED: AtomicBool = AtomicBool::new(false);
    /// Of each program, by its place in the list: how many more are to be
    /// recorded, and how many times one could not be taken yet.
    static LEFT: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
    /// After so many dispatches that could not be taken yet, none is.
    const TRIES: u32 = 256;

    /// A dispatch of program `hash` is recorded now: whether to take it. Each
    /// yes is one of those asked for.
    pub(crate) fn asked(hash: &str) -> bool {
        if !ARMED.load(Ordering::Relaxed) {
            return false;
        }
        let Some(at) = settings().and_then(|s| s.programs.iter().position(|p| p == hash)) else { return false };
        let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
        match left.get_mut(at) {
            Some((n, _)) if *n > 0 => *n -= 1,
            _ => return false,
        }
        ARMED.store(left.iter().any(|(n, _)| *n > 0), Ordering::Relaxed);
        true
    }

    /// One [`asked`] said yes to could not be taken for something that passes:
    /// the program's next is, unless this has happened too often.
    pub(crate) fn asked_again(hash: &str, why: &str) {
        let Some(at) = settings().and_then(|s| s.programs.iter().position(|p| p == hash)) else { return };
        let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
        let Some((n, tries)) = left.get_mut(at) else { return };
        *tries += 1;
        if *tries < TRIES {
            *n += 1;
            ARMED.store(true, Ordering::Relaxed);
        } else if *tries == TRIES {
            tracing::warn!(hash, why, "VICTORY_RECORD_PASS: {TRIES} dispatches in a row could not be recorded: given up");
        }
    }

    /// One that cannot be taken at all: the program is asked for no more.
    pub(crate) fn given_up(hash: &str, why: &str) {
        tracing::warn!(hash, why, "VICTORY_RECORD_PASS: this program's dispatch is not recorded");
        let Some(at) = settings().and_then(|s| s.programs.iter().position(|p| p == hash)) else { return };
        let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((n, _)) = left.get_mut(at) {
            *n = 0;
        }
        ARMED.store(left.iter().any(|(n, _)| *n > 0), Ordering::Relaxed);
    }

    /// The folder the records go into, and the most bytes one may take.
    pub(crate) fn room() -> Option<(&'static Path, u64)> {
        settings().map(|s| (s.folder.as_path(), s.mib << 20))
    }

    /// A new folder in `into` for a record of `hash`.
    pub(crate) fn next_folder(into: &Path, hash: &str) -> std::io::Result<PathBuf> {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        loop {
            let dir = into.join(format!("{hash}-{}", NUMBER.fetch_add(1, Ordering::Relaxed)));
            match std::fs::create_dir(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                made => return made.map(|()| dir),
            }
        }
    }

    /// Called with every present: every 16th looks for the file `go`.
    pub(crate) fn presented(frame: u64) {
        if !frame.is_multiple_of(16) {
            return;
        }
        let Some(s) = settings() else { return };
        if std::fs::remove_file(s.folder.join("go")).is_err() {
            return;
        }
        *LEFT.lock().unwrap_or_else(|e| e.into_inner()) = vec![(s.most, 0); s.programs.len()];
        ARMED.store(true, Ordering::Relaxed);
        tracing::info!(frame, "VICTORY_RECORD_PASS: asked for (the file \"go\")");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entries as the title's programs have them: a stride of 4 at every
    /// texture, of its element at a buffer, 0 at a constant buffer.
    #[test]
    fn a_program_is_not_refused_for_the_size_of_its_elements() {
        use victory_shader::emit::{Options, test_programs};
        use victory_shader::{ResourceType, RootType, UsedResource};
        let host = test_programs::read_and_store(Options { store_guard: true, ..Options::default() }).expect("translated");
        let used = |kind, root, stride, dwords| UsedResource { kind, root, table_offset_dwords: 0, lower_bound: 0, stride, dwords, user_data: 0, slot: 0 };
        let named = [
            used(ResourceType::Srv, RootType::Table, 4, 8),
            used(ResourceType::Uav, RootType::Table, 288, 4),
            used(ResourceType::Cbv, RootType::Table, 0, 4),
            used(ResourceType::Sampler, RootType::ImmediateSampler, 0, 4),
        ];
        assert_eq!(refused(&host, &named), None);
        assert!(refused(&host, &[used(ResourceType::Sampler, RootType::Table, 0, 4)]).is_some());
        assert!(refused(&host, &[used(ResourceType::Srv, RootType::Descriptor, 4, 4)]).is_some());
        let heap = victory_shader::emit::HostShader { heap: true, ..host.clone() };
        assert!(refused(&heap, &named).is_some());
        // Each of the two is refused for what it is: a program that asks a texture
        // for its size reads no title memory.
        let asks = victory_shader::emit::HostShader { view_addresses: true, ..host.clone() };
        let reads = victory_shader::emit::HostShader { memory: true, ..host.clone() };
        assert!(refused(&asks, &named).is_some_and(|why| why.contains("sizes") && !why.contains("memory")));
        assert_eq!(refused(&reads, &named), Some("it reads title memory"));
        // A translation whose container says that it takes samplers from the heap
        // is refused; the test program's does not say so.
        assert_eq!(sampler_heap(&host.dxil), Some(false));
        let features = victory_shader::Container::parse(&host.dxil).expect("a container").part(victory_shader::FourCC::SFI0).expect("the feature flags").data;
        let at = features.as_ptr() as usize - host.dxil.as_ptr() as usize;
        let mut indexed = host.clone();
        indexed.dxil[at..at + 8].copy_from_slice(&(u64::from_le_bytes(features[..8].try_into().unwrap()) | SAMPLER_HEAP_FEATURE).to_le_bytes());
        assert_eq!(refused(&indexed, &named), Some("it takes samplers from the heap by indices of its own"));
        // And one whose container does not say either way is not taken.
        let mut unknown = host.clone();
        unknown.dxil[at - 8..at - 4].copy_from_slice(b"XXXX");
        assert_eq!(sampler_heap(&unknown.dxil), None);
        assert!(refused(&unknown, &named).is_some_and(|why| why.contains("no feature flags")));
        assert!(refused(&victory_shader::emit::HostShader { dxil: Vec::new(), ..host.clone() }, &named).is_some());
    }

    #[test]
    fn a_line_is_read_as_it_was_written() {
        let line = Line::new("bind").with("view", "srv").with_all("entry", [1, u64::MAX, 0]).with_all("none", []);
        let text = line.text();
        assert_eq!(text, "bind view=srv entry=1,18446744073709551615,0 none=");
        let back = Line::read(&text).unwrap();
        assert_eq!(back, line);
        assert_eq!((back.get("view"), back.number("view")), (Some("srv"), None));
        assert_eq!(back.numbers("entry"), Some(vec![1, u64::MAX, 0]));
        assert_eq!((back.numbers("none"), back.numbers("other")), (Some(vec![]), None));
        assert_eq!((Line::read(""), Line::read("a b")), (None, None));
    }

    #[test]
    fn bytes_are_read_back_from_their_digits() {
        assert_eq!(hex(&[0, 0xab, 255]), "00abff");
        assert_eq!(unhex("00abff"), Some(vec![0, 0xab, 255]));
        assert_eq!((unhex("0"), unhex("0g"), unhex("")), (None, None, Some(vec![])));
    }

    #[test]
    fn a_texture_is_copied_by_levels_and_slices_and_a_volume_by_levels() {
        let t = Texture { format: 70, kind: 3, usage: 1, width: 100, height: 3, depth: 2, levels: 3 };
        let subs = t.subs();
        assert_eq!(subs.len(), 6);
        assert_eq!(subs[0], Sub { level: 0, slice: 0, size: [100, 3, 1], rows: 3, pitch: 512 });
        assert_eq!(subs[5], Sub { level: 2, slice: 1, size: [25, 1, 1], rows: 1, pitch: 256 });
        assert_eq!(subs[0].bytes(), 1536);
        let volume = Texture { format: 115, kind: THREE, usage: 3, width: 64, height: 64, depth: 32, levels: 2 };
        assert_eq!(volume.subs().iter().map(|s| (s.slice, s.size, s.bytes())).collect::<Vec<_>>(), [(0, [64, 64, 32], 512 * 64 * 32), (0, [32, 32, 16], 256 * 32 * 16)]);
        // Blocks: 5 texels are two of them.
        let bc = Texture { format: 152, kind: 2, usage: 1, width: 5, height: 5, depth: 1, levels: 1 };
        assert_eq!(bc.subs(), [Sub { level: 0, slice: 0, size: [5, 5, 1], rows: 2, pitch: 256 }]);
        assert!(Texture { format: 260, ..bc }.subs().is_empty(), "depth with stencil");
        assert_eq!(Texture::of(&t.numbers()), Some(t));
        assert_eq!(Texture::of(&[1, 2]), None);
    }

    #[test]
    fn the_switch_takes_hashes_and_a_macs_folder() {
        assert_eq!(programs(" 922E1D0EE1E19A85,be6ce5d849d51127,922e1d0ee1e19a85 "), Ok(vec!["922e1d0ee1e19a85".into(), "be6ce5d849d51127".into()]));
        assert_eq!(programs("1"), Err("1".into()));
        assert_eq!(folder_of("/Users/x/a b"), Some(PathBuf::from("Z:/Users/x/a b")));
        assert_eq!(folder_of("C:\\a"), Some(PathBuf::from("C:\\a")));
        assert_eq!(folder_of(" "), None);
    }
}
