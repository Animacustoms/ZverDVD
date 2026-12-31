//! mac: the pipeline pre-build on Metal: `victory translate --cache --pipelines <the title's folder>` with the run's own
//! switches (`VICTORY_GPU=metal` among them) makes pipelines of the title's shader pack into the bridge's archive, where the
//! run looks for them (`VICTORY_METAL_CACHE`, else `VICTORY_CACHE_DIR`). The title does not run, and its files are only read.
//!
//! **Which.** The pack lists 27,000, and a ride draws with some hundreds of them. `VICTORY_PREBUILD_SCOPE`: without it, or
//! with `usual`, those the player's own list has (`early-pipelines.txt`), every compute pipeline, and the graphics ones
//! [`Prebuild::structural`] picks; `compute`: the player's list and the compute ones; `all`: the whole pack; `list`: those of
//! `VICTORY_PREBUILD_LIST` alone. That is a file of keys, one a line; with the other scopes they are made first, beside theirs.
//!
//! **In what order.** The player's list and the compute ones as said, then the rest; in each, those of the largest programs
//! first ([`first`]): how long one takes goes by its programs' size, and one that takes long is a wait in the title. So a
//! pre-build that is stopped early (`VICTORY_PREBUILD_MINUTES`, or by the player) has done the most useful part.
//!
//! **What is kept.** Pipelines are made in rounds of [`ROUND`] at most, and of [`ROUND_TIME`] or little more. After each the archive is saved into a file of its own and
//! opened from it, and only then are the round's keys written down ([`Marks`], a file beside the archives): a pre-build
//! stopped at any point loses the round it was in, and the next one goes on behind what is written down. The marks hold for
//! one system, one bridge, one converter, one program and one set of switches ([`set`]); for another set everything is made
//! again, and what the archive has already is only looked up.
//!
//! **How much.** Threads by the Mac's memory ([`threads_for`]; `VICTORY_PREBUILD_THREADS`: from 1 to 16, to measure by). It
//! does not begin without room for what it would write, and stops before the disk is full.
//!
//! **`VICTORY_PREBUILD_LOOK=1`**: adds nothing and marks nothing; says of how many pipelines all was found in the archive.
//!
//! The pre-build on Metal and its scopes are Florida Driving Sim's idea (v1.5.1, `apps/fds-run/src/prebuild.rs`,
//! GPL-3.0-or-later), as are which files are read first and the usual states; the rounds, marks and limits are ours.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use victory_gpu::pipeline::ahead::{self, Kind, Made, Saved};
use victory_gpu::pipeline::{self, Prebuild};

use super::{Job, each};
use crate::translate::lock;

/// Pipelines between two saves, at most.
const ROUND: usize = 1024;
/// How long a round takes new ones: the large programs are first, and a stop loses the round it is in. (Not less: each
/// round is a file more for the title to open at its start.)
const ROUND_TIME: Duration = Duration::from_secs(60);
/// What one takes of the disk, at most and roughly (a run's archive has 0.27 MB for one, and the converted programs lie
/// beside it), and what is left free whatever happens.
const ONE: u64 = 512 << 10;
const KEEP_FREE: u64 = 2 << 30;

