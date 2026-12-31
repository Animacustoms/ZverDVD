//! D3D12.X on host D3D12.
//!
//! D3D12.X records commands from code inlined into the title, which writes
//! packets into the command list while its put pointer is below a limit and
//! calls the list's method otherwise. Our lists keep the limits at zero, so
//! every command arrives here as a call, to be run on host D3D12. The
//! title's GPU addresses are CPU addresses (console memory is unified).
//!
//! [`device`] is the device object titles create, [`dxgi`] its adapter side,
//! [`resource`] heaps and resources, [`fence`] fences, [`queue`] command
//! queues, [`list`] command allocators and lists, [`descriptor`]
//! descriptor heaps, [`root`] root signatures, [`query`] query heaps,
//! [`signature`] command signatures, [`pipeline`] pipeline states,
//! [`frame`] frame pacing, [`object`] what all console graphics objects
//! share, [`console`] which console model the title sees, `external` host
//! libraries recording into title lists. Planned:
//! `present` (swap chain).

// mac: `VICTORY_AB`, one switch flipped while the game runs; plain std,
// so its tests run everywhere.
mod ab;
#[cfg(windows)]
mod ambient;
#[cfg(windows)]
mod ambient_estimate;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod ambient_estimate_set;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod ambient_set;
#[cfg(windows)]
mod alias;
// mac: `VICTORY_ALPHA_LIGHT=0|<scale>`, off by default.
#[cfg(windows)]
mod alpha_light;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod alpha_light_set;
// mac: stage 2's GPU side (`VICTORY_ALIAS_PHYSICAL=gpu`).
#[cfg(windows)]
mod alias_physical;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod alias_plan;
// mac: `VICTORY_ASKED_COUNT=1`, log only.
mod asked;
// mac: `VICTORY_IMPORT_COUNT=1`, log only.
pub mod import_count;
// mac: `VICTORY_RECORD_COUNT=1`, log only.
mod record_count;
// mac: how often a table of the title's says what an earlier one said (`VICTORY_TABLE_REPEATS=1`, off by default, log only).
mod table_repeats;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod batch;
#[cfg(windows)]
mod bindless;
#[cfg(all(windows, feature = "diagnostics"))]
mod capture;
#[cfg(any(windows, test))]
mod caption;
#[cfg(any(windows, test))]
mod census_fast;
#[cfg(any(windows, test))]
mod census_maps;
#[cfg(windows)]
mod composite;
#[cfg(windows)]
mod compute;
pub mod console;
// mac: `VICTORY_COPY_BACK_RACE_COUNT=1`, a count only; plain std, so its
// tests run everywhere.
#[cfg(any(windows, test))]
mod copy_back_race;
#[cfg(all(windows, feature = "diagnostics"))]
mod copystat;
// mac: `VICTORY_DEPTH_TOUCH_LOG=1`, log only.
mod depth_touch;
pub mod descriptor;
pub mod device;
#[cfg(windows)]
mod draw;
pub mod dxgi;
// mac: `VICTORY_MASK_COUNT=1`, log only.
mod mask_count;
// mac: `VICTORY_MODEL_FADE=1`; plain std but for its lines, so its tests run everywhere.
mod model_fade;
// mac: `VICTORY_RENDER_SIZE_LOG=1`, log only; plain std, so its tests run
// everywhere.
mod render_size;
// mac: the sun's shadow at every pixel (`VICTORY_SUN_EVERY_PIXEL=1`, off by default).
#[cfg(any(windows, test))]
mod sun_every_pixel;
// mac: `VICTORY_EXPOSURE_REALTIME`; plain std, so its tests run everywhere.
pub mod exposure_rate;
#[cfg(windows)]
pub mod external;
pub mod fence;
// mac: plain std, so its tests run everywhere.
#[cfg(windows)]
mod heap_worker;
#[cfg(any(windows, test))]
mod flights;
// mac: `VICTORY_FLICKER_WATCH`; plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod flicker;
// mac: `VICTORY_PLACED_AT_ONCE=read`; plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod placed_read;
pub mod frame;
// mac: `VICTORY_SLOT_RETURN`; its queue is plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
pub mod slot_return;
/// mac (`VICTORY_HAIR_TABLES=1`, off by default; from vodka-macos 31c12b6).
#[cfg(windows)]
mod hairtables;
/// mac: one dispatch of a program recorded whole, to be run again outside the
/// game (`VICTORY_RECORD_PASS`, off by default; after Florida Driving Sim).
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod pass_record;
// mac: the lamps' shapes drawn larger into the light grid (`VICTORY_LIGHT_GROW=1`, off by default; after vodka-macos #65).
#[cfg(any(windows, test))]
mod light_grow;
// mac: the concrete road's normal maps read softer (`VICTORY_ROAD_NORMAL_BIAS=<n>`, off by default;
// after vodka-macos 1951ae2 and 31f7b40).
#[cfg(any(windows, test))]
mod road_normals;
// mac: the same maps read with gradients made before their branches (`VICTORY_ROAD_GRADIENTS=1`, off by default; after
// vodka-macos 643a8c3c), and with `2` the layers' other twelve reads.
#[cfg(any(windows, test))]
mod road_gradients;
// mac: two of the sun's shadow programs find a tile's depths over the whole wave (`VICTORY_SHADOW_TILE_WAVES=1`, off by
// default).
#[cfg(any(windows, test))]
mod shadow_tile;
// mac: neighbouring rays count more in the reflections on glass (`VICTORY_GLASS_SMOOTH=<n>`, off by default; after WinMac
// 7eaa5905).
#[cfg(any(windows, test))]
mod glass_smooth;
// mac: the raindrops' two programs, changed for a layer of their own (`VICTORY_RAIN_LAYER=1`, off by default; after
// WinMac f59aed94).
#[cfg(any(windows, test))]
mod rain_drops;
// mac: fewer steps for the title's wind (`VICTORY_WIND_STEPS=<n>`, off by default).
#[cfg(any(windows, test))]
mod wind_steps;
mod hold;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod indirect;
/// mac (`VICTORY_HDR=1`, off by default): HDR10 output, its first part
/// (from Florida Driving Sim ab50149).
pub mod hdr;
// mac: the menu over the game: what it says, and what it changes while the title runs; plain std, so their tests run everywhere.
pub mod live;
pub mod overlay_picture;
pub mod list;
/// mac (`VICTORY_XMEM_STATS=1`, off by default; log only): where the time
/// of the title's page mappings goes.
pub mod map_time;
#[cfg(windows)]
mod memory;
#[cfg(windows)]
mod native_metal;
// mac: the recorder's `format reads` reason, worked out per bind
// (`VICTORY_METAL_TYPED`); plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod native_format_reads;
// mac: where the recorder's value writes go and what became of the buffer
// over it; plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod native_write_dests;
pub(crate) mod metal;
// Streamed mip levels on the card only, under handles (`VICTORY_MIPS_ON_CARD`).
pub mod mips;
// mac: quicker keys on the recording path (`VICTORY_FAST_KEYS=1`); plain std.
mod fast_keys;
// mac: a probe of the frame's path (`VICTORY_DEBUG_DELAY_US`); plain std.
mod debug_delay;
// mac: the frames' times by half for the runtime's own `VICTORY_METAL_AB` names; a line.
mod ab_frames;
// mac: a thread nobody waits for, to tell what a ms of work costs a frame (`VICTORY_BALLAST`).
#[cfg(windows)]
mod ballast;
// mac: what the title's enhanced barrier calls say, counted (`VICTORY_METAL_BARRIER_RUNS=1`); log only.
mod barrier_classes;
// mac: how often they throw a texture's contents away (`VICTORY_DISCARD_FLAGS=count`); log only.
#[cfg_attr(not(windows), allow(dead_code))]
mod discard_flags;
// mac: those of them that order nothing are left out (`VICTORY_METAL_BARRIER_FILTER=1|2|count`).
mod barrier_filter;
// mac: a dispatch that need not wait for the barrier before it goes ahead of it (`VICTORY_METAL_BARRIER_REACH=1|count`).
#[cfg(windows)]
mod barrier_reach;
// mac: slots mirrored while recording and the waits for BUILDING (`VICTORY_MIRROR_COVER=1`); counts only.
mod mirror_cover;
// mac: BUILDING, one lock or a lane for each thread (`VICTORY_BUILDING_LANES=1`); plain std, so its tests run everywhere.
mod gate;
// mac: what a frame of 100 ms or more was made of; a line.
mod slow_frame;
// mac: what the title's frame thread did between Present and the next submission (`VICTORY_SILENCE_WATCH=1`, off by default, log only).
pub mod silence;
/// mac: the mip handles' locks, counted (`VICTORY_METAL_DELIVERY_LOG=1`).
mod lock_count;
/// mac: counts a thread keeps in cells of its own (`VICTORY_RECORDING_CHEAP=counts`).
mod thread_counts;
// mac: changed slots put off from recording to the heap sync while BUILDING is busy (`VICTORY_MIRROR_PUT_OFF=1`, P1a).
mod put_off;
// mac: how many of rayon's workers a heap sync shares its slots among.
mod sync_workers;
// mac (`VICTORY_PAGER_ARENA`, off by default; from WinMac ab1d7f8): the
// allocator of streamed memory that is to stand in the title's pager's
// place. Step 1 of the port: by itself, nothing calls it yet.
pub mod pager;
// mac: what the sharing out of a heap sync gives (`VICTORY_HEAP_SYNC_STATS=1`, log only).
mod sync_split;
// mac (`VICTORY_HEAP_SYNC_CALLER=1`, off by default): a heap sync's shares done by the thread that asks, with helpers.
mod sync_caller;
// mac: exceptions by kind, thread and place (`VICTORY_EXCEPTION_STATS=1`).
#[cfg(windows)]
mod exception_stats;
pub mod object;
// mac: a sleep that makes no timer (`VICTORY_SLEEP_PLAIN=1`).
pub mod pause;
pub mod pipeline;
#[cfg(windows)]
mod placement;
#[cfg(windows)]
mod primitive;
// mac: a sampling profile of the process's threads (`VICTORY_PROFILE`).
pub mod profile;
pub mod query;
mod queries;
// mac: `VICTORY_METAL_OCCLUSION_QUERIES`.
mod occlusion;
pub mod queue;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod physical_runs;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod ranges;
// Plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod ray_skip;
#[cfg(any(windows, test))]
mod recent;
// Its rules are plain std, so their tests run everywhere.
#[cfg(any(windows, test))]
mod release_copies;
/// mac: the Mac's memory in bytes: all of it, the pages nobody has, and the files kept in memory, which macOS drops without
/// compressing or writing anything. (Not `kern.memorystatus_level`: programs' own memory is in that one too, 28 GiB of 32 where
/// these two were 17. Adolf's finding, 30 December 2026.)
#[cfg(windows)]
#[derive(Clone, Copy, Debug)]
pub struct MacMemory {
    pub free: u64,
    pub files: u64,
    pub total: u64,
}
/// mac: [`MacMemory`] now; `None` off macOS or where it cannot be read. (Two `sysctl`.)
#[cfg(windows)]
pub fn mac_memory() -> Option<MacMemory> {
    release_copies::host::pages().map(|[free, files, total]| MacMemory { free, files, total })
}
pub mod resource;
pub mod root;
#[cfg(windows)]
mod sampler;
#[cfg(windows)]
pub mod shader_cache;
#[cfg(windows)]
mod shadow;
#[cfg(any(windows, test))]
mod copy_back_spans;
#[cfg(any(windows, test))]
mod snapshot_spans;
// mac: who called, in place of the system's walk of the stack.
#[cfg(windows)]
pub mod stack;
pub mod signature;
// mac: the serial path's clocks (`notes/serial-path-budget.md`), log only;
// plain std, so its tests run everywhere.
mod serial_clocks;
// mac: the lists' slot steps, counted, and `VICTORY_SLOT_STEPS` (`notes/slot-steps.md`).
#[cfg(any(windows, test))]
mod slot_steps;
// from notmytempo: the copies into host copies, counted, and
// `VICTORY_NMT_COPIES` (`notes/prep-nmt-copies.md`); plain std, so its tests
// run everywhere.
#[cfg(any(windows, test))]
mod nmt_copies;
// from notmytempo: the texture refreshes and the eviction pass, split and
// paced (`VICTORY_NMT_TEX`, `notes/prep-nmt-tex.md`); plain std, so its
// tests run everywhere.
#[cfg(any(windows, test))]
mod nmt_tex;
// from notmytempo: fewer guarded pages, and the title's write faults
// counted by what holds the page (`VICTORY_NMT_PAGES`,
// `notes/prep-nmt-pages.md`); plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod nmt_pages;
// mac: three cuts of the preparing at the cell (`VICTORY_PREP_FLUSH`,
// `VICTORY_PREP_NULLS`, `VICTORY_PREP_GATHER`, `notes/prep-cut.md`), and
// their line; plain std, so its tests run everywhere.
mod prep_cut;
// mac: `VICTORY_THREAD_CLASS`, the priority of our own threads a frame waits for.
#[cfg(any(windows, test))]
pub mod thread_class;
mod mac_switches;
mod postfx_kept;
// mac (prep115): the read and write marks' switches (`VICTORY_READ_MARKS`,
// `VICTORY_WRITE_MARKS`) and the read marks the host sets; plain std, so
// its tests run everywhere.
#[cfg(any(windows, test))]
mod marks;
// mac: `VICTORY_METAL_DIRTY_WHY=1`, what marked the pages of texture looks (log only).
#[cfg(windows)]
mod dirty_why;
// mac: `VICTORY_METAL_DELIVERY_LOG=1`, log only.
mod delivery_log;
mod memory_kinds;
mod sync_census;
mod switch;
// mac: a draw's arguments with less work (`VICTORY_ARGS_LEAN`, off by default).
pub(crate) mod args_lean;
#[cfg(windows)]
mod tdr;
mod wait_probe;
mod whole_changed;
mod hot_pages;
// Its rules are plain std, so their tests run everywhere.
#[cfg(any(windows, test))]
mod texback;
#[cfg(windows)]
mod texture;
// mac: stage 2's tile plan (`VICTORY_ALIAS_PHYSICAL`); plain std, so its
// tests run everywhere.
#[cfg(any(windows, test))]
mod tile_plan;
#[cfg(windows)]
mod twin;
// mac: stage 2's verify mode (`VICTORY_ALIAS_PHYSICAL=verify`): the compare
// over the tile plan in plain std, so its tests run everywhere; the hooks on
// Windows.
#[cfg(any(windows, test))]
mod verify_plan;
// mac: title ranges carved out of aliasing for withheld writes
// (`VICTORY_WITHHELD_COPIES`); plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod carve_set;
// mac: stage 2's one-range rule (one GPU range per physical page while views
// reach it); plain std, so its tests run everywhere.
#[cfg(any(windows, test))]
mod one_range;
#[cfg(windows)]
mod alias_verify;
#[cfg(windows)]
mod watch;
/// mac: `VICTORY_STREAMED_FINAL=log|check` (L7-0, log only): the title's
/// streamed chunks its pager calls final, counted.
#[cfg(windows)]
pub mod streamed;
#[cfg(windows)]
mod widened;

