//! Runs a title's original x86-64 code natively, inside our process.
//!
//! Xbox Series X|S executables are x86-64 PE32+ images built for a Zen 2
//! CPU, so the machine code needs no translation. What differs is the
//! platform underneath, so the loader's job is to:
//!
//! 1. [`prepare()`] a lightly patched copy of the image (pure, portable): mark
//!    it as a DLL, remove its entry point and import directory, and detach
//!    its TLS callbacks, so the Windows loader maps it, relocates it,
//!    allocates its static TLS and registers its unwind tables, but runs
//!    none of its code and resolves none of its imports;
//! 2. load that copy as a real module (debuggers, profilers, crash dumps
//!    and stack walks all see it); this step is Windows-only;
//! 3. map the DLLs the title ships beside it the same way
//!    (`load_title_dlls`);
//! 4. bind every import ourselves through an [`ImportResolver`], our
//!    runtime (`victory-hle`), the host or the title's DLLs, and route
//!    anything unresolved to a generated stub that reports exactly what
//!    was called;
//! 5. initialise the title's DLLs, then run TLS callbacks and the entry
//!    point on a thread with the stack size the image asks for; from then
//!    on, pass every thread start and end on to the attached images.

// The native ARM64 build of the program (ARM64EC): what is x86-64 assembly here is left out of it, and what served that alone
// is then unused.
#![cfg_attr(not(target_arch = "x86_64"), allow(dead_code, unused_imports, unused_macros))]

/// What a switch says in a build that is not x86-64 when it is asked for and its code is x86-64 assembly, which that build
/// does not have: nothing is placed. `None` where it is not asked for (unset, empty or 0).
#[cfg(all(windows, not(target_arch = "x86_64")))]
pub(crate) fn x86_only(switch: &str, value: Option<&str>) -> Option<String> {
    let asked = value.map(str::trim).filter(|v| !v.is_empty() && *v != "0")?;
    Some(format!("NOT placed ({switch}={asked}): its code is x86-64 assembly, which the native ARM64 build of the program does not have"))
}

/// mac, the native ARM64 build of the program alone (and the tests of its bytes): small pieces of x86-64 code of ours in
/// executable memory, where the x86-64 build has a routine in assembly.
#[cfg(any(all(windows, target_arch = "arm64ec"), all(test, windows)))]
pub mod x86_stub;
/// mac: the x86-64 routines the native ARM64 build keeps as bytes (the recording threads'), and their placing. The
/// x86-64 build has them in assembly and uses this in its tests alone.
#[cfg(windows)]
#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
pub mod x86_blob;
// mac, a test alone: a call from x86-64 code into a native function keeps xmm6 to xmm15 whole.
#[cfg(all(test, windows))]
mod kept_registers;

