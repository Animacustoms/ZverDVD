//! Implementations, one module per area of the console API.
//!
//! Adding an API: write an `extern "system"` function named exactly like
//! the import, then list it with `hle_export!` in the module's `module()`.
//! Run `victory census` over your titles to see what is still missing.
//!
//! Planned areas (driven by census results, not by completeness):
//! `thread` (TLS callbacks for title threads), `xaudio2`.

#[cfg(windows)]
pub mod apu;
pub mod audio;
// mac (`VICTORY_AUDIO_RT=1`, off by default; from WinMac): the title's sound mixer on macOS's real-time policy.
#[cfg(windows)]
pub(crate) mod audio_rt;
pub(crate) mod sound_sse;
// mac: by which functions the title learns this computer's name (log only), and
// with `VICTORY_COMPUTER_NAME=1` (off by default) a constant one in its place.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod computer_name;
pub mod d3d12x;
pub mod display;
pub mod dsp;
#[cfg(windows)]
pub mod dstorage;
#[cfg(windows)]
pub mod fidelityfx;
#[cfg(windows)]
pub mod files;
pub mod gameinput;
pub mod kernel;
#[cfg(windows)]
pub mod lifecycle;
#[cfg(windows)]
pub mod media;
#[cfg(windows)]
pub mod net;
// mac (`VICTORY_NUMBER_LOCALE=1`, off by default; from HybridMac 9bc3a55): the title's strtod, strtof, atof and sscanf with a locale of their own.
#[cfg(windows)]
pub(crate) mod number_locale;
pub mod priority;
#[cfg(windows)]
mod read_ahead;
pub(crate) mod disk_room;
pub mod read_stats;
pub mod rpcrt4;
/// mac (`VICTORY_SLEEP_DIRECT=audio|1|log`, off by default; from WinMac
/// ab1d7f8): the title's `Sleep` without Wine's yield.
pub mod sleep_direct;
// mac (`VICTORY_SLEEP_ZERO=1`, off by default, log only): the title's `Sleep(0)` inside a recording task, counted and timed.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod sleep_zero;
// mac (`VICTORY_SLEEP_ZERO_SKIP=1|2`, off by default; from vodka-macos d16acab): that `Sleep(0)`, or it and a second one, returns at once.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod sleep_yield;
// mac (`VICTORY_PAUSE_WATCH=1` with `VICTORY_DSTORAGE_STATS=1`, log only): who wakes the title's thread that sends its reads.
pub mod event_watch;
// mac (`VICTORY_POOL_WAIT=1`, off by default, log only): whose work the title's main thread waits for.
pub mod pool_wait;
// mac (`VICTORY_SILENCE_WATCH=1`, off by default, log only): what the title's frame thread waits for between a Present and the next submission.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod silence_watch;
// mac (`VICTORY_POOL_PRIORITY=fixed`, off by default): the title's job pool at macOS's 41, not timeshared.
pub(crate) mod pool_fixed;
// mac (`VICTORY_LOADER_PRIORITY=27|36|40|41`, off by default): macOS's priority of the title's thread that brings the world's memory in.
pub mod loader_priority;
// mac (`VICTORY_POOL_QUEUE=1` beside it, off by default, log only): how much of that stood in the pool's queue.
pub mod pool_queue;
// mac (`VICTORY_SLEEP_DIRECT=waits`, off by default, log only): the title's waits with a time limit, and how late they end.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) mod wait_lag;
pub mod speech;
pub mod storage;
pub mod xasync;
pub mod xg;
pub mod xgame;
pub mod xgameruntime;
pub mod xgamesave;
pub mod xgameui;
#[cfg(windows)]
pub mod streamed_final;
#[cfg(windows)]
pub mod xmem;
pub mod xnetworking;
pub mod xpackage;
pub mod xstore;
pub mod xsystem;
pub mod xuser;

use std::sync::{Mutex, MutexGuard};

use crate::HleModule;