/// mac: the title's descriptor stores report the slots they write
/// (`VICTORY_HEAP_REPORTS`, `descriptor::reports`): what the launcher and
/// the import resolver need of it.
#[cfg(windows)]
pub mod heap_reports {
    pub use crate::descriptor::reports::{MARKS_LEN, Mode, bound_to_bytes, copies_told, hooked, import, mark_written, marks_address, marks_bounds, mode, wanted};
}

#[cfg(all(windows, feature = "diagnostics"))]
pub use copystat::CountingAlloc;
#[cfg(windows)]
pub use alias::{
    alias_region, committed as alias_committed, enabled as alias_buffers, unalias_region,
    uncommitted as alias_uncommitted,
};
// mac: in every build (`VICTORY_ALIAS_PHYSICAL=cpu`).
#[cfg(windows)]
pub use alias::{MetalPhysicalHeap, PhysicalHeap, metal_detach_view, metal_physical_heaps, physical_heap};

/// Registers a direct-mapped Metal physical-page reservation `[base, base + len)`
/// with the write watch so vetting needs no `VirtualQuery` syscalls.
#[cfg(windows)]
pub fn metal_physical_reserved(base: usize, len: usize) {
    watch::metal_physical_reserved(base, len);
}

/// mac (`VICTORY_EXIT_BY_HOST=1`, off by default): ends the process by the
/// system's own call, in the Metal bridge's library, with `code` as its
/// exit code. Comes back only where it cannot: the switch is not set, the
/// backend is not Metal, or its library was never loaded; the caller then
/// ends the process as before.
///
/// Why: a run of 22 December hung at its end. After the Windows side's
/// `TerminateProcess` a thread of the process waited for Wine's lock of
/// the address space (the sample: NtTerminateProcess, usr1_handler,
/// wait_suspend, virtual_locked_server_call), and the process stayed.
#[cfg(windows)]
pub fn exit_by_host(code: u32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("VICTORY_EXIT_BY_HOST").is_ok_and(|v| v.trim() == "1")) {
        return;
    }
    if metal::on() {
        metal::process_exit(code);
    }
}

