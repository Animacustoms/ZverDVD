//! The offline batch: every shader found goes through the translator, and
//! what it cannot handle yet is tallied (decision 0003).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use victory_shader::emit::host::{self, Host};
use victory_shader::emit::{self, validator::Validator};
use victory_shader::structure::{self, Atom, LaneExit};
use victory_shader::{
    Container, FourCC, HwStage, NativeProgram, RootType, ShaderError, ir, native_programs,
};
use victory_shader::{io, resource};

use crate::shader::{MAX_FILE, Source, sources};

#[derive(Default)]
struct Tally {
    containers: usize,
    duplicates: usize,
    programs: usize,
    translated: usize,
    instructions: usize,
    structured: usize,
    vector: usize,
    guarded: usize,
    /// Guards that read a mask the pass cannot see into.
    opaque: usize,
    lane_branches: usize,
    uniform_branches: usize,
    tracked: usize,
    loaded: usize,
    built: usize,
    constant: usize,
    /// Descriptors and scalar accesses with a computed address term.
    dynamic: usize,
    scalar: usize,
    used: usize,
    /// Used-resource entries whose root parameter no descriptor traces
    /// to, by resource and root type.
    untraced_used: BTreeMap<String, usize>,
    /// Root parameters descriptors trace to that no used entry names.
    unlisted: usize,
    /// Vertex and pixel programs, and those whose I/O was raised.
    io_programs: usize,
    io_raised: usize,
    interpolated: usize,
    vertex_values: usize,
    /// Exports by target kind.
    exports: BTreeMap<&'static str, usize>,
    /// Exports still packed as f16 pairs after the export patch.
    compressed: usize,
    /// Vertex and pixel programs every earlier stage handled, and how far
    /// emission got with them.
    emit_programs: usize,
    emitted: usize,
    validated: usize,
    pipelines: usize,
    /// The same for compute programs.
    cs_programs: usize,
    cs_emitted: usize,
    cs_validated: usize,
    cs_pipelines: usize,
    /// The same for mesh programs.
    ms_programs: usize,
    ms_emitted: usize,
    ms_validated: usize,
    ms_pipelines: usize,
    /// Programs that ask a writable image for its size: from its
    /// descriptor's dwords only, by a query only, both ways (mac,
    /// `emit::uav_size_queries`).
    uav_sizes: [usize; 3],
    /// Reason → programs stopped by it, and the first one.
    failed: BTreeMap<String, (usize, String)>,
    /// With `--list`: one line per program and outcome.
    list: bool,
    lines: Vec<String>,
}

impl Tally {
    fn fail(&mut self, reason: String, example: impl FnOnce() -> String) {
        if self.list {
            let e = example();
            self.lines.push(format!("{e}  {reason}"));
            self.failed.entry(reason).or_insert((0, e)).0 += 1;
            return;
        }
        self.failed
            .entry(reason)
            .or_insert_with(|| (0, example()))
            .0 += 1;
    }

    fn merge(&mut self, other: Tally) {
        self.containers += other.containers;
        self.duplicates += other.duplicates;
        self.programs += other.programs;
        self.translated += other.translated;
        self.instructions += other.instructions;
        self.structured += other.structured;
        self.vector += other.vector;
        self.guarded += other.guarded;
        self.opaque += other.opaque;
        self.lane_branches += other.lane_branches;
        self.uniform_branches += other.uniform_branches;
        self.tracked += other.tracked;
        self.loaded += other.loaded;
        self.built += other.built;
        self.constant += other.constant;
        self.dynamic += other.dynamic;
        self.scalar += other.scalar;
        self.used += other.used;
        for (k, n) in other.untraced_used {
            *self.untraced_used.entry(k).or_default() += n;
        }
        self.unlisted += other.unlisted;
        self.io_programs += other.io_programs;
        self.io_raised += other.io_raised;
        self.interpolated += other.interpolated;
        self.vertex_values += other.vertex_values;
        self.compressed += other.compressed;
        self.emit_programs += other.emit_programs;
        self.emitted += other.emitted;
        self.validated += other.validated;
        self.pipelines += other.pipelines;
        self.cs_programs += other.cs_programs;
        self.cs_emitted += other.cs_emitted;
        self.cs_validated += other.cs_validated;
        self.cs_pipelines += other.cs_pipelines;
        self.ms_programs += other.ms_programs;
        self.ms_emitted += other.ms_emitted;
        self.ms_validated += other.ms_validated;
        self.ms_pipelines += other.ms_pipelines;
        for (k, n) in other.exports {
            *self.exports.entry(k).or_default() += n;
        }
        for (a, b) in self.uav_sizes.iter_mut().zip(other.uav_sizes) {
            *a += b;
        }
        self.lines.extend(other.lines);
        for (reason, (n, example)) in other.failed {
            self.failed.entry(reason).or_insert((0, example)).0 += n;
        }
    }
}

/// Emitted shaders by label, shared between threads.
type Kept = std::sync::Arc<Mutex<Vec<(String, emit::HostShader)>>>;

/// The optional checks after emission, one set per thread.
struct Checks {
    /// Shaders named in `VICTORY_PAIRS` (`vs+ps,...`, label substrings),
    /// kept to build those pipelines after the walk.
    keep: Option<Kept>,
    validator: Option<Validator>,
    host: Option<(Host, emit::HostShader)>,
    /// Translate for a host of 32-lane waves (`--wave32`, or the GPU
    /// `--pipelines` makes them on).
    wave32: bool,
    /// With `wave32`: programs that read across the halves are translated
    /// with each half as its own wave (`VICTORY_HALVES_LOCAL=1`, as `run`),
    /// and one-wave groups share LDS between the halves without sync
    /// (`VICTORY_HALVES_SHARED_LDS=1`).
    halves_local: [bool; 2],
    /// One-wave groups that share LDS get its exact order where there is
    /// one (`VICTORY_HALVES_LDS_ORDER=1`, as `run`).
    lds_order: bool,
    /// Lane reads across the halves are handed over through group-shared
    /// memory where every lane runs (`VICTORY_HALVES_EXCHANGE=1`, as `run`).
    exchange: bool,
    /// With `exchange`: every lane walks the skips around a hand-over
    /// (`VICTORY_HALVES_WALK=1`, as `run`).
    walk: bool,
    /// With half-local reads: the Mac port's hand-over across the halves
    /// comes before them (`VICTORY_HALVES_ACROSS=1`, as `run`).
    across: bool,
    /// The dwords of one console load are read four a call
    /// (`VICTORY_SHADER_OPT=64`, as `run`; mac).
    wide: bool,
    /// One-wave groups that share LDS across loop rounds get barriers where
    /// every thread that has not ended meets (`VICTORY_HALVES_LDS_ROUNDS=1`,
    /// as `run`).
    lds_rounds: bool,
    /// With `walk`: regions with whole-wave code are walked too, and a
    /// first-lane read under a narrowed EXEC is handed over
    /// (`VICTORY_HALVES_WHOLE_WAVE=1`, as `run`).
    whole_wave: bool,
}