/// Compact states (`victory_game::pipelines`) for a record whose own are not named: depth tested and written, less; solid,
/// back faces culled, clipped by depth.
pub(super) const USUAL_DEPTH: [u8; 24] = [1, 1, 2, 0, 0xFF, 0xFF, 1, 1, 1, 8, 1, 1, 1, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
pub(super) const USUAL_RASTER: [u8; 16] = [3, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];

/// Another file with containers of the title's, by its name's hash ([`is_named`]): its name is not ours to spread.
const PACKS_FILE: &str = "e907040bba5f9a4a";

/// Whether the file's name, in small letters, has this hash (the first 16 digits of its BLAKE3).
fn is_named(name: &str, hash: &str) -> bool {
    blake3::hash(name.as_bytes()).to_hex()[..16] == *hash
}

/// The files the pack and its databases lie in, by name. (The title's program holds a few containers too.)
pub(super) fn likely(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    name.contains("shader") || is_named(&name, PACKS_FILE) || name == "appdata0.rpf" || name.ends_with(".exe")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Usual,
    Compute,
    All,
    List,
}

impl Scope {
    fn of(value: Option<&str>) -> Result<Scope> {
        Ok(match value.map(str::trim) {
            None | Some("" | "usual") => Scope::Usual,
            Some("compute") => Scope::Compute,
            Some("all") => Scope::All,
            Some("list") => Scope::List,
            Some(other) => anyhow::bail!("VICTORY_PREBUILD_SCOPE={other}: it takes usual, compute, all or list"),
        })
    }

    /// Whether a pipeline is made, and when: the lower the sooner. `listed`: in `VICTORY_PREBUILD_LIST`; `early`: an earlier
    /// run drew with it.
    fn place(self, listed: bool, early: bool, kind: Kind, structural: bool) -> Option<u8> {
        match self {
            _ if listed => Some(0),
            Scope::List => None,
            _ if early => Some(0),
            _ if kind == Kind::Compute => Some(1),
            Scope::Usual | Scope::All if structural => Some(2),
            Scope::All => Some(3),
            _ => None,
        }
    }
}

/// One to make: its place ([`Scope::place`]), its programs' bytes, key, record and kind.
type Todo = (u8, usize, String, Job, Kind);

/// The order: by place, the large programs of a place first, and those alike by their keys.
fn first(a: &(u8, usize, &str), b: &(u8, usize, &str)) -> std::cmp::Ordering {
    a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2))
}

/// `VICTORY_PREBUILD_MINUTES`: how long pipelines are made; `None` where it is not set.
fn minutes(value: Option<&str>) -> Result<Option<Duration>> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Ok(None) };
    match v.parse::<u64>() {
        Ok(n @ 1..=600) => Ok(Some(Duration::from_secs(n * 60))),
        _ => anyhow::bail!("VICTORY_PREBUILD_MINUTES={v}: it takes a number from 1 to 600"),
    }
}

/// How many make pipelines at once on a Mac with `memory` bytes, where `asked` were asked for: each holds a program in
/// translation and in Metal's compiler.
fn threads_for(memory: u64, asked: usize) -> usize {
    let most = match memory.div_ceil(1 << 30) {
        0..=16 => 2,
        17..=24 => 4,
        _ => 8,
    };
    asked.clamp(1, most)
}

/// A key as the lists have it.
fn is_key(line: &str) -> bool {
    line.len() == 32 && line.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Switches that change no pipeline: where things lie, what is said, how the run is started, and what the menu over the game
/// is told. (Which switches win over the menu, `VICTORY_GIVEN`, need not count: what comes of it, the effects chosen there, is
/// in this process's own switches by now, `victory_hle::settings::load_for_programs`.)
const NOT_OF_THE_SET: [&str; 15] = [
    "VICTORY_CACHE_DIR",
    "VICTORY_METAL_CACHE",
    "VICTORY_LOG",
    "VICTORY_REPORT_EVERY",
    "VICTORY_TRANSLATE_LIMIT",
    "VICTORY_CPU_LOAD",
    "VICTORY_APP",
    "VICTORY_APP_NAME",
    "VICTORY_QOS",
    "VICTORY_PADS",
    "VICTORY_GIVEN",
    "VICTORY_LANG",
    "VICTORY_MODE_NAME",
    "VICTORY_METAL_ARCHIVE_THREADS",
    "VICTORY_METAL_COMPILE_MAX",
];

/// What the marks hold for: what makes the pipelines (`made_by`), this program and the switches. Every switch counts that is
/// not known to change nothing: one too many costs a pass over the archive, one forgotten a mark that is not true.
fn set(made_by: &str, program: &[u8], switches: impl Iterator<Item = (String, String)>) -> String {
    let mut switches: Vec<_> = (switches)
        .filter(|(k, _)| k.starts_with("VICTORY_") && !k.starts_with("VICTORY_PREBUILD_") && !NOT_OF_THE_SET.contains(&k.as_str()))
        .collect();
    switches.sort();
    let mut h = blake3::Hasher::new();
    let mut put = |part: &[u8]| {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part);
    };
    put(made_by.as_bytes());
    put(program);
    for (k, v) in &switches {
        put(k.as_bytes());
        put(v.as_bytes());
    }
    h.finalize().to_hex()[..32].to_owned()
}