#[cfg(all(test, windows))]
mod exit_by_host_tests {
    /// Ends the test process: to be run alone, by hand, with
    /// `VICTORY_EXIT_BY_HOST=1 VICTORY_GPU=metal` and the bridge's variables,
    /// as `the_process_ends_with_the_code -- --ignored`. It passes if the
    /// test program ends with exit code 7 (cargo says so) and the bridge's
    /// line is in its output; it fails here if the call comes back.
    #[test]
    #[ignore = "ends the test process: run alone (see its note)"]
    fn the_process_ends_with_the_code() {
        super::exit_by_host(7);
        panic!("the call came back: the switch is not set, or there is no Metal bridge");
    }
}

/// mac (`VICTORY_XMEM_RESERVATIONS=1`): `[from, to)` is a new reservation: no direct-mapped one listed before has it.
#[cfg(windows)]
pub fn metal_physical_gone(from: usize, to: usize) {
    watch::metal_physical_gone(from, to);
}
#[cfg(windows)]
pub use watch::forget_reserved;

/// Removes the direct-mapped Metal physical-page reservation starting at `base`.
#[cfg(windows)]
pub fn metal_physical_released(base: usize) {
    watch::metal_physical_released(base);
}
#[cfg(windows)]
pub use host::{MeshSupport, host_mesh_support, on_failure};
#[cfg(windows)]
pub use physical_runs::{
    mapped as physical_mapped, mapped_metal as physical_mapped_metal, unmapped as physical_unmapped,
};
#[cfg(windows)]
pub use physical_runs::{MetalView as PhysicalMetalView, mapped_metal_many as physical_mapped_metal_many};

