//! mac: a dispatch recorded in the game (`crate::pass_record`) run again from
//! its folder, and what it writes compared with what it wrote then. After
//! Florida Driving Sim's `metal/tests/replay.rs` (b47366f, RobinWithoutBatman,
//! GPL-3.0-or-later), written anew for this tree.
//!
//! [`a_recorded_dispatch_runs_again`] is a tool: `VICTORY_REPLAY_DIR=<folder of
//! one record>`. Alone it runs the translation recorded, which must give the
//! recorded bytes before anything else is believed. A buffer may have the same
//! dwords in another order: appends land in any, but so does a right value put
//! at a wrong address, so that is said as an outcome of its own, to be looked at.
//! A dispatch that changed nothing it may write checks nothing and is an error.
//! With `VICTORY_REPLAY_ANEW=1` it then runs the title's program translated with
//! the switches this process has, against the same bytes, and only says what
//! differs. It judges the translation alone: the barriers around the copies of a
//! recording hide a wrong order between passes. `VICTORY_REPLAY_OUT`
//! keeps what each run wrote, for measuring how far floats are apart. The folder
//! holds the title's data and stays outside the repository.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use victory_shader::emit::root::{Visibility, with_root_signature};

use super::stream::Stream;
use super::*;
use crate::descriptor::metal::{Entry, named};
use crate::list::metal::pass_record::{Param, Shape};
use crate::pass_record::{Line, Sub, THREE, Texture, block, unhex};
use crate::pipeline::layout::layout;

/// A program as it is run.
struct Form {
    dxil: Vec<u8>,
    shape: Shape,
}

/// A record's folder, read.
struct Kept {
    dir: PathBuf,
    lines: Vec<Line>,
}

impl Kept {
    fn read(dir: &Path) -> Result<Kept, String> {
        let text = std::fs::read_to_string(dir.join("index.txt")).map_err(|e| format!("index.txt: {e}"))?;
        let lines = text.lines().map(|l| Line::read(l).ok_or_else(|| format!("a line that is none: {l}"))).collect::<Result<Vec<_>, _>>()?;
        if lines.last().is_none_or(|l| l.what != "end") {
            return Err("the record is not whole".into());
        }
        Ok(Kept { dir: dir.to_owned(), lines })
    }

    fn of(&self, what: &'static str) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(move |l| l.what == what)
    }

    fn file(&self, name: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.dir.join(name)).map_err(|e| format!("{name}: {e}"))
    }

    fn bytes(&self, l: &Line) -> Result<Vec<u8>, String> {
        self.file(word(l, "file")?)
    }

    /// The translation that ran in the game.
    fn form(&self) -> Result<Form, String> {
        Ok(Form { dxil: self.file("form.dxil")?, shape: Shape::read(&self.lines).ok_or("what its arguments are")? })
    }

    /// The title's program with this process's switches.
    fn anew(&self) -> Result<Form, String> {
        let title = self.file("title.cdxil")?;
        let options = crate::shader_cache::first_options(true, word(self.pass()?, "program")?, crate::shader_cache::runtime_options());
        let host = crate::shader_cache::host_shader_with(&title, options).0?;
        // (What the title's own container asks for was looked at when it was recorded.)
        if let Some(why) = crate::pass_record::refused(&host, &[]) {
            return Err(format!("{why} with these switches, which the record does not have"));
        }
        let layout = layout(&[(&host, Visibility::All)], true, true);
        let dxil = with_root_signature(&host.dxil, &layout.root.for_stage(Visibility::All).serialize())?;
        Ok(Form { dxil, shape: Shape::of(&host, &layout)? })
    }

    fn pass(&self) -> Result<&Line, String> {
        self.of("pass").next().ok_or_else(|| "no pass".into())
    }

    /// The recorded constants, where `shape` has them.
    fn constants(&self, shape: &Shape) -> Result<Vec<u8>, String> {
        let kept = Shape::read(&self.lines).ok_or("what its arguments were")?;
        let args = unhex(word(self.pass()?, "args")?).ok_or("its arguments")?;
        let Some(&Param::Constants(dwords)) = shape.params.first() else { return Ok(Vec::new()) };
        let mut out = vec![0u8; dwords as usize * 4];
        for u in &shape.user {
            let had = kept.user.iter().find(|k| (k.1, &k.2, k.3) == (u.1, &u.2, u.3));
            let from = had.map(|k| k.0 as usize * 4).ok_or_else(|| format!("{u:?}: a constant the recorded program did not have"))?;
            let to = u.0 as usize * 4;
            let (Some(from), Some(to)) = (args.get(from..from + 4), out.get_mut(to..to + 4)) else { return Err("the arguments are short".into()) };
            to.copy_from_slice(from);
        }
        Ok(out)
    }
}

