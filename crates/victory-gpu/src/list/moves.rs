//! mac: `VICTORY_COMPUTE_MOVES=<n>` (log only, off by default): how many of the
//! title's compute encoders that stand between two render passes could be
//! recorded one place earlier or later, beside other compute, so that the GPU
//! has fewer borders between compute and drawing. Nothing is moved: it is counted
//! in every n-th frame, and said every 5 s ("compute moves" lines).
//!
//! What the lists hold is read by the instrument of [`super::frame_seam`]
//! (every dispatch, every draw's stages, a pass's targets, a draw's vertex and
//! index buffers, copies and clears, in their order). A list is a row of
//! render passes with a gap before each and one after the last; a gap holds
//! compute dispatches and commands (copies, clears, the upscaling). A gap
//! with dispatches and a pass on either side is asked for:
//!
//! - ahead: may its dispatches run before the pass before it? The gap before
//!   that one must have compute of its own to take them (a copy there is no
//!   place: it has an encoder of another kind).
//! - behind, if not ahead: may they run after the pass after it? The same of
//!   the gap there.
//!
//! They may if nothing the one side writes is touched by the other. A gap that
//! has taken another's dispatches stays where it is. All of a gap goes or
//! none of it does; one with a command in it stays. A barrier of the title's
//! by itself holds nothing here: what it orders is met by what the two sides
//! touch. A list's border is not crossed.
//!
//! Each count is made twice: `told`, where what is not known holds (a
//! resource not worked out, a program that reaches title memory at addresses
//! it computes, against buffers of the other side), and `untold_free`,
//! where it does not: the truth is between the two.
//!
//! - `ahead`, `behind`: gaps that would go so, a frame.
//! - `encoders_gone`: of those, the ones that leave no compute between the two
//!   passes: borders saved. `ours_stays`: the ones where our own work (mesh pull,
//!   the clamp of indirect draws) runs before the pass after it anyway, so
//!   that the border stays.
//! - `passes_joined`: of `encoders_gone`, those between two passes with the
//!   same targets: the second could go on in the first.
//! - `held_ahead`, `held_behind`: what held the others, on either side:
//!   `target` (the pass's targets), `draws` (what its draws read or write),
//!   `untold`, `command` (in the gap), `nowhere` (no compute there to join).
//! - `only_by_memory`: of `ahead` and `behind`, those where the two sides have
//!   different Metal textures on the same title memory: no meeting for the
//!   GPU, and not counted as one.
//! - `gaps_at_small`: gaps beside a pass of a program that
//!   `VICTORY_METAL_SMALL_PASSES=1` (the profile) makes a kernel. With this log on it does
//!   not (`small_pass_fits`), so there are more passes and gaps here than in the
//!   game: by up to that many. `gone_at_small`: how many of `encoders_gone`
//!   are such; the game has less of both.
//! - `gaps_by`: the programs of the gaps, by how often, and how often they
//!   would go (told, untold_free).
//!
//! Not seen: our own copies and uploads, and what the bridge itself puts
//! between encoders: `encoders_gone` is an estimate and no promise. The shader translations are those of
//! `VICTORY_LIGHT_SETS` (the same cache key). The counting runs on a thread of its own.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::frame_seam::{Log, What, meet, touched};
use super::light_sets::Access;

/// Every how many frames (0: off).
pub(super) fn every() -> u64 {
    static EVERY: OnceLock<u64> = OnceLock::new();
    *EVERY.get_or_init(|| {
        let n = std::env::var("VICTORY_COMPUTE_MOVES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        if n != 0 {
            tracing::info!(every = n, "VICTORY_COMPUTE_MOVES: which compute between two passes could stand beside other compute, counted only (\"compute moves\" lines)");
        }
        n
    })
}

pub(crate) fn on() -> bool {
    every() != 0
}

/// Whether a place is a pass's target.
type Touch = (Access, What, bool);

/// What a gap or a pass touches.
#[derive(Clone, Debug, Default)]
struct Side {
    touches: HashSet<Touch>,
    /// Programs of it reach title memory by address: read, may write.
    memory: [bool; 2],
    /// Something it touches was not worked out.
    unknown: bool,
}

impl Side {
    fn add(&mut self, other: &Side) {
        self.touches.extend(&other.touches);
        self.memory = [0, 1].map(|k| self.memory[k] || other.memory[k]);
        self.unknown |= other.unknown;
    }