/// mac (`VICTORY_XMEM_WRAPS=1|check`, off by default; `metal::memory::many`):
/// what XMem's portions of page mappings ask of the wraps.
#[cfg(windows)]
pub mod wraps_many {
    use crate::metal::{self, memory::many};

    /// Whether a portion's views go and enter under one hold of the wraps'
    /// lock now (the switch, the two it stands on, its check not failed).
    pub fn on() -> bool {
        metal::on() && many::on()
    }

    /// Whether the check is asked for.
    pub fn checking() -> bool {
        many::checking()
    }

    /// Whether the switch is set at all (read once).
    pub fn asked() -> bool {
        many::asked() != 0
    }

    /// [`crate::metal_memory_unmapping_physical`] for every view of `ranges`
    /// (`(at, len)`), under one hold; the unpaid writes by their addresses
    /// are made before this returns.
    pub fn unmapping(ranges: &[(usize, usize)]) -> Vec<Option<u64>> {
        if metal::on() { many::unwrap_many(ranges) } else { vec![None; ranges.len()] }
    }

    /// A portion's second half stood `ns` with new pages and no wraps yet.
    pub fn window(ns: u64) {
        many::window(ns);
    }

    /// The check: the wrap holding `at` (start, length, buffer, offset, GPU address).
    pub fn holding(at: usize) -> Option<(usize, usize, u64, usize, u64)> {
        many::wrap_holding(at)
    }