fn word<'a>(l: &'a Line, name: &str) -> Result<&'a str, String> {
    l.get(name).ok_or_else(|| format!("{}: no {name}", l.what))
}

fn numbers<const N: usize>(l: &Line, name: &str) -> Result<[u64; N], String> {
    l.numbers(name).and_then(|n| n.try_into().ok()).ok_or_else(|| format!("{}: no {name} of {N}", l.what))
}

/// The start and length of a range of the title's memory, from its name.
fn range_of(name: &str) -> Option<(u64, u64)> {
    let (gpu, bytes) = name.strip_prefix('m')?.split_once('-')?;
    Some((u64::from_str_radix(gpu, 16).ok()?, u64::from_str_radix(bytes, 16).ok()?))
}

/// How a resource a run wrote compares with the recorded one.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    name: String,
    level: Vec<u64>,
    /// Of so many texels (of a buffer: dwords) so many differ.
    all: usize,
    differ: usize,
    /// The same dwords, in another order (a buffer).
    moved: bool,
    /// So many the recorded dispatch changed.
    changed: usize,
}

/// What a run comes to, the worst last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Verdict {
    Same,
    /// The same dwords in another order: appends, or a wrong address.
    Moved,
    Differs,
}

impl Outcome {
    fn verdict(&self) -> Verdict {
        match (self.differ, self.moved) {
            (0, _) => Verdict::Same,
            (_, true) => Verdict::Moved,
            _ => Verdict::Differs,
        }
    }
}

/// Ranges of the title's memory as buffers: those that meet share one, as they
/// did, and each starts where a view may (256 bytes), which may make them meet.
fn joined(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut joined: Vec<(u64, u64)> = Vec::new();
    for (from, to) in ranges {
        match joined.last_mut() {
            Some(last) if from & !255 <= last.1 => last.1 = last.1.max(to),
            _ => joined.push((from & !255, to)),
        }
    }
    joined
}

/// Compares `got` with `want`, texel by texel where it is a texture's
/// subresource (what is between its rows is nobody's).
fn compare(name: &str, level: Vec<u64>, sub: Option<(Texture, Sub)>, want: &[u8], got: &[u8]) -> Outcome {
    let (unit, used, pitch) = match sub.and_then(|(t, s)| block(t.format).map(|(bytes, side)| (bytes as usize, s.size[0].div_ceil(side) as usize, s.pitch as usize))) {
        Some((bytes, across, pitch)) => (bytes, bytes * across, pitch),
        None => (4, usize::MAX, usize::MAX),
    };
    let (mut all, mut differ) = (0, 0);
    for (w, g) in want.chunks(pitch.min(want.len().max(1))).zip(got.chunks(pitch.min(got.len().max(1)))) {
        for (a, b) in w[..used.min(w.len())].chunks(unit).zip(g[..used.min(g.len())].chunks(unit)) {
            all += 1;
            differ += usize::from(a != b);
        }
    }
    let sorted = |b: &[u8]| {
        let mut w: Vec<[u8; 4]> = b.as_chunks::<4>().0.to_vec();
        w.sort_unstable();
        w
    };
    Outcome { name: name.to_owned(), level, all, differ, moved: sub.is_none() && differ > 0 && sorted(want) == sorted(got), changed: 0 }
}

