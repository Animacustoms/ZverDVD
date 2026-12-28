//! mac (`VICTORY_METAL_SHARED_PSO=1`, off by default): compute pipelines of one container are made once.
//!
//! Most of the alike ones are not the title's: a mesh program drawn with several pixel programs has a pull
//! variant for each (`VICTORY_METAL_MESH_PULL`), and those that read the same channels run one compute form.
//! In a drive of 25 December 1449 compute pipelines were made of 1212 containers: 224 of the 237 made again
//! were such forms, 13 programs of the title's.
//!
//! The idea (weak values by the container's hash, a lock a key so that two threads do not make one twice, the
//! object buried with its last owner) is Florida Driving Sim's (v0.10.2, `FDS_METAL_SHARED_PSO`, GPL-3.0);
//! what is shared, and the code, are ours. Nothing on disk depends on it.
//!
//! What the bridge knows of a pipeline it knows by its handle. So a program some switch names by its hash
//! (left out, free of barriers, counted or timed apart, with a second pipeline) is never shared:
//! [`plain_program`]. A switch that tells the bridge something new of a handle belongs there too.
//!
//! **`VICTORY_METAL_SHARED_RENDER=1`** (off by default) does the same with render pipelines ([`render`]). Metal's is made of
//! the programs, the targets, the blending, the topology's class and the vertex's inputs; culling, winding, fill, bias, the
//! depth test and the stencil are set beside it. Pipelines of the title's that differ in those alone run one, their own and
//! the one of their mesh pull. What a draw sets beside the pipeline is compared for itself, here (`pass_raster`, the depth
//! state's handle) and in the bridge. A pipeline made again was found in the bridge's archive before: this spares the
//! asking, the object and its setting, not a compile. The idea is BareMetalVI's (04b53df5, GPL-3.0-or-later), whose keys
//! leave the culling and the stencil out; none of its code is here.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use crate::mac_switches::Bounds;
use crate::metal::{ComputePipeline, Handle, Program, RenderPipeline, RenderTargets, VertexInput};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::mac_switches::setting(std::env::var("VICTORY_METAL_SHARED_PSO").ok().as_deref(), false);
        if on {
            tracing::info!("VICTORY_METAL_SHARED_PSO=1: compute pipelines of one container are made once");
        }
        on
    })
}

fn render_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::mac_switches::setting(std::env::var("VICTORY_METAL_SHARED_RENDER").ok().as_deref(), false);
        if on {
            tracing::info!("VICTORY_METAL_SHARED_RENDER=1: render pipelines that differ in nothing Metal makes them of are made once");
        }
        on
    })
}

/// A pipeline (compute or render) its owners run as; buried when the last of them goes, as one's own is.
pub(crate) struct SharedCompute {
    handle: Handle,
    threads: [u64; 3],
}

impl Drop for SharedCompute {
    fn drop(&mut self) {
        crate::metal::memory::bury(self.handle);
    }
}

