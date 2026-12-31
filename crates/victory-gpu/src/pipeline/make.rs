//! Host pipelines are made by workers, not by the title thread that first
//! records a draw with them. Translating a shader and the host driver's
//! compile take from milliseconds to seconds each (structurisation of the
//! biggest compute programs ~0.4 s, some driver compiles 3.4 s), and Grand
//! Theft Auto VI's first world frame wants over 1,200 new pipelines: made
//! on its recording threads, that frame took more than 30 s and the
//! title's GPU watchdog ended the run (decision 0007, "Pipelines made off
//! the title's threads").
//!
//! A first use queues the pipeline and waits for it within a budget per
//! frame, so the cheap ones (menus, one-off passes such as a colour-grading
//! bake) are there at once as before; past the budget a draw or dispatch
//! whose pipeline is not ready is dropped, as an untranslated one is. The
//! budget is one for all the frame's threads (`super::frame_wait`), and a
//! pipeline is waited for one budget in all: one not made within it is not
//! waited for in later frames ([`wait_within`]).
//! Pipelines a draw waits for go ahead of those started early (at the
//! title's creation, because an earlier run drew them).
//!
//! Passes over the screen have workers and a longer wait of their own (see
//! [`screen`], from Belobug 18e57db): the title fills its lighting tables
//! with such draws once, at the world's first frame.
//!
//! shortcut: the budget (half a second of waiting per title frame) is a
//! guess; a pass the title runs only once and whose pipeline takes longer
//! is lost, unless [`once`] has its program (`VICTORY_ONE_TIME_DRAWS=1`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::Shader;
use super::frame_wait::FrameWait;
use super::host::{GraphicsState, HostPipeline};
use super::once;
use super::screen;
use super::short_first;

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Box<GraphicsState>>,
    queued: AtomicBool,
    /// Whether it went into the queue of pipelines a draw waits for, and
    /// whether a worker took it (it may be in both queues).
    now: AtomicBool,
    taken: AtomicBool,
    made: OnceLock<Option<HostPipeline>>,
    /// The Metal pipeline (`VICTORY_GPU=metal`), made where `made` is.
    metal: OnceLock<Option<super::metal::MetalPipeline>>,
    /// `VICTORY_MERGE_DRAWS`: a mesh pipeline's merged-draw variant.
    merged: OnceLock<Option<super::metal::MetalPipeline>>,
    /// `VICTORY_METAL_MESH_PULL`: a mesh pipeline's pull variant.
    pull: OnceLock<Option<super::metal::PullPipeline>>,
    /// mac (`VICTORY_MODEL_FADE`): its form for draws under a mask, and whether that was asked for ([`ready_fade`]).
    fade: OnceLock<Option<super::metal::FadePipeline>>,
    fade_asked: AtomicBool,
    /// A pass over the screen (see [`screen`]).
    screen: bool,
    /// A draw the title makes once (mac, see [`once`]): a screen pass too.
    once: once::Once,
    /// mac (`VICTORY_RESOLVE_NO_WAIT`, [`super::no_wait`]): no frame waits for it, and it is made behind all others.
    quiet: bool,
    /// Its shader named by `VICTORY_SKIP_PIPELINES`, if one is: it has no
    /// host pipeline and is never queued.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(super) skipped_shader: Option<String>,
    /// What identifies it across runs (shader containers and state), and
    /// whether a draw has used it yet.
    pub(crate) key: String,
    used: AtomicBool,
    /// How long draws have waited for it in vain so far, in microseconds
    /// ([`wait`]: one frame's allowance in all, then it is not waited for
    /// again).
    waited_us: AtomicU64,
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(
        shaders: Vec<Arc<Shader>>,
        graphics: Option<Box<GraphicsState>>,
        skip_hashes: &[String],
    ) -> Pending {
        let once = once::on() && once::drawn_once(&shaders);
        let mut p = Self::with_once(shaders, graphics, skip_hashes, once);
        p.quiet = !p.screen && super::no_wait::names(p.shaders.iter().map(|s| s.hash.as_str()));
        p
    }

    /// [`Pending::new`]; `once`: as a draw the title makes once.
    fn with_once(
        shaders: Vec<Arc<Shader>>,
        graphics: Option<Box<GraphicsState>>,
        skip_hashes: &[String],
        once: bool,
    ) -> Pending {
        let key = key(&shaders, graphics.as_deref());
        #[cfg(feature = "diagnostics")]
        log("created", &key, || {
            let state = graphics.as_ref().map(|g| g.describe()).unwrap_or_default();
            format!("{shaders:?}\t{state}")
        });
        let skipped_shader = super::skipped_shader(&shaders, skip_hashes).map(str::to_owned);
        let made = OnceLock::new();
        // Publish the completed result before the pipeline can be queued.
        if skipped_shader.is_some() {
            let _ = made.set(None);
        }
        let over_screen = screen_pass(&shaders, graphics.as_deref());
        if once {
            tracing::info!(?shaders, over_screen, "a pipeline of a draw the title makes once (VICTORY_ONE_TIME_DRAWS)");
        }
        Pending {
            screen: screen::budget().is_some() && (over_screen || once),
            once: once::Once::new(once),
            quiet: false,
            key,
            shaders,
            graphics,
            queued: AtomicBool::new(false),
            now: AtomicBool::new(false),
            taken: AtomicBool::new(false),
            made,
            metal: OnceLock::new(),
            merged: OnceLock::new(),
            pull: OnceLock::new(),
            fade: OnceLock::new(),
            fade_asked: AtomicBool::new(false),
            skipped_shader,
            used: AtomicBool::new(false),
            waited_us: AtomicU64::new(0),
        }
    }

    /// mac (`super::related`): what names its shaders, in their order, and
    /// what names it; `None` for one without a pixel shader, and for a pass
    /// over the screen: those have two workers of their own, and the title
    /// waits for them, so no guess is to stand before one; and for one
    /// `VICTORY_SKIP_PIPELINES` leaves out.
    pub(super) fn family(&self) -> Option<(u64, u64)> {
        if self.screen || self.skipped_shader.is_some() || !self.shaders.iter().any(|s| s.stage == "pixel") {
            return None;
        }
        let mut family = blake3::Hasher::new();
        for s in &self.shaders {
            family.update(s.stage.as_bytes());
            family.update(s.hash.as_bytes());
        }
        let family = u64::from_le_bytes(*family.finalize().as_bytes().first_chunk()?);
        Some((family, u64::from_str_radix(self.key.get(..16)?, 16).ok()?))
    }

    fn make(&self) {
        self.made.get_or_init(|| {
            let (started, cpu) = (Instant::now(), super::thread_cpu());
            if crate::metal::on() {
                let made = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    super::metal::MetalPipeline::new(&self.shaders, self.graphics.as_deref())
                })) {
                    Ok(m) => m,
                    Err(e) => {
                        let msg = e
                            .downcast_ref::<&str>()
                            .copied()
                            .or_else(|| e.downcast_ref::<String>().map(String::as_str))
                            .unwrap_or("?");
                        tracing::error!(shaders = ?self.shaders, panic = msg, "metal pipeline panicked");
                        None
                    }
                };
                tracing::debug!(
                    shaders = ?self.shaders,
                    ms = started.elapsed().as_millis() as u64,
                    made = made.is_some(),
                    "metal pipeline made"
                );
                let _ = self.metal.set(made);
                if super::merge_draws() && self.metal.get().is_some_and(|m| m.as_ref().is_some_and(|m| m.mesh)) {
                    let merged = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        super::metal::MetalPipeline::new_merged(&self.shaders, self.graphics.as_deref())
                    }))
                    .ok()
                    .flatten();
                    tracing::debug!(shaders = ?self.shaders, made = merged.is_some(), "metal merged-draw pipeline made");
                    let _ = self.merged.set(merged);
                }
                if super::mesh_pull()
                    && let Some(Some(base)) = self.metal.get()
                    && base.mesh
                {
                    let pull = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        super::metal::PullPipeline::new(&self.shaders, self.graphics.as_deref(), base)
                    }))
                    .ok()
                    .flatten();
                    tracing::debug!(shaders = ?self.shaders, made = pull.is_some(), "metal mesh-pull pipeline made");
                    let _ = self.pull.set(pull);
                }
                return None;
            }
            let made = HostPipeline::new(&self.shaders, self.graphics.as_deref());
            #[cfg(feature = "diagnostics")]
            log_built(&self.key);
            let (user, kernel) = super::thread_cpu_since(cpu);
            tracing::debug!(
                shaders = ?self.shaders,
                ms = started.elapsed().as_millis() as u64,
                user_ms = user,
                kernel_ms = kernel,
                "pipeline made"
            );
            made
        });
        let (lock, done) = &DONE;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        done.notify_all();
    }

    /// mac: the pre-build's ([`super::ahead`]): made now, on this thread, with all the forms a run makes with it; whether Metal
    /// has it.
    pub(super) fn make_ahead(&self) -> bool {
        self.make();
        self.metal.get().is_some_and(Option::is_some)
    }

    /// mac (`VICTORY_MODEL_FADE`): whether it draws into no colour target.
    fn depth_alone(&self) -> bool {
        self.graphics.as_ref().is_some_and(|g| g.targets.NumRenderTargets == 0)
    }

    /// mac (`VICTORY_MODEL_FADE`): whether it writes depth as well as colour.
    fn depth_and_colour(&self) -> bool {
        self.graphics.as_ref().is_some_and(|g| g.targets.NumRenderTargets != 0 && g.depth.DepthEnable.as_bool() && g.depth.DepthWriteMask.0 != 0)
    }

    /// mac (`VICTORY_MODEL_FADE`): makes its form for draws under a mask; the pipeline itself is made.
    fn make_fade(&self) {
        let started = Instant::now();
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let base = self.metal.get().and_then(Option::as_ref).ok_or("the pipeline itself was refused")?;
            let pulled = self.pull.get().is_some_and(Option::is_some);
            super::metal::FadePipeline::new(&self.shaders, self.graphics.as_deref(), base, pulled)
        }))
        .unwrap_or_else(|_| Err("it panicked".to_owned()));
        let (made, why) = match made {
            Ok(made) => (Some(made), None),
            Err(why) => (None, Some(why)),
        };
        // (There for the draws before they are told of it.)
        let _ = self.fade.set(made);
        crate::model_fade::made(&self.shaders, why.as_deref(), self.depth_alone(), started.elapsed().as_millis() as u64);
    }

    /// mac (`super::burst_wait`): the hash of its first program (a compute
    /// pipeline has one).
    fn program(&self) -> &str {
        self.shaders.first().map_or("", |s| &s.hash)
    }

    /// mac (`super::short_first`): the bytes of its programs together, as the title gave them.
    pub(super) fn program_bytes(&self) -> usize {
        self.shaders.iter().map(|s| s.size).sum()
    }

    /// mac (`super::short_first`): whether a worker took it (it may be in a queue still).
    pub(super) fn is_taken(&self) -> bool {
        self.taken.load(Ordering::Relaxed)
    }

    /// Tests: as `VICTORY_RESOLVE_NO_WAIT=1` has a program of its.
    #[cfg(test)]
    fn quiet_for_test(self) -> Pending {
        Pending { quiet: true, ..self }
    }

    /// Tests: as if a worker took it.
    #[cfg(test)]
    pub(super) fn take_for_test(&self) {
        self.taken.store(true, Ordering::Relaxed);
    }
}