pub fn run(
    paths: Vec<PathBuf>,
    validate: bool,
    pipelines: bool,
    list: bool,
    jobs: Option<usize>,
    wave32: bool,
) -> Result<()> {
    // Dumped shaders and validator reports are game-derived (rule #1).
    if let Some(dir) = std::env::var_os("VICTORY_EMIT_DUMP") {
        victory_core::ensure_outside_repo(Path::new(&dir))?;
    }
    let paths = crate::default_paths(paths)?;
    let dll = validate.then(Validator::default_path).flatten();
    if validate {
        Validator::load(dll.as_deref()).map_err(anyhow::Error::msg)?;
        println!(
            "validator    {}",
            dll.as_ref()
                .map_or("dxil.dll".into(), |p| p.display().to_string())
        );
    }
    let wave32 = if pipelines {
        let host = Host::new(false).map_err(anyhow::Error::msg)?;
        // As `run` translates for this GPU.
        wave32 || host.wave32().map_err(anyhow::Error::msg)?
    } else {
        wave32
    };
    if wave32 {
        println!("waves        of 32 lanes at most (wave64 programs in halves)");
    }
    let halves_local = [
        victory_gpu::shader_cache::halves_local(),
        victory_gpu::shader_cache::halves_shared_lds(),
    ];
    if halves_local[0] {
        println!("halves       answer reads across them on their own (VICTORY_HALVES_LOCAL=1)");
    }
    if halves_local[1] {
        println!("halves       share one-wave LDS without sync (VICTORY_HALVES_SHARED_LDS=1)");
    }
    let lds_order = victory_gpu::shader_cache::halves_lds_order();
    if lds_order {
        println!("LDS          of one-wave groups ordered exactly where it can be (VICTORY_HALVES_LDS_ORDER=1)");
    }
    let exchange = victory_gpu::shader_cache::halves_exchange();
    if exchange {
        println!("halves       hand lane reads over through shared memory where every lane runs (VICTORY_HALVES_EXCHANGE=1)");
    }
    let walk = victory_gpu::shader_cache::halves_walk();
    if walk {
        println!("halves       walk the skips around a hand-over, where that is exact (VICTORY_HALVES_WALK=1)");
    }
    let across = victory_gpu::shader_cache::halves_across();
    if across {
        println!("halves       hand reads over as VIctory-macOS does, before half-local reads (VICTORY_HALVES_ACROSS=1)");
    }
    let wide = victory_gpu::shader_cache::wide_loads();
    if wide {
        println!("loads        the dwords of one console load four a call (VICTORY_SHADER_OPT=64)");
    }
    let lds_rounds = victory_gpu::shader_cache::halves_lds_rounds();
    if lds_rounds {
        println!("LDS          of one-wave groups ordered across loop rounds where it can be (VICTORY_HALVES_LDS_ROUNDS=1)");
    }
    let whole_wave = victory_gpu::shader_cache::halves_whole_wave();
    if whole_wave {
        println!("halves       walk whole-wave code and hand first lanes over under a narrowed EXEC, where exact (VICTORY_HALVES_WHOLE_WAVE=1)");
    }
    if victory_gpu::shader_cache::descriptor_as_data() {
        println!(
            "descriptors  dwords a program only reads as numbers come from their source (VICTORY_DESCRIPTOR_AS_DATA=1)"
        );
    }
    let pairs: Vec<(String, String)> = std::env::var("VICTORY_PAIRS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|p| p.split_once('+'))
        .map(|(v, p)| (v.trim().to_owned(), p.trim().to_owned()))
        .collect();
    let kept = std::sync::Arc::new(Mutex::new(Vec::new()));
    let threads = thread_count(jobs);
    let seen = Mutex::new(HashSet::new());
    let total = Mutex::new(Tally::default());
    let started = std::time::Instant::now();
    for root in &paths {
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() || entry.metadata().map_or(0, |m| m.len()) > MAX_FILE {
                continue;
            }
            let Ok(data) = std::fs::read(entry.path()) else {
                continue;
            };
            let jobs = sources(&data);
            let next = AtomicUsize::new(0);
            std::thread::scope(|s| {
                let workers: Vec<_> = (0..threads.min(jobs.len()))
                    .map(|_| {
                        s.spawn(|| {
                            let mut t = Tally {
                                list,
                                ..Tally::default()
                            };
                            let mut checks = Checks {
                                keep: (!pairs.is_empty()).then(|| kept.clone()),
                                validator: validate
                                    .then(|| Validator::load(dll.as_deref()).ok())
                                    .flatten(),
                                host: pipelines
                                    .then(|| Host::new(false).ok().map(|h| (h, host::stub_ps())))
                                    .flatten(),
                                wave32,
                                halves_local,
                                lds_order,
                                exchange,
                                walk,
                                across,
                                wide,
                                lds_rounds,
                                whole_wave,
                            };
                            while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                                translate(job, entry.path(), &seen, &mut t, &mut checks);
                            }
                            lock(&total).merge(t);
                        })
                    })
                    .collect();
                report(
                    entry.path(),
                    jobs.len(),
                    "containers",
                    &next,
                    started,
                    &workers,
                    String::new,
                );
            });
        }
    }
    let t = total.into_inner().unwrap_or_else(|e| e.into_inner());
    println!(
        "containers   {} ({} duplicates skipped)",
        t.containers, t.duplicates
    );
    println!(
        "programs     {} translated of {} ({} IR instructions)",
        t.translated, t.programs, t.instructions
    );
    println!(
        "structured   {} of {} ({} vector instructions, {} guarded, {} on opaque masks; \
         branches {} per lane, {} uniform)",
        t.structured,
        t.translated,
        t.vector,
        t.guarded,
        t.opaque,
        t.lane_branches,
        t.uniform_branches
    );
    println!(
        "resources    {} of {} tracked (descriptors {} loaded, {} built, {} constant; \
         {} scalar accesses; {} with a computed term)",
        t.tracked, t.translated, t.loaded, t.built, t.constant, t.scalar, t.dynamic
    );
    println!(
        "  used-resource entries {}: {} not traced {:?}; {} traced parameters not listed",
        t.used,
        t.untraced_used.values().sum::<usize>(),
        t.untraced_used,
        t.unlisted
    );
    println!(
        "I/O          {} of {} vertex and pixel programs raised ({} interpolations, \
         {} vertex values; exports {:?}, {} still f16 pairs)",
        t.io_raised, t.io_programs, t.interpolated, t.vertex_values, t.exports, t.compressed
    );
    println!(
        "DXIL         {} emitted of {} vertex and pixel programs; {} validated, {} pipelines",
        t.emitted, t.emit_programs, t.validated, t.pipelines
    );
    println!(
        "             {} emitted of {} compute programs; {} validated, {} pipelines",
        t.cs_emitted, t.cs_programs, t.cs_validated, t.cs_pipelines
    );
    println!(
        "             {} emitted of {} mesh programs; {} validated, {} pipelines",
        t.ms_emitted, t.ms_programs, t.ms_validated, t.ms_pipelines
    );
    if t.uav_sizes != [0; 3] {
        let [descriptor, query, both] = t.uav_sizes;
        println!(
            "sizes        of writable images asked by {} programs: {descriptor} from descriptors, \
             {query} by query, {both} both ways (--list names them)",
            descriptor + query + both
        );
    }
    if !pairs.is_empty() {
        let host = Host::new(false).map_err(anyhow::Error::msg)?;
        let kept = lock(&kept);
        let find = |name: &str| kept.iter().find(|(l, _)| l.contains(name));
        for (v, p) in &pairs {
            let made = match (find(v), find(p)) {
                (Some((_, vs)), Some((_, ps))) => if vs.stage == HwStage::Ms {
                    host.mesh_pipeline(vs, ps)
                } else {
                    host.pipeline(vs, ps)
                }
                .map(|_| "pipeline created".to_owned())
                .unwrap_or_else(|e| e),
                _ => "not emitted".to_owned(),
            };
            println!("pair {v} + {p}: {made}");
        }
    }
    let mut lines = t.lines;
    lines.sort();
    for l in lines {
        println!("{l}");
    }
    let mut failed: Vec<_> = t.failed.into_iter().collect();
    failed.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for (reason, (n, example)) in failed {
        println!("  {n:>7}  {reason}  (e.g. {example})");
    }
    Ok(())
}