/// What a mark says of a pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    /// All of it is in the archive.
    Kept,
    /// It has no pixel program: the archive does not take it, or not all of it.
    DepthOnly,
    /// The archive would not take it: the run makes it.
    NotTaken,
}

impl Mark {
    const ALL: [(Mark, char); 3] = [(Mark::Kept, 'k'), (Mark::DepthOnly, 'd'), (Mark::NotTaken, 'n')];

    fn of(made: &Made) -> Mark {
        match made {
            m if m.refused > 0 => Mark::NotTaken,
            m if m.left_out > 0 => Mark::DepthOnly,
            _ => Mark::Kept,
        }
    }

    fn letter(self) -> char {
        Mark::ALL.iter().find(|(m, _)| *m == self).expect("all are there").1
    }
}

/// The pipelines that are done, by key: a text file beside the archives, one for each set.
///
/// ```text
/// victory pre-build 1 <set>
/// @ <the archive the lines below went to, or - if none was needed>
/// <key> <k, d or n>
/// ```
///
/// Written round by round, behind the archive's own save. A line cut short by a stop is no line; those under an archive that
/// is gone do not count.
struct Marks {
    path: PathBuf,
    head: String,
    done: HashMap<String, Mark>,
}

impl Marks {
    fn open(folder: &Path, set: &str) -> Marks {
        let path = folder.join(format!("prebuilt-{set}.txt"));
        let text = std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let head = format!("victory pre-build 1 {set}");
        let done = Self::read(&text, &head, |file| folder.join(file).is_file());
        Marks { path, head, done }
    }

    fn read(text: &str, head: &str, there: impl Fn(&str) -> bool) -> HashMap<String, Mark> {
        let mut done = HashMap::new();
        // (Whole lines alone: the last piece has no end.)
        let mut lines = text.split_inclusive('\n').filter_map(|l| l.strip_suffix('\n'));
        if lines.next() != Some(head) {
            return done;
        }
        let mut counts = false;
        for line in lines {
            if let Some(file) = line.strip_prefix("@ ") {
                counts = file == "-" || there(file);
            } else if counts
                && let Some((key, letter)) = line.split_once(' ')
                && is_key(key)
                && let Some(&(mark, _)) = Mark::ALL.iter().find(|(_, l)| letter.len() == 1 && letter.starts_with(*l))
            {
                done.insert(key.to_owned(), mark);
            }
        }
        done
    }

    /// A round's: `file` is the archive it went to, empty if nothing was added.
    fn add(&mut self, file: &str, round: Vec<(String, Mark)>) -> std::io::Result<()> {
        if round.is_empty() {
            return Ok(());
        }
        let old = std::fs::read(&self.path).unwrap_or_default();
        let ours = old.strip_prefix(self.head.as_bytes()).is_some_and(|rest| rest.starts_with(b"\n"));
        let mut text = String::new();
        if !ours {
            text = format!("{}\n", self.head);
        } else if !old.ends_with(b"\n") {
            text.push('\n');
        }
        text += &format!("@ {}\n", if file.is_empty() { "-" } else { file });
        for (key, mark) in &round {
            text += &format!("{key} {}\n", mark.letter());
        }
        let mut to = std::fs::OpenOptions::new().create(true).write(true).append(ours).truncate(!ours).open(&self.path)?;
        to.write_all(text.as_bytes())?;
        to.sync_all()?;
        self.done.extend(round);
        Ok(())
    }
}