/// Everything one run made on the GPU, let go when it is over.
struct Made(&'static Metal, Vec<Handle>);

impl Made {
    fn buffer(&mut self, bytes: u64) -> Result<SharedBuffer, String> {
        let b = self.0.new_buffer((bytes as usize).max(16).next_multiple_of(1 << 16)).ok_or("no buffer")?;
        self.1.push(b.handle);
        Ok(b)
    }

    fn filled(&mut self, bytes: &[u8]) -> Result<SharedBuffer, String> {
        let b = self.buffer(bytes.len() as u64)?;
        // SAFETY: a fresh shared buffer of so many bytes and more.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), b.cpu as *mut u8, bytes.len()) };
        Ok(b)
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        self.1.iter().rev().for_each(|&h| self.0.release(h));
    }
}

/// Runs `form` on what `kept` holds. `keep`: a folder for what it wrote.
fn run(m: &'static Metal, kept: &Kept, form: &Form, keep: Option<&Path>) -> Result<Vec<Outcome>, String> {
    let mut made = Made(m, Vec::new());
    let mut s = Stream::default();
    // The textures, whole.
    let mut textures: BTreeMap<&str, (Object, Texture)> = BTreeMap::new();
    let sub_of = |l: &Line| -> Result<Option<(Texture, Sub)>, String> {
        let Some(of) = l.numbers("of") else { return Ok(None) };
        let t = Texture::of(&of).ok_or("a texture")?;
        let [level, slice] = numbers::<2>(l, "level")?;
        let sub = t.subs().into_iter().find(|s| (u64::from(s.level), u64::from(s.slice)) == (level, slice)).ok_or("a subresource")?;
        Ok(Some((t, sub)))
    };
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    let mut shadows: BTreeMap<&str, SharedBuffer> = BTreeMap::new();
    for l in kept.of("in") {
        let name = word(l, "name")?;
        if let Some((t, sub)) = sub_of(l)? {
            if !textures.contains_key(name) {
                let three = t.kind == THREE;
                let object = m
                    .texture(TextureArgs {
                        kind: t.kind,
                        format: t.format,
                        width: t.width.into(),
                        height: t.height.into(),
                        depth: if three { t.depth.into() } else { 1 },
                        layers: if three { 1 } else { t.depth.into() },
                        levels: t.levels.into(),
                        samples: 1,
                        usage: t.usage,
                        storage: 2,
                        ..Default::default()
                    })
                    .ok_or_else(|| format!("{name}: no texture made"))?;
                made.1.push(object.handle);
                textures.insert(name, (object, t));
            }
            let from = made.filled(&kept.bytes(l)?)?;
            s.upload(from.handle, 0, sub.pitch, sub.pitch * u64::from(sub.rows), textures[name].0.handle, sub.level, sub.slice, [0; 3], sub.size);
        } else if let Some((gpu, bytes)) = range_of(name) {
            ranges.push((gpu, gpu + bytes));
        } else {
            shadows.insert(name, made.filled(&kept.bytes(l)?)?);
        }
    }
    // The title's memory.
    let memory: Vec<(u64, SharedBuffer)> = joined(ranges).iter().map(|&(from, to)| Ok((from, made.buffer(to - from)?))).collect::<Result<_, String>>()?;
    // A recorded address in this process: its buffer, and how far into it.
    let place = |gpu: u64| memory.iter().rev().find(|(from, _)| *from <= gpu).map(|(from, b)| (*b, gpu - from)).ok_or("an address of no range");
    for l in kept.of("in") {
        if let Some((gpu, _)) = range_of(word(l, "name")?) {
            let ((b, at), bytes) = (place(gpu)?, kept.bytes(l)?);
            // SAFETY: inside the buffer made for the range.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (b.cpu + at as usize) as *mut u8, bytes.len()) };
        }
    }

    // The heap, its strides, and its views made anew.
    let count = victory_shader::emit::HEAP_VIEWS as usize;
    let (heap, strides) = (made.buffer(count as u64 * 24)?, made.buffer(count as u64 * 4)?);
    let write = |index: usize, e: Entry, stride: u32| {
        assert!(index < count);
        // SAFETY: inside the two tables, of an entry and a dword for each view.
        unsafe {
            (heap.cpu as *mut Entry).add(index).write(e);
            (strides.cpu as *mut u32).add(index).write(stride);
        }
    };
    let none = Entry { gpu: 0, view: crate::descriptor::metal::stand_in_default(), metadata: 0 };
    (0..count).for_each(|i| write(i, none, 4));
    for (index, unordered) in [(victory_shader::emit::NULL_BUFFER_VIEW - 1, true), (victory_shader::emit::NULL_BUFFER_VIEW, false)] {
        write(index as usize, Entry { gpu: pages::null_gpu(unordered), ..none }, 0);
    }
    for l in kept.of("bind") {
        let [_, _, metadata] = numbers::<3>(l, "entry")?;
        let gpu = match (l.number("nowhere"), l.number("gpu")) {
            (Some(n), _) => named::Nowhere::gpu(n).ok_or("an address of ours")?,
            (None, Some(gpu)) => place(gpu).map(|(b, at)| b.gpu + at)?,
            _ => return Err("a binding with no address".into()),
        };
        let view = if let Some(name) = l.get("texture") {
            let (object, t) = textures.get(name).ok_or("a binding's texture")?;
            let [format, kind, level, levels, slice, slices, swizzle] = numbers::<7>(l, "view")?;
            let whole = [t.format, t.kind, 0, t.levels.into(), 0, if t.kind == THREE { 1 } else { t.depth.into() }, 0];
            if [format, kind, level, levels, slice, slices, swizzle] == whole {
                object.resource_id
            } else {
                let v = m
                    .texture_view(ViewArgs { texture: object.handle, format, kind, level, levels, slice, slices, swizzle, ..Default::default() })
                    .ok_or("no view of a texture made")?;
                made.1.push(v.handle);
                v.resource_id
            }
        } else if let Some(name) = l.get("typed") {
            let [format, texels, element] = numbers::<3>(l, "texels")?;
            let (buffer, at) = match range_of(name) {
                Some((gpu, _)) => place(gpu)?,
                None => (*shadows.get(name).ok_or("a typed view's bytes")?, 0),
            };
            let v = m.buffer_view(buffer.handle, at, texels, format, element).ok_or("no typed view made")?;
            made.1.push(v.handle);
            v.resource_id
        } else {
            named::StandIn::id(&numbers::<2>(l, "instead")?).ok_or("a view of ours")?
        };
        let index = l.number("index").ok_or("a binding's index")? as usize;
        write(index, Entry { gpu, view, metadata }, l.number("stride").ok_or("a binding's stride")? as u32);
    }

    // Its arguments, as `Recording::arguments_into` lays them out.
    let mut args = Vec::new();
    let writes = made.buffer(victory_shader::emit::VIEW_WRITES_BYTES.into())?;
    let marks = pages::unmarked(count).ok_or("no view marks")?;
    for p in &form.shape.params {
        let gpu = match p {
            Param::Constants(_) if args.is_empty() => {
                args = kept.constants(&form.shape)?;
                continue;
            }
            Param::Constants(_) => return Err("constants after other arguments".into()),
            Param::Strides => strides.gpu,
            Param::Marks => marks.gpu,
            Param::Writes => writes.gpu,
        };
        args.resize(args.len().next_multiple_of(8), 0);
        args.extend(gpu.to_le_bytes());
    }
    if !form.shape.samplers.is_empty() {
        args.resize(args.len().next_multiple_of(8), 0);
        args.extend(crate::descriptor::metal::static_sampler_table(&form.shape.samplers).ok_or("no static samplers")?.to_le_bytes());
    }

    let pipeline = m.compute_pipeline(&form.dxil)?;
    made.1.push(pipeline.handle);
    let groups = numbers::<3>(kept.pass()?, "groups")?.map(|g| g as u32);
    s.barrier();
    s.dispatch(pipeline.handle, pipeline.threads, (heap.handle, 0), &args, groups);
    s.barrier();
    let mut back = Vec::new();
    for l in kept.of("out") {
        let name = word(l, "name")?;
        let bytes = l.number("bytes").ok_or("a resource's bytes")?;
        let (cpu, sub) = match sub_of(l)? {
            Some((t, sub)) => {
                let b = made.buffer(sub.bytes())?;
                let from = textures.get(name).ok_or("a texture written and not read")?.0;
                s.download(from.handle, sub.level, sub.slice, [0; 3], sub.size, b.handle, 0, sub.pitch, sub.pitch * u64::from(sub.rows));
                (b.cpu, Some((t, sub)))
            }
            None => match range_of(name) {
                Some((gpu, _)) => place(gpu).map(|(b, at)| (b.cpu + at as usize, None))?,
                None => (shadows.get(name).ok_or("a copy written and not read")?.cpu, None),
            },
        };
        back.push((l, name, sub, cpu, bytes as usize));
    }
    let errors = m.errors();
    let serial = m.submit(&mut s).map_err(|e| format!("submit: {e:#x}"))?;
    if m.wait(serial, Duration::from_secs(30)) < serial {
        // (Nothing it uses is let go under the GPU.)
        std::mem::forget(made);
        return Err("the GPU did not finish".into());
    }
    if m.errors() != errors {
        return Err("a GPU error".into());
    }
    let mut out = Vec::new();
    for (n, (l, name, sub, cpu, bytes)) in back.into_iter().enumerate() {
        // SAFETY: a shared buffer of so many bytes and more, which the GPU has done with.
        let got = unsafe { std::slice::from_raw_parts(cpu as *const u8, bytes) };
        if let Some(keep) = keep {
            std::fs::write(keep.join(format!("{n}-{name}.bin")), got).map_err(|e| e.to_string())?;
        }
        let want = kept.bytes(l)?;
        if want.len() != bytes {
            return Err(format!("{name}: {} bytes are kept of {bytes}", want.len()));
        }
        let level = l.numbers("level").unwrap_or_default();
        let before = kept
            .of("in")
            .find(|i| i.get("name") == Some(name) && i.numbers("level").unwrap_or_default() == level)
            .ok_or_else(|| format!("{name}: written, but not kept from before"))?;
        let changed = compare(name, Vec::new(), sub, &kept.bytes(before)?, &want).differ;
        out.push(Outcome { changed, ..compare(name, level, sub, &want, got) });
    }
    if out.is_empty() {
        return Err("it writes nothing that is recorded".into());
    }
    if out.iter().all(|o| o.changed == 0) {
        return Err("NOTHING IS CHECKED: the dispatch changed nothing of what it may write; record another".into());
    }
    Ok(out)
}

/// Runs the record in `dir` as it was: of each resource it may write, the
/// dwords or texels compared and those that differ.
pub(crate) fn again(m: &'static Metal, dir: &Path) -> Result<Vec<(usize, usize)>, String> {
    let kept = Kept::read(dir)?;
    Ok(run(m, &kept, &kept.form()?, None)?.iter().map(|o| (o.all, o.differ)).collect())
}

/// The worst that became of a resource.
fn worst(outcomes: &[Outcome]) -> Verdict {
    outcomes.iter().map(Outcome::verdict).max().unwrap_or(Verdict::Differs)
}

/// What the new translation comes to beside the recorded one: another order is
/// the program's own way only in a resource the recorded one reorders too.
fn beside(recorded: &[Outcome], anew: &[Outcome]) -> &'static str {
    let too = |o: &Outcome| recorded.iter().any(|r| (&r.name, &r.level) == (&o.name, &o.level) && r.verdict() == Verdict::Moved);
    match worst(anew) {
        Verdict::Same => "all as recorded",
        Verdict::Moved if anew.iter().filter(|o| o.verdict() == Verdict::Moved).all(too) => {
            "the same dwords in another order, in resources where the recorded program gives them so too"
        }
        Verdict::Moved => "THE SAME DWORDS IN ANOTHER ORDER, which the recorded program keeps: look",
        Verdict::Differs => "NOT as recorded",
    }
}