/// The warm-up (`--cache`): every distinct container found goes through
/// the shader cache `run` reads (`<cache>/shaders`, decision 0003), by the
/// same code, so a run finds it translated or refused. With `pipelines`,
/// then the shader pack's pipelines go into the pipeline library
/// (`prebuild`).
pub fn warm(paths: Vec<PathBuf>, jobs: Option<usize>, pipelines: bool) -> Result<()> {
    let config = victory_core::Config::load()?;
    // mac: the run's programs are made by what was chosen in the menu over the game too: ahead of whatever reads a switch.
    if let Some(line) = victory_hle::settings::load_for_programs(&config.data_dir) {
        println!("menu         {line}");
    }
    let paths = crate::default_paths(paths)?;
    let shaders = config.cache_subdir("shaders")?;
    let Some(dir) = victory_gpu::shader_cache::use_shader_cache(shaders.clone()) else {
        anyhow::bail!("no shader cache in {}", shaders.display());
    };
    let threads = thread_count(jobs);
    // The pre-build's key listing (diagnostics) translates nothing.
    // mac: on Metal the pipelines are a step of their own, which translates
    // what it needs (`prebuild::metal`): the same without `--pipelines` is
    // the translation of everything.
    if pipelines
        && (std::env::var_os("VICTORY_PREBUILD_KEYS").is_some() || victory_gpu::pipeline::ahead::on_metal())
    {
        return crate::prebuild::run(&paths, threads);
    }
    let started = std::time::Instant::now();
    let seen = Mutex::new(HashSet::new());
    // Containers already cached, translated now, refused now.
    let counts = [const { AtomicUsize::new(0) }; 3];
    // mac: programs left out, the longest one that ended, and files or folders not read: said at the end, if any.
    let left_out = LeftOut::new(limit(std::env::var("VICTORY_TRANSLATE_LIMIT").ok().as_deref()));
    let longest = Mutex::new((Duration::ZERO, String::new()));
    let mut unread = 0;
    for root in &paths {
        for entry in walkdir::WalkDir::new(root) {
            let Ok(entry) = entry else {
                unread += 1;
                continue;
            };
            if !entry.file_type().is_file() || entry.metadata().map_or(0, |m| m.len()) > MAX_FILE {
                continue;
            }
            let Ok(data) = std::fs::read(entry.path()) else {
                unread += 1;
                continue;
            };
            let jobs = sources(&data);
            let pass = Pass::new(&left_out, threads, jobs.len());
            let translate = |job: &Source| {
                let Some(bytes) = job.bytes() else { return };
                // As the title passes it: the container's own size
                // (a raw source runs on to the end of the file).
                let size = bytes.get(0x18..0x1c).map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4")) as usize);
                let container = &bytes[..size.min(bytes.len())];
                let hash = blake3::hash(container);
                if !lock(&seen).insert(hash) {
                    return;
                }
                let one = Instant::now();
                // mac: one program that panics, or that does not end, does not hold up the others.
                let own = container.to_vec();
                let made = pass.program(&hash.to_hex()[..16], std::thread::Builder::new(), move || {
                    let (done, cached) = victory_gpu::warm_shader(&own);
                    (done.is_ok(), cached)
                });
                let Some((ok, cached)) = made else { return };
                {
                    let mut longest = lock(&longest);
                    if one.elapsed() > longest.0 {
                        *longest = (one.elapsed(), hash.to_hex()[..16].to_string());
                    }
                }
                let k = if cached {
                    0
                } else if ok {
                    1
                } else {
                    2
                };
                counts[k].fetch_add(1, Ordering::Relaxed);
                tracing::debug!(
                    hash = %&hash.to_hex()[..16],
                    ms = one.elapsed().as_millis() as u64,
                    cached,
                    ok,
                    "warm-up"
                );
            };
            std::thread::scope(|s| {
                let workers = pass.start(s, &jobs, &translate);
                let [c, t, r] = &counts;
                report(
                    entry.path(),
                    jobs.len(),
                    "containers",
                    &pass.next,
                    started,
                    &workers,
                    || {
                        let n = |a: &AtomicUsize| a.load(Ordering::Relaxed);
                        format!(
                            "; all files so far: {} cached, {} translated, {} refused",
                            n(c),
                            n(t),
                            n(r)
                        )
                    },
                );
            });
            if let Some(why) = left_out.ended.get() {
                anyhow::bail!("{why}: the rest is not translated");
            }
        }
    }
    let [cached, translated, refused] = counts.map(AtomicUsize::into_inner);
    let bytes: u64 = walkdir::WalkDir::new(&dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum();
    println!("cache        {} ({} MB)", dir.display(), bytes >> 20);
    println!(
        "containers   {} in {:.1} s: {cached} already cached, {translated} translated, {refused} refused",
        cached + translated + refused,
        started.elapsed().as_secs_f64()
    );
    let (longest, hash) = longest.into_inner().unwrap_or_else(|e| e.into_inner());
    if !hash.is_empty() {
        println!("longest      {:.1} s ({hash})", longest.as_secs_f64());
    }
    if let Some(line) = left_out.line() {
        println!("{line}");
    }
    if unread > 0 {
        println!("not read     {unread} files or folders");
    }
    if pipelines {
        crate::prebuild::run(&paths, threads)?;
    }
    Ok(())
}

/// Shows on stderr how far `workers` are through `file`'s `jobs` (`next`
/// hands them out) until they finish: on a terminal one line rewritten
/// every second, else a line every 10 s; then the file's last line.
pub(crate) fn report<T>(
    file: &Path,
    jobs: usize,
    what: &str,
    next: &AtomicUsize,
    started: std::time::Instant,
    workers: &[std::thread::ScopedJoinHandle<'_, T>],
    extra: impl Fn() -> String,
) {
    use std::io::IsTerminal;
    if workers.is_empty() {
        return;
    }
    let terminal = std::io::stderr().is_terminal();
    // mac: `VICTORY_REPORT_EVERY=<seconds>` where a script reads the lines and shows them (forjavi-play.sh).
    let asked = std::env::var("VICTORY_REPORT_EVERY").ok().and_then(|v| v.trim().parse().ok()).filter(|s| (1..=60).contains(s));
    let every = std::time::Duration::from_secs(if terminal { 1 } else { asked.unwrap_or(10) });
    let line = || {
        // `next` counts jobs handed out; a worker still running holds one.
        let busy = workers.iter().filter(|w| !w.is_finished()).count();
        let taken = next.load(Ordering::Relaxed).min(jobs);
        let done = taken.saturating_sub(busy);
        format!(
            "{}: {done} of {jobs} {what} ({}%), {:.0} s{}",
            file.display(),
            done * 100 / jobs.max(1),
            started.elapsed().as_secs_f64(),
            extra()
        )
    };
    let mut shown = std::time::Instant::now();
    while !workers.iter().all(|w| w.is_finished()) {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if shown.elapsed() >= every {
            shown = std::time::Instant::now();
            if terminal {
                eprint!("\r{}", line());
            } else {
                eprintln!("{}", line());
            }
        }
    }
    eprintln!("{}{}", if terminal { "\r" } else { "" }, line());
}

fn translate(
    source: &Source,
    path: &Path,
    seen: &Mutex<HashSet<blake3::Hash>>,
    t: &mut Tally,
    checks: &mut Checks,
) {
    let example = || format!("{}{}", path.display(), source.label());
    let Some(bytes) = source.bytes() else {
        return t.fail("corrupt record".into(), example);
    };
    // As the title passes it, for the switches that list programs by their
    // hash: the container's own size (a raw source runs on to the end of the file).
    let size = bytes.get(0x18..0x1c).map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4")) as usize);
    let as_passed = &bytes[..size.min(bytes.len())];
    t.containers += 1;
    let Ok(container) = Container::parse(&bytes) else {
        return t.fail("no DXIL part (SM5 or older)".into(), example);
    };
    let Some(dxil) = container
        .part(FourCC::DXIL)
        .or(container.part(FourCC::ACCC))
        .map(|p| p.data)
    else {
        return t.fail("no DXIL part (SM5 or older)".into(), example);
    };
    if !lock(seen).insert(blake3::hash(dxil)) {
        t.duplicates += 1;
        return;
    }
    let programs = match native_programs(dxil) {
        Ok(p) => p,
        Err(e) => return t.fail(e.to_string(), example),
    };
    for p in programs {
        t.programs += 1;
        match victory_shader::range::build(&p.patched_code(), p.wave64, p.vgprs) {
            Ok((program, structured)) => {
                t.translated += 1;
                t.instructions += program.blocks.iter().map(|b| b.insts.len()).sum::<usize>();
                // Per-lane descriptors are traced on the per-lane form; its
                // failure is listed after the resources' and I/O's.
                let lanes = structured.as_ref().ok();
                let res = match resource::track(&program, &p.layout, p.stage, lanes) {
                    Ok(r) => {
                        tally_resources(&p, &r, t);
                        Some(r)
                    }
                    Err(ShaderError::Unsupported { offset, what }) => {
                        t.fail(format!("resources: {what}"), || {
                            format!("{} {:?} at {offset:#x}", example(), p.stage)
                        });
                        None
                    }
                    Err(e) => {
                        t.fail(e.to_string(), || format!("{} {:?}", example(), p.stage));
                        None
                    }
                };
                let graphics = matches!(p.stage, HwStage::Vs | HwStage::Ps);
                let compute = p.stage == HwStage::Cs;
                let mut raised = None;
                if graphics || compute || p.stage == HwStage::Ms {
                    t.io_programs += usize::from(graphics);
                    match io::raise(&program, &p) {
                        Ok(r) => {
                            if graphics {
                                tally_io(&r, t);
                            }
                            raised = Some(r);
                        }
                        Err(ShaderError::Unsupported { offset, what }) => t
                            .fail(format!("I/O: {what}"), || {
                                format!("{} {:?} at {offset:#x}", example(), p.stage)
                            }),
                        Err(e) => t.fail(e.to_string(), || format!("{} {:?}", example(), p.stage)),
                    }
                }
                let structured = match structured {
                    Ok(s) => {
                        tally_structured(&program, &s, t);
                        Some(s)
                    }
                    Err(e) => {
                        let reason = match e {
                            ShaderError::Unsupported { what, .. } => format!("structure: {what}"),
                            ShaderError::Isa { reason, .. } => format!("structure: {reason}"),
                            e => e.to_string(),
                        };
                        t.fail(reason, || format!("{} {:?}", example(), p.stage));
                        None
                    }
                };
                if let (Some(r), Some(i), Some(s)) = (res, raised, structured) {
                    let label = || format!("{} {:?}", example(), p.stage);
                    *counter(t, p.stage, 0) += 1;
                    let marks = emit::Options {
                        view_marks: true,
                        host_wave32: checks.wave32,
                        halves_local: checks.halves_local[0],
                        halves_shared_lds: checks.halves_local[1],
                        lds_order: checks.lds_order || victory_gpu::halves_lds_order_for(as_passed),
                        halves_exchange: checks.exchange,
                        halves_walk: checks.walk,
                        halves_across: checks.across,
                        wide_loads: checks.wide,
                        lds_rounds: checks.lds_rounds,
                        halves_whole_wave: checks.whole_wave,
                        descriptor_as_data: victory_gpu::shader_cache::descriptor_as_data(),
                        code_table_loads: victory_gpu::shader_cache::code_table_loads(),
                        ..Default::default()
                    };
                    let _ = (emit::uav_size_queries(), emit::code_table_loads());
                    let emitted = emit::emit_with(&container, &p, &program, &s, &i, &r, marks);
                    let sizes = emit::uav_size_queries();
                    if t.list && emit::code_table_loads() > 0 {
                        t.lines.push(format!(
                            "{}  buffer loads of the code's constant table ({})",
                            label(),
                            if marks.code_table_loads { "read" } else { "missing values" }
                        ));
                    }
                    match emitted {
                        Ok(shader) => {
                            *counter(t, p.stage, 1) += 1;
                            // The other source of sizes: descriptors the
                            // program reads only as numbers, which the host
                            // fills in (`HostShader::view_addresses`).
                            if t.list && shader.view_addresses {
                                t.lines.push(format!(
                                    "{}  descriptors read only as numbers (the host's view table)",
                                    label()
                                ));
                            }
                            if sizes != [0; 2] {
                                let k = usize::from(sizes[1] != 0) * (1 + usize::from(sizes[0] != 0));
                                t.uav_sizes[k] += 1;
                                if t.list {
                                    t.lines.push(format!(
                                        "{}  sizes of writable images: {} from descriptors, {} by query",
                                        label(),
                                        sizes[0],
                                        sizes[1]
                                    ));
                                }
                            }
                            check(shader, t, checks, label);
                        }
                        Err(ShaderError::Unsupported { offset, what }) => t
                            .fail(format!("emit: {what}"), || {
                                format!("{} at {offset:#x}", label())
                            }),
                        Err(e) => t.fail(format!("emit: {e}"), label),
                    }
                }
            }
            Err(e) => {
                let reason = match e {
                    ShaderError::Unsupported { what, .. } => format!("unsupported: {what}"),
                    e => e.to_string(),
                };
                t.fail(reason, || format!("{} {:?}", example(), p.stage));
            }
        }
    }
}

/// Validates an emitted shader if asked to.
fn check(
    mut shader: emit::HostShader,
    t: &mut Tally,
    checks: &mut Checks,
    label: impl Fn() -> String,
) {
    if let Some(keep) = &checks.keep {
        lock(keep).push((label(), shader.clone()));
    }
    // `VICTORY_EMIT_DUMP` with `--list`: every emitted shader as a file.
    if t.list
        && let Ok(dir) = std::env::var("VICTORY_EMIT_DUMP")
    {
        let name: String = label()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let _ = std::fs::write(
            format!("{dir}/{}.dxil", &name[name.len().saturating_sub(100)..]),
            &shader.dxil,
        );
    }
    if let Some((h, stub_ps)) = &checks.host {
        let made = match shader.stage {
            HwStage::Vs => h.pipeline(&shader, stub_ps).map(drop),
            HwStage::Cs => h.compute_pipeline(&shader).map(drop),
            HwStage::Ms => h.mesh_pipeline(&shader, stub_ps).map(drop),
            _ => host::stub_vs(&shader).and_then(|vs| h.pipeline(&vs, &shader).map(drop)),
        };
        match made {
            Ok(()) => {
                *counter(t, shader.stage, 3) += 1;
                if t.list {
                    t.lines.push(format!("{}  pipeline created", label()));
                }
            }
            Err(e) => t.fail(format!("pipeline: {e}"), &label),
        }
    }
    let Some(v) = checks.validator.as_mut() else {
        if t.list && checks.host.is_none() {
            t.lines.push(format!("{}  emitted", label()));
        }
        return;
    };
    match v.validate(&mut shader.dxil) {
        Ok(()) => {
            *counter(t, shader.stage, 2) += 1;
            if t.list {
                t.lines.push(format!("{}  validated", label()));
            }
        }
        Err(text) => {
            let first = text
                .lines()
                .find(|l| l.contains("error"))
                .unwrap_or(text.lines().next().unwrap_or(""))
                .to_owned();
            if let Ok(dir) = std::env::var("VICTORY_EMIT_DUMP") {
                let n = t
                    .failed
                    .get(&format!("validator: {first}"))
                    .map_or(0, |f| f.0);
                if n < 3 {
                    let name = format!(
                        "{dir}/{}_{n}",
                        first
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .take(40)
                            .collect::<String>()
                    );
                    let _ = std::fs::write(format!("{name}.dxil"), &shader.dxil);
                    let _ = std::fs::write(format!("{name}.txt"), format!("{}\n{text}", label()));
                }
            }
            t.fail(format!("validator: {first}"), label);
        }
    }
}

/// Emission counts of `stage`'s kind: 0 programs, 1 emitted, 2 validated,
/// 3 pipelines.
fn counter(t: &mut Tally, stage: HwStage, k: usize) -> &mut usize {
    let [a, b, c, d] = match stage {
        HwStage::Cs => [
            &mut t.cs_programs,
            &mut t.cs_emitted,
            &mut t.cs_validated,
            &mut t.cs_pipelines,
        ],
        HwStage::Ms => [
            &mut t.ms_programs,
            &mut t.ms_emitted,
            &mut t.ms_validated,
            &mut t.ms_pipelines,
        ],
        _ => [
            &mut t.emit_programs,
            &mut t.emitted,
            &mut t.validated,
            &mut t.pipelines,
        ],
    };
    [a, b, c, d].into_iter().nth(k).expect("0 to 3")
}

fn tally_io(r: &io::Io, t: &mut Tally) {
    t.io_raised += 1;
    for (_, i) in &r.interps {
        match i {
            io::Interp::Interpolated { .. } => t.interpolated += 1,
            io::Interp::Vertex { .. } => t.vertex_values += 1,
        }
    }
    for e in &r.exports {
        let kind = match e.target {
            io::Target::Color(_) => "color",
            io::Target::Depth => "depth",
            io::Target::Null => "null",
            io::Target::Position(_) => "position",
            io::Target::Param { .. } => "param",
            io::Target::Unread => "unread param",
            io::Target::Primitive => "primitive",
            io::Target::PrimitiveParam { .. } => "primitive param",
        };
        *t.exports.entry(kind).or_default() += 1;
        t.compressed += usize::from(e.compressed);
    }
}

fn tally_resources(p: &NativeProgram, r: &resource::Resources, t: &mut Tally) {
    t.tracked += 1;
    t.scalar += r.scalar.len();
    t.dynamic += r.scalar.iter().filter(|s| s.1.dynamic.is_some()).count();
    let address = |load| r.scalar.iter().find(|s| s.0 == load).map(|s| s.1);
    let mut traced = HashSet::new();
    for leaf in r.descriptors.iter().flat_map(|d| d.source.leaves()) {
        let a = match *leaf {
            resource::Source::Loaded { load, .. } | resource::Source::Fetched { load, .. } => {
                t.loaded += 1;
                address(load)
            }
            resource::Source::Built { address, .. } => {
                t.built += 1;
                t.dynamic += usize::from(address.dynamic.is_some());
                Some(address)
            }
            resource::Source::Constant(_) => {
                t.constant += 1;
                None
            }
            resource::Source::Phi { .. }
            | resource::Source::Select { .. }
            | resource::Source::Lanes { .. }
            | resource::Source::LanePhi { .. } => {
                unreachable!("leaves are no phis, selects or per-lane choices")
            }
        };
        // Heaps hold dynamic resources, which no used entry lists; code
        // tables and title memory are no root parameter.
        if let Some(a) = a
            && a.param < p.layout.len()
            && !matches!(
                p.layout[a.param].root,
                RootType::ResourceHeap | RootType::SamplerHeap
            )
        {
            traced.insert(p.layout[a.param].user_data);
        }
    }
    // Root constants are listed as a CBV, read straight from the SGPRs.
    traced.extend(
        r.params
            .iter()
            .map(|&(_, param, _)| &p.layout[param])
            .filter(|l| l.root == RootType::Constants)
            .map(|l| l.user_data),
    );
    let listed: HashSet<u8> = p.used.iter().map(|u| u.user_data).collect();
    t.used += p.used.len();
    // Immediate samplers are literals in the code: the distinct sampler
    // values (decoded) are matched against the listed entries, which do not
    // say which value is whose.
    let mut values: Vec<emit::StaticSampler> = Vec::new();
    for d in r
        .descriptors
        .iter()
        .filter(|d| d.role == resource::Role::Sampler)
    {
        for leaf in d.source.leaves() {
            if let resource::Source::Constant(words) = leaf
                && let Ok(w) = <[u32; 4]>::try_from(&words[..words.len().min(4)])
            {
                let s = emit::StaticSampler::from_words(w);
                if !values.contains(&s) {
                    values.push(s);
                }
            }
        }
    }
    // Engines often declare equal samplers at several registers, so equal
    // values may stand for several entries, but never more values than
    // entries.
    let immediate = p
        .used
        .iter()
        .filter(|u| u.root == RootType::ImmediateSampler)
        .count();
    let samplers_match = !values.is_empty() && values.len() <= immediate;
    let matched = |u: &&victory_shader::UsedResource| {
        if u.root == RootType::ImmediateSampler {
            samplers_match
        } else {
            traced.contains(&u.user_data)
        }
    };
    for u in p.used.iter().filter(|u| !matched(u)) {
        *t.untraced_used
            .entry(format!("{:?} via {:?}", u.kind, u.root))
            .or_default() += 1;
    }
    t.unlisted += traced.difference(&listed).count();
}

fn tally_structured(program: &ir::Program, s: &structure::Structured, t: &mut Tally) {
    t.structured += 1;
    for (block, guards) in program.blocks.iter().zip(&s.guards) {
        t.vector += block
            .insts
            .iter()
            .filter(|i| i.read(ir::Reg::S(ir::EXEC)).is_some())
            .count();
        for &g in guards.iter().flatten() {
            t.guarded += 1;
            let support = s.bools.support(g);
            t.opaque += usize::from(support.iter().any(|a| matches!(a, Atom::Opaque(_))));
        }
    }
    for exit in &s.exits {
        if let LaneExit::Branch { when, .. } = *exit {
            if s.bools
                .support(when)
                .iter()
                .all(|a| matches!(a, Atom::Uniform(_)))
            {
                t.uniform_branches += 1;
            } else {
                t.lane_branches += 1;
            }
        }
    }
}

/// mac: how long the warm-up waits for one program before it says so, and, once every thread has one that takes longer,
/// for any of them to end: `VICTORY_TRANSLATE_LIMIT=<seconds>`, 120 unset or not a number, no end with 0.
fn limit(asked: Option<&str>) -> Option<Duration> {
    let seconds = asked.and_then(|v| v.trim().parse().ok()).unwrap_or(120);
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// The programs a warm-up left out, and whether it has to end.
struct LeftOut {
    limit: Option<Duration>,
    panicked: AtomicUsize,
    /// The threads of those given up on. A thread cannot be ended from outside: it goes on, to its end or the process's, and
    /// keeps a core and its memory (one was seen to take 2 GB).
    given_up: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// Why the warm-up ends before its time: it is then no whole one, and must not pass for one.
    ended: OnceLock<String>,
}

impl LeftOut {
    fn new(limit: Option<Duration>) -> Self {
        Self { limit, panicked: AtomicUsize::new(0), given_up: Mutex::default(), ended: OnceLock::new() }
    }

    fn seconds(&self) -> u64 {
        self.limit.unwrap_or_default().as_secs()
    }

    /// Of `threads`, those no program given up on still has.
    fn free(&self, threads: usize) -> usize {
        threads.saturating_sub(lock(&self.given_up).iter().filter(|t| !t.is_finished()).count())
    }

    /// The warm-up ends: no thread is left for the programs still to come.
    fn no_thread_left(&self) {
        let _ = self.ended.set(format!("every thread has a program whose translation does not end within {} s (named above)", self.seconds()));
    }

    /// The line at the end, if any was left out. (One line, its number first: forjavi-play.sh takes it from there.)
    fn line(&self) -> Option<String> {
        let (panicked, given_up) = (self.panicked.load(Ordering::Relaxed), lock(&self.given_up).len());
        let mut line = format!("left out     {} programs (named above): the translator panicked on {panicked}", panicked + given_up);
        if given_up > 0 {
            line += &format!(", {given_up} did not end within {} s", self.seconds());
        }
        (panicked + given_up > 0).then_some(line)
    }
}

/// The threads that go through one file's programs, each with one at a time.
///
/// A program that takes longer than the limit keeps its thread, and the others go on: no more translations are at work than
/// threads were asked for, and a slow one that ends after all is as good as any. On a slow Mac a sound program can take
/// longer than the limit. Only when every thread has such a program, and none of them ends for as long again, are they given
/// up on. With programs still to come that ends the warm-up; at the file's end they are left out and it goes on.
struct Pass<'a> {
    left_out: &'a LeftOut,
    threads: usize,
    jobs: usize,
    /// The next job to take.
    next: AtomicUsize,
    state: Mutex<PassState>,
}

#[derive(Default)]
struct PassState {
    /// Threads that have not come to the end of the jobs.
    at_work: usize,
    /// Those of them whose program takes longer than the limit.
    late: usize,
    /// Since when that is all of them, with none ending.
    all_late: Option<Instant>,
    /// The late ones are given up on.
    over: bool,
}

/// A thread's place in its [`Pass`], given back however the thread ends.
struct Place<'a>(&'a Pass<'a>);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.change(|state| state.at_work -= 1);
    }
}