    /// The check: the views between their two steps now.
    pub fn leaving() -> usize {
        many::leaving()
    }

    /// The check failed: off from here on.
    pub fn broken() {
        many::broken();
    }
}

/// Wraps committed title memory `[at, at + len)` for Metal (`VICTORY_GPU=metal`).
/// mac: for a commit of the title's; `cpu_only`:
/// it asked for memory the GPU does not use (XMem flags & 3 = 1, or the
/// protection's 0x800). With `VICTORY_METAL_LAZY_WRAPS` such a commit, or
/// a large one, is wrapped without residency until the GPU can reach it
/// (`metal::lazy_sections`); without the switch nothing differs.
#[cfg(windows)]
pub fn title_memory_committed_with(at: usize, len: usize, cpu_only: bool) {
    if metal::on() && at != 0 {
        metal::memory::wrap_committed(at, len, cpu_only);
    }
}

/// mac (`VICTORY_METAL_SUBMIT_AHEAD=1`; two loads without it): returns once
/// the title's submissions so far are made. For a caller about to unmap
/// memory with a lock of its own: the unmapping waits for them in any case,
/// and then finds few or none left.
#[cfg(windows)]
pub fn metal_submissions_made() {
    if metal::on() {
        metal::submit_ahead::drain(metal::submit_ahead::Why::BeforeUnmap);
    }
}

/// Unwraps title memory `[at, at + len)` before it is freed or unmapped under Metal.
#[cfg(windows)]
pub fn metal_memory_unmapping(at: usize, len: usize) {
    if metal::on() && at != 0 {
        metal::memory::unwrap(at, len);
        // mac (`VICTORY_METAL_DIRECT_READ=1`): no thread still reads it itself.
        watch::metal_physical_freeing(at, len);
    }
}

/// Defers the GPU wait when unmapping an XMem view backed by a `MetalPhysicalHeap`.
#[cfg(windows)]
pub fn metal_memory_unmapping_physical(at: usize, len: usize) -> Option<u64> {
    if metal::on() && at != 0 {
        metal::memory::unwrap_deferred(at, len)
    } else {
        None
    }
}

/// mac: the calling thread's processor time so far in nanoseconds, asked of
/// macOS through the Metal bridge (`None` without it): under Wine
/// `GetThreadTimes` gives the whole process's.
#[cfg(windows)]
pub fn metal_thread_cpu_ns() -> Option<u64> {
    if metal::on() { metal::thread_cpu_ns() } else { None }
}

/// mac (`VICTORY_MOUSE=direct`): what the mouse did since the last call, as
/// AppKit has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MousePoll {
    /// The motion in points, right and down; only while captured.
    pub dx: f64,
    pub dy: f64,
    /// Up is positive: notches of a wheel, or points when `scroll_precise`
    /// (a trackpad).
    pub scroll_y: f64,
    pub scroll_precise: bool,
    /// The pointer's place in the picture, 0 to 1 right and down, while it
    /// is over it and a menu is up.
    pub cursor: Option<(f32, f32)>,
    /// 1 left, 2 right, 4 middle, 8 and 16 the side ones.
    pub buttons: u32,
    /// The title has the mouse: the pointer is hidden and held.
    pub captured: bool,
    /// The Command key is down: keys are the system's.
    pub command: bool,
}