/// Tests: a pipeline not made yet, of programs of `sizes` bytes.
#[cfg(test)]
pub(super) fn sized_for_test(sizes: &[usize]) -> Arc<Pending> {
    let shaders = sizes.iter().map(|&size| {
        Arc::new(Shader {
            stage: "compute",
            hash: "0123456789abcdef".into(),
            full_hash: [0; 32],
            size,
            container: Mutex::new(Vec::new()),
            translated: OnceLock::new(),
            spilled: OnceLock::new(),
            options: None,
        })
    });
    Arc::new(Pending::new(shaders.collect(), None, &[]))
}

/// Whether a pipeline is a pass over the screen (see [`screen`]): a vertex
/// shader without vertex input or depth. Mesh pipelines have no vertex input
/// either and are not meant.
fn screen_pass(shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>) -> bool {
    shaders.iter().any(|s| s.stage == "vertex") && graphics.is_some_and(GraphicsState::screen_pass)
}

/// What identifies a title pipeline across runs: its shader containers
/// and graphics state.
pub(crate) fn key(shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>) -> String {
    let mut key = blake3::Hasher::new();
    for s in shaders {
        key.update(s.stage.as_bytes());
        key.update(s.hash.as_bytes());
    }
    key.update(graphics.map(|g| g.describe()).unwrap_or_default().as_bytes());
    key.finalize().to_hex()[..32].to_owned()
}