impl<'a> Pass<'a> {
    fn new(left_out: &'a LeftOut, threads: usize, jobs: usize) -> Self {
        let free = left_out.free(threads);
        if free == 0 && jobs > 0 {
            left_out.no_thread_left();
        }
        let threads = free.min(jobs);
        let state = Mutex::new(PassState { at_work: threads, ..PassState::default() });
        Self { left_out, threads, jobs, next: AtomicUsize::new(0), state }
    }

    /// The threads, each taking the next of `jobs` for `one` until none is left or the warm-up ends.
    fn start<'s, J: Sync>(
        &'s self,
        s: &'s std::thread::Scope<'s, '_>,
        jobs: &'s [J],
        one: &'s (impl Fn(&J) + Sync),
    ) -> Vec<std::thread::ScopedJoinHandle<'s, ()>> {
        let work = move || {
            let _place = Place(self);
            while let Some(job) = jobs.get(self.next.fetch_add(1, Ordering::Relaxed)) {
                if self.left_out.ended.get().is_some() {
                    break;
                }
                one(job);
            }
        };
        (0..self.threads).map(|_| s.spawn(work)).collect()
    }

    fn change(&self, change: impl FnOnce(&mut PassState)) {
        let mut state = lock(&self.state);
        change(&mut state);
        if state.late > 0 && state.late == state.at_work {
            state.all_late.get_or_insert_with(Instant::now);
        } else {
            state.all_late = None;
        }
    }

    /// Whether the late programs are given up on.
    fn over(&self, limit: Duration) -> bool {
        let mut state = lock(&self.state);
        if !state.over && state.all_late.is_some_and(|since| since.elapsed() >= limit) {
            state.over = true;
            if self.next.load(Ordering::Relaxed) < self.jobs {
                self.left_out.no_thread_left();
            }
        }
        state.over
    }

    /// Runs `work`, the translation of the program `hash`, on a thread of its own made by `builder` and waits for it, one of
    /// [`Self::start`]'s threads. None if the program is left out, which the log then says.
    fn program<T: Send + 'static>(
        &self,
        hash: &str,
        builder: std::thread::Builder,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        use std::sync::mpsc::{RecvTimeoutError, sync_channel};
        let left_out = self.left_out;
        let (tell, told) = sync_channel(1);
        let thread = match builder.spawn(move || {
            let _ = tell.send(work());
        }) {
            Ok(thread) => thread,
            Err(error) => {
                tracing::warn!(hash, %error, "warm-up: no thread for the program: the warm-up ends");
                let _ = left_out.ended.set(format!("no thread could be made for a program ({error})"));
                return None;
            }
        };
        let began = Instant::now();
        let mut answer = match left_out.limit {
            Some(limit) => told.recv_timeout(limit),
            None => told.recv().map_err(RecvTimeoutError::from),
        };
        if let (Err(RecvTimeoutError::Timeout), Some(limit)) = (&answer, left_out.limit) {
            tracing::warn!(hash, seconds = left_out.seconds(), "warm-up: the translation takes long; the other threads go on");
            self.change(|state| state.late += 1);
            let look = (limit / 10).clamp(Duration::from_millis(1), Duration::from_secs(1));
            while matches!(answer, Err(RecvTimeoutError::Timeout)) && !self.over(limit) {
                answer = told.recv_timeout(look);
            }
            // (One that ended just as it was given up on.)
            if let Ok(made) = told.try_recv() {
                answer = Ok(made);
            }
            self.change(|state| state.late -= 1);
        }
        match answer {
            Ok(made) => {
                if left_out.limit.is_some_and(|limit| began.elapsed() > limit) {
                    tracing::info!(hash, seconds = began.elapsed().as_secs(), "warm-up: the long translation has ended");
                }
                Some(made)
            }
            Err(RecvTimeoutError::Disconnected) => {
                left_out.panicked.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(hash, "warm-up: the translator panicked; the program is left out");
                None
            }
            Err(RecvTimeoutError::Timeout) => {
                let seconds = began.elapsed().as_secs();
                tracing::warn!(hash, seconds, "warm-up: the translation does not end; the program is left out");
                lock(&left_out.given_up).push(thread);
                None
            }
        }
    }
}