/// What the title shows, for [`metal_poll_mouse`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseScreen {
    /// A menu or the map is up: the pointer is free, its place is told.
    pub menu: bool,
    /// A gamepad is in use: the mouse is let go.
    pub pad: bool,
    /// The title takes no mouse now: a click does not capture it.
    pub blocked: bool,
}

/// The mouse since the last call, from the Metal bridge, whose first call
/// here has it read AppKit's events; `None` without the bridge or the window.
#[cfg(windows)]
pub fn metal_poll_mouse(screen: MouseScreen) -> Option<MousePoll> {
    if !metal::on() {
        return None;
    }
    let screen = u64::from(screen.menu) | u64::from(screen.pad) << 1 | u64::from(screen.blocked) << 2;
    let m = metal::poll_mouse(screen)?;
    Some(MousePoll {
        dx: m.dx,
        dy: m.dy,
        scroll_y: m.scroll_y,
        scroll_precise: m.scroll_precise != 0,
        cursor: (m.cursor_valid != 0).then_some((m.cursor_x as f32, m.cursor_y as f32)),
        buttons: m.buttons as u32,
        captured: m.captured != 0,
        command: m.command != 0,
    })
}

/// mac: whether the frame now is of half B of `VICTORY_METAL_AB` (every
/// other 64 frames): for a switch with halves outside this crate
/// (`victory_hle`'s `VICTORY_THREAD_PRIORITY=idle`).
pub fn ab_half_b() -> bool {
    frame::half_b(frame::current())
}

/// mac (`VICTORY_TLS_DIRECT`, `victory_loader::tls`): a pthread key of the
/// process's own, made by the Metal bridge: under this Wine the title's
/// code reads the key's value on its thread as `gs:[8 * key]`. Asked before
/// the title's image is loaded, so the bridge is loaded for it alone (no
/// device is made); `None` without the Metal backend or its library.
///
/// In an ARM64 Wine `gs` is the thread's Windows block, as on Windows: a
/// thread-local slot of Windows' own stands in (the first 64 lie in the
/// block, at `0x1480`), read by the same instruction. The key is then the
/// slot's place in words, 656 to 719; the loader is told so apart
/// ([`crossarch`]), for a pthread key may have such a number too.
#[cfg(windows)]
pub fn metal_tls_key() -> Option<u32> {
    if !metal::on() {
        return None;
    }
    static KEY: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *KEY.get_or_init(|| {
        if watch::crossarch() {
            // SAFETY: takes nothing; the slot is kept for the process's life.
            let slot = unsafe { windows_sys::Win32::System::Threading::TlsAlloc() };
            return (slot < 64).then_some(TLS_SLOTS_AT + slot);
        }
        metal::bridge::Bridge::load().ok()?.tls_key(0, 0).map(|(key, _)| key)
    })
}

/// `TEB.TlsSlots` (`0x1480`), in words.
#[cfg(windows)]
const TLS_SLOTS_AT: u32 = 0x1480 / 8;

/// Tests of `VICTORY_TLS_DIRECT` outside this crate: the calling thread's
/// value of [`metal_tls_key`] as the system has it, set first if `set`.
#[cfg(windows)]
#[doc(hidden)]
pub fn metal_tls_key_value(set: Option<u64>) -> Option<u64> {
    if watch::crossarch() {
        use windows_sys::Win32::System::Threading::{TlsGetValue, TlsSetValue};
        let slot = metal_tls_key()? - TLS_SLOTS_AT;
        // SAFETY: a slot of the process's own.
        return Some(unsafe {
            if let Some(value) = set {
                TlsSetValue(slot, value as *const _);
            }
            TlsGetValue(slot) as u64
        });
    }
    let bridge = metal::bridge::Bridge::load().ok()?;
    if let Some(value) = set {
        bridge.tls_key(1, value)?;
    }
    bridge.tls_key(2, 0).map(|(_, value)| value)
}

/// mac: what [`on_title_recording`] was given.
static TITLE_RECORDING: std::sync::OnceLock<fn(bool)> = std::sync::OnceLock::new();

/// mac: `told` is called on a thread of the title's when it first starts a
/// command list's recording (with `true`), and at every 64th start after
/// (with `false`): for a switch outside this crate that goes by the
/// recording threads (`victory_hle`'s `VICTORY_THREAD_PRIORITY=record`).
/// Given once; nothing is counted until it is.
pub fn on_title_recording(told: fn(bool)) {
    let _ = TITLE_RECORDING.set(told);
}

/// mac: the calling thread starts a command list's recording
/// ([`on_title_recording`]).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn title_recording() {
    let Some(told) = TITLE_RECORDING.get() else { return };
    thread_local! {
        static STARTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let n = STARTS.with(|s| s.replace(s.get().wrapping_add(1)));
    if n % 64 == 0 {
        told(n == 0);
    }
}

/// mac: what [`on_title_present`] was given.
static TITLE_PRESENT: std::sync::OnceLock<fn(bool)> = std::sync::OnceLock::new();

