//! Translated shaders kept on disk (decision 0003): under the configured
//! cache folder, keyed by the container's content and by what the
//! translation depends on ([`build`]), so a changed translator never serves
//! an old translation, while rebuilding the rest of VIctory keeps them.
//! Each translator's entries are in a folder of their own, named by the
//! start of that key: older translators' folders can be deleted whole.
//! Entries go through `victory-pipeline`'s content-addressed cache, which
//! writes them atomically; an entry that does not read back is translated
//! again. A container that does not translate is kept too, with the reason,
//! so it is not tried again on every run.
//!
//! `victory translate --cache` fills the same cache ahead of a run, through
//! [`host_shader`].
//!
//! The entry is our own encoding of [`HostShader`]; this file's text is part
//! of the key, so changing the encoding invalidates every entry.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use victory_pipeline::{Cache, Converter};
use victory_shader::emit::{HostShader, StaticSampler, UserData};
use victory_shader::{HwStage, RootType};

static CACHE: OnceLock<Cache> = OnceLock::new();
/// [`CACHE`]'s folder, for what is kept beside the translations.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Keeps translated shaders in a folder of `dir` from now on: the folder
/// of this translator, `None` if it cannot be opened.
pub fn use_shader_cache(dir: PathBuf) -> Option<PathBuf> {
    let dir = dir.join(&blake3::Hash::from(*build()).to_hex()[..16]);
    match Cache::open(&dir) {
        Ok(cache) => {
            tracing::info!(dir = %dir.display(), "shader cache");
            let _ = CACHE.set(cache);
            let _ = FOLDER.set(dir.clone());
            Some(dir)
        }
        Err(e) => {
            tracing::warn!(error = %e, "no shader cache");
            None
        }
    }
}

/// Shaders found in the cache and translated since the start.
pub fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// What a translation depends on besides its container: the translator
/// (`victory_shader::SOURCE_HASH`: its sources, manifest, the lock file and
/// the compiler), the entry's encoding (this file's text) and the
/// translation settings (the loop limit, which a diagnostics build can
/// change at run time, and whether the host's waves are 32 lanes at most,
/// [`host_wave32`]).
fn build() -> &'static [u8; 32] {
    static BUILD: OnceLock<[u8; 32]> = OnceLock::new();
    BUILD.get_or_init(|| {
        let limit = victory_shader::emit::loop_limit();
        if limit != victory_shader::emit::DEFAULT_LOOP_LIMIT {
            tracing::warn!(
                limit,
                "VICTORY_SHADER_LOOP_LIMIT: translated loops stop sooner"
            );
        }
        key(victory_shader::SOURCE_HASH, ENCODING, limit, host_wave32())
    })
}

/// Whether translations are for a host of 32-lane waves: the host GPU's
/// (made here if it is not yet: the cache belongs to the GPU it was filled
/// on, as the pipeline library does); none without one.
fn host_wave32() -> bool {
    crate::metal::on() || crate::host::host().is_some_and(crate::host::Host::wave32)
}

/// This file, whose `encode` and `decode` define the entries.
const ENCODING: &[u8] = include_bytes!("shader_cache.rs");

fn key(translator: &str, encoding: &[u8], limit: u32, wave32: bool) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(translator.as_bytes());
    h.update(blake3::hash(encoding).as_bytes());
    h.update(&limit.to_le_bytes());
    h.update(&[u8::from(wave32)]);
    *h.finalize().as_bytes()
}

/// Whether translations put 64-bit image atomics under locks: under Wine,
/// whose D3DMetal claims the atomics and leaves the texels untouched.
/// `VICTORY_ATOMIC_LOCKS=0` or `1` overrides.
fn atomic_locks() -> bool {
    static LOCKS: OnceLock<bool> = OnceLock::new();
    *LOCKS.get_or_init(|| match std::env::var("VICTORY_ATOMIC_LOCKS").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => under_wine(),
    })
}

/// Whether the lanes of a wave first try their 64-bit atomics' locks in
/// rounds before the lanes still not done take turns (`emit`, "Atomic
/// locks"; #240): wherever [`atomic_locks`] are on. In the game the rounds
/// took a world frame from 7.9 to 2.5 s on an M2 Max, from 5.29 to 0.71 s
/// on an M4 Pro and from 2.9 to 0.88 s on an M4, and left no GPU resets.
/// `VICTORY_ATOMIC_LOCK_ROUNDS=0` goes back to the turns alone.
fn atomic_lock_rounds() -> bool {
    static ROUNDS: OnceLock<bool> = OnceLock::new();
    *ROUNDS.get_or_init(|| {
        let var = std::env::var("VICTORY_ATOMIC_LOCK_ROUNDS").ok();
        rounds_on(atomic_locks(), var.as_deref())
    })
}

/// Whether a glc-clear 64-bit `umax` first reduces each texel's lanes of
/// a wave to their maximum key, one representative locking (`emit`,
/// "Atomic locks"; #240): opt-in while it is measured,
/// `VICTORY_ATOMIC_UMAX=1`. Only with [`atomic_lock_rounds`].
fn atomic_umax() -> bool {
    static UMAX: OnceLock<bool> = OnceLock::new();
    *UMAX.get_or_init(|| {
        atomic_lock_rounds() && std::env::var("VICTORY_ATOMIC_UMAX").as_deref() == Ok("1")
    })
}

/// The rounds, given whether the locks are on and
/// `VICTORY_ATOMIC_LOCK_ROUNDS`: on with the locks unless it is `0`.
fn rounds_on(locks: bool, var: Option<&str>) -> bool {
    locks && var != Some("0")
}

/// Whether compute shaders' biased samples run as scaled gradient samples:
/// under Wine, whose D3DMetal ignores the bias there (#30).
/// `VICTORY_BIAS_AS_GRADIENTS=0` or `1` overrides.
fn bias_as_gradients() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var("VICTORY_BIAS_AS_GRADIENTS").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => under_wine(),
    })
}

/// Whether translations take wave64 programs to run in 32-lane host waves:
/// under Wine, whose D3DMetal reports 32 lanes and ignores `WaveSize(64)`.
/// `VICTORY_NARROW_WAVES=0` or `1` overrides.
fn narrow_waves() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var("VICTORY_NARROW_WAVES").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => under_wine(),
    })
}

/// Whether translations for a host of 32-lane waves let a wave64 program
/// that reads across the two halves run with each half answering from its
/// own lanes, instead of refusing it
/// (`victory_shader::emit::Options::halves_local`): only with
/// `VICTORY_HALVES_LOCAL=1`. An approximation, so never on by itself.
pub fn halves_local() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_HALVES_LOCAL");
        if on {
            tracing::info!(
                "VICTORY_HALVES_LOCAL=1: wave64 programs that read across 32-lane halves run with each half as its own wave"
            );
        }
        on
    })
}

/// Whether translations for a host of 32-lane waves let a group of one
/// console wave64 share LDS between its two halves with nothing ordering
/// them, instead of refusing it
/// (`victory_shader::emit::Options::halves_shared_lds`): only with
/// `VICTORY_HALVES_SHARED_LDS=1`. The halves race, so a test, not a fix.
pub fn halves_shared_lds() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_HALVES_SHARED_LDS");
        if on {
            tracing::info!(
                "VICTORY_HALVES_SHARED_LDS=1: one-wave64 groups share LDS between their two 32-lane halves without sync"
            );
        }
        on
    })
}

/// Whether one-wave groups that share LDS get the exact order of
/// `victory_shader::emit::Options::lds_order` where there is one
/// (`VICTORY_HALVES_LDS_ORDER=1`; the rule is in `mac_switches`).
pub fn halves_lds_order() -> bool {
    crate::mac_switches::lds_order()
}

/// Whether lane reads across 32-lane halves are handed over through
/// group-shared memory where every lane runs
/// (`victory_shader::emit::Options::halves_exchange`,
/// `VICTORY_HALVES_EXCHANGE=1`; the rule is in `mac_switches`).
pub fn halves_exchange() -> bool {
    crate::mac_switches::exchange()
}

/// Whether buffer loads through a descriptor around the code's constant
/// table read it (`victory_shader::emit::Options::code_table_loads`,
/// `VICTORY_CODE_TABLE_LOADS=1`; the rule is in `mac_switches`).
pub fn code_table_loads() -> bool {
    crate::mac_switches::code_table_loads()
}

/// Whether the dwords of one console load are read four a call
/// (`victory_shader::emit::Options::wide_loads`, `VICTORY_SHADER_OPT=64`;
/// the rule is in `mac_switches`).
pub fn wide_loads() -> bool {
    crate::mac_switches::wide_loads()
}

/// Whether, with that, every lane walks the skips around a hand-over
/// (`victory_shader::emit::Options::halves_walk`, `VICTORY_HALVES_WALK=1`;
/// the rule is in `mac_switches`).
pub fn halves_walk() -> bool {
    crate::mac_switches::walk()
}

/// From ScarlettMac 4921b7e6: whether a descriptor's dwords a program only
/// reads as numbers come from the descriptor's source instead of stopping
/// the program (`victory_shader::emit::Options::descriptor_as_data`; the
/// host then fills a buffer's record count into the view addresses,
/// `descriptor::host`): only with `VICTORY_DESCRIPTOR_AS_DATA=1`, off by
/// default.
pub fn descriptor_as_data() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_DESCRIPTOR_AS_DATA");
        if on {
            tracing::info!(
                "VICTORY_DESCRIPTOR_AS_DATA=1: a program reading a descriptor's dwords as numbers \
                 is translated where the descriptor's source answers them"
            );
        }
        on
    })
}

/// Whether, with half-local reads, the Mac port's hand-over across the
/// halves comes before them (`victory_shader::emit::Options::halves_across`,
/// `VICTORY_HALVES_ACROSS=1`; the rule is in `mac_switches`).
pub fn halves_across() -> bool {
    crate::mac_switches::across()
}

/// Whether one-wave groups that share LDS across loop rounds get barriers
/// where every thread that has not ended meets
/// (`victory_shader::emit::Options::lds_rounds`,
/// `VICTORY_HALVES_LDS_ROUNDS=1`; the rule is in `mac_switches`).
pub fn halves_lds_rounds() -> bool {
    crate::mac_switches::lds_rounds()
}

/// Whether the halves' walk also opens regions holding whole-wave code, and
/// a first-lane read under a narrowed EXEC is handed over
/// (`victory_shader::emit::Options::halves_whole_wave`,
/// `VICTORY_HALVES_WHOLE_WAVE=1`; the rule is in `mac_switches`).
pub fn halves_whole_wave() -> bool {
    crate::mac_switches::whole_wave()
}

/// Whether lane-dependent inputs stay out of the values one per console
/// wave in halves (`victory_shader::emit::Options::halves_uniform_strict`,
/// `VICTORY_HALVES_UNIFORM_STRICT=1`; the rule is in `mac_switches`).
pub fn halves_uniform_strict() -> bool {
    crate::mac_switches::uniform_strict()
}

/// Whether UAV loads after another lane's store get group barriers in
/// wave64 compute programs (`victory_shader::emit::Options::halves_order`,
/// `VICTORY_HALVES_ORDER=1`; the rule is in `mac_switches`).
pub fn halves_order() -> bool {
    crate::mac_switches::halves_order()
}

/// Whether programs run in either of those ways here: asked for, on a host
/// of 32-lane waves (elsewhere the settings change no translation).
#[cfg(windows)]
pub(crate) fn halves_local_here() -> bool {
    (halves_local() || halves_shared_lds()) && host_wave32()
}

/// Whether this runs under Wine (on a Mac: D3DMetal's D3D12).
#[cfg(windows)]
pub(crate) fn under_wine() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    // SAFETY: ntdll is always loaded; both names end with a NUL.
    unsafe {
        GetProcAddress(
            GetModuleHandleA(c"ntdll.dll".as_ptr().cast()),
            c"wine_get_version".as_ptr().cast(),
        )
    }
    .is_some()
}

#[cfg(not(windows))]
pub(crate) fn under_wine() -> bool {
    false
}

/// [`build`] for translations with host workarounds (atomic locks, their
/// rounds and umax reduction, bias as gradients, narrow waves, half-local
/// reads and shared LDS in halves, `local`): their own cache entries, one
/// per combination.
fn options_build(
    locks: bool,
    [rounds, umax]: [bool; 2],
    bias: bool,
    narrow: bool,
    local: [bool; 2],
) -> &'static [u8; 32] {
    static BUILDS: [OnceLock<[u8; 32]>; 128] = [const { OnceLock::new() }; 128];
    let n = usize::from(locks)
        | usize::from(bias) << 1
        | usize::from(narrow) << 2
        | usize::from(local[0]) << 3
        | usize::from(local[1]) << 4
        | usize::from(rounds) << 5
        | usize::from(umax) << 6;
    BUILDS[n].get_or_init(|| options_key(build(), locks, [rounds, umax], bias, narrow, local))
}

/// [`options_build`]'s key over the build `build`. A setting that is off
/// adds nothing, so the entries made without it stay the ones read.
fn options_key(
    build: &[u8; 32],
    locks: bool,
    [rounds, umax]: [bool; 2],
    bias: bool,
    narrow: bool,
    local: [bool; 2],
) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(build);
    if locks {
        h.update(b"atomic locks");
    }
    if rounds {
        h.update(b"atomic lock rounds");
    }
    if umax {
        h.update(b"atomic umax");
    }
    if bias {
        h.update(b"bias as gradients");
    }
    if narrow {
        h.update(b"narrow waves");
    }
    if local[0] {
        h.update(b"halves local");
    }
    if local[1] {
        h.update(b"halves shared lds");
    }
    *h.finalize().as_bytes()
}