/// The worker threads to use: `--jobs`, else one per core.
fn thread_count(jobs: Option<usize>) -> usize {
    jobs.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()))
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::{LeftOut, Pass, limit, lock};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};
    use std::thread::Builder;
    use std::time::{Duration, Instant};

    const LIMIT: Option<Duration> = Some(Duration::from_millis(300));
    /// Where the test does something meanwhile, on a Mac that may be busy.
    const LONGER: Option<Duration> = Some(Duration::from_secs(3));

    fn until(what: impl Fn() -> bool) {
        let began = Instant::now();
        while !what() {
            assert!(began.elapsed() < Duration::from_secs(60), "waited for a minute");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Goes through `count` programs as the warm-up does; `work` is given a program's number and `state`, which the test
    /// has too. Returns those that ended, about in that order, and the most at work at once.
    fn go<S: Send + Sync + 'static>(
        pass: &Pass<'_>,
        count: usize,
        state: &Arc<S>,
        work: fn(usize, &S),
        meanwhile: impl FnOnce(),
    ) -> (Vec<usize>, usize) {
        let jobs: Vec<usize> = (0..count).collect();
        let (ended, at_work, most) = (Mutex::new(Vec::new()), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let one = |&k: &usize| {
            let (state, at_work, most) = (state.clone(), at_work.clone(), most.clone());
            let made = pass.program(&k.to_string(), Builder::new(), move || {
                most.fetch_max(at_work.fetch_add(1, SeqCst) + 1, SeqCst);
                work(k, &state);
                at_work.fetch_sub(1, SeqCst);
                k
            });
            lock(&ended).extend(made);
        };
        std::thread::scope(|s| {
            let _workers = pass.start(s, &jobs, &one);
            meanwhile();
        });
        (ended.into_inner().unwrap(), most.load(SeqCst))
    }

    /// One slow program has its thread to itself, the others go on beside it, never more than the threads there are, and it
    /// is translated like them.
    #[test]
    fn one_slow_program_holds_up_no_other() {
        let left = LeftOut::new(LONGER);
        let pass = Pass::new(&left, 2, 20);
        let quick = Arc::new(AtomicUsize::new(0));
        // Program 0 ends only when all the others have; the last of them waits for it to be late.
        let late = Arc::new((quick, AtomicBool::new(false)));
        let told = late.clone();
        let (ended, most) = go(
            &pass,
            20,
            &late,
            |k, (quick, late)| match k {
                0 => until(|| quick.load(SeqCst) == 19),
                19 => {
                    until(|| late.load(SeqCst));
                    quick.fetch_add(1, SeqCst);
                }
                _ => drop(quick.fetch_add(1, SeqCst)),
            },
            || {
                until(|| lock(&pass.state).late > 0);
                told.1.store(true, SeqCst);
            },
        );
        assert_eq!((ended.len(), most), (20, 2));
        assert_eq!((left.line(), left.ended.get()), (None, None));
    }

    /// Every thread has a slow one, and one of them ends: the warm-up goes on and leaves nothing out.
    #[test]
    fn one_of_all_slow_programs_that_ends_is_enough() {
        let left = LeftOut::new(LONGER);
        let pass = Pass::new(&left, 2, 10);
        let state = Arc::new((AtomicBool::new(false), AtomicUsize::new(0)));
        let told = state.clone();
        let (ended, most) = go(
            &pass,
            10,
            &state,
            |k, (all_late, done)| {
                match k {
                    0 => until(|| all_late.load(SeqCst)),
                    1 => until(|| done.load(SeqCst) == 9),
                    _ => {}
                }
                done.fetch_add(1, SeqCst);
            },
            || {
                until(|| lock(&pass.state).all_late.is_some());
                told.0.store(true, SeqCst);
            },
        );
        assert_eq!((ended.len(), ended[0], most), (10, 0, 2));
        assert_eq!((left.line(), left.ended.get()), (None, None));
    }

    /// No thread's program ends: the warm-up ends as a failure, and nothing more is begun.
    #[test]
    fn no_thread_left_ends_the_warm_up() {
        let left = LeftOut::new(LIMIT);
        let pass = Pass::new(&left, 2, 10);
        let stop = Arc::new(AtomicBool::new(false));
        let (ended, most) = go(&pass, 10, &stop, |_, stop| until(|| stop.load(SeqCst)), || {});
        assert_eq!((ended, most), (vec![], 2));
        assert!(left.ended.get().unwrap().contains("does not end within 0 s"));
        assert_eq!(left.line().unwrap(), "left out     2 programs (named above): the translator panicked on 0, 2 did not end within 0 s");
        stop.store(true, SeqCst);
        until(|| left.free(2) == 2);
    }

    /// The file's last program does not end: it alone is left out, and the next file has the threads that are free.
    #[test]
    fn the_last_program_without_an_end_is_left_out() {
        let left = LeftOut::new(LIMIT);
        let stop = Arc::new(AtomicBool::new(false));
        let last = |k: usize, stop: &AtomicBool| {
            if k == 9 {
                until(|| stop.load(SeqCst));
            }
        };
        let (ended, _) = go(&Pass::new(&left, 2, 10), 10, &stop, last, || {});
        assert_eq!((ended.len(), left.ended.get()), (9, None));
        assert_eq!(left.line().unwrap(), "left out     1 programs (named above): the translator panicked on 0, 1 did not end within 0 s");
        let (ended, most) = go(&Pass::new(&left, 2, 5), 5, &stop, |_, _| {}, || {});
        assert_eq!((ended.len(), most, left.ended.get()), (5, 1, None));
        // Its thread was the only one: there is none for a file more. (An empty one needs none.)
        assert_eq!((Pass::new(&left, 1, 0).threads, left.ended.get()), (0, None));
        assert_eq!(Pass::new(&left, 1, 5).threads, 0);
        assert!(left.ended.get().is_some());
        stop.store(true, SeqCst);
        until(|| left.free(2) == 2);
    }

    /// A program on which the translator panics is left out and counted, and the next one is translated; also with no limit.
    #[test]
    fn a_panic_leaves_one_program_out() {
        for limit in [LIMIT, None] {
            let left = LeftOut::new(limit);
            let (ended, _) = go(&Pass::new(&left, 1, 3), 3, &Arc::new(()), |k, ()| assert_ne!(k, 1, "as asked"), || {});
            assert_eq!((ended, left.ended.get()), (vec![0, 2], None));
            assert_eq!(left.line().unwrap(), "left out     1 programs (named above): the translator panicked on 1");
        }
    }

    /// Without room for a thread nothing was tried: that ends the warm-up as a failure, and is no program left out.
    #[test]
    fn no_room_for_a_thread_ends_the_warm_up() {
        let left = LeftOut::new(LIMIT);
        let pass = Pass::new(&left, 1, 1);
        assert_eq!(pass.program("a", Builder::new().stack_size(1 << 60), || 7), None);
        assert!(left.ended.get().unwrap().starts_with("no thread could be made"));
        assert_eq!(left.line(), None);
    }

    #[test]
    fn the_limit_is_120_seconds_unless_asked() {
        assert_eq!(limit(None), Some(Duration::from_secs(120)));
        assert_eq!(limit(Some("no")), Some(Duration::from_secs(120)));
        assert_eq!(limit(Some(" 30 ")), Some(Duration::from_secs(30)));
        assert_eq!(limit(Some("0")), None);
    }

    /// Shader dumps are game-derived, so a dump directory in the repo is refused.
    #[test]
    fn emit_dump_inside_repo_is_refused() {
        // SAFETY: no other test in this binary touches the environment.
        unsafe { std::env::set_var("VICTORY_EMIT_DUMP", env!("CARGO_MANIFEST_DIR")) };
        let missing = std::env::temp_dir().join("victory-translate-no-such-dir");
        let err = super::run(vec![missing], false, false, false, Some(1), false).unwrap_err();
        // SAFETY: as above; unset so a later test's `run` is not refused.
        unsafe { std::env::remove_var("VICTORY_EMIT_DUMP") };
        assert!(
            matches!(
                err.downcast_ref(),
                Some(victory_core::PolicyError::InsideRepo { .. })
            ),
            "{err}"
        );
    }
}