pub mod amd;
pub mod async_compute;
#[cfg(windows)]
mod crash;
pub mod descriptor_sites;
/// mac (`VICTORY_HOT_CODE`, off by default): four busy places of the title's
/// own code rewritten (from WinMac).
#[cfg(windows)]
pub mod hot_code;
pub mod map_budget;
pub mod map_evict;
pub mod aim_vignette;
pub mod masked;
/// mac (`VICTORY_PATH_TABLE=1`, off by default): a path search's table emptied
/// by its entries (from WinMac).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod path_table;
/// mac (`VICTORY_SHADOW_FAR`, off by default): how large a thing must be for
/// the title's far shadow maps (from WinMac), and a line with their borders.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod shadow_far;
/// mac (`VICTORY_FAR_TREES`, off by default): the far trees' pictures as sharp
/// as the output (from florida-driving-sim, there from PengVIn).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod far_trees;
/// mac (`VICTORY_CULL_AREA_FIX=1`, off by default): the far corners of the
/// title's full-detail area in 64-bit floats (from WinMac).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod cull_area;
/// mac (`VICTORY_FRAME_ALLOC=1`, off by default): the title's frame allocator
/// without its divisions (from WinMac).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod frame_alloc;
/// mac (`VICTORY_SHADOW_BY_DRAWING=1`, off by default): the title makes its
/// shadow maps smaller by drawing (after larp).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod shadow_drawing;
/// mac (a switch for each, off by default): five faults of the title's own
/// mended (after Florida and WinMac).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod title_guards;
/// mac (`VICTORY_RECORD_POOL`, off by default): more room in the title's
/// pool of draw records (after Florida).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod record_pool;
/// mac (`VICTORY_INSTANCE_LIST=1`, off by default): the title's list of
/// visible objects stops before its end (after larp).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod instance_list;
/// mac (`VICTORY_SILENT_LOCK=1`, off by default): the title gives its sound
/// lock back where it has no sound device (after larp).
#[cfg_attr(not(windows), allow(dead_code))]
pub mod silent_lock;
/// mac (a switch for each, off by default): more faults of the title's own
/// mended (after larp), and what those guards share.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod more_guards;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod wait_events;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod title_stops;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod stale_job;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod texture_room;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod batch_wait;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod reset_pass;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod empty_reads;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod first_level;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod batch_contexts;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod view_slots;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod table_binds;
pub mod pool_watch;
/// mac (`VICTORY_POOL_WAIT=1`, off by default; log only): the jobs of the
/// title's pool noted thread by thread.
pub mod pool_wait;
/// mac (`VICTORY_POOL_QUEUE=1`, off by default; log only): how long the jobs
/// of the title's pool stand in its queue.
pub mod pool_queue;
/// mac (`VICTORY_POOL_WAKE=8|4|2`, off by default): more threads of the
/// title's pool woken for what is queued.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod pool_wake;
/// mac (`VICTORY_RAY_SCENE=sleep|measure`, off by default): the title's walk
/// over its scene for rays that nothing traces left out, or timed.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod ray_scene;
/// mac (`VICTORY_AREA_WATCH=1`, off by default; log only): the places the
/// title's scripts ask it to load, and how they come and go.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod area_watch;
/// mac (`VICTORY_PAUSE_WATCH=1`, off by default; log only): the title's
/// pauses of the world, one line each.
pub mod pause_watch;
/// mac (with `VICTORY_FRAME_HZ`, off by default; log only): whether the
/// title's time keeps to the clock when its frames are shorter than 33 ms.
pub mod frame_clock;
/// mac (`VICTORY_CROWD_DENSITY`, `VICTORY_TRAFFIC_DENSITY`, off by default):
/// the title's crowd and traffic thinned out (from WinMac).
pub mod population;
/// mac (`VICTORY_THREAD_CROSSINGS`, off by default; log only): how often what
/// serves the added recording threads calls our own code.
pub mod crossings;
/// mac (`VICTORY_PHASE_COUNT`, off by default; log only): how long the title
/// records its render phases, and how long its render thread waits for them.
pub mod phase_count;
/// mac (`VICTORY_PHASE_ORDER`, `VICTORY_PHASE_WAKE`, off by default): which
/// render phase a recording thread takes next, and when the threads are woken
/// (from vodka-macos).
pub mod phase_order;
/// mac (`VICTORY_WATER_ORDER=probe`, off by default; log only): how the
/// title's water pass falls around the turn of its disturbers' banks (from
/// larp-macos).
pub mod water_order;
pub mod probe_guard;
pub mod ps5_rumble;
pub mod srl_slice;
pub mod time_step;
pub mod range_allocator;
/// mac (`VICTORY_RECORD_THREADS`): static data of the title's moved out of
/// its image, and the search for what addresses it.
pub mod relocate;
pub mod turn_limit;
pub mod wide;
#[cfg(windows)]
mod patch;
pub mod prepare;
pub(crate) mod publish;
pub mod detail;
/// The title's own picture settings by name (`VICTORY_TITLE_SET`), and a log of them (`VICTORY_TITLE_DUMP`), after WinMac.
#[cfg_attr(not(windows), allow(dead_code))]
pub mod title_fields;
pub mod resolution;
pub mod resolve;
pub mod title_code;
pub mod upscaler_patch;
pub mod vehicle_notch;
#[cfg(all(windows, feature = "diagnostics"))]
mod stacks;
#[cfg(windows)]
mod threads;
#[cfg(windows)]
mod thunks;
#[cfg(windows)]
mod tls;
#[cfg(windows)]
mod clzero;
#[cfg(windows)]
pub mod detour;
/// mac (`VICTORY_MOUSE=full`): hooks that go in together or not at all (from
/// larp-macos 7ee22266).
#[cfg(windows)]
pub mod hook_set;
/// mac (`VICTORY_RUSH`): a hook at a title function's entry that leaves no
/// frame of ours under it (from vodka-macos ee7f16f, itself from Darner).
#[cfg(windows)]
pub mod callhook;
/// mac (`VICTORY_RUSH=check|scene|1`, off by default): the scenario run
/// (from vodka-macos ee7f16f, itself from PengVIn 786830e6).
#[cfg(windows)]
pub mod rush;
/// mac (`VICTORY_RECORD_THREADS=6..8`): something of ours right after one
/// call of the title's returns.
#[cfg(windows)]
pub mod after;
/// mac (`VICTORY_RECORD_THREADS=6..8`): a title function run again for the
/// recording threads added.
#[cfg(windows)]
pub mod replay;
#[cfg(windows)]
pub use detour::{DetourError, replace};
#[cfg(windows)]
pub use clzero::translate_clear_loops;
#[cfg(windows)]
mod insertq;
#[cfg(windows)]
pub use insertq::translate_insertq;
#[cfg(windows)]
mod windows;

#[cfg(all(windows, feature = "diagnostics"))]
pub use crash::save_on_crash;
#[cfg(windows)]
pub use crash::{
    locate, log_crash, log_crashes_to, nop_clwb_loops, note_title_output, report_crashes,
    report_unhandled,
};
#[cfg(windows)]
pub use patch::patch_code;
pub use prepare::{PrepareError, PreparedImage, prepare};
pub use resolve::{ImportResolver, Provenance, Resolution};
#[cfg(all(windows, feature = "diagnostics"))]
pub use stacks::dump_stacks_on_schedule;
#[cfg(windows)]
pub use tls::title_tls_index;
#[cfg(windows)]
pub use tls::{
    direct_asked as tls_direct_asked, direct_selftest as tls_direct_selftest, fill_other_threads as tls_direct_fill_other_threads,
    set_direct_key as set_tls_direct_key,
};
#[cfg(windows)]
pub use threads::{disable_thread_calls, in_title_image, title_offset};
#[cfg(windows)]
pub use thunks::{UnimplementedPolicy, unimplemented_call_count};
#[cfg(windows)]
pub use windows::{
    BindReport, LoadedImage, MissingImport, WithTitleDlls, load, load_title_dll, load_title_dlls,
};

/// `DLL_PROCESS_ATTACH`, for TLS callbacks.
pub const DLL_PROCESS_ATTACH: u32 = 1;
/// `DLL_PROCESS_DETACH`.
pub const DLL_PROCESS_DETACH: u32 = 0;
