//! The pipeline pre-build, the warm-up's second half: every pipeline of the
//! title's shader pack made ahead of a run into the host pipeline library
//! the run reads (`<cache>/pipelines`), so that a first run, and a first
//! visit to any place, compiles nothing the pack lists.
//!
//! Each pack record becomes the creation stream the engine would hand the
//! device for that pipeline (`victory_game::pipelines`), which goes through
//! the run's own code (`victory_gpu::pipeline::Prebuild`): a pipeline is
//! only ever used if its host description is the run's, byte for byte.
//! Records whose states cannot be named, or whose shaders are refused, are
//! counted by cause and skipped. The library is saved as it grows: an
//! interrupted pre-build keeps its work, and the next one finds those
//! pipelines there.
//!
//! mac: on Metal (`VICTORY_GPU=metal`) the pipelines go into the bridge's
//! archive in place of the library, and not all of them ([`metal`]).

mod metal;
mod shaders;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::Result;
use victory_game::pipelines::{self, Named, Unnamed};
use victory_game::shaderpack;
use victory_gpu::pipeline::{self, Prebuild};
use victory_shader::HwStage;

use self::shaders::Shaders;
use crate::translate::lock;

/// One pipeline to make: a graphics or compute record of the pack.
#[derive(Clone, Copy, Debug)]
enum Job {
    Graphics(usize),
    Compute(usize),
}