/// mac: `told` is called on a thread of the title's when it first presents
/// (with `true`), and at every 64th present of that thread after (with
/// `false`): for a switch outside this crate that goes by the frame thread
/// (`victory_hle`'s `VICTORY_THREAD_PRIORITY=record_frame`). Given once;
/// nothing is counted until it is.
pub fn on_title_present(told: fn(bool)) {
    let _ = TITLE_PRESENT.set(told);
}

/// mac: the calling thread presents ([`on_title_present`]).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn title_present() {
    let Some(told) = TITLE_PRESENT.get() else { return };
    thread_local! {
        static PRESENTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let n = PRESENTS.with(|s| s.replace(s.get().wrapping_add(1)));
    if n % 64 == 0 {
        told(n == 0);
    }
}

/// mac (`victory_hle`'s `VICTORY_THREAD_PRIORITY=record_feed_pool`): runs
/// `each` once on every thread of rayon's global pool (the heap sync's
/// slots and the textures' detiling run there), and waits for them.
pub fn pool_threads(each: impl Fn() + Sync) {
    rayon::broadcast(|_| each());
}

/// mac: the calling thread's priority as macOS has it, base and current
/// (`None` without the Metal bridge).
#[cfg(windows)]
pub fn metal_thread_mac_priority() -> Option<[u32; 2]> {
    if metal::on() { metal::thread_mac_priority() } else { None }
}

#[cfg(windows)]
pub use metal::ThreadPort as MetalThreadPort;

/// mac (`victory_hle`'s `VICTORY_THREAD_PRIORITY=record_fixed`): the calling
/// thread's Mach port (`None` without the Metal bridge).
#[cfg(windows)]
pub fn metal_thread_port() -> Option<MetalThreadPort> {
    if metal::on() { MetalThreadPort::of_this_thread() } else { None }
}

/// mac (`victory_hle`'s `VICTORY_POOL_WAIT=1`): each port's run state and
/// processor time in ns (`false` without the Metal bridge).
#[cfg(windows)]
pub fn metal_thread_times(ports: &[u64], out: &mut [[u64; 2]]) -> bool {
    metal::on() && metal::thread_times(ports, out)
}

/// Waits until the Metal GPU has finished `serial` (no-op when Metal is off).
#[cfg(windows)]
pub fn metal_wait_serial(serial: u64) {
    if metal::on() && serial != 0 {
        let started = std::time::Instant::now();
        metal::memory::wait_for_serial(serial);
        metal::waits::add(metal::waits::Wait::Xmem, started.elapsed());
    }
}
// mac: the title's physical-page allocations, for the "buffer sources" line.
pub use metal::buffer_sources::physical_allocation as note_physical_allocation;
// mac: stage 2's counts (`notes/alias-physical-design.md`, I0).
#[cfg(windows)]
pub use physical_runs::{
    counting as physical_counts, mapped_in as physical_mapped_in,
    pages_changed as physical_pages_changed, reserved as physical_reserved,
    section as physical_section, shown_changed as physical_shown_changed,
    shown_delta as physical_shown_delta, tally_call as physical_tally_call,
    view_remap_retried as physical_view_remap_retried,
};
// mac: stage 2's GPU side (`notes/alias-physical-design.md`, I3b).
#[cfg(windows)]
pub use alias_physical::{
    flush_now as alias_physical_flush_now, mapped as alias_physical_mapped,
    reserved as alias_physical_reserved, tile_at as alias_physical_tile_at,
    unmapped as alias_physical_unmapped,
};
#[cfg(windows)]
pub use physical_runs::gpu_mode as physical_gpu_mode;
// mac: `VICTORY_MEMORY_KINDS`.
pub use memory_kinds::{on as memory_kinds, region as memory_kind_region};
/// mac: `VICTORY_METAL_PHYS_LAZY=map`: whether the title's large physical
/// allocations are made of sections made resident when first mapped, their
/// pages, and the fewest pages an allocation is made so from.
pub use metal::lazy_sections::{
    least as phys_lazy_least, on as phys_lazy_on, pages as phys_lazy_pages, resident_counts as phys_lazy_resident_counts,
};
/// mac: `VICTORY_METAL_ALIAS_LAZY=1`: whether a physical allocation of so
/// many pages is the title's pool of render targets, to be made of small
/// sections resident when the GPU reaches them, and such a section's pages.
pub use metal::lazy_sections::{POOL_SECTION_PAGES as alias_lazy_section_pages, pool_allocation as alias_lazy_pool};
/// mac: `VICTORY_METAL_ALIAS_SHARE=1`: the title's pool of render targets
/// told of its reservation, and the way to ask what physical pages are
/// mapped in it (`metal::poolheap`).
#[cfg(windows)]
pub use metal::poolheap::{mapped_pages_from as alias_pool_pages_from, pages_changed as title_pages_changed, reservation as alias_pool_reservation};
/// mac: `VICTORY_METAL_INDIRECT_GONE` (log only): whether it is on.
pub use metal::indirect_gone::on as indirect_gone_on;
/// mac: `VICTORY_MEMORY_LEDGER` (log only): whether it is on, and a CPU
/// cache of a crate above this one for its process line.
pub use metal::ledger::{cpu_part as ledger_cpu_part, on as ledger_on};
/// mac: `VICTORY_MEMORY_COUNT=1` (log only): whether it is on, and the
/// application's allocator in words for its line.
pub use metal::memory_count::{on as memory_count_on, our_heap as memory_count_our_heap};
#[cfg(windows)]
pub use native_metal::{
    on as native_metal_on, private_committed as native_private_committed, private_released as native_private_released,
    section_dropped as native_section_dropped, section_made as native_section_made,
};
#[cfg(windows)]
pub use watch::{
    Writing as KernelWrite, crossarch, fault_tracking, rosetta, stores_need_patching, title_floor, title_memory_aliased,
    title_memory_remapped, writing as kernel_will_write,
};