/// Ends a round: its pipelines are marked only if the archive says that all of them are on the disk. How many are lost, that is
/// neither marked nor counted on: the run makes them.
fn settle(marks: &mut Marks, saved: &Saved, round: Vec<(String, Mark)>) -> std::io::Result<usize> {
    if !saved.ok {
        return Ok(round.len());
    }
    marks.add(&saved.file, round)?;
    Ok(0)
}

/// The keys of the player's own list against the pack's.
#[derive(Debug, Default, PartialEq, Eq)]
struct Known {
    /// Keys in the list; of them, those a record of the pack has.
    listed: usize,
    in_pack: usize,
    /// Records with usual states, which the list cannot know: their keys; of them, those not chosen for another reason.
    usual: usize,
    usual_left: usize,
}

impl Known {
    /// The listed ones no record has, and how many of them, at most, are among the records with usual states. (A key is a hash:
    /// which are is not to be told from it.)
    fn unknown(&self) -> (usize, usize) {
        let unknown = self.listed.saturating_sub(self.in_pack);
        (unknown, unknown.min(self.usual))
    }
}

/// What was made of one kind.
#[derive(Default)]
struct Sum {
    n: usize,
    /// Of them: all was found in the archive; something was added to it; something was missing and not added.
    found: usize,
    added: usize,
    missing: usize,
    /// With a part that is not for the archive (no pixel program), whatever became of the rest.
    left_out: usize,
    ms: f64,
    longest: f64,
}

impl Sum {
    fn add(&mut self, m: &Made) {
        self.n += 1;
        self.found += usize::from(m.missed == 0 && m.left_out == 0);
        self.added += usize::from(m.added > 0);
        // (By what was added, not by the misses: one asked for twice, its compiler gone the first time, misses twice.)
        self.missing += usize::from(m.refused > 0 || (m.missed > 0 && m.added == 0));
        self.left_out += usize::from(m.left_out > 0);
        self.ms += m.ms;
        self.longest = self.longest.max(m.ms);
    }
}