/// Why a pipeline has no host pipeline (diagnostics): its shaders that do
/// not translate, else "refused" or "being made"; `None` if it has one.
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    match p.made.get() {
        Some(Some(_)) => None,
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

/// Logs the library name of the host pipeline this thread just made or
/// loaded for `key` (diagnostics).
#[cfg(feature = "diagnostics")]
pub(crate) fn log_built(key: &str) {
    if let Some((name, loaded)) = super::library::LAST.take() {
        log("built", key, || format!("{name}\t{}", if loaded { "loaded" } else { "made" }));
    }
}

/// `VICTORY_PIPELINE_LOG=<file>` (diagnostics): a line per title pipeline
/// key created (`created`, its shaders, its state as described) and first
/// drawn or dispatched with (`used`), and its host pipeline's library name
/// once made or loaded (`built`, also from the pre-build), to compare what
/// a run creates with what the pre-build makes.
#[cfg(feature = "diagnostics")]
fn log(what: &str, key: &str, rest: impl FnOnce() -> String) {
    use std::collections::HashSet;
    use std::io::Write;
    static LOG: Mutex<Option<(std::fs::File, HashSet<String>)>> = Mutex::new(None);
    static PATH: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();
    let Some(path) = PATH.get_or_init(|| std::env::var_os("VICTORY_PIPELINE_LOG")) else {
        return;
    };
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    if log.is_none() {
        *log = std::fs::File::create(path).ok().map(|f| (f, HashSet::new()));
    }
    let Some((file, seen)) = log.as_mut() else { return };
    if seen.insert(format!("{what} {key}")) {
        let _ = writeln!(file, "{what}\t{key}\t{}", rest());
    }
}

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Waiting allowed per title frame, over all threads: 500 ms, or
/// `VICTORY_PIPELINE_WAIT_MS` (0 to 500). Shorter trades a frame frozen on a
/// cold compile for its draws missing until the pipeline is made.
fn budget() -> Duration {
    static MS: OnceLock<u64> = OnceLock::new();
    Duration::from_millis(*MS.get_or_init(|| {
        let ms = parse_wait_ms(std::env::var("VICTORY_PIPELINE_WAIT_MS").ok().as_deref());
        tracing::info!(ms, "VICTORY_PIPELINE_WAIT_MS: waiting allowed per frame for pipelines still being made");
        ms
    }))
}

fn parse_wait_ms(v: Option<&str>) -> u64 {
    v.and_then(|v| v.trim().parse::<u64>().ok()).map_or(500, |ms| ms.min(500))
}

/// mac (from WinMac #456, ae923b5 by munder6, and its 5a3113f: 100 ms;
/// GPL-3.0): `VICTORY_COMPUTE_WAIT_MS` (100; 0 to 1000), the waiting a
/// frame is allowed for compute pipelines still being made, apart from the
/// allowance of the others ([`budget`]). A dispatch left out because its
/// pipeline is not made yet feeds passes that come later (skinning, the
/// faces' blend shapes): with a cold cache and the short
/// `VICTORY_PIPELINE_WAIT_MS` of the measured set, heads and faces were
/// missing until the pipelines were made. `0`: one allowance for all, as
/// before. A compute pipeline never gets less than the others: where this
/// is no more than their allowance (the 500 ms without the other switch),
/// it waits with them as before.
fn compute_budget(p: &Pending) -> Option<Duration> {
    static MS: OnceLock<u64> = OnceLock::new();
    let ms = *MS.get_or_init(|| {
        let ms = parse_compute_wait_ms(std::env::var("VICTORY_COMPUTE_WAIT_MS").ok().as_deref());
        tracing::info!(ms, "VICTORY_COMPUTE_WAIT_MS: waiting allowed per frame for compute pipelines still being made (0: with the others)");
        ms
    });
    compute_allowance(p.graphics.is_some(), p.screen, crate::metal::on(), budget().as_millis() as u64, ms).map(Duration::from_millis)
}

fn parse_compute_wait_ms(v: Option<&str>) -> u64 {
    v.and_then(|v| v.trim().parse::<u64>().ok()).map_or(100, |ms| ms.min(1000))
}

/// The allowance of its own a pipeline has (ms), if any: a compute pipeline
/// that is no pass over the screen, on Metal, where `compute_ms` is more
/// than the allowance of the others (`general_ms`).
fn compute_allowance(graphics: bool, screen: bool, metal: bool, general_ms: u64, compute_ms: u64) -> Option<u64> {
    (!graphics && !screen && metal && compute_ms > general_ms).then_some(compute_ms)
}

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    // Listed for an early start in later runs from its first use, made or
    // not: one a run never got made is the one it should start early.
    // mac (`VICTORY_RECORDING_CHEAP=used`): the mark is read first, and
    // written the first time alone: every recording thread looks its
    // pipelines up for every draw, and a swap writes the shared word each
    // time. The same mark either way.
    #[cfg(windows)]
    let marked = crate::mac_switches::recording_cheap().used && p.used.load(Ordering::Relaxed);
    #[cfg(not(windows))]
    let marked = false;
    if !marked && !p.used.swap(true, Ordering::Relaxed) {
        super::library::note_used(&p.key);
        // mac (`VICTORY_WARM_RELATED`; one load without it): the pipeline this
        // draw waits for goes to the workers before any guess; the start
        // below then does nothing.
        if p.made.get().is_none() {
            start(p, !p.quiet);
        }
        super::related::used(p);
        #[cfg(feature = "diagnostics")]
        log("used", &p.key, String::new);
    }
    // (mac: one that is `quiet` neither goes ahead of others nor holds the frame.)
    if p.made.get().is_none() {
        start(p, !p.quiet);
        if !p.quiet {
            wait(p, crate::frame::current());
        }
    }
    // mac (`VICTORY_COMPUTE_WAIT_BURST`; one load without it, for a dispatch).
    if p.graphics.is_none() {
        super::burst_wait::asked(p.program());
    }
    p.made.get()?.as_ref()
}

/// The Metal pipeline (`VICTORY_GPU=metal`), queued on first use and waited for
/// within the per-frame budget just like [`ready`].
pub(crate) fn ready_metal(p: &Arc<Pending>) -> Option<&super::metal::MetalPipeline> {
    let _ = ready(p);
    p.metal.get()?.as_ref()
}

/// Tests: a pipeline whose Metal pipeline is `metal`, made already.
#[cfg(test)]
pub(super) fn made_for_test(shaders: Vec<Arc<Shader>>, metal: super::metal::MetalPipeline) -> Arc<Pending> {
    let p = Pending::new(shaders, None, &[]);
    let _ = (p.made.set(None), p.metal.set(Some(metal)));
    Arc::new(p)
}

/// `p`'s merged-draw variant (`VICTORY_MERGE_DRAWS`), once made.
pub(crate) fn ready_merged(p: &Arc<Pending>) -> Option<&super::metal::MetalPipeline> {
    p.merged.get()?.as_ref()
}

/// `p`'s pull variant (`VICTORY_METAL_MESH_PULL`), once made.
pub(crate) fn ready_pull(p: &Arc<Pending>) -> Option<&super::metal::PullPipeline> {
    p.pull.get()?.as_ref()
}