    fn buffers(&self, written: bool) -> bool {
        self.touches.iter().any(|(access, what, _)| matches!(what, What::Buffer(..)) && (!written || *access != Access::Read))
    }

    /// Whether what is not known of the two may meet.
    fn untold(&self, other: &Side) -> bool {
        let by_address = |a: &Side, b: &Side| a.memory[1] && (b.buffers(false) || b.memory != [false; 2]) || a.memory[0] && b.buffers(true);
        self.unknown || other.unknown || by_address(self, other) || by_address(other, self)
    }
}

#[derive(Clone, Debug, Default)]
struct Pass {
    side: Side,
    /// Our own compute runs before it.
    ours: bool,
    /// Its targets are those of the pass before it.
    same: bool,
    /// A program of it would be a kernel without this log.
    small: bool,
}

#[derive(Clone, Debug, Default)]
struct Gap {
    side: Side,
    programs: Vec<String>,
    command: bool,
}

/// What holds a gap on one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    Target,
    Draws,
    Untold,
    Command,
    Nowhere,
}

const HELD: [&str; 5] = ["target", "draws", "untold", "command", "nowhere"];

/// Whether `gap` and `pass` may change places; if so, whether they have
/// different textures on the same title memory.
fn judge(gap: &Side, pass: &Side, told: bool) -> Result<bool, Held> {
    let (mut held, mut by_memory) = (None, false);
    for &(ga, gw, _) in &gap.touches {
        for &(pa, pw, target) in &pass.touches {
            // ("memory": two Metal textures, each with memory of its own.)
            if ga == Access::Read && pa == Access::Read {
                continue;
            }
            match meet(gw, pw) {
                None => continue,
                Some(("memory", ..)) => {
                    by_memory = true;
                    continue;
                }
                Some(_) => {}
            }
            if target {
                return Err(Held::Target);
            }
            held = Some(Held::Draws);
        }
    }
    match held {
        Some(held) => Err(held),
        None if told && gap.untold(pass) => Err(Held::Untold),
        None => Ok(by_memory),
    }
}

/// A list as a row: `gaps[k]` stands before `passes[k]`, the last after all.
#[derive(Clone, Debug, Default)]
struct Row {
    gaps: Vec<Gap>,
    passes: Vec<Pass>,
}

fn row(log: &Log) -> Row {
    let mut row = Row { gaps: vec![Gap::default()], passes: Vec::new() };
    // The stages of a draw whose end has not come yet.
    let mut stages = Side::default();
    let mut small = false;
    // The vertex and index buffers: said only when they change, and read by
    // every pass until then.
    let mut buffers = Side::default();
    let mut from = 0;
    let ends = log.drawn.iter().map(|d| (d.end, Some(d))).chain([(log.pieces.len(), None)]);
    for (end, drawn) in ends {
        let mut targets = None;
        for piece in &log.pieces[from.min(end)..end] {
            let (name, touches, unknown) = touched(piece, &log.places);
            let target = name == "pass";
            let side = Side { touches: touches.into_iter().map(|(a, w)| (a, w, target)).collect(), memory: piece.memory, unknown };
            if target {
                targets = Some(side);
            } else if let Some(program) = name.strip_prefix("draw ") {
                small |= crate::list::metal::small_passes::has_kernel(program);
                stages.add(&side);
                if program == "buffers" {
                    buffers = side;
                }
            } else {
                // Compute or a command: after what was drawn before it.
                if row.gaps.len() == row.passes.len() {
                    row.gaps.push(Gap::default());
                }
                let gap = row.gaps.last_mut().expect("one at least");
                gap.side.add(&side);
                if matches!(name.as_str(), "copy" | "clear" | "upscale") {
                    gap.command = true;
                } else {
                    gap.programs.push(name);
                }
            }
        }
        from = end;
        let Some(drawn) = drawn else { break };
        let open = row.gaps.len() == row.passes.len();
        if targets.is_some() || !open {
            // Another pass: with other targets, or the same ones after compute.
            if open {
                row.gaps.push(Gap::default());
            }
            let same = targets.is_none() && !row.passes.is_empty();
            let side = match (targets, row.passes.last()) {
                (Some(side), _) => side,
                (None, Some(before)) => Side { touches: before.side.touches.iter().filter(|t| t.2).copied().collect(), ..Side::default() },
                // (Its targets were said in no piece: not known.)
                (None, None) => Side { unknown: true, ..Side::default() },
            };
            row.passes.push(Pass { side, same, ..Pass::default() });
            row.passes.last_mut().expect("just made").side.add(&buffers);
        }
        let pass = row.passes.last_mut().expect("made above or open");
        pass.side.add(&std::mem::take(&mut stages));
        pass.ours |= drawn.ours;
        pass.small |= std::mem::take(&mut small);
    }
    if row.gaps.len() == row.passes.len() {
        row.gaps.push(Gap::default());
    }
    row
}