pub(super) fn run(
    pack: &Path,
    jobs: &[Job],
    asked: usize,
    started: Instant,
    prepare: impl Fn(Job) -> Result<Prebuild, String> + Sync,
    usual: impl Fn(Job) -> bool + Sync,
) -> Result<()> {
    let switch = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let scope = Scope::of(switch("VICTORY_PREBUILD_SCOPE").as_deref())?;
    let look = switch("VICTORY_PREBUILD_LOOK").is_some_and(|v| v.trim() != "0");
    let list: HashSet<String> = match switch("VICTORY_PREBUILD_LIST") {
        Some(file) => {
            let text = std::fs::read_to_string(&file).with_context(|| format!("VICTORY_PREBUILD_LIST={file}"))?;
            text.lines().map(str::trim).filter(|l| is_key(l)).map(str::to_owned).collect()
        }
        None => HashSet::new(),
    };
    anyhow::ensure!(scope != Scope::List || !list.is_empty(), "VICTORY_PREBUILD_SCOPE=list: VICTORY_PREBUILD_LIST has no keys");
    let Some(archive) = ahead::begin(look) else {
        anyhow::bail!("no pipeline archive: VICTORY_METAL_CACHE and VICTORY_CACHE_DIR name no folder it can be in, or it is off");
    };
    let limit = minutes(switch("VICTORY_PREBUILD_MINUTES").as_deref())?;
    let threads = match switch("VICTORY_PREBUILD_THREADS") {
        Some(v) => match v.trim().parse() {
            Ok(n @ 1..=16) => n,
            _ => anyhow::bail!("VICTORY_PREBUILD_THREADS={v}: it takes a number from 1 to 16"),
        },
        None => threads_for(archive.memory, asked),
    };
    // (Wine's drive of the Mac's whole disk, as the bridge takes it off.)
    let folder = PathBuf::from(format!("Z:{}", archive.folder));
    let program = std::env::current_exe().and_then(std::fs::read).context("this program's own file")?;
    let switches = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.to_string_lossy().into_owned())));
    let set = set(&archive.made_by, &program, switches);
    drop(program);
    let mut marks = Marks::open(&folder, &set);
    println!("pipelines    archive {} ({} files, {} MB); {}; set {set}", archive.folder, archive.opened, archive.bytes >> 20, archive.made_by);

    // Every record's key, which needs no translation; one record a key.
    let skipped: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());
    let skip = |why: String| *lock(&skipped).entry(why).or_default() += 1;
    let picked: Mutex<BTreeMap<String, (u8, usize, Job, Kind)>> = Mutex::new(BTreeMap::new());
    // (With whether the key is of usual states.)
    let keys: Mutex<HashMap<String, bool>> = Mutex::new(HashMap::new());
    each(jobs, asked, |job| match prepare(job) {
        Ok(p) => {
            let (key, kind) = (p.key(), p.kind());
            if let Some(place) = scope.place(list.contains(&key), pipeline::wanted_early(&key), kind, p.structural()) {
                lock(&picked).entry(key.clone()).or_insert((place, p.program_bytes(), job, kind));
            }
            lock(&keys).insert(key, usual(job));
        }
        Err(why) => skip(why),
    });
    let keys = keys.into_inner().unwrap_or_else(|e| e.into_inner());
    let picked = picked.into_inner().unwrap_or_else(|e| e.into_inner());
    let chosen = picked.len();
    let mut known = Known { listed: pipeline::early_listed(), ..Known::default() };
    for (key, &usual) in &keys {
        known.in_pack += usize::from(pipeline::wanted_early(key));
        known.usual += usize::from(usual);
        known.usual_left += usize::from(usual && !picked.contains_key(key));
    }
    let mut todo: Vec<Todo> = (picked.into_iter())
        .filter(|(key, _)| look || !marks.done.contains_key(key))
        .map(|(key, (place, bytes, job, kind))| (place, bytes, key, job, kind))
        .collect();
    todo.sort_by(|a, b| first(&(a.0, a.1, &a.2), &(b.0, b.1, &b.2)));
    println!(
        "pipelines    {} in the pack; {chosen} chosen ({scope:?}), {} of them done before; {} now, on {threads} threads",
        keys.len(),
        chosen - todo.len(),
        todo.len()
    );
    let (unknown, at_most) = known.unknown();
    println!(
        "pipelines    the player's list: {} keys, {} of them in the pack, {unknown} not known, of these at most {at_most} because the pack's record has usual states and so another key; {} records have those, {} of them not chosen",
        known.listed, known.in_pack, known.usual, known.usual_left
    );
    if !list.is_empty() {
        println!("pipelines    of the {} keys listed the pack has {}", list.len(), list.iter().filter(|&k| keys.contains_key(k)).count());
    }
    if !look {
        let need = todo.len() as u64 * ONE + KEEP_FREE;
        anyhow::ensure!(archive.free >= need, "{} MB free, {} MB needed: nothing is made", archive.free >> 20, need >> 20);
    }

    let next = AtomicUsize::new(0);
    let making = Instant::now();
    let mut out_of_time = false;
    let mut sums: BTreeMap<Kind, Sum> = BTreeMap::new();
    let (mut lost, mut in_a_row, mut saves, mut stopped) = (0, 0, 0, None);
    let mut from = 0;
    while from < todo.len() {
        let to = todo.len().min(from + ROUND);
        // (The first of a round is always made, so every round gets on.)
        let until = limit.map_or(ROUND_TIME, |l| l.saturating_sub(making.elapsed()).min(ROUND_TIME));
        let begun = Instant::now();
        type One = (String, Kind, Result<Made, String>);
        let round: Mutex<Vec<One>> = Mutex::new(Vec::with_capacity(to - from));
        std::thread::scope(|s| {
            let workers: Vec<_> = (0..threads.min(to - from))
                .map(|_| {
                    s.spawn(|| {
                        while let Ok(i) = next.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |i| {
                            (i < to && (i == from || begun.elapsed() < until)).then_some(i + 1)
                        }) {
                            let (_, _, key, job, kind) = &todo[i];
                            let made = prepare(*job).and_then(Prebuild::make_on_metal);
                            lock(&round).push((key.clone(), *kind, made));
                        }
                    })
                })
                .collect();
            crate::translate::report(pack, todo.len(), "pipelines", &next, started, &workers, String::new);
        });
        from = next.load(Ordering::Relaxed);
        out_of_time = limit.is_some_and(|l| making.elapsed() >= l) && from < todo.len();
        let mut done = Vec::new();
        for (key, kind, made) in round.into_inner().unwrap_or_else(|e| e.into_inner()) {
            match made {
                Ok(m) => {
                    sums.entry(kind).or_default().add(&m);
                    done.push((key, Mark::of(&m)));
                }
                // (Not marked: the next pre-build asks again, which is quick where the translation is refused.)
                Err(why) => skip(why),
            }
        }
        if look {
            if out_of_time {
                break;
            }
            continue;
        }
        let saved = ahead::save();
        saves = saved.saves;
        in_a_row = if saved.ok { 0 } else { in_a_row + 1 };
        lost += settle(&mut marks, &saved, done).with_context(|| format!("{}: not written", marks.path.display()))?;
        if in_a_row == 2 {
            stopped = Some("two saves of the archive in a row failed".to_owned());
        } else if saved.free < KEEP_FREE {
            stopped = Some(format!("{} MB are left free", saved.free >> 20));
        }
        // (Asked again: the save took its time too.)
        out_of_time = limit.is_some_and(|l| making.elapsed() >= l) && from < todo.len();
        if stopped.is_some() || out_of_time {
            break;
        }
        let place = |n: u8| (todo.iter().filter(|t| t.0 == n).count(), todo[..from].iter().filter(|t| t.0 == n).count());
        let [(own, own_done), (compute, compute_done)] = [place(0), place(1)];
        println!(
            "pipelines    {from} of {} made and saved in {:.0} s: {own_done} of {own} the player's list has, {compute_done} of {compute} other compute ones",
            todo.len(),
            making.elapsed().as_secs_f64()
        );
    }
    if out_of_time && stopped.is_none() {
        println!("pipelines    VICTORY_PREBUILD_MINUTES: the time is up, {} are left for the next pre-build", todo.len() - from);
    }

    println!("pipelines    {from} of {} made in {:.1} s; {saves} archives saved, {lost} pipelines lost to failed saves", todo.len(), started.elapsed().as_secs_f64());
    for (kind, s) in &sums {
        println!(
            "  {kind:<10} {:>6}: all found in the archive {}, added to it {}, something missing and not added {}, with a part that is not for it {}; {:.1} s of making, {:.1} ms each, the longest {:.0} ms",
            s.n,
            s.found,
            s.added,
            s.missing,
            s.left_out,
            s.ms / 1e3,
            s.ms / s.n.max(1) as f64,
            s.longest,
            kind = format!("{kind:?}"),
        );
    }
    let mut by: BTreeMap<Mark, usize> = BTreeMap::new();
    marks.done.values().for_each(|&m| *by.entry(m).or_default() += 1);
    println!("  marked for this set: {by:?}");
    for (why, n) in lock(&skipped).iter() {
        println!("  {n:>7}  skipped: {why}");
    }
    match stopped {
        Some(why) => anyhow::bail!("stopped: {why}; what is marked stays"),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "victory pre-build 1 abc";
    const A: &str = "0123456789abcdef0123456789abcdef";
    const B: &str = "fedcba9876543210fedcba9876543210";

    #[test]
    fn a_cut_line_and_a_lost_archive_do_not_count() {
        let read = |text: &str| Marks::read(text, HEAD, |f| f == "one.metallib");
        let whole = format!("{HEAD}\n@ one.metallib\n{A} k\n@ -\n{B} d\n");
        assert_eq!(read(&whole), HashMap::from([(A.to_owned(), Mark::Kept), (B.to_owned(), Mark::DepthOnly)]));
        // Cut anywhere, it never says more than the whole.
        for end in 0..whole.len() {
            assert!(read(&whole[..end]).iter().all(|(k, m)| read(&whole).get(k) == Some(m)), "{end}");
        }
        assert!(!read(&whole[..whole.len() - 1]).contains_key(B), "a line without its end");
        assert_eq!(read(&whole.replace("one.", "two.")).len(), 1, "its archive is gone");
        assert!(read(&whole.replace("abc", "abd")).is_empty(), "of another set");
        assert!(read(&format!("{HEAD}\n@ -\n{A} x\n{A} kk\n{A}\nshort k\n")).is_empty());
    }

    #[test]
    fn marks_are_there_the_next_time_behind_a_cut_line_too() {
        let folder = std::env::temp_dir().join(format!("victory-marks-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("one.metallib"), b"x").unwrap();
        let mut marks = Marks::open(&folder, "abc");
        assert!(marks.done.is_empty());
        marks.add("", Vec::new()).unwrap();
        assert!(!marks.path.exists());
        marks.add("one.metallib", vec![(A.to_owned(), Mark::Kept)]).unwrap();
        // A stop in the middle of a write.
        let mut text = std::fs::read(&marks.path).unwrap();
        text.extend(b"@ one.metal");
        std::fs::write(&marks.path, &text).unwrap();
        let mut again = Marks::open(&folder, "abc");
        assert_eq!(again.done, marks.done);
        again.add("", vec![(B.to_owned(), Mark::NotTaken)]).unwrap();
        assert_eq!(Marks::open(&folder, "abc").done, HashMap::from([(A.to_owned(), Mark::Kept), (B.to_owned(), Mark::NotTaken)]));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_round_whose_save_failed_is_not_marked() {
        let folder = std::env::temp_dir().join(format!("victory-settle-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("one.metallib"), b"x").unwrap();
        let saved = |ok, file: &str| Saved { ok, file: file.to_owned(), free: 0, saves: 0, failed: 0 };
        let round = |key: &str| vec![(key.to_owned(), Mark::Kept)];
        let mut marks = Marks::open(&folder, "abc");
        // The bridge names no file then; if it did, that would count for nothing.
        assert_eq!(settle(&mut marks, &saved(false, "one.metallib"), round(A)).unwrap(), 1);
        assert!(marks.done.is_empty() && !marks.path.exists());
        assert_eq!(settle(&mut marks, &saved(true, "one.metallib"), round(B)).unwrap(), 0);
        assert_eq!(settle(&mut marks, &saved(false, ""), round(A)).unwrap(), 1);
        // The next pre-build asks for the lost one again.
        assert_eq!(Marks::open(&folder, "abc").done, HashMap::from([(B.to_owned(), Mark::Kept)]));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_lists_unknown_keys_are_told_from_the_known() {
        let of = |listed, in_pack, usual| Known { listed, in_pack, usual, usual_left: 0 }.unknown();
        assert_eq!([of(100, 90, 4), of(100, 90, 400), of(0, 0, 400), of(5, 5, 1)], [(10, 4), (10, 10), (0, 0), (0, 0)]);
    }

    #[test]
    fn a_sum_counts_one_asked_for_twice_as_added() {
        let mut s = Sum::default();
        for (missed, added, refused) in [(2, 1, 0), (1, 0, 1), (1, 0, 0), (0, 0, 0)] {
            s.add(&Made { missed, added, refused, ..Default::default() });
        }
        assert_eq!((s.n, s.found, s.added, s.missing), (4, 1, 1, 2));
    }

    #[test]
    fn a_set_is_its_makers_program_and_switches() {
        let of = |by: &str, program: &[u8], s: &[(&str, &str)]| set(by, program, s.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())));
        let one = of("macOS 1", b"exe", &[("VICTORY_A", "1"), ("VICTORY_B", "2")]);
        assert_eq!(one, of("macOS 1", b"exe", &[("VICTORY_B", "2"), ("PATH", "x"), ("VICTORY_A", "1"), ("VICTORY_CACHE_DIR", "y"), ("VICTORY_PREBUILD_LOOK", "1")]));
        for other in [
            of("macOS 2", b"exe", &[("VICTORY_A", "1"), ("VICTORY_B", "2")]),
            of("macOS 1", b"eye", &[("VICTORY_A", "1"), ("VICTORY_B", "2")]),
            of("macOS 1", b"exe", &[("VICTORY_A", "1"), ("VICTORY_B", "3")]),
            of("macOS 1", b"exe", &[("VICTORY_A", "1")]),
            // Parts do not run into each other.
            of("macOS 1", b"exe", &[("VICTORY_A", "1VICTORY_B2")]),
        ] {
            assert_ne!(one, other);
        }
    }

    #[test]
    fn a_scope_takes_what_it_names_the_players_own_first() {
        use Kind::*;
        let places = |s: Scope| {
            [(false, false, Compute, false), (false, false, Graphics, true), (false, false, Graphics, false), (false, true, DepthOnly, false), (true, false, Graphics, false)]
                .map(|(l, e, k, st)| s.place(l, e, k, st))
        };
        assert_eq!(places(Scope::Usual), [Some(1), Some(2), None, Some(0), Some(0)]);
        assert_eq!(places(Scope::Compute), [Some(1), None, None, Some(0), Some(0)]);
        assert_eq!(places(Scope::All), [Some(1), Some(2), Some(3), Some(0), Some(0)]);
        assert_eq!(places(Scope::List), [None, None, None, None, Some(0)]);
        assert_eq!([None, Some(" "), Some("usual"), Some(" all ")].map(|v| Scope::of(v).unwrap()), [Scope::Usual, Scope::Usual, Scope::Usual, Scope::All]);
        assert!(Scope::of(Some("some")).is_err());
    }

    #[test]
    fn the_large_ones_of_a_place_are_first() {
        let mut all = [(2, 900, "a"), (1, 10, "b"), (1, 500, "d"), (1, 500, "c"), (0, 1, "e")];
        all.sort_by(first);
        assert_eq!(all.map(|(.., k)| k), ["e", "c", "d", "b", "a"]);
    }

    #[test]
    fn the_time_is_in_minutes() {
        assert_eq!([None, Some(" "), Some("1"), Some(" 10 ")].map(|v| minutes(v).unwrap().map(|d| d.as_secs())), [None, None, Some(60), Some(600)]);
        assert!(["0", "601", "-1", "1.5", "ten"].iter().all(|v| minutes(Some(v)).is_err()));
    }

    #[test]
    fn threads_go_by_the_memory() {
        const GB: u64 = 1 << 30;
        assert_eq!([0, 8 * GB, 16 * GB, 18 * GB, 24 * GB, 32 * GB, 128 * GB].map(|m| threads_for(m, 10)), [2, 2, 2, 4, 4, 8, 8]);
        assert_eq!([threads_for(32 * GB, 3), threads_for(32 * GB, 0)], [3, 1]);
    }

    #[test]
    fn a_mark_says_what_the_archive_did() {
        let made = |added, refused, left_out| Made { missed: added + refused, added, refused, left_out, ..Default::default() };
        assert_eq!([made(2, 0, 0), made(0, 0, 0), made(1, 0, 1), made(1, 1, 1)].map(|m| Mark::of(&m)), [Mark::Kept, Mark::Kept, Mark::DepthOnly, Mark::NotTaken]);
    }

    #[test]
    fn a_name_is_told_by_its_hash() {
        // Of "abc", as BLAKE3's own test vectors have it.
        assert_eq!(["abc", "abd", ""].map(|name| is_named(name, "6437b3ac38465133")), [true, false, false]);
        assert_eq!(PACKS_FILE.len(), 16);
    }

    #[test]
    fn files_named_for_shaders_come_first() {
        assert_eq!(["Z:/g/my shaders.bin", "Z:/g/AppData0.rpf", "Z:/g/title.exe", "Z:/g/big.bin", "Z:/shaders/other.bin"].map(|p| likely(Path::new(p))), [true, true, true, false, false]);
    }
}