/// mac (`VICTORY_MODEL_FADE`): `p`'s form for the draw about to be recorded under a mask; `None` where that draw is whole
/// (`crate::model_fade`, which counts why). The first call has it made, by a thread of its own: no draw waits for it.
pub(crate) fn ready_fade(p: &Arc<Pending>) -> Option<&super::metal::FadePipeline> {
    use crate::model_fade::{Draw, depth_asked, drew, held};
    let (what, form) = match p.fade.get() {
        Some(Some(_)) if held(p.depth_alone()) => (Draw::Held, None),
        Some(Some(form)) => (Draw::Masked, Some(form)),
        Some(None) => (Draw::Refused, None),
        None => {
            if p.made.get().is_some() && !p.fade_asked.swap(true, Ordering::Relaxed) {
                if p.depth_alone() {
                    depth_asked();
                }
                queue_fade(p.clone());
            }
            (Draw::Unmade, None)
        }
    };
    drew(what, p.depth_and_colour());
    form
}

/// Hands `p` to the thread that makes the forms for draws under a mask, one after another and below the title's threads.
fn queue_fade(p: Arc<Pending>) {
    use std::sync::mpsc::{Sender, channel};
    static TO: OnceLock<Option<Mutex<Sender<Arc<Pending>>>>> = OnceLock::new();
    let to = TO.get_or_init(|| {
        let (to, from) = channel::<Arc<Pending>>();
        let spawned = std::thread::Builder::new().name("victory-model-fade".into()).spawn(move || {
            set_priority(windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL);
            for p in from {
                p.make_fade();
            }
        });
        spawned.inspect_err(|e| tracing::warn!(error = %e, "no thread for the forms of draws under a mask")).ok().map(|_| Mutex::new(to))
    });
    let sent = to.as_ref().is_some_and(|to| to.lock().unwrap_or_else(|e| e.into_inner()).send(p.clone()).is_ok());
    if !sent {
        let _ = p.fade.set(None);
        crate::model_fade::made(&p.shaders, Some("no thread to make it"), p.depth_alone(), 0);
    }
}

/// Starts making `p` now, without waiting for it.
pub(crate) fn begin(p: &Arc<Pending>) {
    if !p.shaders.is_empty() {
        start(p, false);
    }
}

/// Tests: whether `p` was ever put in a queue to be made.
#[cfg(test)]
pub(crate) fn begun(p: &Pending) -> bool {
    p.queued.load(Ordering::Relaxed)
}

/// Whether `p`'s host pipeline is made (`Some(true)`), refused or not
/// translated (`Some(false)`), or not yet (`None`); never waits.
pub(crate) fn state(p: &Pending) -> Option<bool> {
    if crate::metal::on() {
        return p.made.get().map(|_| p.metal.get().is_some_and(Option::is_some));
    }
    p.made.get().map(Option::is_some)
}

/// mac: draws and dispatches left out because their pipeline was not there
/// ([`note_left_out`]), since the last [`take_left_out`]: not made yet, and
/// refused, not translated or skipped. For the Metal frame line: what the
/// short wait for pipelines (`VICTORY_PIPELINE_WAIT_MS`, [`wait_within`])
/// costs in draws is seen nowhere else. Log only.
static LEFT_OUT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Counts a draw or dispatch left out for want of `p`'s pipeline, by
/// [`state`] (nothing for one that is made: the draw went for another
/// reason).
pub(crate) fn note_left_out(p: &Pending) {
    match state(p) {
        None => {
            LEFT_OUT[0].fetch_add(1, Ordering::Relaxed);
            unmade::note(p);
            if p.graphics.is_none() {
                super::burst_wait::left_out(p.program());
            }
        }
        Some(false) => {
            LEFT_OUT[1].fetch_add(1, Ordering::Relaxed);
        }
        Some(true) => {}
    };
}

/// mac (log only): which pipelines the draws and dispatches left out for
/// one not made yet were of (the frame line's `skipped_unmade` gives their
/// number alone). A pipeline is named by its programs' hashes as the
/// `shader translated` lines print them. The first [`unmade::SAID`]
/// of a run (a pipeline new to its window) are said as they come; [`unmade::line`] gives those
/// of the window for a line beside the frame summary.
pub(crate) mod unmade {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::Pending;

    /// Pipelines said at their first draw left out.
    pub(super) const SAID: u32 = 16;
    /// Pipelines a window's line names (those with the most draws left out).
    const NAMED: usize = 8;
    /// Pipelines a window keeps apart; the draws of others are counted together.
    const KEPT: usize = 256;

    /// The window's pipelines by the address of their state, with their
    /// name and draws left out; and the draws of those past [`KEPT`].
    static WINDOW: Mutex<Option<(HashMap<usize, (String, u64)>, u64)>> = Mutex::new(None);
    static FIRST: AtomicU32 = AtomicU32::new(0);

    /// `p`'s programs: `<stage> <hash>` of each, in the title's order.
    pub(super) fn name(p: &Pending) -> String {
        let names: Vec<String> = p.shaders.iter().map(|s| format!("{} {}", s.stage, s.hash)).collect();
        if names.is_empty() { "no program".into() } else { names.join(", ") }
    }

    /// A draw or dispatch was left out for `p`, not made yet.
    pub(super) fn note(p: &Pending) {
        let mut window = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        let (seen, others) = window.get_or_insert_with(Default::default);
        let at = std::ptr::from_ref(p) as usize;
        if let Some(entry) = seen.get_mut(&at) {
            entry.1 += 1;
            return;
        }
        if seen.len() >= KEPT {
            *others += 1;
            return;
        }
        let name = name(p);
        if FIRST.load(Ordering::Relaxed) < SAID {
            let n = FIRST.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::info!(
                n,
                queued = p.queued.load(Ordering::Relaxed),
                taken = p.taken.load(Ordering::Relaxed),
                "metal: a draw or dispatch left out, its pipeline not made yet (said {SAID} times in a run): {name}"
            );
        }
        seen.insert(at, (name, 1));
    }

    /// The window's line and a new window: the pipelines with the most
    /// draws and dispatches left out, `None` if none was.
    pub(crate) fn line() -> Option<String> {
        let (seen, others) = WINDOW.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        text(seen.into_values().collect(), others)
    }

    pub(super) fn text(mut seen: Vec<(String, u64)>, others: u64) -> Option<String> {
        if seen.is_empty() {
            return None;
        }
        let all: u64 = seen.iter().map(|(_, n)| n).sum::<u64>() + others;
        let pipelines = seen.len();
        seen.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let named: Vec<String> = seen.iter().take(NAMED).map(|(name, n)| format!("{n} [{name}]")).collect();
        let rest = if pipelines > NAMED || others > 0 { "; the rest not named" } else { "" };
        Some(format!(
            "draws and dispatches left out since the last line, their pipeline not made yet: {all} of {pipelines} pipelines{}; \
             the most: {}{rest}",
            if others > 0 { format!(" and of others past {KEPT}") } else { String::new() },
            named.join(", ")
        ))
    }
}