/// What a row came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Came {
    ahead: u64,
    behind: u64,
    gone: u64,
    ours_stays: u64,
    joined: u64,
    by_memory: u64,
    gone_at_small: u64,
    held: [[u64; 5]; 2],
    /// The gaps asked for that would go.
    went: BTreeSet<usize>,
}

/// The gaps with dispatches and a pass on either side.
fn between(row: &Row) -> impl Iterator<Item = usize> + '_ {
    (1..row.passes.len()).filter(|&k| !row.gaps[k].programs.is_empty())
}

/// Whether a pass beside gap `k` would be a kernel without this log.
fn at_small(row: &Row, k: usize) -> bool {
    row.passes[k - 1].small || row.passes[k].small
}

fn plan(row: &Row, told: bool) -> Came {
    let mut came = Came::default();
    let mut gaps = row.gaps.clone();
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    // Whether compute is encoded in gap `k` whatever goes. (A copy or a clear is not counted: a copy's encoder takes none.)
    let stands = |gaps: &[Gap], went: &BTreeSet<usize>, k: usize| {
        row.passes.get(k).is_some_and(|p| p.ours) || !went.contains(&k) && !gaps[k].programs.is_empty()
    };
    for k in between(row).collect::<Vec<_>>() {
        if taken.contains(&k) {
            continue;
        }
        let mut goes = None;
        for (way, pass, to) in [(0, k - 1, k - 1), (1, k, k + 1)] {
            let may = if gaps[k].command {
                Err(Held::Command)
            } else if !stands(&gaps, &came.went, to) {
                Err(Held::Nowhere)
            } else {
                judge(&gaps[k].side, &row.passes[pass].side, told)
            };
            match may {
                Ok(by_memory) => {
                    goes = Some((way, to));
                    came.by_memory += u64::from(by_memory);
                    break;
                }
                Err(held) => came.held[way][held as usize] += 1,
            }
        }
        let Some((way, to)) = goes else { continue };
        let gone = std::mem::take(&mut gaps[k]);
        gaps[to].side.add(&gone.side);
        gaps[to].programs.extend(gone.programs);
        taken.insert(to);
        came.went.insert(k);
        came.ahead += u64::from(way == 0);
        came.behind += u64::from(way == 1);
        if row.passes[k].ours {
            came.ours_stays += 1;
        } else {
            came.gone += 1;
            came.joined += u64::from(row.passes[k].same);
            came.gone_at_small += u64::from(at_small(row, k));
        }
    }
    came
}

/// All lists since the last line.
#[derive(Default)]
struct Window {
    frames: BTreeSet<u64>,
    lists: u64,
    lacks: u64,
    passes: u64,
    ours: u64,
    gaps: u64,
    at_small: u64,
    dispatches: u64,
    came: [Came; 2],
    /// By a gap's programs: how many, and how many would go (told, untold_free).
    by: BTreeMap<String, [u64; 3]>,
}

impl Window {
    fn add(&mut self, log: &Log) {
        self.lists += 1;
        self.frames.insert(log.frame);
        if log.lacks {
            self.lacks += 1;
            return;
        }
        let row = row(log);
        self.passes += row.passes.len() as u64;
        self.ours += row.passes.iter().filter(|p| p.ours).count() as u64;
        let came = [plan(&row, true), plan(&row, false)];
        for k in between(&row) {
            let programs = &row.gaps[k].programs;
            self.gaps += 1;
            self.at_small += u64::from(at_small(&row, k));
            self.dispatches += programs.len() as u64;
            let name = if programs.len() == 1 { programs[0].clone() } else { format!("{}+{}", programs[0], programs.len() - 1) };
            let by = self.by.entry(name).or_default();
            by[0] += 1;
            by[1] += u64::from(came[0].went.contains(&k));
            by[2] += u64::from(came[1].went.contains(&k));
        }
        for (all, now) in self.came.iter_mut().zip(came) {
            all.ahead += now.ahead;
            all.behind += now.behind;
            all.gone += now.gone;
            all.ours_stays += now.ours_stays;
            all.joined += now.joined;
            all.by_memory += now.by_memory;
            all.gone_at_small += now.gone_at_small;
            for (all, now) in all.held.iter_mut().flatten().zip(now.held.iter().flatten()) {
                *all += now;
            }
        }
    }