/// Locks `mutex`, taking the data even if a thread panicked holding it.
pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn all() -> Vec<HleModule> {
    let mut all = vec![
        kernel::module(),
        xgameruntime::module(),
        gameinput::module(),
        d3d12x::module(),
        audio::module(),
        dsp::module(),
        xg::module(),
    ];
    #[cfg(windows)]
    all.push(apu::module());
    #[cfg(windows)]
    all.push(audio::silent::module());
    #[cfg(windows)]
    all.push(media::module());
    #[cfg(windows)]
    all.push(dstorage::module());
    #[cfg(windows)]
    all.push(files::module());
    #[cfg(windows)]
    all.push(lifecycle::module());
    #[cfg(windows)]
    all.push(net::module());
    #[cfg(windows)]
    all.push(computer_name::module());
    all.push(rpcrt4::module());
    #[cfg(windows)]
    all.push(xmem::module());
    #[cfg(windows)]
    all.push(xmem::virtual_free_module());
    #[cfg(windows)]
    all.push(xmem::memory_status_module());
    #[cfg(windows)]
    all.push(xsystem::module());
    #[cfg(windows)]
    if fidelityfx::serving() {
        all.push(fidelityfx::module());
    }
    // `VICTORY_MWAITX_WAKE=1` (with `VICTORY_PATCH_AMD`): the patched fence
    // waits sleep until a fence value is written.
    #[cfg(windows)]
    if victory_loader::amd::wake_mode() {
        victory_gpu::fence::on_moved(victory_loader::amd::fence_moved);
    }
    // mac (`VICTORY_XMEM_STATS=1`, log only): the mappings' line is told
    // which pause of the title's is on by the pause watch, which the GPU
    // side cannot see.
    #[cfg(windows)]
    victory_gpu::map_time::pause_from(victory_loader::pause_watch::kind2_span);
    // mac (`VICTORY_SLEEP_DIRECT=audio|1|log`; from WinMac ab1d7f8): the
    // title's Sleep is this module's only with the switch; without it the
    // import goes to the host as ever.
    #[cfg(windows)]
    if sleep_direct::on() {
        all.push(sleep_direct::module());
    }
    // mac (`VICTORY_SLEEP_DIRECT=waits`; log only): the title's waits with
    // a time limit are counted; without it the imports go to the host.
    #[cfg(windows)]
    if wait_lag::on() {
        all.push(wait_lag::module());
    }
    // mac (`VICTORY_PAUSE_WATCH=1` with `VICTORY_DSTORAGE_STATS=1`; log
    // only): the title's WaitForSingleObject, SetEvent and ReleaseSemaphore
    // pass through the event watch only with both; without them the imports
    // go to the host as ever.
    #[cfg(windows)]
    if event_watch::on() {
        all.push(event_watch::module());
    }
    // mac (`VICTORY_POOL_WAIT=1`, log only): the same three imports, for
    // whose work the title's main thread waits for; never beside the two
    // above (it is off then, and says so).
    #[cfg(windows)]
    if pool_wait::on() {
        all.push(pool_wait::module());
    }
    // mac (`VICTORY_POOL_PRIORITY=fixed`): `WaitForSingleObject`, for the title's pool to set its own level; off beside
    // the three above, without it the import goes to the host as ever.
    #[cfg(windows)]
    if pool_fixed::on() {
        all.push(pool_fixed::module());
    }
    // mac (`VICTORY_SILENCE_WATCH=1`, log only): the same calls, on the frame thread between a Present and the next
    // submission; off beside the four above, without it the imports go to the host as ever.
    #[cfg(windows)]
    if silence_watch::on() {
        all.push(silence_watch::module());
    }
    // mac (`VICTORY_NUMBER_LOCALE=1`): Wine's strtod, strtof, atof and sscanf can end the title while another thread calls
    // setlocale; without the switch the imports go to the host as ever.
    #[cfg(windows)]
    all.extend(number_locale::module());
    // `VICTORY_METAL_FRAME_THREAD=1` (log only): those waits by thread.
    #[cfg(windows)]
    victory_gpu::fence::waits_by_thread(victory_loader::amd::thread_waits);
    all
}