/// [`shader_cache::under_wine`], asked once: it looks `wine_get_version` up
/// in ntdll, which takes Wine's loader lock, and draws ask it per descriptor,
/// barrier and heap write. Not in `shader_cache`, whose bytes key the
/// translation caches.
#[cfg(windows)]
pub(crate) fn under_wine() -> bool {
    static WINE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WINE.get_or_init(shader_cache::under_wine)
}

/// [`shader_cache::runtime_options`], asked once: it asks Wine for its version
/// twice and every switch, at each translation. Each is read once a run, so
/// the answer is always the same. Here for the reason [`under_wine`] is.
/// (After macbox-gdk #262, b32e877, GPL-3.0.)
#[cfg(windows)]
pub(crate) fn translation_options() -> victory_shader::emit::Options {
    static OPTIONS: std::sync::OnceLock<victory_shader::emit::Options> = std::sync::OnceLock::new();
    *OPTIONS.get_or_init(shader_cache::runtime_options)
}

/// Whether the program in `container` gets the exact order of shared LDS
/// (`VICTORY_HALVES_LDS_ORDER`): every program with `1`, those listed with a list.
pub fn halves_lds_order_for(container: &[u8]) -> bool {
    mac_switches::lds_order_for(&blake3::hash(container).to_hex()[..16])
}

/// [`shader_cache::host_shader`] for the warm-up (`victory translate --cache`),
/// with what the title's pipelines add for the programs a list names
/// ([`warm_options`]), so that they find what it made.
#[cfg(windows)]
pub fn warm_shader(container: &[u8]) -> (Result<victory_shader::emit::HostShader, String>, bool) {
    match warm_options(container) {
        Some(options) => shader_cache::host_shader_with(container, options),
        None => shader_cache::host_shader(container),
    }
}

/// What a program listed in `VICTORY_HALVES_LDS_ORDER` is translated with
/// (compute programs, all that share LDS); `None` for any other. Here and not
/// in `shader_cache`, whose text is part of every translation's key.
///
/// The stage is not looked at: a program of another one in the list would only
/// be warmed under a key the title does not ask for. Nor are the programs whose
/// container is replaced (`road_normals::container` and the like): before one of
/// those is listed, the replacement has to be made here too.
#[cfg(windows)]
pub(crate) fn warm_options(container: &[u8]) -> Option<victory_shader::emit::Options> {
    if mac_switches::lds_order() || !halves_lds_order_for(container) {
        return None;
    }
    let mut options = translation_options();
    options.lds_order = true;
    Some(shader_cache::first_options(true, &blake3::hash(container).to_hex()[..16], options))
}

/// A whole file, read without asking for its size or other metadata.
/// `std::fs::read` and `read_to_end` call `File::metadata()`, which Wine
/// answers with `NtQueryVolumeInformationFile`: an ioctl to its mount
/// manager whose completion runs as a system APC inside Wine's virtual
/// memory lock. Under Rosetta a thread was paused there by SIGUSR1 with
/// the lock held, and every other thread then waited on it for good (#50).
/// The shader cache read files this way on the pipeline workers.
pub fn read_file(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 1 << 16];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok(out),
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

#[cfg(windows)]
pub use victory_pipeline::make_dir;

#[cfg(test)]
mod read_file_tests {
    #[test]
    fn whole_files_come_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        for len in [0usize, 1, 65_535, 65_536, 65_537, 300_000] {
            let path = dir.path().join(format!("f{len}"));
            let data: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
            std::fs::write(&path, &data).unwrap();
            assert_eq!(super::read_file(&path).unwrap(), data, "{len} bytes");
        }
        assert!(super::read_file(&dir.path().join("missing")).is_err());
    }
}