/// The draws and dispatches [`note_left_out`] counted since the last call:
/// with a pipeline not made yet, and with one refused.
pub(crate) fn take_left_out() -> [u64; 2] {
    std::array::from_fn(|i| LEFT_OUT[i].swap(0, Ordering::Relaxed))
}

/// Queues `p` for the workers: once, and once more ahead of the early
/// starts if a draw waits for it (`now`) while it is still queued.
fn start(p: &Arc<Pending>, now: bool) {
    if let Some(now) = enqueue(p, now) {
        queue(p.clone(), now);
    }
}

/// Which queue `p` goes into now (true: the one draws wait for), if any.
fn enqueue(p: &Pending, now: bool) -> Option<bool> {
    let first = !p.queued.swap(true, Ordering::Relaxed);
    if first {
        PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        if p.screen {
            screen::queued();
        }
    }
    let ahead = now && !p.now.swap(true, Ordering::Relaxed);
    (first || ahead && !p.taken.load(Ordering::Relaxed)).then_some(ahead)
}

/// At the title's creation of a pipeline: starts it at once if an earlier
/// run drew with it (during loading, so the world's first frames find it).
pub(crate) fn early(p: &Arc<Pending>) {
    super::library::note_created(&p.key);
    if p.made.get().is_none() && !p.shaders.is_empty() && super::library::wanted_early(&p.key) {
        super::library::EARLY.fetch_add(1, Ordering::Relaxed);
        start(p, false);
        super::compile_max::queued(waiting());
    }
    // mac (`VICTORY_WARM_RELATED`; one load without it).
    super::related::created(p);
}

/// Waits for `p` while frame `frame` has budget left.
fn wait(p: &Pending, frame: u64) {
    if p.screen && wait_long(p) {
        return;
    }
    // mac (`VICTORY_COMPUTE_WAIT_MS`): a compute pipeline's own allowance, counted apart.
    if let Some(allowed) = compute_budget(p) {
        static COMPUTE: FrameWait = FrameWait::new();
        // (`VICTORY_COMPUTE_WAIT_REST`; one load without it.)
        wait_compute(p, frame, allowed, &COMPUTE, super::wait_rest::rest());
        return;
    }
    static FRAME: FrameWait = FrameWait::new();
    wait_within(p, frame, budget(), &FRAME);
}

/// [`wait`] for a compute pipeline with an allowance of its own, the frames' waiting for those so far given
/// (`frames`), and `VICTORY_COMPUTE_WAIT_REST` if it is on.
fn wait_compute(p: &Pending, frame: u64, allowed: Duration, frames: &FrameWait, rest: Option<&super::wait_rest::Rest>) {
    if let Some(rest) = rest.filter(|r| r.passes(frame)) {
        // Its turn is over with this: waited for in a later frame, the title would only stand still later.
        let all = allowed.as_micros() as u64;
        if p.waited_us.fetch_max(all, Ordering::Relaxed) < all {
            rest.passed(p.program());
        }
        return;
    }
    // (`VICTORY_COMPUTE_WAIT_BURST`; one load without it.)
    let (allowed, burst) = super::burst_wait::allowance(frame, waiting(), allowed);
    let waited = wait_within(p, frame, allowed, frames);
    if waited.is_zero() {
        if let Some(rest) = rest.filter(|_| p.made.get().is_none()) {
            rest.not_waited(p.program(), frame);
        }
        return;
    }
    if !burst && rest.is_none() {
        return;
    }
    let (held, made) = (frames.held(frame, Instant::now()), p.made.get().is_some());
    if burst {
        super::burst_wait::waited(p.program(), frame, waited, held, made);
    }
    if let Some(rest) = rest {
        rest.waited(&super::wait_rest::Waited { program: p.program(), frame, waited, held, allowed, made });
    }
}

/// [`wait`] with the waiting a frame is `allowed` and the frames' waiting so
/// far given (`frames`); how long this thread waited.
///
/// The frame's allowance is one for all its threads, taken before the wait
/// and not counted after it (`super::frame_wait`): threads that wait side
/// by side end together. And a pipeline is waited for one allowance in all,
/// over every frame and thread: one that is still not made after that (a
/// compile that takes seconds, or never ends) is not waited for again, and
/// its draws are left out until a worker has made it, where each frame
/// waited its whole allowance for it anew before.
fn wait_within(p: &Pending, frame: u64, allowed: Duration, frames: &FrameWait) -> Duration {
    let own = allowed.saturating_sub(Duration::from_micros(p.waited_us.load(Ordering::Relaxed)));
    if own.is_zero() {
        return Duration::ZERO;
    }
    let started = Instant::now();
    let Some(left) = frames.enter(frame, started, allowed) else {
        return Duration::ZERO;
    };
    let left = left.min(own);
    {
        let (lock, done) = &DONE;
        let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
        while p.made.get().is_none() {
            let rest = left.saturating_sub(started.elapsed());
            if rest.is_zero() {
                break;
            }
            held = done
                .wait_timeout(held, rest)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    let ended = Instant::now();
    let waited = ended.saturating_duration_since(started);
    if p.made.get().is_none() {
        p.waited_us.fetch_add(waited.as_micros() as u64, Ordering::Relaxed);
        if own <= waited {
            tracing::debug!(shaders = ?p.shaders, ms = allowed.as_millis() as u64, "a pipeline was not made within the waiting allowed; not waited for again");
        }
    }
    // The frame line's `pipeline_wait`: how long the frame was held up, counted
    // once for the threads that waited together.
    if let Some(held_up) = frames.leave(frame, ended)
        && crate::metal::on()
    {
        crate::metal::waits::add(crate::metal::waits::Wait::Pipeline, held_up);
    }
    waited
}

/// A screen pass's own wait (see [`screen`]): for `p`, to the end of the
/// time screen passes have before the next present. False if none is left,
/// and `p` waits as the others do.
fn wait_long(p: &Pending) -> bool {
    let Some(left) = screen::left(crate::queue::presented(), p.once.waits_long()) else {
        return false;
    };
    let started = Instant::now();
    let (lock, done) = &DONE;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    while p.made.get().is_none() {
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        held = done
            .wait_timeout(held, rest)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
    drop(held);
    let made = p.made.get().is_some();
    if !made {
        p.once.ran_out();
        screen::ran_out();
    }
    let ms = started.elapsed().as_millis() as u64;
    if ms >= 100 {
        tracing::info!(shaders = ?p.shaders, ms, made, "waited for a screen-pass pipeline");
    }
    true
}

/// Pipelines for the workers: those draws wait for, then those started
/// early ([`short_first::Lines`]). The second pair is the screen passes'
/// (see [`screen`]).
type Queues = (Mutex<short_first::Lines>, Condvar);
static QUEUES: [Queues; 2] = [
    (Mutex::new(short_first::Lines::new()), Condvar::new()),
    (Mutex::new(short_first::Lines::new()), Condvar::new()),
];

/// Hands `p` to the workers (half the logical processors, 2 to 8, and
/// [`screen::WORKERS`] for screen passes), started on first use.
fn queue(p: Arc<Pending>, now: bool) {
    static WORKERS: [OnceLock<usize>; 2] = [const { OnceLock::new() }; 2];
    let kind = usize::from(p.screen);
    let workers = *WORKERS[kind].get_or_init(|| {
        let n = if p.screen {
            tracing::info!(
                workers = screen::WORKERS,
                wait_s = screen::budget().map_or(0, |b| b.as_secs()),
                "screen-pass pipelines have workers and a wait of their own"
            );
            screen::WORKERS
        } else {
            let max_workers = if crate::metal::on() { 12 } else { 8 };
            std::thread::available_parallelism().map_or(2, |n| (n.get() * 2 / 3).clamp(2, max_workers))
        };
        let name = if p.screen { "victory-pipelines-screen" } else { "victory-pipelines" };
        (0..n)
            .filter(|i| {
                let spawned = std::thread::Builder::new()
                    .name(format!("{name}-{i}"))
                    .spawn(move || work(kind));
                if let Err(e) = &spawned {
                    tracing::warn!(error = %e, "no pipeline worker");
                }
                spawned.is_ok()
            })
            .count()
    });
    if workers == 0 {
        // No worker: made here instead.
        if !p.taken.swap(true, Ordering::Relaxed) {
            p.make();
            WAITING.fetch_sub(1, Ordering::Relaxed);
            if p.screen {
                screen::made();
            }
        }
        return;
    }
    // mac (`VICTORY_SHORT_FIRST`; one load without it): screen passes, with workers of their own, keep their order.
    let mode = if kind == 0 { short_first::mode() } else { short_first::Mode::Off };
    let (lock, work) = &QUEUES[kind];
    {
        let mut lines = lock.lock().unwrap_or_else(|e| e.into_inner());
        // (One an earlier run used is started early as ever, before it is asked for.)
        if p.quiet && p.used.load(Ordering::Relaxed) { lines.push_quiet(p) } else { lines.push(p, now, mode) }
    }
    work.notify_one();
}

/// `VICTORY_PIPELINE_WAITED_FAST=1`: a background worker (below normal, so
/// early starts leave the title's threads alone) makes a pipeline a draw waits
/// for at `THREAD_PRIORITY_HIGHEST` and drops back after it. A Wine thread's
/// Mach priority decides its core kind on Apple silicon. Off by default.
fn waited_fast() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICTORY_PIPELINE_WAITED_FAST").is_ok_and(|v| v == "1");
        if on {
            tracing::info!("VICTORY_PIPELINE_WAITED_FAST: pipelines a draw waits for are made at THREAD_PRIORITY_HIGHEST");
        }
        on
    })
}