    fn line(&self) -> String {
        let frames = self.frames.len().max(1) as f64;
        let a_frame = |n: u64| format!("{:.1}", n as f64 / frames);
        let held = |held: &[u64; 5]| HELD.iter().zip(held).filter(|(_, n)| **n != 0).map(|(what, n)| format!("{what}:{}", a_frame(*n))).collect::<Vec<_>>().join(",");
        let came = |c: &Came| {
            format!(
                "ahead={} behind={} encoders_gone={} ours_stays={} passes_joined={} only_by_memory={} gone_at_small={} held_ahead={} held_behind={}",
                a_frame(c.ahead),
                a_frame(c.behind),
                a_frame(c.gone),
                a_frame(c.ours_stays),
                a_frame(c.joined),
                a_frame(c.by_memory),
                a_frame(c.gone_at_small),
                held(&c.held[0]),
                held(&c.held[1]),
            )
        };
        let mut by: Vec<_> = self.by.iter().collect();
        by.sort_by(|a, b| b.1[0].cmp(&a.1[0]).then_with(|| a.0.cmp(b.0)));
        let by: Vec<String> = by.iter().take(24).map(|(name, n)| format!("{name}:{}/{}/{}", n[0], n[1], n[2])).collect();
        format!(
            "compute moves: frames={} lists={} lacks={} a_frame: passes={} passes_with_ours={} gaps={} gaps_at_small={} dispatches={} told: {} untold_free: {} gaps_by={}",
            self.frames.len(),
            self.lists,
            self.lacks,
            a_frame(self.passes),
            a_frame(self.ours),
            a_frame(self.gaps),
            a_frame(self.at_small),
            a_frame(self.dispatches),
            came(&self.came[0]),
            came(&self.came[1]),
            by.join(";"),
        )
    }
}

/// A list of a submission, in a frame read whole: counted by the thread.
pub(crate) fn executed(log: Log) {
    static TO: OnceLock<Mutex<Option<Sender<Log>>>> = OnceLock::new();
    if !on() || log.part {
        return;
    }
    let to = TO.get_or_init(|| {
        let (to, logs) = std::sync::mpsc::channel::<Log>();
        let counts = move || {
            let (mut window, mut said) = (Window::default(), Instant::now());
            while let Ok(log) = logs.recv() {
                window.add(&log);
                if said.elapsed() >= Duration::from_secs(5) {
                    tracing::info!("{}", std::mem::take(&mut window).line());
                    said = Instant::now();
                }
            }
        };
        let made = std::thread::Builder::new().name("compute moves".into()).spawn(counts);
        if let Err(e) = &made {
            tracing::warn!(error = %e, "VICTORY_COMPUTE_MOVES: no thread to count on: nothing is counted");
        }
        Mutex::new(made.is_ok().then_some(to))
    });
    if let Some(to) = to.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        let _ = to.send(log);
    }
}

#[cfg(test)]
mod tests {
    use super::super::frame_seam::tests::{piece, place};
    use super::super::frame_seam::{Drawn, Piece};
    use super::super::light_sets::Domain::{self, Buffer, Texture};
    use super::*;
    use Access::{MayWrite, Read, Written};

    /// A list under way: its pieces, a draw's end after each `Draw`.
    enum Step<'a> {
        Work(&'a str, &'a [(Domain, Access, u64, u64)]),
        /// The targets, if they are others than before, and what the draw reads.
        Draw(Option<u64>, &'a [(Domain, Access, u64, u64)], bool),
    }
    use Step::{Draw, Work};