/// `VICTORY_LIGHT_SETS` names a program (`crate::list::light_sets`).
fn light_sets_on() -> bool {
    #[cfg(windows)]
    {
        crate::list::light_sets::on()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// [`translation_build`]'s part for `VICTORY_LIGHT_SETS`: with it, its own
/// word over `key`; without, `key` itself, byte for byte.
fn light_sets_key(key: [u8; 32], on: bool) -> [u8; 32] {
    if !on {
        return key;
    }
    let mut h = blake3::Hasher::new();
    h.update(&key);
    h.update(b"light sets");
    *h.finalize().as_bytes()
}

/// What the translations made with `options` are keyed by: [`build`], or
/// with host workarounds [`options_build`], and over either the Mac line's
/// settings (`crate::mac_switches::key`). Also what the pre-build's list of
/// the host pipeline library holds for (`crate::pipeline::library`).
pub(crate) fn translation_build(options: victory_shader::emit::Options) -> &'static [u8; 32] {
    let locks = options.atomic_locks;
    let bias = options.bias_as_gradients;
    let narrow = options.narrow_waves;
    let rounds = locks && options.atomic_lock_rounds;
    let umax = rounds && options.atomic_umax;
    let local = [options.halves_local, options.halves_shared_lds];
    let build = if !locks && !bias && !narrow && local == [false; 2] {
        build()
    } else {
        options_build(locks, [rounds, umax], bias, narrow, local)
    };
    // The Mac line's settings, over whichever of those it is.
    let key = crate::mac_switches::key(
        build,
        options.early_depth,
        [options.atomic_lock_helpers, options.atomic_lock_keys],
        options.lds_order,
        options.halves_exchange,
        options.uav_size_level0,
        options.halves_walk,
    );
    // And the Mac port's hand-over before half-local reads
    // (`VICTORY_HALVES_ACROSS=1`); off, it adds nothing.
    let key = if options.halves_across {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves across");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the four-dword loads (`VICTORY_SHADER_OPT=64`); off, nothing.
    let key = if options.wide_loads {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"wide loads");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And f16 results through the host's conversion (`VICTORY_F16_HOST=1`);
    // off, nothing.
    let key = if options.f16_host {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"f16 host");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And built-in constants of 16-bit sources read as 16-bit numbers
    // (`VICTORY_SHADER_F16_CONST=1`); off, nothing.
    let key = if options.f16_const {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"f16 const");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And first-lane reads under a narrowed EXEC taken from its first lane
    // (`VICTORY_FIRST_ACTIVE_LANE=1`); off, nothing.
    let key = if options.first_active {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"first active lane");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And mesh primitives no more than the group's threads
    // (`VICTORY_MESH_COUNT_FIT=1`); off, nothing.
    let key = if options.mesh_count_fit {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"mesh count fit");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And typed accesses adding their view's gap (`VICTORY_METAL_TYPED_FOLD=1`);
    // off, nothing.
    let key = if options.typed_gap {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"typed gap");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And quad permutations as one quad operation (`VICTORY_QUAD_SWAP=1`);
    // off, nothing.
    let key = if options.quad_swap {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"quad swap");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the minimum gathers of one program (`conservative_hiz`); off, nothing.
    let key = if options.min_gather_samples {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"min gather samples");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the heap resources listed for the light sets' count (`VICTORY_LIGHT_SETS`, log only):
    // the list is in what is kept, so the entries made with it are apart; off, nothing.
    let key = light_sets_key(key, options.light_sets);
    // And the BVH tests that all miss (`VICTORY_BVH_MISS=1`); off, nothing.
    let key = if options.bvh_miss {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"bvh miss");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the LDS order across loop rounds (`VICTORY_HALVES_LDS_ROUNDS=1`);
    // off, it adds nothing.
    let key = if options.lds_rounds {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves lds rounds");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And descriptor dwords read as data (`VICTORY_DESCRIPTOR_AS_DATA=1`):
    // a program it translates is refused without it. Off, nothing.
    let key = if options.descriptor_as_data {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"descriptor as data");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the whole-wave walk and first-lane hand-over
    // (`VICTORY_HALVES_WHOLE_WAVE=1`); off, it adds nothing.
    let key = if options.halves_whole_wave {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves whole wave");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And that switch without its LDS part (`VICTORY_HALVES_WHOLE_WAVE_LDS`);
    // off, it adds nothing.
    let key = if options.halves_whole_wave_no_lds {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves whole wave no lds");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the walk's skips kept as group branches
    // (`VICTORY_HALVES_GROUP_SKIP=1`); off, it adds nothing.
    let key = if options.halves_group_skip {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves group skip");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And buffer loads of the code's table (`VICTORY_CODE_TABLE_LOADS=1`);
    // off, nothing.
    let key = if options.code_table_loads {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"code table loads");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And title-memory reads across a page (`VICTORY_CROSS_PAGE_READS=1`);
    // off, nothing.
    let key = if options.cross_page_reads {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"cross page reads");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And title-memory accesses without miss marks, with shared lookups,
    // with guarded misses; off, nothing.
    let key = if options.memory_quiet || options.memory_reuse || options.memory_guard {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        if options.memory_quiet {
            h.update(b"memory quiet");
        }
        if options.memory_reuse {
            h.update(b"memory reuse");
        }
        if options.memory_guard {
            h.update(b"memory guard");
        }
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the frame time read in place of a constant dword (the
    // auto-exposure's step, `VICTORY_EXPOSURE_REALTIME`); off, nothing.
    let key = if let Some(byte) = options.frame_seconds_at {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"frame seconds at");
        h.update(&byte.to_le_bytes());
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the form for dispatches counted in threads (the BVH builder's,
    // `VICTORY_BVH_BUILDER=1`); off, it adds nothing.
    let key = if options.thread_counts {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"thread counts");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And lane-dependent inputs kept out of the values one per console wave
    // (`VICTORY_HALVES_UNIFORM_STRICT=1`); off, nothing.
    let key = if options.halves_uniform_strict {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves uniform strict");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the UAV order across 32-lane halves (`VICTORY_HALVES_ORDER=1`);
    // off, nothing.
    let key = if options.halves_order {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves order");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the clean-up passes over each module (`VICTORY_SHADER_CLEAN=1`,
    // which of them); off, nothing.
    let key = if options.shader_clean != 0 {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"shader clean");
        h.update(&options.shader_clean.to_le_bytes());
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the float shortcuts (`VICTORY_FAST_MATH=1`); off, nothing.
    let key = if options.fast_math {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"fast math");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the first lane handed over at one barrier
    // (`VICTORY_HALVES_FAST_FIRST=1`); off, nothing.
    let key = if options.halves_fast_first {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves fast first");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And no flush of values that cannot be denormals
    // (`VICTORY_FAST_FLUSH=1`); off, nothing.
    let key = if options.fast_flush {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"fast flush");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a merged run of draws' variant (`VICTORY_MERGE_DRAWS`); off, nothing.
    let key = if options.merged_draws {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"merged draws");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a mesh program as a compute program writing the scratch ring
    // (`VICTORY_METAL_MESH_PULL`); off, nothing.
    let key = if options.mesh_pull {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"mesh pull");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And legacy multiplies as plain products (`VICTORY_LEGACY_MUL=plain`);
    // off, nothing.
    let key = if options.plain_legacy_mul {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"plain legacy mul");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the console float rules left out (`VICTORY_FLOAT_EMU`); none, nothing.
    let key = if options.plain_float != 0 {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"plain float");
        h.update(&[options.plain_float]);
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And legacy multiplies' zero tests as one compare (`VICTORY_LEGACY_MUL=min`).
    let key = if options.min_legacy_mul {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"min legacy mul");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a host that reads denormals as zeros (`VICTORY_HOST_DAZ=1`); off,
    // nothing.
    let key = if options.host_daz {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"host daz");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a minimum, maximum or median that only float arithmetic reads as
    // the host's own (`VICTORY_FAST_MINMAX=1`); off, nothing.
    let key = if options.fast_minmax {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"fast minmax");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And that with the median of a NaN and the sign of a zero before a
    // reciprocal as the console has them (`VICTORY_MED3_NAN=1`); off, nothing.
    let key = if options.fast_minmax && options.med3_nan {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"med3 nan 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And gathers at a level that read inside it alone
    // (`VICTORY_GATHER_CLAMP=1`); off, nothing.
    let key = if options.gather_clamp {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"gather clamp 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And reciprocals the host may take its own for (mac,
    // `VICTORY_RCP_FAST=1`); off, nothing.
    let key = if options.rcp_fast {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"rcp fast");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And classes asked by one integer compare (mac, `VICTORY_CLASS_BITS=1`);
    // off, nothing.
    let key = if options.class_bits {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"class bits 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And chains of comparisons looked up in tables (mac,
    // `VICTORY_NUMBER_CHAINS=1`); off, nothing.
    let key = if options.number_chains {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"number chains 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And loops over lamps, each lane through its own (mac,
    // `VICTORY_OWN_LAMPS=1`); off, nothing.
    let key = if options.own_lamps {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"own lamps 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And guards a branch settled together (mac, `VICTORY_GUARD_CHAINS=1`);
    // off, nothing.
    let key = if options.guard_chains {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"guard chains 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And Florida's passes (mac, `VICTORY_LOW_OR`, `VICTORY_TYPED_FUSE`,
    // `VICTORY_LDS_BOUNDS`, `VICTORY_SRV_GVN`; each number is for a change of
    // its pass); off, nothing.
    let mut key = key;
    for (on, word) in [
        (options.low_or, &b"low or 1"[..]),
        (options.typed_fuse, b"typed fuse 1"),
        (options.lds_bounds, b"lds bounds 1"),
        (options.srv_gvn, b"srv gvn 1"),
        // (`VICTORY_FAR_TREES_FENCE`, in its six programs.)
        (options.fenced_counts, b"fenced counts 1"),
        // (`VICTORY_MEMORY_MARKS_ONCE`, in the programs that mark reads.)
        (options.memory_marks_once, b"memory marks once 1"),
        // (`VICTORY_FIRST_CASCADE`, `VICTORY_LAST_STEP`, `VICTORY_ROOT_POWERS`.)
        (options.first_cascade, b"first cascade 1"),
        (options.last_step, b"last step 1"),
        (options.root_powers, b"root powers 1"),
        // (`VICTORY_BARRIER_PAIRS`.)
        (options.barrier_pairs, b"barrier pairs 1"),
        // (`VICTORY_DXIL_FAST_MATH`, its two values, and `VICTORY_LEGACY_ZERO`,
        // which is nothing without the plain product.)
        (options.fast_floats == victory_shader::emit::FastFloats::Near, b"fast floats 1"),
        (options.fast_floats == victory_shader::emit::FastFloats::Every, b"fast floats full"),
        (options.legacy_zero && options.plain_legacy_mul, b"legacy zero 1"),
        // (`VICTORY_NORM_PRODUCTS`.)
        (options.norm_products, b"norm products 1"),
        // (`VICTORY_DECIDED_SELECTS`.)
        (options.decided_selects, b"decided selects 1"),
        // (`VICTORY_GUARDED_WORK`, for the programs it takes.)
        (options.guarded_work, b"guarded work 1"),
        // (`VICTORY_JOINT_GUARDS`, likewise.)
        (options.joint_arms, b"joint guards 1"),
        // (`VICTORY_METAL_CONSTANTS`, likewise.)
        (options.native_constants, b"native constants 1"),
        // (`VICTORY_CUBE_ARRAYS`, in its six programs.)
        (options.cube_arrays, b"cube arrays 1"),
        // (`VICTORY_QUAD_SLOPES`, in the main shading.)
        (options.quad_slopes, b"quad slopes 1"),
        // (`VICTORY_TYPED_INTEGER`.)
        (options.typed_integer, b"typed integer 1"),
    ] {
        if on {
            let mut h = blake3::Hasher::new();
            h.update(&key);
            h.update(word);
            key = *h.finalize().as_bytes();
        }
    }
    // And 16-bit floats rounded to nearest by a native narrowing (mac,
    // `VICTORY_F16_NEAREST=1`); off, nothing.
    let key = if options.f16_host && options.f16_nearest {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"f16 nearest 1");
        // (And the programs without its limit.)
        h.update(crate::mac_switches::F16_UNBOUNDED.concat().as_bytes());
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And sums and products the host may fuse (mac,
    // `VICTORY_FLOAT_CONTRACT`); off, nothing.
    let key = if options.contract {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"contract");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And those that may give a zero of the other sign too (mac,
    // `VICTORY_FLOAT_LOOSE`); off, nothing.
    let key = if options.loose {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"loose");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And constants read in loops shared by a thread group (mac,
    // `VICTORY_LOOP_CONSTANTS`); off, nothing.
    let key = if options.loop_constants {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"loop constants 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a compute program's first reads of the textures it writes through
    // read-only views (mac, `VICTORY_NOFENCE`); off, nothing.
    let key = if options.own_reads {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"own reads 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a vertex program that completes rectangle lists by itself (mac,
    // `VICTORY_METAL_RECT_VERTEX=1`, its second translation); else nothing.
    let key = if options.rect_vertices {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"rect vertices 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a pixel program that draws some pixels of each quad (mac,
    // `VICTORY_MODEL_FADE=1`, its second translation); else nothing.
    let key = if options.quad_mask {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"quad mask 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the screen effects left out of the title's programs (mac,
    // `VICTORY_POSTFX_*`); none left out, nothing.
    let key = if options.postfx.any() {
        let p = options.postfx;
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"postfx strips");
        h.update(&[
            u8::from(p.vignette),
            u8::from(p.gradient),
            u8::from(p.dof),
            u8::from(p.heat_haze),
        ]);
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the fix of the water's or the fog's programs (mac,
    // `VICTORY_WATER_FIX`, `VICTORY_FOG_FIX`; the number is for a change of
    // the fixes); any other program, nothing.
    let key = if options.code_fixes {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"code fixes 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a pulled mesh program with clip distances
    // (`VICTORY_METAL_MESH_PULL_MORE=clip`); off, nothing.
    let key = if options.mesh_pull && options.mesh_pull_clip {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"mesh pull clip");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a pulled mesh program run once for a run of draws
    // (`VICTORY_METAL_PULL_MERGE=1`); off, nothing.
    let key = if options.mesh_pull && options.mesh_pull_merged {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"mesh pull merged");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a pulled mesh program that writes only the channels its pixel
    // program reads (`VICTORY_METAL_PULL_LEAN=reads`): by the channels kept,
    // in the order of the vertex program's outputs; none, nothing.
    let key = match options.pull_keep.filter(|_| options.mesh_pull && !options.mesh_pull_merged) {
        Some(keep) => {
            let mut h = blake3::Hasher::new();
            h.update(&key);
            h.update(b"mesh pull keep");
            h.update(&[keep.count]);
            h.update(keep.masks());
            // (`VICTORY_METAL_PULL_LEAN=f16`; nothing without it, so the
            // forms of `reads` alone keep their place.)
            if keep.half {
                h.update(b"16-bit elements as they are");
            }
            *h.finalize().as_bytes()
        }
        None => key,
    };
    // And a pulled mesh program that leaves out the triangles that cannot
    // show (`VICTORY_METAL_PULL_CULL`), counted or not; off, nothing.
    let key = if options.mesh_pull && !options.mesh_pull_merged && options.mesh_pull_cull != 0 {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"mesh pull cull");
        h.update(&[options.mesh_pull_cull]);
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a pulled mesh program that writes each primitive once
    // (`VICTORY_METAL_PULL_ONCE=1`); off, nothing.
    let key = if options.mesh_pull && options.mesh_pull_once {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"mesh pull once");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And one that checks its buffer reads itself
    // (`VICTORY_METAL_PULL_OWN_CHECKS=1`); off, nothing.
    let key = if options.mesh_pull && options.mesh_pull_own_checks {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"mesh pull own checks");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And stores kept inside their buffer views (`VICTORY_METAL_NOBOUNDS`,
    // the programs it lists); off, nothing.
    let key = if options.store_guard {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"store guard");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the writes that guard leaves out (`VICTORY_METAL_NOBOUNDS_ALL`,
    // compute programs); off, nothing.
    let key = if options.store_guard && options.store_guard_all {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"store guard all 1");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a lockstep branch outside a loop with slots of its own
    // (`VICTORY_HALVES_SITE_SLOTS=1`); off, nothing.
    let key = if options.halves_site_slots {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves site slots");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the walk through a region's copies of scalars
    // (`VICTORY_HALVES_WALK_COPIES`); off, nothing.
    let key = if options.halves_walk_copies {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"halves walk copies");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And a program with two console lanes to a thread (`VICTORY_LANE_PAIRS`);
    // off, nothing.
    let key = if options.lane_pairs {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"lane pairs");
        *h.finalize().as_bytes()
    } else {
        key
    };
    // And the marks left out or left to the host (mac, prep115:
    // `VICTORY_READ_MARKS=0|host|verify`, `VICTORY_WRITE_MARKS=0`); both
    // in the shader, as before, nothing.
    let key = marks_key(key, options);
    // Metal omits view-mark writes (`view_marks: false`), which gets its own cache key.
    let key = if !options.view_marks {
        let mut h = blake3::Hasher::new();
        h.update(&key);
        h.update(b"no view marks");
        *h.finalize().as_bytes()
    } else {
        key
    };
    if key == *build {
        return build;
    }
    // A handful of combinations in a run: each key kept once, for good.
    static KEYS: Mutex<Vec<&'static [u8; 32]>> = Mutex::new(Vec::new());
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(kept) = keys.iter().find(|k| ***k == key) {
        return kept;
    }
    let kept: &'static [u8; 32] = Box::leak(Box::new(key));
    keys.push(kept);
    kept
}

/// How the BVH builder's own forms are translated under
/// `VICTORY_BVH_BUILDER=1` (`crate::pipeline::builder`): as this run's
/// settings say, but with no half of a console wave answering on its own
/// (`VICTORY_HALVES_LOCAL` and `VICTORY_HALVES_SHARED_LDS` off), so that a
/// read across the halves is handed over exactly or the program is refused;
/// `thread_counts` for the form of dispatches counted in threads.
pub(crate) fn exact_options(thread_counts: bool) -> victory_shader::emit::Options {
    victory_shader::emit::Options {
        halves_local: false,
        halves_shared_lds: false,
        thread_counts,
        // mac (prep115): its dispatches bind their own user data, so their
        // read marks stay in the shader.
        host_read_marks: false,
        read_marks_verify: false,
        ..runtime_options()
    }
}

pub(crate) fn runtime_options() -> victory_shader::emit::Options {
    // Writes through views mark their pages: copy-backs compare only those
    // (`crate::shadow::copy_back_marks`).
    // Under Wine (D3DMetal), 64-bit image atomics run under locks: its own
    // leave the texels untouched (`emit`, "Atomic locks"). On a host of
    // 32-lane waves, wave64 programs run in halves (`build` keys on it).
    // Which lanes take those locks matters only where there are locks: off
    // elsewhere, so that the switch then makes no cache entries of its own.
    let lock_writers = if atomic_locks() {
        crate::mac_switches::lock_writers(under_wine())
    } else {
        [false; 2]
    };
    victory_shader::emit::Options {
        view_marks: !crate::metal::on(),
        atomic_locks: atomic_locks(),
        atomic_lock_rounds: atomic_lock_rounds(),
        atomic_umax: atomic_umax(),
        bias_as_gradients: bias_as_gradients(),
        host_wave32: host_wave32(),
        narrow_waves: narrow_waves(),
        halves_local: halves_local(),
        halves_shared_lds: halves_shared_lds(),
        early_depth: crate::mac_switches::early_depth(under_wine()),
        atomic_lock_helpers: lock_writers[0],
        atomic_lock_keys: lock_writers[1],
        lds_order: crate::mac_switches::lds_order(),
        halves_exchange: crate::mac_switches::exchange(),
        uav_size_level0: crate::mac_switches::uav_size_level0(),
        // Per program (`host_shader_with`, `VICTORY_CONSERVATIVE_HIZ`).
        min_gather_samples: false,
        // Per program (`options_of`, `host_linked`; `VICTORY_CUBE_ARRAYS`).
        cube_arrays: false,
        // Likewise (`VICTORY_QUAD_SLOPES`).
        quad_slopes: false,
        halves_walk: crate::mac_switches::walk(),
        halves_across: crate::mac_switches::across(),
        wide_loads: crate::mac_switches::wide_loads(),
        f16_host: crate::mac_switches::f16_host(),
        f16_const: crate::mac_switches::f16_const(),
        first_active: crate::mac_switches::first_active(),
        mesh_count_fit: crate::mac_switches::mesh_count_fit(),
        typed_gap: crate::mac_switches::typed_gap(),
        quad_swap: crate::mac_switches::quad_swap(),
        bvh_miss: crate::mac_switches::bvh_miss(),
        lds_rounds: crate::mac_switches::lds_rounds(),
        descriptor_as_data: descriptor_as_data(),
        halves_whole_wave: crate::mac_switches::whole_wave(),
        // Per program (`host_shader_with`, `VICTORY_HALVES_WHOLE_WAVE_LDS`).
        halves_whole_wave_no_lds: false,
        halves_group_skip: crate::mac_switches::group_skip(),
        code_table_loads: crate::mac_switches::code_table_loads(),
        cross_page_reads: crate::mac_switches::cross_page_reads(),
        // mac: no switch turns these three on (the one that did cost 1376 ms
        // a frame and GPU errors; back from fbb7e8c7).
        memory_quiet: false,
        memory_reuse: false,
        memory_guard: false,
        // Per program (`host_shader_with`, `VICTORY_EXPOSURE_REALTIME`).
        frame_seconds_at: None,
        // Only for the second translation of a pixel program drawn under a mask
        // (`crate::pipeline::Shader::translate_faded`).
        quad_mask: false,
        // Only for the BVH builder's pipelines, which ask for it
        // (`crate::pipeline::builder`).
        thread_counts: false,
        halves_uniform_strict: crate::mac_switches::uniform_strict(),
        halves_order: crate::mac_switches::halves_order(),
        // (Of `VICTORY_METAL_AB=clean` the second translation has them.)
        shader_clean: if crate::mac_switches::ab_second() == Some(crate::mac_switches::Second::Clean) { 0 } else { crate::mac_switches::shader_clean() },
        fast_math: crate::mac_switches::fast_math(),
        halves_fast_first: crate::mac_switches::fast_first(),
        fast_flush: crate::mac_switches::fast_flush(),
        // Only for a merged run's variant, which asks for it.
        merged_draws: false,
        // Only for a mesh pipeline's pull variant, which asks for it.
        mesh_pull: false,
        mesh_pull_clip: false,
        mesh_pull_merged: false,
        // Only for a pull variant's compute form, which asks for it
        // (`VICTORY_METAL_PULL_CULL`).
        mesh_pull_cull: 0,
        // The same (`VICTORY_METAL_PULL_ONCE`).
        mesh_pull_once: false,
        // The same (`VICTORY_METAL_PULL_OWN_CHECKS`).
        mesh_pull_own_checks: false,
        // Only for a pull variant's lean form, which asks for it
        // (`VICTORY_METAL_PULL_LEAN=reads`).
        pull_keep: None,
        // Only for a rectangle list's second vertex program
        // (`crate::pipeline::Shader::translate_rectangles`).
        rect_vertices: false,
        // Per program (`host_shader_with`, `VICTORY_METAL_NOBOUNDS`).
        store_guard: false,
        // Per compute program (`crate::pipeline::Shader::options`,
        // `VICTORY_METAL_NOBOUNDS_ALL`).
        store_guard_all: false,
        plain_legacy_mul: crate::mac_switches::plain_legacy_mul(),
        min_legacy_mul: crate::mac_switches::min_legacy_mul(),
        plain_float: crate::mac_switches::plain_float(),
        // mac (prep115): `VICTORY_READ_MARKS`, `VICTORY_WRITE_MARKS`.
        no_read_marks: crate::marks::read_marks() == crate::marks::ReadMarks::Off,
        no_write_marks: !crate::marks::write_marks(),
        host_read_marks: crate::marks::host_on(),
        // mac: `VICTORY_LIGHT_SETS` (log only; keyed).
        light_sets: light_sets_on(),
        read_marks_verify: crate::marks::read_marks() == crate::marks::ReadMarks::Verify,
        // mac: `VICTORY_HOST_DAZ`.
        host_daz: crate::mac_switches::host_daz(),
        // mac: `VICTORY_FAST_MINMAX`.
        fast_minmax: crate::mac_switches::fast_minmax(),
        gather_clamp: crate::mac_switches::gather_clamp(),
        med3_nan: crate::mac_switches::med3_nan(),
        // mac: `VICTORY_RCP_FAST`.
        rcp_fast: crate::mac_switches::rcp_fast() && crate::mac_switches::ab_second() != Some(crate::mac_switches::Second::Rcp),
        // mac: `VICTORY_CLASS_BITS`.
        class_bits: crate::mac_switches::class_bits(),
        // mac: `VICTORY_NUMBER_CHAINS`.
        number_chains: crate::mac_switches::number_chains(),
        // mac: `VICTORY_OWN_LAMPS`.
        own_lamps: crate::mac_switches::own_lamps(),
        // mac: `VICTORY_GUARD_CHAINS`.
        guard_chains: crate::mac_switches::guard_chains(),
        // mac: `VICTORY_LOW_OR`, `VICTORY_TYPED_FUSE`, `VICTORY_LDS_BOUNDS`,
        // `VICTORY_SRV_GVN`.
        low_or: crate::mac_switches::low_or(),
        typed_fuse: crate::mac_switches::typed_fuse(),
        // mac: `VICTORY_TYPED_INTEGER`.
        typed_integer: crate::mac_switches::typed_integer(),
        lds_bounds: crate::mac_switches::lds_bounds(),
        srv_gvn: crate::mac_switches::srv_gvn(),
        // Per program (`options_of`, `VICTORY_FAR_TREES_FENCE`).
        fenced_counts: false,
        // The same (`VICTORY_MEMORY_MARKS_ONCE`).
        memory_marks_once: false,
        guarded_work: false,
        joint_arms: false,
        native_constants: false,
        // mac: `VICTORY_FIRST_CASCADE`, `VICTORY_LAST_STEP`,
        // `VICTORY_ROOT_POWERS`.
        first_cascade: crate::mac_switches::first_cascade(),
        last_step: crate::mac_switches::last_step(),
        root_powers: crate::mac_switches::root_powers(),
        // mac: `VICTORY_BARRIER_PAIRS`.
        barrier_pairs: crate::mac_switches::barrier_pairs(),
        // mac: `VICTORY_DXIL_FAST_MATH`, `VICTORY_LEGACY_ZERO`.
        fast_floats: crate::mac_switches::fast_floats(),
        legacy_zero: crate::mac_switches::legacy_zero(),
        norm_products: crate::mac_switches::norm_products(),
        decided_selects: crate::mac_switches::decided_selects(),
        // mac: `VICTORY_F16_NEAREST`.
        f16_nearest: crate::mac_switches::f16_nearest(),
        // Per program (`options_of`).
        f16_unbounded: false,
        // Per program (`options_of`, `VICTORY_FLOAT_CONTRACT`).
        contract: false,
        // Per program (`options_of`, `VICTORY_FLOAT_LOOSE`).
        loose: false,
        // mac: `VICTORY_LOOP_CONSTANTS`.
        loop_constants: crate::mac_switches::loop_constants() && crate::mac_switches::ab_second() != Some(crate::mac_switches::Second::Loops),
        // mac: `VICTORY_POSTFX_*`.
        postfx: crate::mac_switches::postfx(),
        // Per program (`options_of`, `VICTORY_WATER_FIX`, `VICTORY_FOG_FIX`).
        code_fixes: false,
        // mac: `VICTORY_HALVES_SITE_SLOTS`.
        halves_site_slots: crate::mac_switches::site_slots() && crate::mac_switches::ab_second() != Some(crate::mac_switches::Second::Slots),
        // mac: `VICTORY_NOFENCE`.
        own_reads: crate::mac_switches::nofence() && crate::mac_switches::ab_second() != Some(crate::mac_switches::Second::NoFence),
        // Per program (`options_of`, `VICTORY_HALVES_WALK_COPIES`).
        halves_walk_copies: false,
        // mac: `VICTORY_LANE_PAIRS`.
        lane_pairs: crate::mac_switches::lane_pairs() && crate::mac_switches::ab_second() != Some(crate::mac_switches::Second::Pairs),
    }
}

/// mac (`VICTORY_CONSERVATIVE_HIZ=1`, off by default): the program that
/// makes the first level of the occlusion depth pyramid
/// (CS_InitDepthPyramid3x3, 2dc602192abf6288) takes 3x3 point taps of the
/// depth a texel, which cover a texel's footprint only when the depth is 3
/// times the pyramid (1536 wide for its 512). At 1280x720 a texel misses
/// up to a column and a row of the pixels it covers and can hold a nearer
/// depth than they do, so objects behind thin gaps (far trees, poles) are
/// culled on some frames and not on others as the jitter moves them. With
/// the switch each tap reads the minimum of the 2x2 texels around it
/// (`Options::min_gather_samples`): the taps cover every pixel of the
/// footprint, and a few beyond, which only keeps more objects. (A minimum
/// reduction sampler would do it, but D3DMetal ignores this static
/// sampler's reduction, the WinMac port measured.) From the WinMac port
/// (GPL-3.0).
fn conservative_hiz(container: &[u8]) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_CONSERVATIVE_HIZ");
        if on {
            tracing::info!("VICTORY_CONSERVATIVE_HIZ=1: the depth pyramid's first level takes the minimum of 2x2 texels a tap");
        }
        on
    });
    on && blake3::hash(container).to_hex().starts_with("2dc602192abf6288")
}

/// Whether the program of this hash reads an array of cubes and is translated
/// so (`Options::cube_arrays`): the far lamps', with `VICTORY_CUBE_ARRAYS=1`.
fn cube_arrays_for(hash: blake3::Hash) -> bool {
    crate::mac_switches::cube_arrays() && victory_shader::emit::reads_cube_array(&hash.to_hex()[..16])
}

/// And whether its slopes are derivatives (`Options::quad_slopes`): the main
/// shading's, with `VICTORY_QUAD_SLOPES=1`. Only where a read of one lane of the
/// quad is one read (`Options::quad_swap`): no other form of it is looked for.
fn quad_slopes_for(hash: blake3::Hash, options: &victory_shader::emit::Options) -> bool {
    crate::mac_switches::quad_slopes() && options.quad_swap && victory_shader::emit::takes_quad_slopes(&hash.to_hex()[..16])
}

/// The translation of a console shader container, from the cache when
/// there is one, and whether it came from there: the one the title's pipelines
/// take first ([`first_options`]). The warm-up's (`victory translate --cache`).
pub fn host_shader(container: &[u8]) -> (Result<HostShader, String>, bool) {
    let (container, options) = as_the_title_asks(container);
    host_shader_with(&container, options)
}

/// What a pipeline of the title's would translate for `container`, and with
/// which options, without the pipeline: the stage is read from the container.
fn as_the_title_asks(container: &[u8]) -> (std::borrow::Cow<'_, [u8]>, victory_shader::emit::Options) {
    let digest = blake3::hash(container);
    // (Of the one program `VICTORY_ROAD_NORMAL_BIAS` changes, the changed copy,
    // under the title's hash, as `crate::pipeline::Shader` keeps it.)
    #[cfg(any(windows, test))]
    let container = crate::road_normals::container(container, &digest);
    #[cfg(not(any(windows, test)))]
    let container = std::borrow::Cow::Borrowed(container);
    let compute = victory_shader::emit::is_compute(&container);
    let options = first_options(compute, &digest.to_hex()[..16], runtime_options());
    (container, options)
}

/// `options` for a program's first translation, with what hangs on its stage:
/// the one rule for the title's pipelines (`crate::pipeline::Shader`) and the
/// warm-up ([`host_shader`]), so that the one finds what the other made.
/// `hash`: the title's, 16 digits. What hangs on the program alone is
/// [`options_of`]'s.
pub(crate) fn first_options(compute: bool, hash: &str, options: victory_shader::emit::Options) -> victory_shader::emit::Options {
    victory_shader::emit::Options {
        // mac: a compute program built without bounds checks guards its writes.
        store_guard_all: compute && crate::mac_switches::nobounds_all_hash(hash),
        // mac: `VICTORY_NOFENCE=all` changes compute programs alone; the others
        // keep the cache key they have without it.
        own_reads: options.own_reads && compute,
        ..options
    }
}

/// [`host_shader`] made from `options` instead of this run's (cached under
/// their own key): the BVH builder's own forms (`crate::pipeline::builder`).
pub(crate) fn host_shader_with(
    container: &[u8],
    options: victory_shader::emit::Options,
) -> (Result<HostShader, String>, bool) {
    let options = options_of(container, options);
    let translate = |c: &[u8]| {
        let made = victory_shader::emit::translate_with(c, options).map_err(|e| e.to_string());
        if options.halves_walk_copies {
            crate::mac_switches::walk_copies_made(c, made.is_ok() && victory_shader::emit::walk_copies_used());
        }
        if options.lane_pairs {
            crate::mac_switches::lane_pairs_made(c, victory_shader::emit::lane_pairs_made());
        }
        made
    };
    let build = translation_build(options);
    let (made, from_cache, switched) = match CACHE.get() {
        Some(cache) => cached_with(cache, build, container, translate),
        None => {
            let made = translate(container);
            let switched = switched_of(&made);
            (made, false, switched)
        }
    };
    // Log only: which of the newer switches changed the program.
    if options.number_chains
        || options.own_lamps
        || options.guard_chains
        || options.class_bits
        || options.f16_nearest
        || options.loose
        || options.low_or
        || options.typed_fuse
        || options.lds_bounds
        || options.srv_gvn
        || options.fenced_counts
        || options.memory_marks_once
        || options.first_cascade
        || options.last_step
        || options.root_powers
        || options.barrier_pairs
        || options.fast_floats != victory_shader::emit::FastFloats::Off
        || options.legacy_zero
        || options.norm_products
        || options.decided_selects
        || options.guarded_work
        || options.joint_arms
        || options.native_constants
        || options.typed_integer
    {
        crate::mac_switches::switched_met(container, switched, from_cache);
    }
    // Log only: that the run has met one of the far lamps' programs.
    if options.cube_arrays && made.is_ok() {
        crate::mac_switches::cube_arrays_met(blake3::hash(container), false, from_cache);
    }
    if options.quad_slopes && made.is_ok() {
        crate::mac_switches::quad_slopes_met(false, from_cache);
    }
    // Log only: how many programs the run has with these switches.
    if made.is_ok() && (options.shader_clean != 0 || options.own_reads) {
        crate::mac_switches::made_with(options.shader_clean != 0, options.own_reads, from_cache);
    }
    // Log only: whether the switch changed the program, from the cache or not.
    if options.contract
        && let Ok(made) = &made
    {
        crate::mac_switches::contract_met(container, from_cache, || {
            let without = victory_shader::emit::Options { contract: false, ..options };
            victory_shader::emit::translate_with(container, without).is_ok_and(|w| w.dxil != made.dxil)
        });
    }
    (made, from_cache)
}

/// `options` for the program in `container`: with what the switches say of it
/// by its hash.
fn options_of(container: &[u8], options: victory_shader::emit::Options) -> victory_shader::emit::Options {
    let mut options = options;
    // One program at a time, if the switch lists hashes (mac).
    options.uav_size_level0 = crate::mac_switches::uav_size_level0_for(container);
    // The whole-wave switch's LDS part, if a list leaves this program out.
    options.halves_whole_wave_no_lds =
        options.halves_whole_wave && !crate::mac_switches::whole_wave_lds_for(container);
    // The depth pyramid's first level from minimum gathers (`VICTORY_CONSERVATIVE_HIZ`).
    options.min_gather_samples = conservative_hiz(container);
    // The far lamps' light shapes, an array of cubes (mac, `VICTORY_CUBE_ARRAYS`).
    options.cube_arrays = cube_arrays_for(blake3::hash(container));
    // The main shading's slopes (mac, `VICTORY_QUAD_SLOPES`).
    options.quad_slopes = quad_slopes_for(blake3::hash(container), &options);
    // Stores kept inside their views in the programs built without bounds checks.
    options.store_guard = crate::mac_switches::nobounds_for(container) || options.store_guard_all;
    // Reciprocals left exact where the host's own cost registers (mac).
    options.rcp_fast &= !crate::mac_switches::rcp_exact_for(container);
    // 16-bit floats that may overflow to an infinity (mac).
    options.f16_unbounded = crate::mac_switches::f16_unbounded_for(container);
    // The far trees' counts, waited for (mac, `VICTORY_FAR_TREES_FENCE`).
    options.fenced_counts = crate::mac_switches::fenced_counts_for(container);
    // The marks of a block's reads together (mac, `VICTORY_MEMORY_MARKS_ONCE`).
    options.memory_marks_once = crate::mac_switches::memory_marks_once_for(container);
    // Work for some lanes behind a branch, in the programs asked for (mac).
    options.guarded_work = crate::mac_switches::guarded_work_for(container);
    options.joint_arms = crate::mac_switches::joint_arms_for(container);
    options.native_constants = crate::mac_switches::native_constants_for(container);
    // Sums and products the host may fuse, in the programs asked for (mac).
    options.loose = crate::mac_switches::loose_for(container);
    // (A program on both lists has the looser flags, which hold the other's.)
    options.contract = !options.loose && crate::mac_switches::contract_for(container);
    // Loops' constants shared in the programs asked for, and in none built
    // without bounds checks: its reads no longer wait for their branches.
    options.loop_constants &= crate::mac_switches::loop_constants_for(container) && !options.store_guard;
    // Lockstep slots of their own, and first reads of written textures without
    // a fence, in the programs asked for.
    options.halves_site_slots &= crate::mac_switches::site_slots_for(container);
    options.own_reads &= crate::mac_switches::nofence_for(container);
    // Skipped regions that only move scalars about, opened (mac).
    options.halves_walk_copies = options.halves_walk && crate::mac_switches::walk_copies_for(container);
    // Two console lanes to a thread, in the programs asked for (mac).
    options.lane_pairs &= crate::mac_switches::lane_pairs_for(container);
    // The auto-exposure's step from the host's clock (mac, only that program).
    let rule = crate::exposure_rate::rule();
    if rule != crate::exposure_rate::Rule::Off {
        options.frame_seconds_at =
            crate::exposure_rate::step_byte_for(rule, &blake3::hash(container).to_hex()[..16]);
    }
    options.code_fixes = code_fixes_for(container);
    // Of the screen effects left out, those the program carries (mac): one
    // turned off makes no other program anew.
    options.postfx = postfx_for(blake3::hash(container).as_bytes(), options.postfx, || victory_shader::emit::strips_in(container, options.postfx));
    options
}

/// Those of `asked` (`VICTORY_POSTFX_*`, one set a run) that change the program
/// of full hash `hash`: found by `find` once and kept, for the runs after this
/// one too ([`crate::postfx_kept`]). None asked, nothing is.
fn postfx_for(hash: &[u8; 32], asked: victory_shader::emit::Strips, find: impl FnOnce() -> victory_shader::emit::Strips) -> victory_shader::emit::Strips {
    static KEPT: OnceLock<Mutex<crate::postfx_kept::Kept>> = OnceLock::new();
    if !asked.any() {
        return asked;
    }
    let kept = KEPT.get_or_init(|| {
        let kept = FOLDER.get().map(|f| crate::postfx_kept::Kept::open(f)).unwrap_or_default();
        tracing::info!(programs = kept.len(), "the screen effects of programs known from earlier runs");
        Mutex::new(kept)
    });
    if let Some(found) = kept.lock().unwrap_or_else(|e| e.into_inner()).get(hash, asked) {
        return found;
    }
    let found = find();
    kept.lock().unwrap_or_else(|e| e.into_inner()).keep(hash, asked, found);
    found
}

/// mac (`VICTORY_WATER_FIX=1`, `VICTORY_FOG_FIX=1`; both off by default):
/// whether the program in `container` is one of the water's or the fog's and
/// its switch is on (`victory_shader::emit::Options::code_fixes`): only those
/// eight are then translated anew, under a cache key of their own. From WinMac
/// 54821e1 (GPL-3.0-or-later), where both are on by default. Each program is
/// said once in the log, with whether its code is the one the fix is written
/// for: a fix for other code changes nothing.
fn code_fixes_for(container: &[u8]) -> bool {
    static ON: std::sync::OnceLock<[bool; 2]> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| {
        let on = ["VICTORY_WATER_FIX", "VICTORY_FOG_FIX"].map(crate::switch::on);
        if on != [false; 2] {
            tracing::info!(water = on[0], fog = on[1], "VICTORY_WATER_FIX, VICTORY_FOG_FIX: fixes in the water's and the fog's programs, a line for each as it is met");
        }
        on
    });
    if on == [false; 2] {
        return false;
    }
    let hash = blake3::hash(container).to_hex();
    let Some(name) = code_fix_asked(on, &hash[..16]) else { return false };
    static SAID: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());
    if SAID.lock().unwrap_or_else(|e| e.into_inner()).insert(hash[..16].to_owned()) {
        if victory_shader::emit::code_fits(container) {
            tracing::info!(program = &hash[..16], "{name}: the fix is applied");
        } else {
            tracing::warn!(program = &hash[..16], "{name}: the code's fingerprint is not the one the fix is written for, NOT applied");
        }
    }
    true
}

/// The switch of `on` (water, fog) that asks for a fix in the program `hash`.
fn code_fix_asked(on: [bool; 2], hash: &str) -> Option<&'static str> {
    if on[0] && victory_shader::emit::water_fix_for(hash) {
        Some("VICTORY_WATER_FIX")
    } else if on[1] && victory_shader::emit::fog_fix_for(hash) {
        Some("VICTORY_FOG_FIX")
    } else {
        None
    }
}

/// Linked translation of a mesh shader and optional paired pixel shader,
/// cached on disk by `(translation_build, mesh_hash, pixel_hash, merge_rows)`.
/// `load` runs only on cache misses so warm hits avoid cloning raw containers.
#[cfg(windows)]
pub(crate) fn host_linked(
    mesh_hash: &[u8; 32],
    pixel_hash: Option<&[u8; 32]>,
    options: victory_shader::emit::Options,
    merge_rows: u8,
    load: impl Fn() -> (Vec<u8>, Option<Vec<u8>>) + Send + Sync,
) -> (Result<(HostShader, Option<HostShader>), String>, bool) {
    // Of the screen effects left out, those either program carries; asked of
    // its code where its own translation has not already.
    let mut options = options;
    // Per program, as in `options_of`; only a pixel program's translation asks for it.
    options.cube_arrays = pixel_hash.is_some_and(|h| cube_arrays_for(blake3::Hash::from(*h)));
    options.quad_slopes = pixel_hash.is_some_and(|h| quad_slopes_for(blake3::Hash::from(*h), &options));
    if options.postfx.any() {
        let asked = options.postfx;
        let mesh = postfx_for(mesh_hash, asked, || victory_shader::emit::strips_in(&load().0, asked));
        let pixel = pixel_hash.map(|h| postfx_for(h, asked, || load().1.map(|p| victory_shader::emit::strips_in(&p, asked)).unwrap_or_default()));
        options.postfx = mesh.or(pixel.unwrap_or_default());
    }
    let input = linked_key(translation_build(options), mesh_hash, pixel_hash, merge_rows);
    let translate = move || {
        let (mesh, pixel) = load();
        victory_shader::emit::translate_linked(&mesh, pixel.as_deref(), options, merge_rows)
            .map_err(|e| e.to_string())
    };
    let (made, from_cache) = match CACHE.get() {
        Some(cache) => cached_linked(cache, &input, translate),
        None => (translate(), false),
    };
    if options.cube_arrays
        && made.is_ok()
        && let Some(h) = pixel_hash
    {
        crate::mac_switches::cube_arrays_met(blake3::Hash::from(*h), true, from_cache);
    }
    if options.quad_slopes && made.is_ok() {
        crate::mac_switches::quad_slopes_met(true, from_cache);
    }
    (made, from_cache)
}

#[cfg(any(windows, test))]
fn linked_key(
    build: &[u8; 32],
    mesh_hash: &[u8; 32],
    pixel_hash: Option<&[u8; 32]>,
    merge_rows: u8,
) -> Vec<u8> {
    let mut input = Vec::with_capacity(32 + 32 + 1 + 32 + 1);
    input.extend_from_slice(build);
    input.extend_from_slice(mesh_hash);
    input.push(u8::from(pixel_hash.is_some()));
    input.extend_from_slice(pixel_hash.unwrap_or(&[0; 32]));
    input.push(merge_rows);
    input
}

#[cfg(any(windows, test))]
struct TranslateLinked<F> {
    translate: F,
    ran: AtomicBool,
    made: Mutex<Option<Result<(HostShader, Option<HostShader>), String>>>,
}

#[cfg(any(windows, test))]
impl<F: Fn() -> Result<(HostShader, Option<HostShader>), String> + Send + Sync> Converter
    for TranslateLinked<F>
{
    fn id(&self) -> &'static str {
        "shader.linked"
    }
    fn version(&self) -> u32 {
        1
    }
    fn convert(&self, _input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let made = (self.translate)();
        let bytes = encode_linked(&made);
        *self.made.lock().unwrap_or_else(|e| e.into_inner()) = Some(made);
        Ok(bytes)
    }
}

#[cfg(any(windows, test))]
fn cached_linked(
    cache: &Cache,
    input: &[u8],
    translate: impl Fn() -> Result<(HostShader, Option<HostShader>), String> + Send + Sync,
) -> (Result<(HostShader, Option<HostShader>), String>, bool) {
    let converter = TranslateLinked {
        translate,
        ran: AtomicBool::new(false),
        made: Mutex::new(None),
    };
    let take_made = || converter.made.lock().unwrap_or_else(|e| e.into_inner()).take();
    for _ in 0..2 {
        let Ok(path) = cache.get_or_convert(&converter, input) else { break };
        if let Some(pair) = take_made() {
            MISSES.fetch_add(1, Ordering::Relaxed);
            return (pair, false);
        }
        if let Some(pair) = crate::read_file(&path).ok().and_then(|b| decode_linked(&b)) {
            let hit = !converter.ran.load(Ordering::Relaxed);
            (if hit { &HITS } else { &MISSES }).fetch_add(1, Ordering::Relaxed);
            return (pair, hit);
        }
        let _ = std::fs::remove_file(&path);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    (take_made().unwrap_or_else(|| (converter.translate)()), false)
}

/// [`translation_build`]'s part for the marks (mac, prep115): each kind of
/// mark left out, and read marks left to the host (and checked), add their
/// own words; both kept in the shader, as before, nothing.
fn marks_key(key: [u8; 32], options: victory_shader::emit::Options) -> [u8; 32] {
    let host = options.host_read_marks;
    let verify = host && options.read_marks_verify;
    if !options.no_read_marks && !options.no_write_marks && !host {
        return key;
    }
    let mut h = blake3::Hasher::new();
    h.update(&key);
    if options.no_read_marks {
        h.update(b"no read marks");
    }
    if options.no_write_marks {
        h.update(b"no write marks");
    }
    if host {
        h.update(b"host read marks");
    }
    if verify {
        h.update(b"read marks verify");
    }
    *h.finalize().as_bytes()
}

/// The cache entry's converter: the build and the container in, the
/// encoded translation (or refusal) out. `ran` tells a miss from a hit;
/// `made` keeps a miss's translation, so the entry just written is not read
/// back (the first read of a new file costs about as much as a small
/// translation where a virus scanner looks at it: 0.5-3 ms here).
struct Translate<F> {
    translate: F,
    ran: AtomicBool,
    made: Mutex<Option<(Result<HostShader, String>, u32)>>,
}

impl<F: Fn(&[u8]) -> Result<HostShader, String> + Send + Sync> Converter for Translate<F> {
    fn id(&self) -> &'static str {
        "shader.dxil"
    }
    fn version(&self) -> u32 {
        // The build fingerprint in the input does the versioning.
        1
    }
    fn convert(&self, input: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.ran.store(true, Ordering::Relaxed);
        let made = (self.translate)(&input[32..]);
        let mut bytes = encode(&made);
        let switched = switched_of(&made);
        given_up_said(&input[32..], &made);
        if made.is_ok() {
            bytes.extend(SWITCHED);
            bytes.extend(switched.to_le_bytes());
        }
        *self.made.lock().unwrap_or_else(|e| e.into_inner()) = Some((made, switched));
        Ok(bytes)
    }
}

/// The switches that changed a translation just made on this thread
/// (`victory_shader::emit::switched`), for the log.
fn switched_of(made: &Result<HostShader, String>) -> u32 {
    made.as_ref().map_or(0, |s| victory_shader::emit::switched::of(&s.dxil))
}

/// Log only: the switches that left a program just translated on this thread
/// as it was, for the work they would have taken
/// (`victory_shader::emit::switched::given_up`). Said when the translation is
/// made, not when it comes from the cache.
fn given_up_said(container: &[u8], made: &Result<HostShader, String>) {
    let left = made.as_ref().map_or(0, |s| victory_shader::emit::switched::given_up(&s.dxil));
    if left != 0 {
        let names = victory_shader::emit::switched::NAMES;
        let by: Vec<&str> = (0..names.len()).filter(|n| left >> n & 1 != 0).map(|n| names[n]).collect();
        tracing::warn!(hash = &blake3::hash(container).to_hex()[..16], by = by.join(" "), "a program is translated without these switches: there is more in it to look through than they may take");
    }
}

/// What they follow at the end of an entry that is a translation.
const SWITCHED: &[u8; 4] = b"VSHW";

/// An entry's translation (or refusal), and [`switched_of`] when it was made.
fn decode_entry(bytes: &[u8]) -> Option<(Result<HostShader, String>, u32)> {
    if bytes.starts_with(REFUSED) {
        return Some((decode(bytes)?, 0));
    }
    let (rest, switched) = bytes.split_last_chunk::<4>()?;
    Some((decode(rest.strip_suffix(SWITCHED)?)?, u32::from_le_bytes(*switched)))
}

/// [`cached_with`] without the switches.
#[cfg(test)]
fn cached(
    cache: &Cache,
    build: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> (Result<HostShader, String>, bool) {
    let (made, hit, _) = cached_with(cache, build, container, translate);
    (made, hit)
}

/// The translation of `container` by `build`, from the cache or made and kept
/// there; whether it came from there, and [`switched_of`] when it was made.
fn cached_with(
    cache: &Cache,
    build: &[u8; 32],
    container: &[u8],
    translate: impl Fn(&[u8]) -> Result<HostShader, String> + Send + Sync,
) -> (Result<HostShader, String>, bool, u32) {
    let input = [&build[..], container].concat();
    let converter = Translate {
        translate,
        ran: AtomicBool::new(false),
        made: Mutex::new(None),
    };
    let made = || {
        converter
            .made
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    };
    for _ in 0..2 {
        let path = match cache.get_or_convert(&converter, &input) {
            Ok(path) => path,
            Err(e) => {
                tracing::warn!(error = format!("{e:#}"), "shader cache entry not written");
                break;
            }
        };
        if let Some((shader, switched)) = made() {
            MISSES.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(path = %path.display(), "shader translated and cached");
            return (shader, false, switched);
        }
        if let Some((shader, switched)) = crate::read_file(&path).ok().and_then(|b| decode_entry(&b)) {
            let hit = !converter.ran.load(Ordering::Relaxed);
            let (counter, what) = if hit {
                (&HITS, "from the cache")
            } else {
                (&MISSES, "translated and cached")
            };
            counter.fetch_add(1, Ordering::Relaxed);
            tracing::debug!(path = %path.display(), "shader {what}");
            return (shader, hit, switched);
        }
        tracing::debug!(path = %path.display(), "unreadable shader cache entry; translating again");
        let _ = std::fs::remove_file(&path);
    }
    MISSES.fetch_add(1, Ordering::Relaxed);
    // A translation whose entry could not be written is not made again.
    let (shader, switched) = made().unwrap_or_else(|| {
        let shader = (converter.translate)(container);
        let switched = switched_of(&shader);
        (shader, switched)
    });
    (shader, false, switched)
}

const MAGIC: &[u8; 4] = b"VSH2";
#[cfg(any(windows, test))]
const LINKED_MAGIC: &[u8; 4] = b"VSL1";
/// A container that does not translate: the reason follows.
const REFUSED: &[u8; 4] = b"VSHE";
const STAGES: [HwStage; 8] = [
    HwStage::Ls,
    HwStage::Hs,
    HwStage::Es,
    HwStage::Gs,
    HwStage::Vs,
    HwStage::Ps,
    HwStage::Ms,
    HwStage::Cs,
];

fn root_code(r: RootType) -> u32 {
    match r {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(x) => 6 + x,
    }
}

fn root_type(code: u32) -> RootType {
    match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        x => RootType::Other(x - 6),
    }
}

/// Little-endian words and length-prefixed lists; a refusal is its
/// reason's text.
fn encode(translation: &Result<HostShader, String>) -> Vec<u8> {
    match translation {
        Ok(s) => encode_host(s),
        Err(reason) => [REFUSED.as_slice(), reason.as_bytes()].concat(),
    }
}

fn encode_host(s: &HostShader) -> Vec<u8> {
    // Every field by name: a field added to `HostShader` must be added here
    // (and to `decode`).
    let HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        root_srv_bytes,
        memory,
        memory_writes,
        view_addresses,
        heap,
        heap_writes,
        uav_writes,
        view_marks,
        host_reads,
        heap_uses,
    } = s;
    let mut out = MAGIC.to_vec();
    let word = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    let stage = STAGES.iter().position(|x| x == stage).unwrap_or(0) as u32;
    word(&mut out, stage);
    word(&mut out, dxil.len() as u32);
    out.extend(dxil);
    word(&mut out, user_data.len() as u32);
    for u in user_data {
        for v in [u.index, u32::from(u.slot), root_code(u.root), u.dword] {
            word(&mut out, v);
        }
    }
    word(&mut out, samplers.len() as u32);
    for sampler in samplers {
        for &v in sampler {
            word(&mut out, v);
        }
    }
    word(&mut out, static_samplers.len() as u32);
    for t in static_samplers {
        let [u, v, w] = t.address;
        let words = [
            t.filter,
            u,
            v,
            w,
            t.mip_lod_bias.to_bits(),
            t.max_anisotropy,
            t.comparison,
            t.border,
            t.min_lod.to_bits(),
            t.max_lod.to_bits(),
        ];
        for v in words {
            word(&mut out, v);
        }
    }
    for slots in [root_cbvs, root_srvs, root_uavs] {
        word(&mut out, slots.len() as u32);
        out.extend(slots);
    }
    word(&mut out, root_srv_bytes.len() as u32);
    for &(slot, end) in root_srv_bytes {
        word(&mut out, u32::from(slot));
        word(&mut out, end);
    }
    word(
        &mut out,
        u32::from(*memory)
            | u32::from(*memory_writes) << 1
            | u32::from(*view_addresses) << 2
            | u32::from(*heap) << 3
            | u32::from(*heap_writes) << 4
            | u32::from(*view_marks) << 5
            | u32::from(*uav_writes) << 6,
    );
    // mac (prep115): the read marks the host sets at a draw.
    word(&mut out, host_reads.len() as u32);
    for program in host_reads.iter() {
        word(&mut out, program.len() as u32);
        for &w in program {
            word(&mut out, w);
        }
    }
    // mac (`VICTORY_LIGHT_SETS`): the heap resources, after a word of their own; none (without the
    // switch), nothing: an entry is then what it was, byte for byte.
    if !heap_uses.is_empty() {
        out.extend(HEAP_USES);
        word(&mut out, heap_uses.len() as u32);
        for u in heap_uses.iter() {
            word(&mut out, u32::from(u.unordered) | u32::from(u.written) << 1 | u32::from(u.texture) << 2);
            word(&mut out, u.programs.len() as u32);
            for program in &u.programs {
                word(&mut out, program.len() as u32);
                for &w in program {
                    word(&mut out, w);
                }
            }
            word(&mut out, u.stop.len() as u32);
            out.extend(u.stop.as_bytes());
        }
    }
    out
}

/// What the heap resources of `VICTORY_LIGHT_SETS` follow in an entry.
const HEAP_USES: &[u8; 4] = b"VSHU";

fn decode(bytes: &[u8]) -> Option<Result<HostShader, String>> {
    struct Reader<'a>(&'a [u8]);
    impl<'a> Reader<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let (head, rest) = self.0.split_at_checked(n)?;
            self.0 = rest;
            Some(head)
        }
        fn word(&mut self) -> Option<u32> {
            Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
        }
        fn list(&mut self) -> Option<Vec<u8>> {
            let n = self.word()? as usize;
            Some(self.take(n)?.to_vec())
        }
    }
    if let Some(reason) = bytes.strip_prefix(REFUSED) {
        return Some(Err(String::from_utf8(reason.to_vec()).ok()?));
    }
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return None;
    }
    let stage = *STAGES.get(r.word()? as usize)?;
    let dxil = r.list()?;
    let n = r.word()? as usize;
    let mut user_data = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        user_data.push(UserData {
            index: r.word()?,
            slot: u8::try_from(r.word()?).ok()?,
            root: root_type(r.word()?),
            dword: r.word()?,
        });
    }
    let n = r.word()? as usize;
    let mut samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        samplers.push([r.word()?, r.word()?, r.word()?, r.word()?]);
    }
    let n = r.word()? as usize;
    let mut static_samplers = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        static_samplers.push(StaticSampler {
            filter: r.word()?,
            address: [r.word()?, r.word()?, r.word()?],
            mip_lod_bias: f32::from_bits(r.word()?),
            max_anisotropy: r.word()?,
            comparison: r.word()?,
            border: r.word()?,
            min_lod: f32::from_bits(r.word()?),
            max_lod: f32::from_bits(r.word()?),
        });
    }
    let root_cbvs = r.list()?;
    let root_srvs = r.list()?;
    let root_uavs = r.list()?;
    let n = r.word()? as usize;
    let mut root_srv_bytes = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        root_srv_bytes.push((u8::try_from(r.word()?).ok()?, r.word()?));
    }
    let memory = r.word()?;
    let n = r.word()? as usize;
    let mut host_reads = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        let len = r.word()? as usize;
        host_reads.push((0..len.min(4096)).map(|_| r.word()).collect::<Option<Vec<u32>>>()?);
    }
    let mut heap_uses = Vec::new();
    if r.0.starts_with(HEAP_USES) {
        r.take(4)?;
        let n = r.word()? as usize;
        for _ in 0..n.min(1 << 16) {
            let bits = r.word()?;
            let m = r.word()? as usize;
            let mut programs = Vec::with_capacity(m.min(64));
            for _ in 0..m {
                let len = r.word()? as usize;
                programs.push((0..len.min(4096)).map(|_| r.word()).collect::<Option<Vec<u32>>>()?);
            }
            let len = r.word()? as usize;
            let stop = String::from_utf8(r.take(len)?.to_vec()).ok()?;
            heap_uses.push(victory_shader::emit::HeapUse { programs, unordered: bits & 1 != 0, written: bits & 2 != 0, texture: bits & 4 != 0, stop });
        }
    }
    r.0.is_empty().then_some(Ok(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        root_srv_bytes,
        memory: memory & 1 != 0,
        memory_writes: memory & 2 != 0,
        view_addresses: memory & 4 != 0,
        heap: memory & 8 != 0,
        heap_writes: memory & 16 != 0,
        view_marks: memory & 32 != 0,
        uav_writes: memory & 64 != 0,
        host_reads: std::sync::Arc::new(host_reads),
        heap_uses: std::sync::Arc::new(heap_uses),
    }))
}

#[cfg(any(windows, test))]
fn encode_linked(translation: &Result<(HostShader, Option<HostShader>), String>) -> Vec<u8> {
    let (ms, ps) = match translation {
        Ok(pair) => pair,
        Err(reason) => return [REFUSED.as_slice(), reason.as_bytes()].concat(),
    };
    let ms_bytes = encode_host(ms);
    let ps_bytes = ps.as_ref().map(encode_host);
    let mut out = Vec::with_capacity(
        4 + 4 + ms_bytes.len() + 1 + ps_bytes.as_ref().map_or(0, |b| 4 + b.len()),
    );
    out.extend_from_slice(LINKED_MAGIC);
    out.extend_from_slice(&(ms_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&ms_bytes);
    match ps_bytes {
        Some(b) => {
            out.push(1);
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(&b);
        }
        None => out.push(0),
    }
    out
}

#[cfg(any(windows, test))]
fn decode_linked(bytes: &[u8]) -> Option<Result<(HostShader, Option<HostShader>), String>> {
    if let Some(reason) = bytes.strip_prefix(REFUSED) {
        return Some(Err(String::from_utf8(reason.to_vec()).ok()?));
    }
    let rest = bytes.strip_prefix(LINKED_MAGIC)?;
    let (len, rest) = rest.split_at_checked(4)?;
    let ms_len = u32::from_le_bytes(len.try_into().ok()?) as usize;
    let (ms_raw, rest) = rest.split_at_checked(ms_len)?;
    let ms = decode(ms_raw)?.ok()?;
    let (&has_ps, rest) = rest.split_first()?;
    let (ps, rest) = match has_ps {
        0 => (None, rest),
        1 => {
            let (len, rest) = rest.split_at_checked(4)?;
            let ps_len = u32::from_le_bytes(len.try_into().ok()?) as usize;
            let (ps_raw, rest) = rest.split_at_checked(ps_len)?;
            (Some(decode(ps_raw)?.ok()?), rest)
        }
        _ => return None,
    };
    rest.is_empty().then_some(Ok((ms, ps)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the translations (this run's settings) of the programs
    /// `VICTORY_TEST_DUMP_LIST` names (16-digit hashes, commas), from
    /// `VICTORY_TEST_DUMP_DIR` (`<hash>.<stage>.cdxil`,
    /// `VICTORY_TEST_DUMP_STAGE`, else compute), to
    /// `VICTORY_TEST_DUMP_OUT` as bitcode for `llvm-dis`.
    #[cfg(windows)]
    #[test]
    #[ignore = "a tool: needs VICTORY_TEST_DUMP_LIST, _DIR, _OUT"]
    fn dump_translations() {
        let Ok(list) = std::env::var("VICTORY_TEST_DUMP_LIST") else { return };
        let [from, to] = ["DIR", "OUT"].map(|n| std::env::var(format!("VICTORY_TEST_DUMP_{n}")).expect(n));
        let stage = std::env::var("VICTORY_TEST_DUMP_STAGE").unwrap_or("compute".into());
        for hash in list.split(',') {
            let c = std::fs::read(std::path::Path::new(&from).join(format!("{hash}.{stage}.cdxil"))).expect(hash);
            assert_eq!(&blake3::hash(&c).to_hex()[..16], hash, "the title's hash");
            let host = host_shader_with(&c, runtime_options()).0.expect(hash);
            let at = host.dxil.windows(4).position(|w| w == b"BC\xC0\xDE").expect("bitcode");
            std::fs::write(std::path::Path::new(&to).join(format!("{hash}.bc")), &host.dxil[at..]).expect("written");
            std::fs::write(std::path::Path::new(&to).join(format!("{hash}.dxil")), &host.dxil).expect("written");
        }
    }

    /// Writes the translations (this run's settings) of every program of
    /// `VICTORY_TEST_DUMP_DIR` of stage `VICTORY_TEST_DUMP_STAGE` (compute)
    /// to `VICTORY_TEST_DUMP_OUT`, as [`dump_translations`] does those of a
    /// list (`<hash>.dxil`, `<hash>.bc`), on nine threads. A program whose
    /// files are there already is left (a run cut short goes on); the ones
    /// not translated are listed with why in `failed.<stage>.txt` there.
    #[cfg(windows)]
    #[test]
    #[ignore = "a tool: needs VICTORY_TEST_DUMP_DIR, _OUT"]
    fn dump_all_translations() {
        let stage = std::env::var("VICTORY_TEST_DUMP_STAGE").unwrap_or("compute".into());
        let ending = format!(".{stage}.cdxil");
        let [from, to] = ["DIR", "OUT"].map(|n| std::env::var(format!("VICTORY_TEST_DUMP_{n}")).expect(n));
        let to = std::path::Path::new(&to);
        let files: Vec<_> = std::fs::read_dir(&from).expect("the folder").flatten().map(|f| f.path()).filter(|p| p.to_string_lossy().ends_with(&ending)).collect();
        let (next, written, there) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
        let failed = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..9 {
                let work = || {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed) as usize) {
                        let name = path.file_name().unwrap().to_string_lossy()[..16].to_owned();
                        if to.join(format!("{name}.dxil")).exists() {
                            there.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        let c = std::fs::read(path).expect("read");
                        if blake3::hash(&c).to_hex()[..16] != name {
                            failed.lock().unwrap().push(format!("{name}: the file is not of this hash"));
                            continue;
                        }
                        match host_shader_with(&c, runtime_options()).0 {
                            Ok(host) => {
                                if let Some(at) = host.dxil.windows(4).position(|w| w == b"BC\xC0\xDE") {
                                    std::fs::write(to.join(format!("{name}.bc")), &host.dxil[at..]).expect("written");
                                }
                                std::fs::write(to.join(format!("{name}.dxil")), &host.dxil).expect("written");
                                written.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(why) => failed.lock().unwrap().push(format!("{name}: {why:?}")),
                        }
                    }
                };
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).expect("a thread");
            }
        });
        let mut failed = failed.into_inner().unwrap();
        failed.sort();
        std::fs::write(to.join(format!("failed.{stage}.txt")), failed.join("\n") + "\n").expect("written");
        println!(
            "dump_all_translations: of {} {stage} programs {} written, {} were there, {} not translated",
            files.len(),
            written.into_inner(),
            there.into_inner(),
            failed.len()
        );
    }

    /// Writes the translations (this run's settings) of every program of
    /// `VICTORY_TEST_DUMP_DIR` of stage `VICTORY_TEST_DUMP_STAGE` (compute)
    /// that `VICTORY_TEST_DUMP_WHICH` changes (`rcp`: `Options::rcp_fast`;
    /// `loops`: `Options::loop_constants`; `nofence`: `Options::own_reads`;
    /// `slots`: `Options::halves_site_slots`; `copies`:
    /// `Options::halves_walk_copies`; `med3`: `Options::med3_nan`;
    /// `gather`: `Options::gather_clamp`; `class`: `Options::class_bits`;
    /// `chains`: `Options::number_chains`; `lamps`: `Options::own_lamps`;
    /// `guards`: `Options::guard_chains`;
    /// `nearest`: `Options::f16_nearest`; `guard_all`:
    /// `Options::store_guard_all`), without it to
    /// `VICTORY_TEST_DUMP_OUT`\0 and with it to \1, for `codesize.m`: the
    /// list of `crate::mac_switches::RCP_EXACT` is made from what they compile
    /// to.
    #[cfg(windows)]
    #[test]
    #[ignore = "a tool: needs VICTORY_TEST_DUMP_DIR, _OUT"]
    fn dump_both_ways() {
        let ending = format!(".{}.cdxil", std::env::var("VICTORY_TEST_DUMP_STAGE").unwrap_or("compute".into()));
        let which = std::env::var("VICTORY_TEST_DUMP_WHICH").unwrap_or("rcp".into());
        let only = std::env::var("VICTORY_TEST_DUMP_LIST").ok();
        // (One takes minutes: f133e35efed2a48a, 93 s on every core in a run.)
        let skip = std::env::var("VICTORY_TEST_DUMP_SKIP").unwrap_or_default();
        let [from, to] = ["DIR", "OUT"].map(|n| std::env::var(format!("VICTORY_TEST_DUMP_{n}")).expect(n));
        let files: Vec<_> = std::fs::read_dir(&from).expect("the folder").flatten().map(|f| f.path()).filter(|p| p.to_string_lossy().ends_with(&ending)).collect();
        let (next, changed, failed) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
        std::thread::scope(|s| {
            for _ in 0..9 {
                let work = || {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed) as usize) {
                        let c = std::fs::read(path).expect("read");
                        let name = path.file_name().unwrap().to_string_lossy()[..16].to_owned();
                        if only.as_ref().is_some_and(|o| !o.contains(&name)) || skip.contains(&name) {
                            continue;
                        }
                        println!("begins {name}");
                        let made = [false, true].map(|with| {
                            println!("{name} {with}");
                            // (Its own switches too, but the lists of these two.)
                            let base = options_of(&c, runtime_options());
                            let options = match which.as_str() {
                                "loops" => victory_shader::emit::Options { loop_constants: with && !base.store_guard, ..base },
                                "nofence" => victory_shader::emit::Options { own_reads: with, ..base },
                                "slots" => victory_shader::emit::Options { halves_site_slots: with, ..base },
                                "copies" => victory_shader::emit::Options { halves_walk_copies: with, ..base },
                                "contract" => victory_shader::emit::Options { contract: with, ..base },
                                "loose" => victory_shader::emit::Options { loose: with, ..base },
                                "clean" => victory_shader::emit::Options { shader_clean: if with { crate::mac_switches::shader_clean() } else { 0 }, ..base },
                                "pairs" => victory_shader::emit::Options { lane_pairs: with, ..base },
                                "rcp" => victory_shader::emit::Options { rcp_fast: with, ..base },
                                "med3" => victory_shader::emit::Options { med3_nan: with, ..base },
                                "gather" => victory_shader::emit::Options { gather_clamp: with, ..base },
                                "class" => victory_shader::emit::Options { class_bits: with, ..base },
                                "chains" => victory_shader::emit::Options { number_chains: with, ..base },
                                "lamps" => victory_shader::emit::Options { own_lamps: with, ..base },
                                "guards" => victory_shader::emit::Options { guard_chains: with, ..base },
                                "nearest" => victory_shader::emit::Options { f16_nearest: with, f16_unbounded: crate::mac_switches::F16_UNBOUNDED.contains(&&*name), ..base },
                                // (`VICTORY_METAL_NOBOUNDS_ALL`'s translation; the second is built without bounds checks.)
                                "guard_all" => victory_shader::emit::Options { store_guard: with || base.store_guard, store_guard_all: with, ..base },
                                other => panic!("VICTORY_TEST_DUMP_WHICH={other}"),
                            };
                            victory_shader::emit::translate_with(&c, options).map(|h| h.dxil)
                        });
                        println!("ends {name}");
                        match made {
                            [Ok(exact), Ok(fast)] if exact != fast => {
                                changed.fetch_add(1, Ordering::Relaxed);
                                for (k, dxil) in [exact, fast].iter().enumerate() {
                                    std::fs::write(std::path::Path::new(&to).join(k.to_string()).join(format!("{name}.dxil")), dxil).expect("written");
                                }
                            }
                            [Ok(_), Ok(_)] => {}
                            _ => {
                                failed.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                };
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).expect("a thread");
            }
        });
        println!("dump_both_ways: of {} programs {} change, {} are not translated", files.len(), changed.into_inner(), failed.into_inner());
    }

    /// The vertex programs of rectangle lists `VICTORY_TEST_DUMP_LIST` names,
    /// of `VICTORY_TEST_DUMP_DIR`, translated both ways of
    /// `VICTORY_METAL_RECT_VERTEX` and drawn over made-up tiles: each picture
    /// by the geometry program and by the vertex program, to the bit
    /// (`crate::metal::tests::rectangles_drawn_both_ways`).
    #[cfg(windows)]
    #[test]
    #[ignore = "a tool: needs VICTORY_TEST_DUMP_LIST, _DIR"]
    fn rectangle_programs_draw_the_same_both_ways() {
        let [list, from] = ["LIST", "DIR"].map(|n| std::env::var(format!("VICTORY_TEST_DUMP_{n}")).expect(n));
        let (mut same, mut left) = (0, Vec::new());
        for hash in list.split(',') {
            let c = std::fs::read(std::path::Path::new(&from).join(format!("{hash}.vertex.cdxil"))).expect(hash);
            let [plain, whole] = [false, true].map(|rect_vertices| {
                let options = victory_shader::emit::Options { rect_vertices, ..options_of(&c, runtime_options()) };
                victory_shader::emit::translate_with(&c, options).expect("translated")
            });
            if plain.dxil == whole.dxil {
                println!("{hash}: not a program for it");
                left.push(hash);
                continue;
            }
            let drawn = crate::metal::tests::rectangles_drawn_both_ways(hash, &plain, &whole);
            println!("{hash}: the same, pixels drawn {drawn:?}");
            assert!(drawn.iter().any(|&n| n > 1000), "{hash}: nothing to compare");
            same += 1;
        }
        println!("rectangle programs: {same} draw the same both ways, left as they are {left:?}");
    }

    /// The rounds are on wherever the locks are, `VICTORY_ATOMIC_LOCK_ROUNDS=0`
    /// turns them off, and without the locks there are none (#240).
    #[test]
    fn lock_rounds_are_on_with_the_locks_unless_turned_off() {
        assert!(rounds_on(true, None), "on by default with the locks");
        assert!(rounds_on(true, Some("1")), "the old opt-in still works");
        assert!(!rounds_on(true, Some("0")), "0 goes back to the turns");
        assert!(!rounds_on(false, None), "no rounds without the locks");
        assert!(!rounds_on(false, Some("1")), "nor when asked for");
    }

    /// `VICTORY_BVH_MISS` changes the translation, so the cache keys on it;
    /// off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_bvh_miss() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { bvh_miss: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { bvh_miss: false, ..off }));
    }

    /// `VICTORY_DESCRIPTOR_AS_DATA` changes the translation, so the cache
    /// keys on it; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_descriptor_as_data() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { descriptor_as_data: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let bvh = victory_shader::emit::Options { bvh_miss: true, ..off };
        assert_ne!(translation_build(bvh), translation_build(victory_shader::emit::Options { descriptor_as_data: true, ..bvh }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { descriptor_as_data: false, ..off }));
    }

    /// `Options::rcp_fast` on the title's own programs: it changes compute
    /// and pixel ones, and no mesh or vertex program, nor a mesh program's
    /// compute form.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs VICTORY_TEST_DUMP_DIR"]
    fn fast_reciprocals_leave_programs_of_positions_alone() {
        use victory_shader::emit::{Options, translate_with};
        let dir = std::env::var("VICTORY_TEST_DUMP_DIR").expect("the folder");
        let mut changed = std::collections::BTreeMap::<String, [usize; 2]>::new();
        let mut files: Vec<_> = std::fs::read_dir(dir).expect("the folder").flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "cdxil")).collect();
        files.sort();
        for path in files.iter().step_by(12) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let stage = name.split('.').nth(1).unwrap_or_default().to_owned();
            let c = std::fs::read(path).expect("read");
            if c.len() > 40_000 {
                continue; // (the large ones take long)
            }
            for pull in if stage == "mesh" { vec![false, true] } else { vec![false] } {
                let of = |rcp_fast| translate_with(&c, Options { rcp_fast, mesh_pull: pull, ..Options::default() }).map(|h| h.dxil);
                if let (Ok(exact), Ok(fast)) = (of(false), of(true)) {
                    changed.entry(stage.clone()).or_default()[usize::from(exact != fast)] += 1;
                }
            }
        }
        println!("by stage, the same and changed: {changed:?}");
        assert!(changed["compute"][1] > 0 && changed["pixel"][1] > 0);
        assert!(changed["mesh"][0] > 0 && changed["mesh"][1] + changed["vertex"][1] == 0);
    }

    /// `VICTORY_NOFENCE` changes translations, so the cache keys on it; off,
    /// the key is the one without it.
    #[test]
    fn the_cache_keys_on_first_reads_of_written_textures() {
        use victory_shader::emit::Options;
        let off = Options::default();
        assert_ne!(translation_build(off), translation_build(Options { own_reads: true, ..off }));
        assert_eq!(translation_build(off), translation_build(Options { own_reads: false, ..off }));
        // And `VICTORY_METAL_RECT_VERTEX`.
        assert_ne!(translation_build(off), translation_build(Options { rect_vertices: true, ..off }));
        // And `VICTORY_MODEL_FADE`.
        assert_ne!(translation_build(off), translation_build(Options { quad_mask: true, ..off }));
    }

    /// `VICTORY_METAL_PULL_OWN_CHECKS` changes a mesh program's compute form
    /// alone, so the cache keys on it there; off, and for every other
    /// program, the key is the one without it.
    #[test]
    fn the_cache_keys_on_own_checks_of_compute_forms_alone() {
        use victory_shader::emit::Options;
        let other = Options::default();
        let pulled = Options { mesh_pull: true, mesh_pull_once: true, ..other };
        let on = |o| translation_build(Options { mesh_pull_own_checks: true, ..o });
        assert_ne!(translation_build(pulled), on(pulled));
        assert_eq!(translation_build(pulled), translation_build(Options { mesh_pull_own_checks: false, ..pulled }));
        assert_eq!(translation_build(other), on(other));
    }

    /// `VICTORY_RCP_FAST` and `VICTORY_LOOP_CONSTANTS` change translations, so
    /// the cache keys on each; off, the key is the one without them.
    #[test]
    fn the_cache_keys_on_fast_reciprocals_and_loop_constants() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let [rcp, loops] = [Options { rcp_fast: true, ..off }, Options { loop_constants: true, ..off }];
        let both = Options { loop_constants: true, ..rcp };
        let keys = [off, rcp, loops, both].map(translation_build);
        assert!((0..4).all(|a| (0..a).all(|b| keys[a] != keys[b])));
        assert_eq!(keys[0], translation_build(Options { rcp_fast: false, loop_constants: false, ..off }));
    }

    /// `VICTORY_CLASS_BITS` changes translations, so the cache keys on it;
    /// off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_class_bits() {
        use victory_shader::emit::Options;
        let off = Options::default();
        assert_ne!(translation_build(off), translation_build(Options { class_bits: true, ..off }));
        assert_eq!(translation_build(off), translation_build(Options { class_bits: false, ..off }));
    }

    /// `VICTORY_NUMBER_CHAINS` changes translations, so the cache keys on it,
    /// apart from every other switch; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_number_chains() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let on = translation_build(Options { number_chains: true, ..off });
        assert_ne!(translation_build(off), on);
        assert_ne!(translation_build(Options { class_bits: true, ..off }), on);
        assert_eq!(translation_build(off), translation_build(Options { number_chains: false, ..off }));
    }

    /// `VICTORY_OWN_LAMPS`: the same.
    #[test]
    fn the_cache_keys_on_own_lamps() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let on = translation_build(Options { own_lamps: true, ..off });
        assert_ne!(translation_build(off), on);
        assert_ne!(translation_build(Options { number_chains: true, ..off }), on);
        assert_eq!(translation_build(off), translation_build(Options { own_lamps: false, ..off }));
    }

    /// `VICTORY_GUARD_CHAINS`: the same.
    #[test]
    fn the_cache_keys_on_guard_chains() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let on = translation_build(Options { guard_chains: true, ..off });
        assert_ne!(translation_build(off), on);
        assert_ne!(translation_build(Options { own_lamps: true, ..off }), on);
        assert_eq!(translation_build(off), translation_build(Options { guard_chains: false, ..off }));
    }

    /// A console container of a compute program that ends at once, whose
    /// packet's hash words are `salt` (an `ACCC` part, `victory_shader::native`).
    #[cfg(windows)]
    fn empty_compute(salt: u32) -> Vec<u8> {
        let words = |w: &[u32]| w.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        // Packet (one thread a group, wave32), code (s_endpgm), metadata.
        let entries = [(0, words(&[salt, 0, 0, 1 | 1 << 16, 1 | 0x10 << 16, 0, 0])), (6, words(&[0xbf81_0000])), (7, words(&[0x403, 4, 1, 0, 0, 0]))];
        let mut at = 0x10 + 16 * entries.len() as u32;
        let mut part = [b"FSPX".to_vec(), words(&[1, entries.len() as u32, 0])].concat();
        for (kind, bytes) in &entries {
            part.extend(words(&[*kind, at, bytes.len() as u32, 0]));
            at += bytes.len() as u32;
        }
        part.extend(entries.into_iter().flat_map(|e| e.1));
        let mut container = [b"DXBC".to_vec(), vec![0; 16], words(&[1, 36 + 8 + part.len() as u32, 1, 36])].concat();
        container.extend([b"ACCC".to_vec(), words(&[part.len() as u32]), part].concat());
        container
    }

    /// The warm-up (`victory translate --cache`, [`host_shader`]) looks a
    /// program up under the key the title's pipeline does, whatever its stage:
    /// with each of the profiles, as they are and with every screen effect out
    /// and every newer switch on. A process for each, as switches are read once.
    #[cfg(windows)]
    #[test]
    fn the_warm_up_keys_programs_as_the_title_does() {
        const CHILD: &str = "VICTORY_TEST_WARM_KEYS";
        let name = "shader_cache::tests::the_warm_up_keys_programs_as_the_title_does";
        if std::env::var_os(CHILD).is_none() {
            let main = include_str!("../../../tools/macos/profile-zverdvd.txt");
            let over = [("max", ""), ("eff", include_str!("../../../tools/macos/zverdvd/play-now.txt")), ("eco", include_str!("../../../tools/macos/profile-zverdvd_eco.txt"))];
            let effects = ["VIGNETTE", "DARK_EDGES", "DOF", "HEAT_HAZE"].map(|e| format!("VICTORY_POSTFX_{e}"));
            for (profile, over) in over {
                for newer in [false, true] {
                    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
                    child.args(["--exact", name, "--nocapture"]);
                    for (set, _) in std::env::vars().filter(|v| v.0.starts_with("VICTORY_")) {
                        child.env_remove(set);
                    }
                    // (The later of two lines wins, as the launch script has it.)
                    for (set, value) in main.lines().chain(over.lines()).filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')) {
                        child.env(set, value);
                    }
                    if newer {
                        child.envs(effects.iter().map(|e| (e.as_str(), "0")));
                        child.envs(victory_shader::emit::switched::NAMES.iter().filter(|n| **n != "VICTORY_FLOAT_LOOSE").map(|n| (*n, "1")));
                    }
                    let out = child.env("VICTORY_GPU", "metal").env(CHILD, if newer { "newer" } else { "as it is" }).output().expect("this test run again");
                    let text = String::from_utf8_lossy(&out.stdout);
                    assert!(out.status.success() && text.contains("1 passed"), "{profile}, newer {newer}: {text}{}", String::from_utf8_lossy(&out.stderr));
                }
            }
            return;
        }
        let newer = std::env::var(CHILD).unwrap() == "newer";
        let key = |container: &[u8], options| *translation_build(options_of(container, options));
        let compute = empty_compute(1);
        assert!(victory_shader::emit::is_compute(&compute));
        for (stage, bytes) in [("compute", &compute[..]), ("compute", &empty_compute(2)), ("pixel", b"a pixel program"), ("mesh", b"a mesh program"), ("vertex", b"a vertex program")] {
            let (kept, full, options) = crate::pipeline::Shader::asked_for(stage, bytes);
            let (container, warm) = as_the_title_asks(bytes);
            assert_eq!(blake3::hash(&container).as_bytes(), &full, "{stage}");
            assert_eq!(key(&container, warm), key(&kept, options), "{stage}");
            // (Each profile builds compute programs without bounds checks: the
            // key that says so is the title's.)
            assert_eq!(warm.store_guard_all, stage == "compute", "{stage}");
            // Effects left out that a program does not carry are not in its key.
            assert_eq!(runtime_options().postfx.any(), newer);
            let none = victory_shader::emit::Options { postfx: Default::default(), ..options };
            assert_eq!(key(&kept, options), key(&kept, none), "{stage}");
            assert!(!newer || [options.number_chains, options.low_or, options.typed_fuse, options.lds_bounds, options.srv_gvn] == [true; 5]);
        }
    }

    /// `VICTORY_LOW_OR`, `VICTORY_TYPED_FUSE`, `VICTORY_LDS_BOUNDS` and
    /// `VICTORY_SRV_GVN`: the same, each and any of them together.
    #[test]
    fn the_cache_keys_on_floridas_passes() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let of = |set: u32| {
            let [low_or, typed_fuse, lds_bounds, srv_gvn] = [1, 2, 4, 8].map(|bit| set & bit != 0);
            *translation_build(Options { low_or, typed_fuse, lds_bounds, srv_gvn, ..off })
        };
        let keys: std::collections::BTreeSet<[u8; 32]> = (0..16).map(of).collect();
        assert_eq!(keys.len(), 16);
        assert_eq!(of(0), *translation_build(off));
        assert!(!keys.contains(translation_build(Options { guard_chains: true, ..off })));
    }

    /// `VICTORY_FIRST_CASCADE`, `VICTORY_LAST_STEP` and `VICTORY_ROOT_POWERS`: the
    /// same.
    #[test]
    fn the_cache_keys_on_larps_ideas() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let of = |set: u32| {
            let [first_cascade, last_step, root_powers] = [1, 2, 4].map(|bit| set & bit != 0);
            *translation_build(Options { first_cascade, last_step, root_powers, ..off })
        };
        let keys: std::collections::BTreeSet<[u8; 32]> = (0..8).map(of).collect();
        assert_eq!(keys.len(), 8);
        assert_eq!(of(0), *translation_build(off));
        assert!(!keys.contains(translation_build(Options { srv_gvn: true, ..off })));
        assert!(!keys.contains(translation_build(Options { barrier_pairs: true, ..off })));
        assert!(!keys.contains(translation_build(Options { norm_products: true, ..off })));
        assert!(!keys.contains(translation_build(Options { decided_selects: true, ..off })));
    }

    /// `VICTORY_DXIL_FAST_MATH`'s two values and `VICTORY_LEGACY_ZERO`.
    #[test]
    fn the_cache_keys_on_fast_floats_and_their_zeros() {
        use victory_shader::emit::{FastFloats, Options};
        let plain = Options { plain_legacy_mul: true, ..Options::default() };
        let of = |fast_floats, legacy_zero| *translation_build(Options { fast_floats, legacy_zero, ..plain });
        let all = [FastFloats::Off, FastFloats::Near, FastFloats::Every].map(|f| [of(f, false), of(f, true)]);
        assert_eq!(all.as_flattened().iter().collect::<std::collections::BTreeSet<_>>().len(), 6);
        assert_eq!(all[0][0], *translation_build(plain));
        // Without the plain product the zeros are there already.
        let off = Options::default();
        assert_eq!(translation_build(off), translation_build(Options { legacy_zero: true, ..off }));
    }

    /// And on `VICTORY_FAR_TREES_FENCE`'s option, which no program has with the
    /// switch off.
    #[test]
    fn the_cache_keys_on_fenced_counts() {
        use victory_shader::emit::Options;
        let off = Options::default();
        for base in [off, Options { srv_gvn: true, ..off }] {
            assert_ne!(translation_build(base), translation_build(Options { fenced_counts: true, ..base }));
            assert_ne!(translation_build(base), translation_build(Options { memory_marks_once: true, ..base }));
            assert_ne!(translation_build(Options { fenced_counts: true, ..base }), translation_build(Options { memory_marks_once: true, ..base }));
            assert_ne!(translation_build(base), translation_build(Options { guarded_work: true, ..base }));
            assert_ne!(translation_build(base), translation_build(Options { joint_arms: true, ..base }));
            assert_ne!(translation_build(base), translation_build(Options { native_constants: true, ..base }));
            assert_ne!(translation_build(base), translation_build(Options { cube_arrays: true, ..base }));
            assert_ne!(translation_build(base), translation_build(Options { quad_slopes: true, ..base }));
            assert_ne!(translation_build(Options { guarded_work: true, ..base }), translation_build(Options { joint_arms: true, ..base }));
            assert_eq!(translation_build(base), translation_build(Options { fenced_counts: false, ..base }));
        }
        let none = options_of(b"no program", Options { quad_swap: true, ..off });
        assert!(!none.fenced_counts && !none.cube_arrays && !none.quad_slopes);
        // (These may be asked for in every program.)
        for (name, on) in [
            ("VICTORY_MEMORY_MARKS_ONCE", none.memory_marks_once),
            ("VICTORY_GUARDED_WORK", none.guarded_work),
            ("VICTORY_JOINT_GUARDS", none.joint_arms),
            ("VICTORY_METAL_CONSTANTS", none.native_constants),
        ] {
            assert!(!on || std::env::var(name).is_ok_and(|v| v == "all"), "{name}");
        }
    }

    /// `VICTORY_F16_NEAREST` changes translations with `VICTORY_F16_HOST`
    /// alone, and so the key.
    #[test]
    fn the_cache_keys_on_the_nearest_half() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let host = Options { f16_host: true, ..off };
        assert_ne!(translation_build(host), translation_build(Options { f16_nearest: true, ..host }));
        assert_eq!(translation_build(off), translation_build(Options { f16_nearest: true, ..off }));
    }

    /// And on `VICTORY_FLOAT_CONTRACT`'s option.
    #[test]
    fn the_cache_keys_on_fused_sums_and_products() {
        use victory_shader::emit::Options;
        let off = Options::default();
        for base in [off, Options { rcp_fast: true, ..off }] {
            assert_ne!(translation_build(base), translation_build(Options { contract: true, ..base }));
            assert_eq!(translation_build(base), translation_build(Options { contract: false, ..base }));
            // `VICTORY_FLOAT_LOOSE`'s is another.
            let loose = translation_build(Options { loose: true, ..base });
            assert_ne!(translation_build(base), loose);
            assert_ne!(translation_build(Options { contract: true, ..base }), loose);
        }
    }

    /// `VICTORY_HALVES_WHOLE_WAVE` changes translations, so the cache keys on
    /// it; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_halves_whole_wave() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { halves_whole_wave: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { halves_whole_wave: false, ..off }));
    }

    /// `VICTORY_SHADER_CLEAN` changes translations, so the cache keys on it
    /// and on which passes; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_shader_clean() {
        let off = victory_shader::emit::Options::default();
        let all = victory_shader::emit::Options { shader_clean: victory_shader::emit::clean::ALL, ..off };
        let dead = victory_shader::emit::Options { shader_clean: victory_shader::emit::clean::DEAD, ..off };
        assert_ne!(translation_build(off), translation_build(all));
        assert_ne!(translation_build(all), translation_build(dead));
        use victory_shader::emit::clean::{ALL, MEET, NEED, SKIPS};
        let with = |passes| translation_build(victory_shader::emit::Options { shader_clean: passes, ..off });
        let keys = [0, ALL, ALL | NEED, ALL | MEET, ALL | NEED | MEET, ALL | NEED | MEET | SKIPS].map(with);
        for (n, k) in keys.iter().enumerate() {
            assert!(!keys[..n].contains(k), "{n}");
        }
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { shader_clean: 0, ..all }));
    }

    /// The whole-wave switch without its LDS part is another translation,
    /// so the cache keys on it; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_halves_whole_wave_no_lds() {
        let on = victory_shader::emit::Options { halves_whole_wave: true, ..Default::default() };
        let no_lds = victory_shader::emit::Options { halves_whole_wave_no_lds: true, ..on };
        assert_ne!(translation_build(on), translation_build(no_lds));
        assert_eq!(translation_build(on), translation_build(victory_shader::emit::Options { halves_whole_wave_no_lds: false, ..on }));
    }

    /// `VICTORY_HALVES_GROUP_SKIP` changes translations, so the cache keys
    /// on it; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_halves_group_skip() {
        let off = victory_shader::emit::Options { halves_whole_wave: true, ..Default::default() };
        let on = victory_shader::emit::Options { halves_group_skip: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { halves_group_skip: false, ..off }));
    }

    /// The form for dispatches counted in threads (`Options::thread_counts`)
    /// is another translation, so the cache keys on it; off, nothing changes.
    #[test]
    fn the_cache_keys_on_thread_counts() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { thread_counts: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { thread_counts: false, ..off }));
    }

    /// Buffer loads of the code's table (`Options::code_table_loads`) change
    /// the translation, so the cache keys on them; off, nothing changes.
    #[test]
    fn the_cache_keys_on_code_table_loads() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { code_table_loads: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { code_table_loads: false, ..off }));
    }

    /// `VICTORY_METAL_NOBOUNDS`'s store guard changes the translation, so the
    /// cache keys on it; off, nothing changes.
    #[test]
    fn the_cache_keys_on_the_store_guard() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { store_guard: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { store_guard: false, ..off }));
    }

    /// Title-memory reads across a page (`Options::cross_page_reads`) change
    /// the translation, so the cache keys on them; off, nothing changes.
    #[test]
    fn the_cache_keys_on_cross_page_reads() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { cross_page_reads: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { cross_page_reads: false, ..off }));
    }

    /// mac: each of the three title-memory parts changes the translation, so
    /// the cache keys on each; off, nothing changes.
    #[test]
    fn the_cache_keys_on_the_memory_fast_parts() {
        let off = victory_shader::emit::Options::default();
        let quiet = victory_shader::emit::Options { memory_quiet: true, ..off };
        let reuse = victory_shader::emit::Options { memory_reuse: true, ..quiet };
        let guard = victory_shader::emit::Options { memory_guard: true, ..off };
        let all = victory_shader::emit::Options { memory_guard: true, ..reuse };
        let keys = [off, quiet, reuse, guard, all].map(translation_build);
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    /// The frame time in place of a constant dword
    /// (`Options::frame_seconds_at`) changes the translation, so the cache
    /// keys on it and on the byte; off, nothing changes.
    #[test]
    fn the_cache_keys_on_frame_seconds() {
        let off = victory_shader::emit::Options::default();
        let on = |at| victory_shader::emit::Options { frame_seconds_at: Some(at), ..off };
        assert_ne!(translation_build(off), translation_build(on(0x3a4)));
        assert_ne!(translation_build(on(0x3a4)), translation_build(on(0x3a8)));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { frame_seconds_at: None, ..off }));
    }

    /// The water's and the fog's fixes (`Options::code_fixes`) change the
    /// translation, so the cache keys on them; each switch asks for its own
    /// programs alone, and with both off none is asked for.
    #[test]
    fn the_code_fixes_are_keyed_and_asked_a_program_at_a_time() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { code_fixes: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let (water, fog, other) = ("24abbd85477b8da6", "022eb4531da1421b", "2dc602192abf6288");
        assert_eq!([water, fog, other].map(|h| code_fix_asked([true, false], h)), [Some("VICTORY_WATER_FIX"), None, None]);
        assert_eq!([water, fog, other].map(|h| code_fix_asked([false, true], h)), [None, Some("VICTORY_FOG_FIX"), None]);
        assert_eq!([water, fog, other].map(|h| code_fix_asked([false, false], h)), [None; 3]);
        assert!(!code_fixes_for(b"any other program"));
    }

    /// Lane-dependent inputs kept out of the values one per console wave
    /// (`Options::halves_uniform_strict`) change translations, so the cache
    /// keys on it; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_halves_uniform_strict() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { halves_uniform_strict: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { halves_uniform_strict: false, ..off }));
    }

    /// f16 results through the host's conversion (`Options::f16_host`)
    /// change translations, so the cache keys on them; off, the key is the
    /// one without.
    #[test]
    fn the_cache_keys_on_f16_host() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { f16_host: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let wide = victory_shader::emit::Options { wide_loads: true, ..off };
        assert_ne!(translation_build(wide), translation_build(victory_shader::emit::Options { f16_host: true, ..wide }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { f16_host: false, ..off }));
    }

    /// First-lane reads of EXEC's first lane (`Options::first_active`) and
    /// fitted mesh counts (`Options::mesh_count_fit`) change translations, so
    /// the cache keys on each; off, the key is the one without.
    #[test]
    fn the_cache_keys_on_first_active_and_mesh_count_fit() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let first = Options { first_active: true, ..off };
        let fit = Options { mesh_count_fit: true, ..off };
        let both = Options { first_active: true, ..fit };
        let keys = [off, first, fit, both].map(translation_build);
        for (i, a) in keys.iter().enumerate() {
            assert!(keys[..i].iter().all(|b| a != b), "{i}");
        }
        assert_eq!(translation_build(off), translation_build(Options { first_active: false, mesh_count_fit: false, ..off }));
    }

    /// Built-in constants of 16-bit sources read as 16-bit numbers
    /// (`Options::f16_const`) change translations, so the cache keys on
    /// them; off, the key is the one without.
    #[test]
    fn the_cache_keys_on_f16_const() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { f16_const: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let host = victory_shader::emit::Options { f16_host: true, ..off };
        assert_ne!(translation_build(host), translation_build(victory_shader::emit::Options { f16_const: true, ..host }));
        assert_ne!(translation_build(host), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { f16_const: false, ..off }));
    }

    /// Typed accesses adding their view's gap (`Options::typed_gap`) change
    /// translations, so the cache keys on them; off, the key is the one
    /// without.
    #[test]
    fn the_cache_keys_on_typed_gap() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { typed_gap: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_ne!(translation_build(on), translation_build(victory_shader::emit::Options { f16_host: true, ..on }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { typed_gap: false, ..off }));
    }

    /// So do typed loads as integers alone (`Options::typed_integer`).
    #[test]
    fn the_cache_keys_on_typed_integer() {
        use victory_shader::emit::Options;
        let off = Options::default();
        let of = |typed_gap, typed_fuse, typed_integer| *translation_build(Options { typed_gap, typed_fuse, typed_integer, ..off });
        let keys: std::collections::BTreeSet<[u8; 32]> = (0..8).map(|n| of(n & 1 != 0, n & 2 != 0, n & 4 != 0)).collect();
        assert_eq!(keys.len(), 8);
        assert_eq!(of(false, false, false), *translation_build(off));
    }

    /// Quad permutations as one quad operation (`Options::quad_swap`)
    /// change translations, so the cache keys on them, apart from the f16
    /// switch's; off, the key is the one without.
    #[test]
    fn the_cache_keys_on_quad_swap() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { quad_swap: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let f16 = victory_shader::emit::Options { f16_host: true, ..off };
        assert_ne!(translation_build(f16), translation_build(on));
        assert_ne!(translation_build(f16), translation_build(victory_shader::emit::Options { quad_swap: true, ..f16 }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { quad_swap: false, ..off }));
    }

    /// The UAV order across 32-lane halves (`Options::halves_order`)
    /// changes translations, so the cache keys on it; off, the key is the
    /// one without it.
    #[test]
    fn the_cache_keys_on_halves_order() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { halves_order: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let strict = victory_shader::emit::Options { halves_uniform_strict: true, ..off };
        assert_ne!(translation_build(strict), translation_build(victory_shader::emit::Options { halves_order: true, ..strict }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { halves_order: false, ..off }));
    }

    /// The float shortcuts (`Options::fast_math`) change translations, so
    /// the cache keys on them; off, the key is the one without them.
    #[test]
    fn the_cache_keys_on_fast_math() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { fast_math: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let ordered = victory_shader::emit::Options { halves_order: true, ..off };
        assert_ne!(translation_build(ordered), translation_build(victory_shader::emit::Options { fast_math: true, ..ordered }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { fast_math: false, ..off }));
    }

    /// A lockstep branch's own slots (`Options::halves_site_slots`) change
    /// translations, so the cache keys on them; off, the key is the one
    /// without them.
    #[test]
    fn the_cache_keys_on_halves_site_slots() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { halves_site_slots: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let first = victory_shader::emit::Options { halves_fast_first: true, ..off };
        assert_ne!(translation_build(first), translation_build(victory_shader::emit::Options { halves_site_slots: true, ..first }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { halves_site_slots: false, ..off }));
    }

    /// The walk through a region's copies (`Options::halves_walk_copies`)
    /// changes translations, so the cache keys on it; off, the key is the one
    /// without it.
    #[test]
    fn the_cache_keys_on_halves_walk_copies() {
        let off = victory_shader::emit::Options { halves_walk: true, ..Default::default() };
        let on = victory_shader::emit::Options { halves_walk_copies: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let sited = victory_shader::emit::Options { halves_site_slots: true, ..off };
        assert_ne!(translation_build(on), translation_build(sited));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { halves_walk_copies: false, ..off }));
    }

    /// Two console lanes to a thread (`Options::lane_pairs`) is another
    /// program, so the cache keys on it; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_lane_pairs() {
        let off = victory_shader::emit::Options { host_wave32: true, halves_site_slots: true, ..Default::default() };
        let on = victory_shader::emit::Options { lane_pairs: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { lane_pairs: false, ..off }));
    }

    /// The first lane handed over at one barrier
    /// (`Options::halves_fast_first`) changes translations, so the cache
    /// keys on it; off, the key is the one without it.
    #[test]
    fn the_cache_keys_on_halves_fast_first() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { halves_fast_first: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let fast = victory_shader::emit::Options { fast_math: true, ..off };
        assert_ne!(translation_build(fast), translation_build(victory_shader::emit::Options { halves_fast_first: true, ..fast }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { halves_fast_first: false, ..off }));
    }

    /// No flush of values that cannot be denormals (`Options::fast_flush`)
    /// changes translations, so the cache keys on it; off, the key is the
    /// one without it.
    #[test]
    fn the_cache_keys_on_fast_flush() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { fast_flush: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        let fast = victory_shader::emit::Options { fast_math: true, ..off };
        assert_ne!(translation_build(fast), translation_build(victory_shader::emit::Options { fast_flush: true, ..fast }));
        assert_eq!(translation_build(off), translation_build(victory_shader::emit::Options { fast_flush: false, ..off }));
    }

    /// Each kind of mark left out (mac, prep115: `VICTORY_READ_MARKS=0`,
    /// `VICTORY_WRITE_MARKS=0`), and read marks left to the host
    /// (`VICTORY_READ_MARKS=host`, `verify`), change translations, so the
    /// cache keys on each apart; both kept in the shader, the key is the
    /// one before the switches.
    #[test]
    fn the_cache_keys_on_the_marks_left_out() {
        let marks = victory_shader::emit::Options { view_marks: true, ..Default::default() };
        let no_read = victory_shader::emit::Options { no_read_marks: true, ..marks };
        let no_write = victory_shader::emit::Options { no_write_marks: true, ..marks };
        let neither = victory_shader::emit::Options { no_read_marks: true, ..no_write };
        let host = victory_shader::emit::Options { host_read_marks: true, ..marks };
        let verify = victory_shader::emit::Options { read_marks_verify: true, ..host };
        let keys = [marks, no_read, no_write, neither, host, verify].map(translation_build);
        for i in 0..keys.len() {
            for j in i + 1..keys.len() {
                assert_ne!(keys[i], keys[j], "{i} and {j}");
            }
        }
        assert_eq!(marks_key(*build(), marks), *build(), "both kept: the key before the switches");
        let lone_verify = victory_shader::emit::Options { read_marks_verify: true, ..marks };
        assert_eq!(translation_build(lone_verify), translation_build(marks), "verify alone is nothing");
    }

    /// `VICTORY_LIGHT_SETS`: the translations made with it are keyed apart;
    /// without it the key is the one before the switch, byte for byte, and
    /// an entry with no heap resources is the bytes it was (nothing after
    /// the host read marks), while one with them comes back with them.
    #[test]
    fn the_cache_keeps_the_light_sets_apart_and_the_rest_as_it_was() {
        let off = victory_shader::emit::Options::default();
        let on = victory_shader::emit::Options { light_sets: true, ..off };
        assert_ne!(translation_build(off), translation_build(on));
        assert_eq!(light_sets_key([5; 32], false), [5; 32], "without the switch, the key it was given");
        assert_ne!(light_sets_key([5; 32], true), [5; 32]);
        // An entry without heap resources ends where the host read marks do.
        let plain = encode_host(&shader());
        let marks: usize = shader().host_reads.iter().map(|p| 4 + 4 * p.len()).sum::<usize>() + 4;
        assert!(!plain.windows(4).any(|w| w == HEAP_USES), "no heap resources' word in an entry without them");
        let tail = &plain[plain.len() - marks..];
        assert_eq!(&tail[..4], &(shader().host_reads.len() as u32).to_le_bytes(), "the host read marks are last");
        assert_eq!(decode(&plain), Some(Ok(shader())));
        // With them: after their word, and back as they went.
        let uses = vec![
            victory_shader::emit::HeapUse { programs: vec![vec![1, 0, 0, 64, 2, 0, 5, 10]], unordered: true, written: true, texture: false, stop: String::new() },
            victory_shader::emit::HeapUse { programs: Vec::new(), unordered: false, written: false, texture: true, stop: "lanes: a loop's value".to_owned() },
        ];
        let with = HostShader { heap_uses: std::sync::Arc::new(uses), ..shader() };
        let bytes = encode_host(&with);
        assert_eq!(&bytes[..plain.len()], plain.as_slice(), "the rest of the entry as it was");
        assert_eq!(&bytes[plain.len()..plain.len() + 4], HEAP_USES);
        assert_eq!(decode(&bytes), Some(Ok(with)));
        // Cut short, it is no entry.
        assert_eq!(decode(&bytes[..bytes.len() - 2]), None);
    }

    fn shader() -> HostShader {
        HostShader {
            stage: HwStage::Ps,
            dxil: b"DXBC and the rest".to_vec(),
            user_data: vec![UserData {
                index: 8,
                slot: 1,
                root: RootType::Table,
                dword: 0,
            }],
            samplers: vec![[0x400, 0xc0_0000, 0x18f0_0000, 0]],
            static_samplers: vec![StaticSampler::from_words([
                0x400,
                0xc0_0000,
                0x18f0_0000,
                0,
            ])],
            root_cbvs: vec![2],
            root_srvs: vec![0, 3],
            root_uavs: vec![4],
            root_srv_bytes: vec![(1, 48), (5, 16384)],
            memory: true,
            memory_writes: true,
            view_addresses: true,
            heap: true,
            heap_writes: true,
            uav_writes: true,
            view_marks: true,
            // mac (prep115): slot 3 + user dword 2, and user dword 9 >> 5.
            host_reads: std::sync::Arc::new(vec![vec![0, 3, 1, 2, 2], vec![1, 9, 0, 5, 9]]),
            heap_uses: Default::default(),
        }
    }

    /// What changed a translation is kept behind it, and one without that is
    /// no entry.
    #[test]
    fn an_entry_says_which_switches_changed_it() {
        let mut bytes = encode(&Ok(shader()));
        assert_eq!(decode_entry(&bytes), None);
        bytes.extend(SWITCHED);
        bytes.extend(5u32.to_le_bytes());
        assert_eq!(decode_entry(&bytes), Some((Ok(shader()), 5)));
        assert_eq!(decode_entry(&bytes[..bytes.len() - 1]), None);
        let refusal = Err("unsupported".to_owned());
        assert_eq!(decode_entry(&encode(&refusal)), Some((refusal, 0)));
    }

    #[test]
    fn translations_come_back_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        let build = [7u8; 32];
        let container = b"a console container".as_slice();
        let runs = AtomicU64::new(0);
        let translate = |_: &[u8]| {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok(shader())
        };
        assert_eq!(
            cached(&cache, &build, container, translate),
            (Ok(shader()), false)
        );
        assert_eq!(
            cached(&cache, &build, container, translate),
            (Ok(shader()), true)
        );
        assert_eq!(runs.load(Ordering::Relaxed), 1, "the second came from disk");

        // Another build translates again.
        assert_eq!(
            cached(&cache, &[8; 32], container, translate).0,
            Ok(shader())
        );
        assert_eq!(runs.load(Ordering::Relaxed), 2);

        // A damaged entry is a miss, translated and stored again.
        for e in walk(dir.path()) {
            std::fs::write(e, b"VSH1 broken").unwrap();
        }
        assert_eq!(
            cached(&cache, &build, container, translate),
            (Ok(shader()), false)
        );
        assert_eq!(runs.load(Ordering::Relaxed), 3);
        assert_eq!(
            cached(&cache, &build, container, translate),
            (Ok(shader()), true)
        );
        assert_eq!(runs.load(Ordering::Relaxed), 3);

        // Refusals are stored with their reason, and not tried again.
        let fails = AtomicU64::new(0);
        let fail = |_: &[u8]| {
            fails.fetch_add(1, Ordering::Relaxed);
            Err::<HostShader, _>("unsupported".to_owned())
        };
        let refused = (Err("unsupported".to_owned()), false);
        assert_eq!(cached(&cache, &build, b"other", fail), refused);
        assert_eq!(cached(&cache, &build, b"other", fail), (refused.0, true));
        assert_eq!(fails.load(Ordering::Relaxed), 1);
    }

    /// A translation whose entry cannot be written (the cache folder is
    /// a file now) is handed back as it was made, not made again.
    #[test]
    fn a_translation_is_made_once_when_its_entry_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("cache");
        let cache = Cache::open(&root).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::write(&root, b"not a folder").unwrap();
        let runs = AtomicU64::new(0);
        let translate = |_: &[u8]| {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok(shader())
        };
        assert_eq!(
            cached(&cache, &[7; 32], b"a container", translate),
            (Ok(shader()), false)
        );
        assert_eq!(runs.load(Ordering::Relaxed), 1);
    }

    /// The key's parts: a change to any of them (the translator's sources,
    /// this file's encoding, the loop limit, the host's wave width) makes
    /// another key, so no entry written before it is read.
    #[test]
    fn the_key_covers_translator_encoding_and_settings() {
        let k = key("0123456789abcdef", b"encoding", 1 << 20, false);
        assert_eq!(k, key("0123456789abcdef", b"encoding", 1 << 20, false));
        assert_ne!(k, key("0123456789abcdee", b"encoding", 1 << 20, false));
        assert_ne!(k, key("0123456789abcdef", b"encoding.", 1 << 20, false));
        assert_ne!(k, key("0123456789abcdef", b"encoding", 1 << 19, false));
        assert_ne!(k, key("0123456789abcdef", b"encoding", 1 << 20, true));
        assert_eq!(
            *build(),
            key(
                victory_shader::SOURCE_HASH,
                ENCODING,
                victory_shader::emit::loop_limit(),
                host_wave32()
            )
        );
        // Half-local reads (`VICTORY_HALVES_LOCAL=1`) and shared LDS in
        // halves (`VICTORY_HALVES_SHARED_LDS=1`) are entries of their own
        // in every combination; off, the key is what it was without them.
        for n in 0..8u8 {
            let (l, b, w) = (n & 1 != 0, n & 2 != 0, n & 4 != 0);
            let keys: std::collections::HashSet<[u8; 32]> =
                [[false, false], [true, false], [false, true], [true, true]]
                    .map(|local| options_key(&k, l, [false; 2], b, w, local))
                    .into();
            assert_eq!(keys.len(), 4);
        }
        let mut narrow = blake3::Hasher::new();
        narrow.update(&k);
        narrow.update(b"narrow waves");
        assert_eq!(
            options_key(&k, false, [false; 2], false, true, [false, false]),
            *narrow.finalize().as_bytes()
        );
        // The encoding part is this file as built.
        assert!(
            std::str::from_utf8(ENCODING)
                .unwrap()
                .contains("fn encode(translation: &Result<HostShader, String>)")
        );
    }

    fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                files.extend(walk(&e.path()));
            } else {
                files.push(e.path());
            }
        }
        files
    }

    #[test]
    fn entries_round_trip_and_reject_damage() {
        let bytes = encode(&Ok(shader()));
        assert_eq!(decode(&bytes), Some(Ok(shader())));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode(&[bytes.as_slice(), &[0]].concat()), None);
        assert_eq!(decode(b"VSH0"), None);
        let refusal = Err("GFX10 code at 0x10: x is not supported".to_owned());
        assert_eq!(decode(&encode(&refusal)), Some(refusal));
        assert_eq!(decode(&[b"VSHE".as_slice(), &[0xff]].concat()), None);
    }

    #[test]
    fn linked_translations_round_trip_and_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path()).unwrap();
        let mut ms = shader();
        ms.stage = HwStage::Ms;
        let ps = shader();

        let bytes = encode_linked(&Ok((ms.clone(), Some(ps.clone()))));
        assert_eq!(decode_linked(&bytes), Some(Ok((ms.clone(), Some(ps.clone())))));
        assert_eq!(decode_linked(&bytes[..bytes.len() - 1]), None);
        assert_eq!(decode_linked(&encode_linked(&Ok((ms.clone(), None)))), Some(Ok((ms.clone(), None))));

        let runs = AtomicU64::new(0);
        let translate = || {
            runs.fetch_add(1, Ordering::Relaxed);
            Ok((ms.clone(), Some(ps.clone())))
        };
        let key_a = linked_key(&[7; 32], &[1; 32], Some(&[2; 32]), 0);
        assert_eq!(cached_linked(&cache, &key_a, translate).1, false);
        assert_eq!(cached_linked(&cache, &key_a, translate).1, true);
        assert_eq!(runs.load(Ordering::Relaxed), 1);
        assert_ne!(key_a, linked_key(&[7; 32], &[1; 32], Some(&[2; 32]), 1));
        assert_ne!(key_a, linked_key(&[7; 32], &[1; 32], None, 0));
    }
}