/// Sets the calling thread's Windows priority.
fn set_priority(priority: windows::Win32::System::Threading::THREAD_PRIORITY) {
    // SAFETY: a plain call on our own thread.
    unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetThreadPriority(GetCurrentThread(), priority);
    }
}

/// A worker: makes queued pipelines (the screen passes if `kind` is 1, else
/// the others), those draws wait for first, and saves the cache when idle
/// (first uses of pipelines made before).
fn work(kind: usize) {
    // Keep non-screen background workers below the title's threads, but leave
    // screen-pass workers (kind == 1) at normal priority on Metal to prevent
    // priority inversion while the render thread waits for a pipeline.
    if kind == 0 || !crate::metal::on() {
        // SAFETY: a plain call on our own thread.
        unsafe {
            use windows::Win32::System::Threading::*;
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
    let (lock, work) = &QUEUES[kind];
    loop {
        let next = {
            let mut queues = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(next) = queues.take() {
                    break next;
                }
                let (held, waited) = work
                    .wait_timeout(queues, Duration::from_secs(20))
                    .unwrap_or_else(|e| e.into_inner());
                queues = held;
                if waited.timed_out() {
                    drop(queues);
                    super::library::save(false);
                    queues = lock.lock().unwrap_or_else(|e| e.into_inner());
                }
            }
        };
        let quiet = next.quiet;
        if next.p.taken.swap(true, Ordering::Relaxed) {
            if quiet && lock.lock().unwrap_or_else(|e| e.into_inner()).quiet_done() {
                work.notify_one();
            }
            continue; // its other queue entry
        }
        next.begins();
        let p = next.p;
        // A pipeline a draw waits for is made at THREAD_PRIORITY_HIGHEST (`waited_fast`), so the
        // below-normal worker does not keep the title's frame waiting from an efficiency core.
        let raised = kind == 0 && p.now.load(Ordering::Relaxed) && waited_fast();
        if raised {
            set_priority(windows::Win32::System::Threading::THREAD_PRIORITY_HIGHEST);
        }
        p.make();
        if raised {
            set_priority(windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL);
        }
        // (Another is woken for the next quiet one: this worker may find one to make that goes before it.)
        if quiet && lock.lock().unwrap_or_else(|e| e.into_inner()).quiet_done() {
            work.notify_one();
        }
        if p.screen {
            screen::made();
        }
        if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
            drained();
        } else {
            super::library::save(false);
        }
    }
}

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: logged after a batch of 10 or more, and
/// the cache saved (at most every 20 s).
fn drained() {
    use super::library::{EARLY, LOADED, MADE};
    super::compile_max::drained();
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        tracing::info!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            started_early = EARLY.load(Ordering::Relaxed),
            screen_passes = screen::total(),
            "host pipelines all made"
        );
    }
    super::metal::say_seconds();
    // mac (`VICTORY_COMPUTE_WAIT_BURST`; one load without it).
    super::burst_wait::say(true);
    // mac (`VICTORY_SHORT_FIRST`; one load without it).
    short_first::say(true);
    super::library::save(false);
    // mac (`VICTORY_WARM_RELATED=1`; one load without it).
    super::related::feed();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An early start is queued once; a draw waiting for it puts it ahead,
    /// once, unless a worker has taken it.
    #[test]
    fn draws_go_ahead_of_early_starts() {
        let p = Pending::new(
            Vec::new(),
            None,
            &[],
        );
        assert_eq!(enqueue(&p, false), Some(false));
        assert_eq!(enqueue(&p, false), None);
        assert_eq!(enqueue(&p, true), Some(true));
        assert_eq!(enqueue(&p, true), None);
        let q = Pending::new(
            Vec::new(),
            None,
            &[],
        );
        assert_eq!(enqueue(&q, false), Some(false));
        q.taken.store(true, Ordering::Relaxed);
        assert_eq!(enqueue(&q, true), None);
        let r = Pending::new(
            Vec::new(),
            None,
            &[],
        );
        assert_eq!(enqueue(&r, true), Some(true));
        assert_eq!(enqueue(&r, false), None);
        // Counted as waiting by `enqueue`, never handed to a worker.
        WAITING.fetch_sub(3, Ordering::Relaxed);
    }

    /// A first use queues the pipeline and, within the budget, gets the
    /// worker's answer (here: no host pipeline for no shaders).
    #[test]
    fn first_use_is_made_by_a_worker() {
        let p = Arc::new(Pending::new(
            Vec::new(),
            None,
            &[],
        ));
        assert!(ready(&p).is_none());
        assert!(p.queued.load(Ordering::Relaxed));
        let started = Instant::now();
        while p.made.get().is_none() && started.elapsed() < Duration::from_secs(10) {
            std::thread::yield_now();
        }
        assert!(matches!(p.made.get(), Some(None)));
    }

    /// mac (`VICTORY_RESOLVE_NO_WAIT`): a quiet pipeline is queued once, not among those draws wait for, and is not
    /// waited for, however often it is asked for; it is made all the same. Started early before, it stays where it is.
    #[test]
    fn a_quiet_pipeline_is_made_and_not_waited_for() {
        let p = Arc::new(Pending::new(Vec::new(), None, &[]).quiet_for_test());
        let started = Instant::now();
        while p.made.get().is_none() && started.elapsed() < Duration::from_secs(10) {
            assert!(ready(&p).is_none());
            std::thread::yield_now();
        }
        assert!(matches!(p.made.get(), Some(None)), "made by a worker");
        assert!(!p.now.load(Ordering::Relaxed), "never put ahead");
        assert_eq!(p.waited_us.load(Ordering::Relaxed), 0, "never waited for");

        let early = Arc::new(Pending::new(Vec::new(), None, &[]).quiet_for_test());
        assert_eq!(enqueue(&early, false), Some(false), "started early");
        // (Counted as waiting by `enqueue`, never handed to a worker: so it is never made, and would be waited for.)
        assert!(ready(&early).is_none() && ready(&early).is_none());
        assert!(!early.now.load(Ordering::Relaxed));
        assert_eq!(early.waited_us.load(Ordering::Relaxed), 0);
        WAITING.fetch_sub(1, Ordering::Relaxed);
    }

    /// A pipeline no worker makes (never queued here) is waited for one
    /// allowance in all, and then never again: not in a later frame, whose
    /// allowance stays whole for the others. A frame whose allowance is
    /// used up waits for no pipeline.
    #[test]
    fn a_pipeline_not_made_in_time_is_not_waited_for_again() {
        let never = || Pending::new(Vec::new(), None, &[]);
        let (stuck, other) = (never(), never());
        let frames = FrameWait::new();
        let allowed = Duration::from_millis(30);
        let waited = wait_within(&stuck, 5, allowed, &frames);
        assert!(waited >= allowed, "the whole allowance: {waited:?}");
        assert!(stuck.made.get().is_none());
        // Frame 5 has none left, for any pipeline.
        assert_eq!(wait_within(&other, 5, allowed, &frames), Duration::ZERO);
        assert_eq!(other.waited_us.load(Ordering::Relaxed), 0);
        // Frame 6 has its own, but not for the one that had its turn.
        assert_eq!(wait_within(&stuck, 6, allowed, &frames), Duration::ZERO);
        assert_eq!(frames.enter(6, Instant::now(), allowed), Some(allowed), "frame 6's allowance is untouched");
        assert!(frames.leave(6, Instant::now()).is_some());
        // No waiting allowed at all (`VICTORY_PIPELINE_WAIT_MS=0`): none.
        assert_eq!(wait_within(&other, 7, Duration::ZERO, &frames), Duration::ZERO);
    }

    /// mac (`VICTORY_COMPUTE_WAIT_REST`): once a wait ran out the next frames wait for no compute pipeline, and one
    /// asked for in them is not waited for after them either. Without the switch and with `count` each is waited for.
    #[test]
    fn after_a_wait_that_ran_out_the_next_frames_wait_for_none() {
        use super::super::wait_rest;
        let allowed = Duration::from_millis(30);
        // How long each of three pipelines no worker makes holds its frame: the first in 5, the others in 6 and 20.
        let held = |rest: Option<&wait_rest::Rest>| {
            let frames = FrameWait::new();
            let [first, second, third] = std::array::from_fn(|_| Pending::new(Vec::new(), None, &[]));
            let of = |p: &Pending, frame| {
                wait_compute(p, frame, allowed, &frames, rest);
                frames.held(frame, Instant::now()) >= allowed
            };
            [of(&first, 5), of(&second, 6), of(&second, 20), of(&third, 21)]
        };
        assert_eq!(held(None), [true, true, false, true], "each had its turn, once");
        assert_eq!(held(Some(&wait_rest::of("count"))), [true, true, false, true]);
        assert_eq!(held(Some(&wait_rest::of("1"))), [true, false, false, true], "the second had it while they rested");
    }

    /// A draw left out is counted by what its pipeline is: not made yet,
    /// or refused (here: made from no shaders); one that is made, not at all.
    #[test]
    fn draws_left_out_are_counted_by_the_pipelines_state() {
        // (Other tests count none: only these.)
        let _ = take_left_out();
        let p = Pending::new(Vec::new(), None, &[]);
        note_left_out(&p);
        note_left_out(&p);
        assert_eq!(take_left_out(), [2, 0], "not made yet");
        p.make();
        assert_eq!(state(&p), Some(false));
        note_left_out(&p);
        assert_eq!(take_left_out(), [0, 1], "refused");
        assert_eq!(take_left_out(), [0, 0], "taken");
    }

    #[test]
    fn the_unmade_line_names_the_pipelines_with_the_most_left_out() {
        assert_eq!(unmade::text(Vec::new(), 0), None);
        let seen = vec![("pixel aa".to_string(), 2), ("compute cc".to_string(), 7), ("pixel bb".to_string(), 2)];
        assert_eq!(
            unmade::text(seen, 0).as_deref(),
            Some(
                "draws and dispatches left out since the last line, their pipeline not made yet: 11 of 3 pipelines; \
                 the most: 7 [compute cc], 2 [pixel aa], 2 [pixel bb]"
            )
        );
        let many: Vec<(String, u64)> = (0..9).map(|i| (format!("pixel {i}"), 1)).collect();
        let line = unmade::text(many, 3).unwrap();
        assert!(line.contains(": 12 of 9 pipelines and of others past 256; the most: 1 [pixel 0], "), "{line}");
        assert!(line.ends_with("1 [pixel 7]; the rest not named"), "{line}");
    }

    /// A pipeline made while a draw waits for it ends the wait, and what
    /// the frame did not use is left for the next wait in it.
    #[test]
    fn a_wait_ends_when_the_pipeline_is_made() {
        let p = Arc::new(Pending::new(Vec::new(), None, &[]));
        let frames = FrameWait::new();
        let allowed = Duration::from_secs(20);
        let maker = {
            let p = p.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                p.make();
            })
        };
        let waited = wait_within(&p, 9, allowed, &frames);
        maker.join().unwrap();
        assert!(p.made.get().is_some());
        assert!(waited < Duration::from_secs(10), "not the whole allowance: {waited:?}");
        assert_eq!(p.waited_us.load(Ordering::Relaxed), 0, "a wait that was met is not held against it");
        let left = frames.enter(9, Instant::now(), allowed).expect("some left");
        assert!(left > Duration::from_secs(10) && left <= allowed, "{left:?}");
        assert!(frames.leave(9, Instant::now()).is_some());
    }

    /// A vertex shader with no vertex input and no depth is a pass over the
    /// screen; a mesh pipeline with the same state is not, nor is a
    /// pipeline without graphics state.
    #[test]
    fn screen_passes_are_told_apart() {
        use windows::Win32::Graphics::Direct3D12::D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
        let shader = |stage| {
            Arc::new(Shader {
                stage,
                hash: "0123456789abcdef".into(),
                full_hash: [0; 32],
                size: 0,
                container: Mutex::new(Vec::new()),
                translated: OnceLock::new(),
                spilled: OnceLock::new(),
                options: None,
            })
        };
        let mut state = GraphicsState::default();
        assert!(!state.screen_pass());
        state.topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE;
        assert!(state.screen_pass());
        assert!(screen_pass(&[shader("vertex"), shader("pixel")], Some(&state)));
        assert!(!screen_pass(&[shader("mesh"), shader("pixel")], Some(&state)));
        assert!(!screen_pass(&[shader("vertex"), shader("pixel")], None));
        assert!(!screen_pass(&[shader("compute")], None));
    }

    /// mac (`VICTORY_ONE_TIME_DRAWS`): a draw the title makes once, with
    /// depth and so no pass over the screen, whose pipeline is made after
    /// all of the frame's short wait: left out as the others are, and as a
    /// one-time draw waited for, also where a screen pass's wait has run out.
    #[test]
    fn a_one_time_draw_is_there_when_its_pipeline_takes_longer() {
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_D32_FLOAT;
        let shader = |stage, hash: &str| {
            Arc::new(Shader {
                stage,
                hash: hash.into(),
                full_hash: [0; 32],
                size: 0,
                container: Mutex::new(Vec::new()),
                translated: OnceLock::new(),
                spilled: OnceLock::new(),
                options: None,
            })
        };
        let shaders = [shader("vertex", "0123456789abcdef"), shader("pixel", "c0a7fe77b1862e10")];
        assert!(once::drawn_once(&shaders) && !once::drawn_once(&shaders[..1]));
        let late = budget() + Duration::from_millis(400);
        // The pipeline is made `late` after the draw asks for it; what the draw finds.
        let draw = |p: Pending, frame: u64| {
            std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(late);
                    let _ = p.made.set(None);
                    let _held = DONE.0.lock().unwrap_or_else(|e| e.into_inner());
                    DONE.1.notify_all();
                });
                wait(&p, frame);
                p.made.get().is_some()
            })
        };
        let pending = |once| {
            let mut state = GraphicsState::default();
            state.depth_format = DXGI_FORMAT_D32_FLOAT;
            Pending::with_once(shaders.to_vec(), Some(Box::new(state)), &[], once)
        };
        assert!(!pending(false).screen && pending(true).screen);
        assert!(!draw(pending(false), 9_000_001), "past the short wait, left out");
        assert!(draw(pending(true), 9_000_002));
        // A screen pass's wait has run out.
        screen::queued();
        screen::ran_out();
        let found = draw(pending(true), 9_000_003);
        screen::made();
        assert!(found);
    }

    /// In every build, not only with diagnostics.
    #[test]
    fn skipped_pipeline_stays_off_the_queue() {
        let hashes = crate::pipeline::parse_skip_hashes(" 0123456789ABCDEF ");
        let shader = Arc::new(Shader {
            stage: "compute",
            hash: "0123456789abcdef".into(),
            #[cfg(windows)]
            full_hash: [0; 32],
            size: 0,
            container: Mutex::new(Vec::new()),
            translated: OnceLock::new(),
            spilled: OnceLock::new(),
            options: None,
        });
        let cold = Arc::new(Pending::new(vec![shader.clone()], None, &hashes));
        let warm = Arc::new(Pending::new(vec![shader.clone()], None, &hashes));
        assert!(ready(&cold).is_none());
        crate::pipeline::library::note_used(&warm.key);
        early(&warm);
        assert_eq!(
            (
                cold.queued.load(Ordering::Relaxed),
                warm.queued.load(Ordering::Relaxed)
            ),
            (false, false)
        );
        assert!(matches!(cold.made.get(), Some(None)));
        assert!(matches!(warm.made.get(), Some(None)));
        assert!(shader.translated.get().is_none());
    }
}