/// Says what became of each resource.
fn said(what: &str, outcomes: &[Outcome]) {
    for o in outcomes {
        let verdict = match o.verdict() {
            Verdict::Same => "the same",
            Verdict::Moved => "THE SAME DWORDS IN ANOTHER ORDER (appends, or a wrong address: look)",
            Verdict::Differs => "DIFFERS",
        };
        println!("{what}: {} {:?}: {} of {} differ, {} were changed by the recorded run: {verdict}", o.name, o.level, o.differ, o.all, o.changed);
    }
}

#[test]
fn a_recorded_dispatch_runs_again() {
    let name = "a_recorded_dispatch_runs_again";
    let Some(dir) = std::env::var("VICTORY_REPLAY_DIR").ok().as_deref().and_then(crate::pass_record::folder_of) else {
        println!("SKIPPED {name}: VICTORY_REPLAY_DIR is not set");
        return;
    };
    let m = metal().expect("no Metal bridge");
    let kept = Kept::read(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
    println!("{name}: {}", kept.pass().expect("a pass").text());
    let changed: Vec<String> = kept.of("rewritten").map(Line::text).collect();
    if !changed.is_empty() {
        println!("{name}: {} of its slots changed before its copies were back: {}", changed.len(), changed.join(", "));
    }
    let out = std::env::var("VICTORY_REPLAY_OUT").ok().as_deref().and_then(crate::pass_record::folder_of);
    let run = |what: &str, form: Result<Form, String>| {
        let keep = out.as_ref().map(|o| o.join(what));
        if let Some(k) = &keep {
            std::fs::create_dir_all(k).expect("the folder");
        }
        let outcomes = form.and_then(|f| run(m, &kept, &f, keep.as_deref())).unwrap_or_else(|e| panic!("{name}: {what}: {e}"));
        said(what, &outcomes);
        outcomes
    };
    let recorded = run("recorded", kept.form());
    assert_ne!(worst(&recorded), Verdict::Differs, "{name}: the record does not give what it gave in the game");
    if std::env::var("VICTORY_REPLAY_ANEW").is_ok_and(|v| v.trim() == "1") {
        let anew = run("anew", kept.anew());
        println!("{name}: anew: {}", beside(&recorded, &anew));
    }
}

#[test]
fn texels_are_compared_and_what_is_between_rows_is_not() {
    let t = Texture { format: 70, kind: 2, usage: 1, width: 2, height: 2, depth: 1, levels: 1 };
    let sub = t.subs()[0];
    let want = vec![0u8; sub.bytes() as usize];
    let mut got = want.clone();
    got[8] = 1;
    let of = |got: &[u8]| compare("t", vec![0, 0], Some((t, sub)), &want, got);
    assert_eq!((of(&got).all, of(&got).differ), (4, 0), "past the row's texels");
    got[256 + 4..256 + 6].fill(1);
    assert_eq!((of(&got).differ, of(&got).verdict()), (1, Verdict::Differs));
    let buffer = |a: [u32; 3], b: [u32; 3]| {
        let bytes = |w: [u32; 3]| w.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        compare("m", vec![], None, &bytes(a), &bytes(b))
    };
    let (same, moved, other) = (buffer([1, 2, 3], [1, 2, 3]), buffer([1, 2, 3], [1, 3, 2]), buffer([1, 2, 3], [1, 2, 4]));
    assert_eq!([&same, &moved, &other].map(Outcome::verdict), [Verdict::Same, Verdict::Moved, Verdict::Differs]);
    assert_eq!((other.all, other.differ, other.moved), (3, 1, false));
    assert_eq!(worst(&[moved, same]), Verdict::Moved, "another order is not taken for the same");
    // Another order is the program's own only where the recorded one has it.
    let of = |name: &str, moved: bool| Outcome { name: name.into(), level: Vec::new(), all: 3, differ: usize::from(moved) * 2, moved, changed: 3 };
    let recorded = [of("a", true), of("b", false)];
    assert!(beside(&recorded, &[of("a", false), of("b", false)]).starts_with("all as recorded"));
    assert!(beside(&recorded, &[of("a", true), of("b", false)]).starts_with("the same dwords"));
    assert!(beside(&recorded, &[of("a", false), of("b", true)]).ends_with("look"), "of another resource");
    assert!(beside(&recorded, &[of("a", true), of("b", true)]).ends_with("look"), "of one more");
}

#[test]
fn ranges_whose_buffers_would_meet_share_one() {
    // The second starts past the first's end, but its buffer would start before it.
    assert_eq!(joined(vec![(0x1080, 0x1100), (0x800, 0x1010)]), [(0x800, 0x1100)]);
    assert_eq!(joined(vec![(0x810, 0x900), (0xa80, 0xb00)]), [(0x800, 0x900), (0xa00, 0xb00)]);
    assert_eq!(joined(vec![(0x800, 0x1000), (0x880, 0x890)]), [(0x800, 0x1000)], "one inside another");
}

#[test]
fn a_range_is_told_by_its_name() {
    assert_eq!(range_of("m10a0-80"), Some((0x10a0, 0x80)));
    assert_eq!((range_of("t10-80"), range_of("m10"), range_of("mz-1")), (None, None, None));
}