    fn log(steps: &[Step]) -> Log {
        let mut log = Log::default();
        log.frame = 8;
        log.places = [1, 2, 3, 4, 5].map(|r| (r, place(r))).into();
        for step in steps {
            match *step {
                Work(name, touches) => log.pieces.push(piece(name, touches, [false; 2])),
                // (As they are recorded: the stages, then the targets.)
                Draw(target, reads, ours) => {
                    log.pieces.push(piece("draw aaaa", reads, [false; 2]));
                    if let Some(t) = target {
                        log.pieces.push(piece("pass", &[(Texture, Written, t, 1)], [false; 2]));
                    }
                    log.drawn.push(Drawn { end: log.pieces.len(), ours });
                }
            }
        }
        log
    }

    fn with(piece: &mut Piece, memory: [bool; 2]) {
        piece.memory = memory;
    }

    const FREE: &[(Domain, Access, u64, u64)] = &[(Buffer, Written, 0x9000, 64)];

    #[test]
    fn a_list_is_a_row_of_passes_with_gaps() {
        let row = row(&log(&[
            Work("c0", FREE),
            Draw(Some(3), &[(Buffer, Read, 0x100, 16)], false),
            Draw(None, &[(Buffer, Read, 0x200, 16)], false),
            Draw(Some(4), &[(Buffer, Read, 0x300, 16)], true),
            Work("c1", FREE),
            Work("copy", FREE),
            Draw(None, &[], false),
        ]));
        assert_eq!((row.passes.len(), row.gaps.len()), (3, 4));
        // The stages read before the new targets were said are the new pass's.
        assert_eq!(row.passes.iter().map(|p| p.side.touches.len()).collect::<Vec<_>>(), [3, 2, 1]);
        assert_eq!(row.passes.iter().map(|p| (p.ours, p.same)).collect::<Vec<_>>(), [(false, false), (true, false), (false, true)]);
        assert_eq!(row.gaps.iter().map(|g| (g.programs.len(), g.command)).collect::<Vec<_>>(), [(1, false), (0, false), (1, true), (0, false)]);
        assert_eq!(between(&row).collect::<Vec<_>>(), [2]);
    }

    /// One gap between two passes, compute before the first: what holds it there.
    fn ahead(gap: &[(Domain, Access, u64, u64)], pass: &[(Domain, Access, u64, u64)]) -> Came {
        plan(&row(&log(&[Work("c0", &[]), Draw(Some(3), pass, false), Work("c1", gap), Draw(None, &[], false)])), true)
    }

    #[test]
    fn a_gap_goes_ahead_only_past_what_it_does_not_meet() {
        let went = ahead(FREE, &[(Buffer, Read, 0x100, 16)]);
        assert_eq!((went.ahead, went.behind, went.gone, went.joined, went.ours_stays), (1, 0, 1, 1, 0));
        let held = |came: Came| {
            assert_eq!((came.ahead, came.behind, came.held[1]), (0, 0, [0, 0, 0, 0, 1]));
            came.held[0]
        };
        // It reads the pass's target; writes what a draw reads; reads what a draw writes.
        assert_eq!(held(ahead(&[(Texture, Read, 3, 1)], &[])), [1, 0, 0, 0, 0]);
        assert_eq!(held(ahead(FREE, &[(Buffer, Read, 0x9010, 16)])), [0, 1, 0, 0, 0]);
        assert_eq!(held(ahead(&[(Buffer, Read, 0x100, 16)], &[(Buffer, MayWrite, 0x100, 16)])), [0, 1, 0, 0, 0]);
        // Two reads of one place hold nothing.
        assert_eq!(ahead(&[(Buffer, Read, 0x100, 16)], &[(Buffer, Read, 0x100, 16)]).ahead, 1);
    }

    #[test]
    fn what_is_not_known_holds_only_what_is_told() {
        let mut l = log(&[Work("c0", &[]), Draw(Some(3), &[], false), Work("c1", FREE), Draw(None, &[], false)]);
        // A draw that reads title memory by address: against a buffer written.
        with(&mut l.pieces[1], [true, false]);
        let row_of = row(&l);
        assert_eq!(plan(&row_of, true).held[0], [0, 0, 1, 0, 0]);
        assert_eq!(plan(&row_of, false).ahead, 1);
        // Against a texture written: no meeting.
        l.pieces[3] = piece("c1", &[(Texture, Written, 5, 1)], [false; 2]);
        assert_eq!(plan(&row(&l), true).ahead, 1);
    }