pub fn run(paths: &[PathBuf], threads: usize) -> Result<()> {
    let started = Instant::now();
    pipeline::use_pipeline_cache(victory_core::Config::load()?.cache_subdir("pipelines")?);
    // mac: on Metal the files named for shaders are read first, and the
    // others, tens of gigabytes, only if the pack is in none of those.
    let on_metal = pipeline::ahead::on_metal();
    let mut shaders = if on_metal {
        Shaders::gather(paths, threads, &metal::likely)
    } else {
        Shaders::gather(paths, threads, &|_| true)
    };
    if shaders.pack.is_none() && on_metal {
        shaders = Shaders::gather(paths, threads, &|_| true);
    }
    let Some((pack_path, pack)) = shaders.pack.take() else {
        anyhow::ensure!(!on_metal, "no shader pack among the files: nothing to pre-build");
        println!("pipelines    no shader pack among the files: nothing to pre-build");
        return Ok(());
    };
    let pack = shaderpack::Pack::parse(&pack).map_err(anyhow::Error::msg)?;
    let graphics: Vec<shaderpack::Graphics> = pack.graphics().collect();
    let compute: Vec<shaderpack::Compute> = pack.compute().collect();

    let mut named = Named::find(&pack, &shaders.states);
    // mac: a Metal pipeline is made of its programs, targets, blending and
    // inputs; the raster and depth-stencil states are set beside it. So a
    // record whose own are not named is made with usual ones: the run finds
    // it in the archive all the same, though its key is another. (As Florida
    // Driving Sim 1.5.1's `stream_for_metal`, GPL-3.0.)
    // Its key is another than the run's, so the player's list does not know
    // it: these are counted. And `VICTORY_WIRE_OVERLAY` asks the raster
    // state for conservative raster, which the usual one has off: that form
    // of such a record is left to the run.
    let mut usual: HashSet<usize> = HashSet::new();
    if on_metal && std::env::var_os("VICTORY_PREBUILD_KEYS").is_none() {
        for (i, g) in graphics.iter().enumerate() {
            if !named.depth.contains_key(&g.depth_stencil_hash) || !named.raster.contains_key(&g.rasterizer_hash) {
                usual.insert(i);
            }
        }
        for g in &graphics {
            named.depth.entry(g.depth_stencil_hash).or_insert(metal::USUAL_DEPTH);
            named.raster.entry(g.rasterizer_hash).or_insert(metal::USUAL_RASTER);
        }
    }
    eprintln!(
        "{}: shader pack, {} graphics and {} compute pipelines; states named: {} depth-stencil, {} rasteriser, {} blend",
        pack_path.display(),
        graphics.len(),
        compute.len(),
        named.depth.len(),
        named.raster.len(),
        named.blend.len(),
    );

    let container = |code: &[u8], hash: Option<u64>, stages: &[HwStage]| shaders.container(code, hash, stages);
    // A job's pipeline, or why it has none.
    let prepare = |job: Job| -> Result<Prebuild, String> {
        let g = match job {
            Job::Graphics(i) => &graphics[i],
            Job::Compute(i) => {
                let c = &compute[i];
                let (cs, _) = container(c.stage.program, Some(c.shader_hash), &[HwStage::Cs]).ok_or("shader not found")?;
                return Ok(Prebuild::compute(&cs));
            }
        };
        let [ps, vs, gs, ..] = g.stages;
        if g.stages[3..].iter().any(Option::is_some) {
            return Err("stages other than vertex, mesh and pixel".into());
        }
        let (first, stage) = vs
            .or(gs)
            .and_then(|s| container(s.program, Some(g.shader_hash), &[HwStage::Vs, HwStage::Ms]))
            .ok_or("shader not found")?;
        let pixel = match ps {
            Some(ps) => Some(container(ps.program, None, &[HwStage::Ps]).ok_or("shader not found")?.0),
            None => None,
        };
        let mesh = match stage {
            HwStage::Ms => true,
            HwStage::Vs => false,
            _ => return Err("first stage not a vertex or mesh shader".into()),
        };
        let stream = pipelines::stream(g, &named, &first, mesh, pixel.as_deref()).map_err(|u| {
            match u {
                Unnamed::DepthStencil => "depth-stencil state not named",
                Unnamed::Rasterizer => "rasteriser state not named",
                Unnamed::Blend => "blend state not named",
                Unnamed::Metadata => "metadata not read",
            }
            .to_owned()
        })?;
        // SAFETY: the stream points at `first`, `pixel` and its own input
        // elements, all alive here.
        Ok(unsafe { Prebuild::graphics(stream.bytes()) })
    };

    // A job's shaders as a run names them (diagnostics).
    let shaders_of = |job: Job| {
        let stages: Vec<(&str, &[u8], Option<u64>, HwStage)> = match job {
            Job::Compute(i) => vec![("compute", compute[i].stage.program, Some(compute[i].shader_hash), HwStage::Cs)],
            Job::Graphics(i) => {
                let [ps, vs, gs, ..] = graphics[i].stages;
                let hash = Some(graphics[i].shader_hash);
                let first = vs
                    .map(|s| ("vertex", s.program, hash, HwStage::Vs))
                    .or(gs.map(|s| ("mesh", s.program, hash, HwStage::Ms)));
                first
                    .into_iter()
                    .chain(ps.map(|s| ("pixel", s.program, None, HwStage::Ps)))
                    .collect()
            }
        };
        let names: Vec<String> = (stages.iter())
            .map(|&(stage, code, hash, kind)| match container(code, hash, &[kind]) {
                Some((c, _)) => format!("{stage} {}", &blake3::hash(&c).to_hex()[..16]),
                None => format!("{stage} ?"),
            })
            .collect();
        format!("[{}]", names.join(", "))
    };
    let mut jobs: Vec<Job> = (0..compute.len()).map(Job::Compute).collect();
    jobs.extend((0..graphics.len()).map(Job::Graphics));
    // Diagnostics, `VICTORY_PREBUILD_KEYS=<file>`: make nothing, list each
    // record's key (what a run lists pipelines by) with its shaders and
    // state as a run's `VICTORY_PIPELINE_LOG` has them, or why it is
    // skipped; and the records each source named states for.
    let keys_only = std::env::var_os("VICTORY_PREBUILD_KEYS");
    if keys_only.is_some() {
        let mut by: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for g in &graphics {
            for (kind, h) in [
                ("depth-stencil", g.depth_stencil_hash),
                ("rasteriser", g.rasterizer_hash),
                ("blend", g.blend_hash),
            ] {
                *by.entry((kind, named.source.get(&h).copied().unwrap_or("not named")))
                    .or_default() += 1;
            }
        }
        for ((kind, source), n) in by {
            println!("  {kind:<14} {source:<12} {n:>6} records");
        }
    }
    if on_metal && keys_only.is_none() {
        return metal::run(&pack_path, &jobs, threads, started, prepare, |job| {
            matches!(job, Job::Graphics(i) if usual.contains(&i))
        });
    }
    let skipped: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());
    let skip = |why: String| *lock(&skipped).entry(why).or_default() += 1;
    // First every record's key, which needs no translation: what a
    // pre-build put in the library is skipped, what an earlier run drew
    // with is made first.
    let lines: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let todo: Mutex<Vec<(bool, Job)>> = Mutex::new(Vec::new());
    let listed = AtomicUsize::new(0);
    each(&jobs, threads, |job| match prepare(job) {
        Ok(p) if keys_only.is_some() => {
            lock(&lines).push(format!("{}\t{job:?}\t{}", p.key(), p.describe()))
        }
        Ok(p) if pipeline::prebuilt(&p.key()) => drop(listed.fetch_add(1, Ordering::Relaxed)),
        Ok(p) => lock(&todo).push((!pipeline::wanted_early(&p.key()), job)),
        Err(why) => {
            if keys_only.is_some() {
                lock(&lines).push(format!("-\t{job:?}\t{}\t{why}", shaders_of(job)));
            }
            skip(why);
        }
    });
    let listed = listed.into_inner();
    if let Some(file) = keys_only {
        std::fs::write(file, lock(&lines).join("\n"))?;
    }
    let mut todo = todo.into_inner().unwrap_or_else(|e| e.into_inner());
    todo.sort_by_key(|&(later, _)| later);
    let todo: Vec<Job> = todo.into_iter().map(|(_, job)| job).collect();

    let next = AtomicUsize::new(0);
    let (made0, loaded0) = pipeline::pipeline_counts();
    let counts = || {
        let (made, loaded) = pipeline::pipeline_counts();
        (made - made0, loaded - loaded0)
    };
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads.min(todo.len()))
            .map(|_| {
                s.spawn(|| {
                    while let Some(&job) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if let Err(why) = prepare(job).and_then(|p| p.make()) {
                            skip(why);
                        }
                    }
                })
            })
            .collect();
        let (n, what) = (todo.len(), "pipelines to make");
        crate::translate::report(&pack_path, n, what, &next, started, &workers, || {
            let (made, loaded) = counts();
            format!("; {made} made, {loaded} found in the library")
        });
    });
    pipeline::save_pipeline_cache();
    let (made, loaded) = counts();
    println!(
        "pipelines    {} in the pack, {:.1} s: {made} made, {} already in the library",
        jobs.len(),
        started.elapsed().as_secs_f64(),
        listed + loaded as usize,
    );
    for (why, n) in lock(&skipped).iter() {
        println!("  {n:>7}  skipped: {why}");
    }
    Ok(())
}

/// Runs `f` on every job, on `threads` threads.
fn each(jobs: &[Job], threads: usize, f: impl Fn(Job) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads.min(jobs.len()) {
            s.spawn(|| {
                while let Some(&job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    f(job);
                }
            });
        }
    });
}