#[cfg(test)]
mod wait_ms_tests {
    #[test]
    fn a_compute_pipeline_has_an_allowance_of_its_own_only_where_it_is_more() {
        use super::{compute_allowance, parse_compute_wait_ms};
        assert_eq!(parse_compute_wait_ms(None), 100);
        assert_eq!(parse_compute_wait_ms(Some(" 250 ")), 250);
        assert_eq!(parse_compute_wait_ms(Some("0")), 0);
        assert_eq!(parse_compute_wait_ms(Some("9000")), 1000);
        assert_eq!(parse_compute_wait_ms(Some("x")), 100);
        // The measured set's 5 ms for the others: a compute pipeline waits up to 100.
        assert_eq!(compute_allowance(false, false, true, 5, 100), Some(100));
        // Without the other switch (500 ms for all) and with 0: with the others, as before.
        assert_eq!(compute_allowance(false, false, true, 500, 100), None);
        assert_eq!(compute_allowance(false, false, true, 5, 0), None);
        // A draw's pipeline, a pass over the screen, and the D3D12 host: as before.
        assert_eq!(compute_allowance(true, false, true, 5, 100), None);
        assert_eq!(compute_allowance(false, true, true, 5, 100), None);
        assert_eq!(compute_allowance(false, false, false, 5, 100), None);
    }

    #[test]
    fn parse_wait_ms() {
        assert_eq!(super::parse_wait_ms(None), 500);
        assert_eq!(super::parse_wait_ms(Some("50")), 50);
        assert_eq!(super::parse_wait_ms(Some("0")), 0);
        assert_eq!(super::parse_wait_ms(Some("9000")), 500);
        assert_eq!(super::parse_wait_ms(Some("x")), 500);
    }
}