    #[test]
    fn a_gap_goes_behind_a_command_stays_and_our_own_work_keeps_the_border() {
        // Ahead there is no compute to join; behind there is.
        let steps = |last: bool| [Draw(Some(3), &[], false), Work("c1", FREE), Draw(Some(4), &[], last), Work("c2", &[]), Draw(Some(3), &[], false)];
        let came = plan(&row(&log(&steps(false))), true);
        assert_eq!((came.ahead, came.behind, came.gone, came.joined, came.held[0]), (0, 1, 1, 0, [0, 0, 0, 0, 1]));
        // (The gap that took it stays, though it could go.)
        assert_eq!(came.went, BTreeSet::from([1]));
        let came = plan(&row(&log(&steps(true))), true);
        assert_eq!((came.behind, came.gone, came.ours_stays), (1, 0, 1));
        let came = plan(&row(&log(&[Work("c0", &[]), Draw(Some(3), &[], false), Work("c1", FREE), Work("clear", &[]), Draw(None, &[], false)])), true);
        assert_eq!((came.ahead + came.behind, came.held), (0, [[0, 0, 0, 1, 0]; 2]));
    }

    /// The buffers are said once: a second pass with the same ones reads them too.
    #[test]
    fn buffers_that_did_not_change_are_read_by_the_next_pass() {
        let steps = [Draw(Some(3), &[], false), Work("c1", &[(Buffer, Written, 0x100, 16)]), Draw(Some(4), &[], false), Work("c2", &[]), Draw(Some(3), &[], false)];
        let mut l = log(&steps);
        assert_eq!(plan(&row(&l), true).behind, 1);
        l.pieces.insert(2, piece("draw buffers", &[(Buffer, Read, 0x100, 16)], [false; 2]));
        l.drawn.iter_mut().for_each(|d| d.end += 1);
        let came = plan(&row(&l), true);
        // (c2 goes ahead instead, to c1, which stays.)
        assert_eq!((came.ahead, came.behind, came.held[1]), (1, 0, [0, 1, 0, 0, 0]));
    }

    /// An indirect draw's records, and a copy, which is no place for compute.
    #[test]
    fn records_hold_and_a_copy_takes_nothing() {
        let mut l = log(&[Draw(Some(3), &[], false), Work("c1", FREE), Draw(Some(4), &[], true), Work("c2", &[]), Draw(Some(3), &[], false)]);
        l.pieces.insert(5, piece("draw records", &[(Buffer, Read, 0x9000, 20)], [false; 2]));
        l.drawn[1].end += 1;
        l.drawn[2].end += 1;
        let came = plan(&row(&l), true);
        assert_eq!((came.behind, came.held[1]), (0, [0, 1, 0, 0, 0]));
        let came = plan(&row(&log(&[Work("copy", &[]), Draw(Some(3), &[], false), Work("c1", FREE), Draw(None, &[], false)])), true);
        assert_eq!((came.ahead, came.held[0]), (0, [0, 0, 0, 0, 1]));
    }

    #[test]
    fn passes_that_would_be_kernels_are_told_apart() {
        let mut l = log(&[Work("c0", &[]), Draw(Some(3), &[], false), Work("c1", FREE), Draw(None, &[], false)]);
        l.pieces[1] = piece("draw a5a79f925460d149", &[], [false; 2]);
        let came = plan(&row(&l), true);
        assert_eq!((came.gone, came.gone_at_small), (1, 1));
    }

    #[test]
    fn the_line_is_by_the_frame() {
        let mut window = Window::default();
        let mut one = log(&[Work("c0", &[]), Draw(Some(3), &[], false), Work("c1", FREE), Draw(None, &[], false)]);
        window.add(&one);
        one.frame = 16;
        window.add(&one);
        one.lacks = true;
        window.add(&one);
        let came = "ahead=1.0 behind=0.0 encoders_gone=1.0 ours_stays=0.0 passes_joined=1.0 only_by_memory=0.0 gone_at_small=0.0 held_ahead= held_behind=";
        assert_eq!(
            window.line(),
            format!("compute moves: frames=2 lists=3 lacks=1 a_frame: passes=2.0 passes_with_ours=0.0 gaps=1.0 gaps_at_small=0.0 dispatches=1.0 told: {came} untold_free: {came} gaps_by=c1:2/2/2")
        );
    }
}