/// (found made, made) with the switch.
static COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// (compute pipelines found made already, made) so far; zeros without the switch.
pub(crate) fn counts() -> [u64; 2] {
    COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

/// Whether nothing the bridge is told of by its handle hangs on title program `hash`.
pub(crate) fn plain_program(hash: &str) -> bool {
    use crate::mac_switches as s;
    s::ab_second().is_none()
        && !s::skip_dispatch(hash)
        && s::barrier_free_group(hash).is_none()
        && !s::barrier_runs_of(hash)
        && s::bounds_of(hash) != Bounds::Both
        // (The first of the two chains the "ab bounds" line times.)
        && !matches!(hash, "28153514665eb0ad" | "4e65e4280be47b4b")
}

/// Values made once a key while one is held.
struct Made<T> {
    slots: Mutex<HashMap<[u8; 32], Arc<Mutex<Weak<T>>>>>,
    /// The keys at which those nobody holds are let go.
    prune_at: AtomicUsize,
}

impl<T> Made<T> {
    /// The key's value if one is held (`true`), else what `make` gives. Another thread asking for the same key
    /// waits for it; an error is not kept.
    fn get<E>(&self, key: [u8; 32], make: impl FnOnce() -> Result<T, E>) -> Result<(Arc<T>, bool), E> {
        let slot = {
            let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            if slots.len() >= self.prune_at.load(Ordering::Relaxed) {
                // (One another thread has in hand has a second count, taken under this lock.)
                slots.retain(|_, s| Arc::strong_count(s) > 1 || s.lock().unwrap_or_else(|e| e.into_inner()).strong_count() > 0);
                self.prune_at.store((slots.len() * 2).max(1024), Ordering::Relaxed);
            }
            slots.entry(key).or_insert_with(|| Arc::new(Mutex::new(Weak::new()))).clone()
        };
        let mut made = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(there) = made.upgrade() {
            return Ok((there, true));
        }
        let new = Arc::new(make()?);
        *made = Arc::downgrade(&new);
        Ok((new, false))
    }
}

/// The compute pipeline of `container`, made with (`unchecked`: without) the converter's bounds checks by `make`;
/// with the switch and `may`, the one made of the same before if it is held. The second value, if any, owns the
/// handle: whoever runs it keeps it, and does not bury the handle.
pub(crate) fn compute(
    container: &[u8],
    unchecked: bool,
    may: bool,
    make: impl FnOnce() -> Result<ComputePipeline, String>,
) -> Result<(ComputePipeline, Option<Arc<SharedCompute>>), String> {
    if !may || !on() {
        return make().map(|p| (p, None));
    }
    shared(container, unchecked, make)
}

/// [`compute`] as with the switch.
pub(crate) fn shared(
    container: &[u8],
    unchecked: bool,
    make: impl FnOnce() -> Result<ComputePipeline, String>,
) -> Result<(ComputePipeline, Option<Arc<SharedCompute>>), String> {
    static MADE: std::sync::LazyLock<Made<SharedCompute>> =
        std::sync::LazyLock::new(|| Made { slots: Mutex::new(HashMap::new()), prune_at: AtomicUsize::new(1024) });
    let mut key = blake3::Hasher::new();
    key.update(&[u8::from(unchecked)]).update(container);
    let (it, found) = MADE.get(*key.finalize().as_bytes(), || make().map(|p| SharedCompute { handle: p.handle, threads: p.threads }))?;
    COUNTS[usize::from(!found)].fetch_add(1, Ordering::Relaxed);
    Ok((ComputePipeline { handle: it.handle, threads: it.threads }, Some(it)))
}

/// (render pipelines found made, made) with their switch; zeros without it.
static RENDER_COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

pub(crate) fn render_counts() -> [u64; 2] {
    RENDER_COUNTS.each_ref().map(|c| c.load(Ordering::Relaxed))
}

/// All a render pipeline is made of. `apart`: a name whose pipelines are shared among themselves alone.
pub(super) fn render_key(first: Program<'_>, fragment: Option<&[u8]>, targets: &RenderTargets, inputs: &[VertexInput], apart: &str) -> [u8; 32] {
    let mut key = blake3::Hasher::new();
    let mut bytes = |b: Option<&[u8]>| {
        key.update(&b.map_or(u64::MAX, |b| b.len() as u64).to_le_bytes());
        key.update(b.unwrap_or_default());
    };
    let (kind, vertex, geometry) = match first {
        Program::Vertex(v) => (1, v, None),
        Program::Mesh(v) => (2, v, None),
        Program::Geometry { vertex, geometry } => (3, vertex, Some(geometry)),
    };
    bytes(Some(vertex));
    bytes(geometry);
    bytes(fragment);
    bytes(Some(apart.as_bytes()));
    let mut number = |n: u64| {
        key.update(&n.to_le_bytes());
    };
    // (Taken apart whole: a field added is one to think of here.)
    let &RenderTargets { colors, depth, stencil, samples, alpha_to_coverage, blend, topology } = targets;
    [kind, depth, stencil, samples, u64::from(alpha_to_coverage), topology].into_iter().chain(colors).chain(blend).for_each(&mut number);
    number(inputs.len() as u64);
    for &VertexInput { name, format, offset, slot, instanced, step_rate } in inputs {
        key.update(&name);
        for n in [format, offset, slot, instanced, step_rate] {
            key.update(&n.to_le_bytes());
        }
    }
    *key.finalize().as_bytes()
}

/// The render pipeline `make` gives for these; with the switch, the one made of the same before if it is held. The second
/// value as of [`compute`]. What hangs on the handle in the bridge `make` has to tell it of, and `apart` has to name.
pub(crate) fn render<E>(
    first: Program<'_>,
    fragment: Option<&[u8]>,
    targets: &RenderTargets,
    inputs: &[VertexInput],
    apart: &str,
    make: impl FnOnce() -> Result<RenderPipeline, E>,
) -> Result<(RenderPipeline, Option<Arc<SharedCompute>>), E> {
    if !render_on() {
        return make().map(|p| (p, None));
    }
    shared_render(render_key(first, fragment, targets, inputs, apart), make)
}

/// [`render`] as with the switch.
pub(crate) fn shared_render<E>(key: [u8; 32], make: impl FnOnce() -> Result<RenderPipeline, E>) -> Result<(RenderPipeline, Option<Arc<SharedCompute>>), E> {
    static MADE: std::sync::LazyLock<Made<SharedCompute>> =
        std::sync::LazyLock::new(|| Made { slots: Mutex::new(HashMap::new()), prune_at: AtomicUsize::new(1024) });
    let (it, found) = MADE.get(key, || make().map(|p| SharedCompute { handle: p.handle, threads: p.threads }))?;
    RENDER_COUNTS[usize::from(!found)].fetch_add(1, Ordering::Relaxed);
    Ok((RenderPipeline { handle: it.handle, threads: it.threads }, Some(it)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever a render pipeline is made of makes another; the same makes the same.
    #[test]
    fn a_render_pipelines_key_has_all_it_is_made_of() {
        let targets = RenderTargets { colors: [70, 0, 0, 0, 0, 0, 0, 0], samples: 1, topology: 3, ..Default::default() };
        let input = VertexInput { format: 30, ..Default::default() };
        let plain = || render_key(Program::Vertex(b"ab"), Some(b"cd"), &targets, &[input], "");
        assert_eq!(plain(), plain());
        let t = |f: &dyn Fn(&mut RenderTargets)| {
            let mut t = targets;
            f(&mut t);
            render_key(Program::Vertex(b"ab"), Some(b"cd"), &t, &[input], "")
        };
        let i = |f: &dyn Fn(&mut VertexInput)| {
            let mut i = input;
            f(&mut i);
            render_key(Program::Vertex(b"ab"), Some(b"cd"), &targets, &[i], "")
        };
        let mut all = vec![
            plain(),
            render_key(Program::Mesh(b"ab"), Some(b"cd"), &targets, &[input], ""),
            render_key(Program::Geometry { vertex: b"ab", geometry: b"" }, Some(b"cd"), &targets, &[input], ""),
            render_key(Program::Vertex(b"abc"), Some(b"d"), &targets, &[input], ""),
            render_key(Program::Vertex(b"ab"), None, &targets, &[input], ""),
            render_key(Program::Vertex(b"ab"), Some(b""), &targets, &[input], ""),
            render_key(Program::Vertex(b"ab"), Some(b"cd"), &targets, &[], ""),
            render_key(Program::Vertex(b"ab"), Some(b"cd"), &targets, &[input; 2], ""),
            render_key(Program::Vertex(b"ab"), Some(b"cd"), &targets, &[input], "x"),
            t(&|t| t.colors = [0, 70, 0, 0, 0, 0, 0, 0]),
            t(&|t| t.depth = 1),
            t(&|t| t.stencil = 1),
            t(&|t| t.samples = 4),
            t(&|t| t.alpha_to_coverage = true),
            t(&|t| t.blend[1] = 1),
            t(&|t| t.topology = 2),
            i(&|i| i.name[39] = 1),
            i(&|i| i.format = 31),
            i(&|i| i.offset = 1),
            i(&|i| i.slot = 1),
            i(&|i| i.instanced = 1),
            i(&|i| i.step_rate = 1),
        ];
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n, "two of them share a key");
    }

    #[test]
    fn a_value_is_made_once_while_it_is_held() {
        let made = Made::<u32> { slots: Mutex::new(HashMap::new()), prune_at: AtomicUsize::new(4) };
        let ok = |v| move || Ok::<u32, ()>(v);
        let (a, found) = made.get([1; 32], ok(1)).unwrap();
        assert!(!found && *a == 1);
        let (b, found) = made.get([1; 32], || -> Result<u32, ()> { panic!("made twice") }).unwrap();
        assert!(found && Arc::ptr_eq(&a, &b));
        assert!(made.get([2; 32], || Err::<u32, ()>(())).is_err(), "an error goes to the one who asked");
        assert!(!made.get([2; 32], ok(2)).unwrap().1, "and is not kept");
        drop((a, b));
        assert!(!made.get([1; 32], ok(3)).unwrap().1, "gone with its last owner");
        // Keys nobody holds a value of do not pile up; one held stays.
        let (held, _) = made.get([9; 32], ok(9)).unwrap();
        for k in 10..200u8 {
            made.get([k; 32], ok(0)).unwrap();
        }
        assert!(made.slots.lock().unwrap().len() <= 1024);
        made.prune_at.store(4, Ordering::Relaxed);
        made.get([3; 32], ok(3)).unwrap();
        assert_eq!(made.slots.lock().unwrap().len(), 2, "the one held and the one asked for");
        assert!(made.get([9; 32], ok(0)).unwrap().1);
        drop(held);
    }

    #[test]
    fn two_threads_that_ask_at_once_make_one() {
        let made = Made::<u32> { slots: Mutex::new(HashMap::new()), prune_at: AtomicUsize::new(1024) };
        let times = AtomicU64::new(0);
        let gate = std::sync::Barrier::new(8);
        let got: Vec<Arc<u32>> = std::thread::scope(|s| {
            let all: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        gate.wait();
                        made.get([7; 32], || {
                            times.fetch_add(1, Ordering::Relaxed);
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            Ok::<u32, ()>(7)
                        })
                        .unwrap()
                        .0
                    })
                })
                .collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(times.load(Ordering::Relaxed), 1);
        assert!(got.iter().all(|g| Arc::ptr_eq(g, &got[0])));
    }
}
