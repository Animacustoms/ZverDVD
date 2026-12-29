//! The title's own keyboard and mouse in its input mapper, build 1.0.2.1
//! (addresses are offsets into the image; the numbers in the text are too).
//!
//! What the title has, and what is missing in it:
//! - A keyboard and mouse device ([`KBM_DEVICE`]) that is updated every frame
//!   and sends an event for each key that changed ([`KBM_UPDATE`]). Its mouse
//!   is constants: no button, no wheel, no motion.
//! - An input mapper with 8 slots for devices ([`SLOTS`]). Only the user's
//!   pad is ever put in one ([`ATTACH`]); the engine itself takes more.
//! - The mapper's listener ([`QUEUE_EVENT`]) queues an event `{number << 8 |
//!   device, flags, 0, value}` for the mapper's next update ([`TICK`]),
//!   unless that number's kind is in a set it clears each update.
//!
//! What this module does:
//! - In front of the mapper's update it attaches the device the title's own
//!   way once the pad is there, puts [`kbm_listener`] in its slot, and sends
//!   the mouse's motion as `MOUSE_X/Y`.
//! - In place of the device's update it sends the keys as the title does,
//!   then the real mouse: the cursor, the buttons, the wheel.
//! - The listener gives each key the number its route asks for
//!   (`crate::full::keymap`) and keeps account of what the mapper has down
//!   ([`sources`]).
//!
//! Threads: the title updates its devices and its mapper under one input
//! lock, so the two hooks and the listener never run at once. The window's
//! thread only sets atomics here. No lock of ours is held while the title's
//! code runs.
//!
//! The mouse in the mapper follows Darner (GPL-3.0, TrustNo1), the attached
//! device VODKA 0.7.0.
//!
//! From larp-macos (`crates/larp-hle/src/nativekbm.rs`, GPL-3.0-or-later).

mod axes;
mod reel;
mod sources;
pub(crate) mod ui;

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Instant;

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::input::{
    self, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT, BUTTON_X1, BUTTON_X2, Whose,
};
use crate::full::input_state;
pub(crate) use crate::full::{Image, Part, on, plays};
use axes::{FlightConfig, FlightStick, Motion, Reads, Stick};
use sources::Sources;

/// The mapper's update (no arguments), detoured: the tick.
const TICK: usize = 0x041c_b8e0;
/// `push rsi; sub rsp, 0x20`: whole instructions that can move.
const TICK_PROLOGUE: Hashed = Hashed::new(5, "688a422707096942");
const TICK_CODE: Hashed = Hashed::new(32, "7a7d0df6184b08e9");
/// The title's lock and unlock (`rcx` = the lock; recursive).
const LOCK: usize = 0x0000_4b40;
const LOCK_CODE: Hashed = Hashed::new(16, "7e4fd5fb5c1a0154");
const UNLOCK: usize = 0x04d9_dab0;
const UNLOCK_CODE: Hashed = Hashed::new(16, "030e349d594e2783");
/// The mapper's lock (what `0x41c9310`, `0x19cfa60` and `0x41cb8e0` take).
const MAPPER_LOCK: usize = 0x0ab7_7b98;

/// Attaches a device to the mapper (`cl` = device index).
const ATTACH: usize = 0x041c_9310;
const ATTACH_CODE: Hashed = Hashed::new(32, "9dd9c904a9158f51");
/// A device's place in the device list (`rcx` = device; 0xff = none).
const DEVICE_INDEX: usize = 0x0545_79f0;
const DEVICE_INDEX_CODE: Hashed = Hashed::new(16, "32c3894794a1ff07");
/// The mapper's listener (`rcx` = mapper, `rdx` = event), the mapper, its queue's count.
const QUEUE_EVENT: usize = 0x041c_94d0;
const QUEUE_EVENT_CODE: Hashed = Hashed::new(32, "cd818ef7eb3b400c");
const MAPPER: usize = 0x0ab7_7b90;
const QUEUE_COUNT: usize = MAPPER + 0x26b8;
/// The mapper's 8 device slots (listener nodes).
const SLOTS: usize = 0x0ab7_a0c0;
const SLOT_SIZE: usize = 0x30;
const SLOT_DEVICE: usize = 0x28;
const SLOT_COUNT: usize = 8;
/// The title's list of devices has this many places.
const DEVICE_COUNT: u8 = 0x20;
/// The keyboard and mouse device and its function table.
pub(crate) const KBM_DEVICE: usize = 0x09ab_1bc0;
const KBM_VTABLE: usize = 0x065f_2100;

/// The device's update (`rcx` = device, `rdx` = 0), detoured.
const KBM_UPDATE: usize = 0x0545_7890;
/// `push rsi; push rdi; push rbx; sub rsp, 0x40`.
const KBM_UPDATE_PROLOGUE: Hashed = Hashed::new(7, "183c2e9371bdb247");
const KBM_UPDATE_CODE: Hashed = Hashed::new(32, "d1bfdff6909e8ef4");
/// Its two senders: a key or button (`rcx` = device, `edx` = param, `r8b` =
/// down) and a value (`rcx` = device, `rdx` = stored value, `r8d` = param,
/// `r9` = flags, 5th = value).
const KEY_EVENT: usize = 0x043a_1890;
/// 15 bytes: the 16th (`0x65`) starts a `gs:[0x58]` TLS read the loader rewrites at load time.
const KEY_EVENT_CODE: Hashed = Hashed::new(15, "413a4d38aca940be");
const VALUE_EVENT: usize = 0x00a7_5a50;
const VALUE_EVENT_CODE: Hashed = Hashed::new(16, "ceee231f00a41a1c");
/// The key table (two halves of 0x100) and the half in use.
const KEY_TABLE: usize = 0x09ab_17e8;
const KEY_HALF: usize = 0x09ab_1ae8;
const KEY_HALF_SIZE: usize = 0x100;
/// The keys the device's update looks at.
const KEY_COUNT: u32 = 0xff;
/// The last input used (`{number << 8 | device}`), as of this frame.
const LAST_INPUT_FRAME: usize = 0x0ab7_b114;
/// A device's slot 2 of its table is its update.
const VTABLE_UPDATE: usize = 0x10;

/// The device's stored values (`device + ...`), as the title's update uses them.
const STORED_CURSOR_X: usize = 0x28;
const STORED_CURSOR_Y: usize = 0x2c;
const STORED_MOUSE_X: usize = 0x30;
const STORED_MOUSE_Y: usize = 0x34;

const MOUSE_LEFT: u32 = 0x1000;
const MOUSE_WHEEL_UP: u32 = 0x1008;
const MOUSE_WHEEL_DOWN: u32 = 0x1009;
const MOUSE_X: u32 = 0x100a;
const MOUSE_Y: u32 = 0x100b;
const CURSOR_X: u32 = 0x2000;
const CURSOR_Y: u32 = 0x2001;
const PAD_KIND: u32 = 0x3000;
/// An event's flags: a value, a release.
const FLAGS_VALUE: u32 = 3;
const FLAGS_RELEASED: u32 = 11;
const FLAG_RELEASED: u32 = 8;
/// Before the contexts are read, those asked for in this time count as on.
const ASKED_WITHIN_US: u64 = 250_000;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_TICK: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_UPDATE: AtomicUsize = AtomicUsize::new(0);
const NO_DEVICE: u32 = 0xff;
/// The device's number while it is in the mapper.
static KBM_INDEX: AtomicU32 = AtomicU32::new(NO_DEVICE);

fn now_us() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    u64::try_from(START.elapsed().as_micros()).unwrap_or(u64::MAX)
}

fn base() -> usize {
    BASE.load(Ordering::Acquire)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `f` for a hook: a panic stops here and never reaches the title.
pub(crate) fn guarded(f: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                "native keyboard and mouse: a hook failed, its input is dropped (said once)"
            )
        });
    }
}

/// Reads a value of the image that [`PART`] named in its plan.
fn read_u32(rva: usize) -> u32 {
    // SAFETY: `BASE` is set once every range of `plan` was found inside the
    // mapped image; the title writes these aligned words on the thread
    // that calls the hooks.
    unsafe { ((base() + rva) as *const u32).read_volatile() }
}

fn read_u8(rva: usize) -> u8 {
    // SAFETY: as in `read_u32`.
    unsafe { ((base() + rva) as *const u8).read_volatile() }
}

// ---------------------------------------------------------------------------
// The title's functions.
// ---------------------------------------------------------------------------

/// (What it leaves in `rax` is handed on, though nothing is known to read it.)
type TickFn = unsafe extern "C" fn() -> u64;
type AttachFn = unsafe extern "C" fn(u32);
type DeviceIndexFn = unsafe extern "C" fn(usize) -> u32;
type UpdateFn = unsafe extern "C" fn(usize, usize) -> u64;
type KeyEventFn = unsafe extern "C" fn(usize, u32, u32);
type ValueEventFn = unsafe extern "C" fn(usize, usize, u32, *const u32, f32);
/// (As `full::lastinput` has the same function.)
type ListenerFn = unsafe extern "C" fn(usize, *const Event) -> u64;

/// A device event as the title's devices build it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Event {
    /// `number << 8 | device`.
    pub id: u32,
    pub flags: u32,
    pub zero: u32,
    pub value: f32,
}
const _: () = assert!(size_of::<Event>() == 0x10 && std::mem::offset_of!(Event, value) == 0xc);

/// The device's own two senders, for calls out of the title's updates.
#[derive(Clone, Copy)]
struct Sender {
    base: usize,
}

impl Sender {
    fn device(self) -> usize {
        self.base + KBM_DEVICE
    }

    /// A key or button goes down or up.
    fn key(self, param: u32, down: bool) {
        // SAFETY: the title's sender (its bytes were compared) with the
        // device it belongs to, inside an update the title runs under its
        // input lock.
        unsafe {
            std::mem::transmute::<usize, KeyEventFn>(self.base + KEY_EVENT)(
                self.device(),
                param,
                u32::from(down),
            )
        };
    }

    /// A value; the title sends it only when it is not `stored`'s.
    fn value_at(self, stored: usize, param: u32, flags: u32, value: f32) {
        // SAFETY: as in `key`; `stored` is a live f32 only this thread writes.
        unsafe {
            std::mem::transmute::<usize, ValueEventFn>(self.base + VALUE_EVENT)(
                self.device(),
                stored,
                param,
                &flags,
                value,
            )
        };
    }

    /// An axis of the device, whose last value is at `device + stored`.
    fn axis(self, stored: usize, param: u32, value: f32) {
        self.value_at(self.device() + stored, param, FLAGS_VALUE, value);
    }
}

// ---------------------------------------------------------------------------
// Which device is used.
// ---------------------------------------------------------------------------

const USED_NONE: u8 = 0;
const USED_KEYBOARD: u8 = 1;
const USED_PAD: u8 = 2;
/// The title's device in use, read once per mapper update.
static IN_USE: AtomicU8 = AtomicU8::new(USED_NONE);

/// Whose `last` (`{number << 8 | device}`) is, with the device `kbm`.
fn used(last: u32, kbm: u32) -> u8 {
    if kbm != NO_DEVICE && last & 0xff == kbm {
        USED_KEYBOARD
    } else if (last >> 8) & 0xf000 == PAD_KIND {
        USED_PAD
    } else {
        USED_NONE
    }
}

/// The last input was the title's keyboard and mouse device's. One atomic.
pub(crate) fn keyboard_mouse_in_use() -> bool {
    IN_USE.load(Ordering::Relaxed) == USED_KEYBOARD
}

/// The last input was a pad's.
pub(crate) fn pad_in_use() -> bool {
    IN_USE.load(Ordering::Relaxed) == USED_PAD
}

std::thread_local! {
    /// Set while this thread sends cursor events that only sync the stored value.
    static CURSOR_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The cursor events being sent now only bring the device's stored value to
/// where the cursor is: nobody moved it (`crate::full::lastinput`).
pub(crate) fn cursor_sync_now() -> bool {
    CURSOR_SYNC.with(std::cell::Cell::get)
}

/// The number of the device in the mapper.
fn device_index() -> Option<u32> {
    Some(KBM_INDEX.load(Ordering::Relaxed))
        .filter(|&i| i != NO_DEVICE && input_state::keyboard_attached())
}

// ---------------------------------------------------------------------------
// The window's thread.
// ---------------------------------------------------------------------------

/// What the mouse moved and no whole count was sent of yet.
static MOTION_REST: Mutex<[f64; 2]> = Mutex::new([0.0; 2]);

/// The mouse's motion since the last update in whole counts, which is what
/// the title's device has; the rest of a slow motion waits for the next.
fn take_counts() -> (i32, i32) {
    let mut rest = lock(&MOTION_REST);
    let [dx, dy] = whole_counts(&mut rest, input::motion());
    if dx != 0 || dy != 0 {
        crate::full::lastinput::note_raw_motion(dx, dy);
    }
    (dx, dy)
}

fn whole_counts(rest: &mut [f64; 2], moved: [f64; 2]) -> [i32; 2] {
    std::array::from_fn(|i| {
        rest[i] += moved[i];
        let whole = rest[i].trunc();
        rest[i] -= whole;
        whole as i32
    })
}

/// The title gets no key, button or notch now.
fn withheld() -> bool {
    !input::focused() || ui::key_page_captures()
}

// ---------------------------------------------------------------------------
// The mapper's update.
// ---------------------------------------------------------------------------

static STICK: Mutex<Stick> = Mutex::new(Stick::NEW);
static FLIGHT: Mutex<FlightStick> = Mutex::new(FlightStick::NEW);

/// In place of [`TICK`]: ours, then the title's update, whose answer it gives.
unsafe extern "C" fn tick_hook() -> u64 {
    let original = ORIGINAL_TICK.load(Ordering::Acquire);
    // SAFETY: the loader stored the moved entry of `TICK` before the hook
    // could be reached; it takes nothing.
    let title_update = || unsafe { std::mem::transmute::<usize, TickFn>(original)() };
    if !on() {
        return title_update();
    }
    guarded(before_update);
    // Asked once: the title's update must run exactly once.
    let mut recompile = false;
    guarded(|| recompile = ui::recompile_pending());
    // Not while the camera reads the bindings the compile frees: then at the
    // next update.
    let alone = if recompile {
        input_state::change_bindings()
    } else {
        None
    };
    if alone.is_some() {
        // The mapper's lock is held across both (it is recursive), so that
        // the update rebuilds its bindings from the new data before anything
        // reads them.
        let ran = input_state::with_mapper_lock(|| {
            let mut compiled = false;
            guarded(|| {
                reel::send_motion(0, 0, reel::Owner::Nobody);
                reel::forget_check();
                compiled = ui::recompile_at_update_start();
            });
            let answer = title_update();
            if compiled {
                guarded(ui::after_update_rebuild);
            }
            answer
        });
        if let Some(answer) = ran {
            return answer;
        }
    }
    let answer = title_update();
    guarded(reel::check_delivery);
    answer
}

fn before_update() {
    input_state::note_mapper_update();
    // First: the rest of the update, and the next poll of the mouse, go by
    // this frame's menus.
    crate::full::inputcontexts::tick();
    IN_USE.store(
        used(
            read_u32(LAST_INPUT_FRAME),
            KBM_INDEX.load(Ordering::Relaxed),
        ),
        Ordering::Relaxed,
    );
    // A reel that ended gives the mouse back before its motion goes out.
    crate::full::keymap::fishing_prompt_tick();
    if plays() {
        keep_attached();
        send_motion();
    }
    crate::full::playerstate::tick();
    crate::full::keymap::prompt_world_tick();
    crate::full::carryprobe::tick();
}

/// The counts since the last update as `MOUSE_X/Y`: the flight stick's
/// position in a pilot's seat, else the centred stick of a minigame that
/// reads a position, else the motion itself. The sender skips a value that
/// did not change, so a still mouse sends one 0.
fn send_motion() {
    let flying = crate::full::vehicle::update_flight_mouse();
    let (dx, dy) = take_counts();
    if device_index().is_none() {
        reel::send_motion(0, 0, reel::without_mouse());
        return;
    }
    let (dx, dy) = if withheld() { (0, 0) } else { (dx, dy) };
    let owner = if crate::full::fishing_mouse::active() {
        reel::Owner::Mouse
    } else {
        reel::without_mouse()
    };
    let (dx, dy) = if reel::send_motion(dx, dy, owner) {
        (0, 0)
    } else {
        (dx, dy)
    };
    static CONFIG: LazyLock<FlightConfig> = LazyLock::new(FlightConfig::from_switches);
    let flight = lock(&FLIGHT).step(dx, dy, flying, now_us(), &CONFIG);
    let gain = input_state::minigame_mouse_gain();
    let [x, y] = flight.or_else(|| centred(dx, dy, gain)).unwrap_or_else(|| {
        let in_minigame = crate::full::inputcontexts::mouse_axis_context_listed() == Some(true);
        let unit = crate::full::mouselook::UNIT * if in_minigame { gain } else { 1.0 };
        [dx as f32 * unit, dy as f32 * unit]
    });
    if dx != 0 || dy != 0 {
        crate::full::mouselook::note_motion();
    }
    let send = Sender { base: base() };
    send.axis(STORED_MOUSE_X, MOUSE_X, x);
    send.axis(STORED_MOUSE_Y, MOUSE_Y, y);
}

/// The centred stick, while a position context is on (and one 0 after).
fn centred(dx: i32, dy: i32, gain: f32) -> Option<[f32; 2]> {
    let context = crate::full::inputcontexts::position_axis_context();
    let reads = if context != 0
        && crate::full::inputrules::mouse_axis_click_contexts().contains(&context)
    {
        Reads::WithClick {
            held: SENT_BUTTONS.load(Ordering::Relaxed) & BUTTON_LEFT != 0,
        }
    } else {
        Reads::Always
    };
    lock(&STICK)
        .step(
            Motion {
                dx,
                dy,
                unit: crate::full::mouselook::UNIT * gain,
            },
            context,
            reads,
        )
        .0
}

// ---------------------------------------------------------------------------
// Attaching the device.
// ---------------------------------------------------------------------------

fn slot_device(i: usize) -> u8 {
    read_u8(SLOTS + i * SLOT_SIZE + SLOT_DEVICE)
}

fn slot_of(device: u8) -> Option<usize> {
    (0..SLOT_COUNT).find(|&i| slot_device(i) == device)
}

/// A slot's listener node: `{context, function}`.
fn slot_node(slot: usize) -> usize {
    base() + SLOTS + slot * SLOT_SIZE
}

fn node_words(node: usize) -> (usize, usize) {
    // SAFETY: a slot of the mapper inside the image (`plan`), read on the
    // thread that attaches devices.
    unsafe {
        (
            (node as *const usize).read_volatile(),
            ((node + 8) as *const usize).read_volatile(),
        )
    }
}

/// Attaches the device, and again when the title dropped it: without it the
/// virtual pad serves the keyboard and mouse.
fn keep_attached() {
    if let Some(index) = device_index() {
        let ours = slot_of(index as u8)
            .is_some_and(|s| node_words(slot_node(s)).1 == kbm_listener as *const () as usize);
        if ours {
            return;
        }
        input_state::set_keyboard_attached(false);
        KBM_INDEX.store(NO_DEVICE, Ordering::Relaxed);
        lock(&SOURCES).detached();
        tracing::info!(
            "native keyboard and mouse: the title let its keyboard device go, attaching it again"
        );
    }
    match attach() {
        Ok(()) => REFUSED.store(0, Ordering::Relaxed),
        Err(why) => refused(why),
    }
}

/// Why the title's keyboard device could not be attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotYet {
    /// The title is still starting, or has no pad.
    Waits(&'static str),
    /// Nothing in the title makes this better.
    Refused(&'static str),
}

/// Updates in a row with a [`NotYet::Refused`] after which the mode ends. The
/// player has `VICTORY_MOUSE=direct` meanwhile, but without the nine actions:
/// those start only once this mode is over.
const REFUSED_MOST: u32 = 300;
static REFUSED: AtomicU32 = AtomicU32::new(0);

fn refused(why: NotYet) {
    static LAST: Mutex<Option<NotYet>> = Mutex::new(None);
    if lock(&LAST).replace(why) != Some(why) {
        tracing::info!(
            ?why,
            "native keyboard and mouse: waiting to attach the title's keyboard device"
        );
    }
    match why {
        NotYet::Waits(_) => REFUSED.store(0, Ordering::Relaxed),
        NotYet::Refused(why) => {
            if REFUSED.fetch_add(1, Ordering::Relaxed) + 1 >= REFUSED_MOST {
                REFUSED.store(0, Ordering::Relaxed);
                crate::full::give_up(&format!("the title's keyboard device: {why}"));
            }
        }
    }
}

fn attach() -> Result<(), NotYet> {
    use NotYet::{Refused, Waits};
    let base = base();
    let device = base + KBM_DEVICE;
    // SAFETY: the static device object inside the image (`plan`).
    let vtable = unsafe { (device as *const usize).read_volatile() };
    if vtable != base + KBM_VTABLE {
        return Err(Waits("the title has not made it yet"));
    }
    // SAFETY: the title's function (its bytes were compared) with a device
    // it has made; under the input lock, as the title calls it.
    let index =
        unsafe { std::mem::transmute::<usize, DeviceIndexFn>(base + DEVICE_INDEX)(device) } & 0xff;
    let index = u8::try_from(index)
        .ok()
        .filter(|&i| i < DEVICE_COUNT)
        .ok_or(Refused("it is not in the title's list of devices"))?;
    match slot_device(0) {
        0xff => return Err(Waits("the user's pad is not in the mapper yet")),
        pad if pad == index => return Err(Refused("it holds the user's pad's place")),
        _ => {}
    }
    if slot_of(index).is_none() {
        // SAFETY: the title's function (its bytes were compared), on the
        // thread and under the lock of the title's own attach.
        unsafe { std::mem::transmute::<usize, AttachFn>(base + ATTACH)(u32::from(index)) };
    }
    let slot = slot_of(index).ok_or(Refused("the mapper has no free place"))?;
    let node = slot_node(slot);
    let ours = kbm_listener as *const () as usize;
    let (context, function) = node_words(node);
    if context != base + MAPPER || (function != base + QUEUE_EVENT && function != ours) {
        return Err(Refused(
            "its place in the mapper has a listener of somebody else",
        ));
    }
    // The title told the mapper of the keys down now, as themselves.
    lock(&SOURCES).attached(|key| key < KEY_COUNT && key_down(key as usize));
    // SAFETY: the aligned function pointer of that node, just compared; the
    // title calls either function, and ours hands every event on.
    unsafe { (*((node + 8) as *const AtomicUsize)).store(ours, Ordering::Release) };
    KBM_INDEX.store(u32::from(index), Ordering::Relaxed);
    input_state::set_keyboard_attached(true);
    tracing::info!(
        slot,
        device = index,
        "native keyboard and mouse: the title's keyboard device is attached"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// The listener.
// ---------------------------------------------------------------------------

/// What the mapper has of the device; changed only on the title's input
/// thread, never held while the title runs.
static SOURCES: Mutex<Sources> = Mutex::new(Sources::new());

fn queue_len() -> u16 {
    // SAFETY: the mapper's queue count inside the image (`plan`), read with
    // the mapper's lock held.
    unsafe { ((base() + QUEUE_COUNT) as *const u16).read_volatile() }
}

/// Hands an event to the mapper; whether it was queued. The title drops one
/// whose kind it does not take in this update.
fn forward(event: &Event) -> bool {
    hand_on(event).0
}

/// [`forward`], and what the title's listener answered; 0 if it was not
/// called.
fn hand_on(event: &Event) -> (bool, u64) {
    input_state::with_mapper_lock(|| {
        let before = queue_len();
        // SAFETY: the title's listener (its bytes were compared) with the
        // mapper it belongs to and an event of its layout.
        let answer = unsafe {
            std::mem::transmute::<usize, ListenerFn>(base() + QUEUE_EVENT)(base() + MAPPER, event)
        };
        (queue_len() != before, answer)
    })
    .unwrap_or((false, 0))
}

/// The keyboard device's place in the mapper calls this in place of
/// [`QUEUE_EVENT`]. The answer is the title's listener's for the event that
/// went on to it, 0 for one that did not.
unsafe extern "C" fn kbm_listener(_mapper: usize, event: *const Event) -> u64 {
    if event.is_null() {
        return 0;
    }
    // SAFETY: the device's event, valid for the call.
    let event = unsafe { event.read() };
    let mut answer = 0;
    match heard(event.id >> 8, plays() || RESTING.load(Ordering::Relaxed)) {
        Heard::Ours => guarded(|| answer = on_event(event)),
        Heard::Directs => guarded(|| answer = hand_on(&event).1),
        Heard::Nobodys => {}
    }
    answer
}

/// Whose an event of the title's keyboard device is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heard {
    Ours,
    /// The nine actions of `crate::mouse::actions`, which come by the same
    /// device: they go on as they are.
    Directs,
    /// The mode does not play: the keyboard is the stand-in pad's, and the
    /// title's device says no key a second time.
    Nobodys,
}

fn heard(source: u32, plays: bool) -> Heard {
    if plays {
        Heard::Ours
    } else if crate::mouse::actions::is_source(source) {
        Heard::Directs
    } else {
        Heard::Nobodys
    }
}

/// Whether the mapper may hear an event from `source`, whichever listener it
/// came by. Without the mode the title's keyboard device says nothing but the
/// nine actions: our keys stay in the title's mappings until it makes them
/// again, and once the device is attached anew (by the title, or by
/// `crate::mouse::actions`) its events no longer pass [`kbm_listener`].
pub(crate) fn mapper_hears(source: u32) -> bool {
    source >= PAD_KIND
        || heard(source, plays() || RESTING.load(Ordering::Relaxed)) != Heard::Nobodys
}

/// The answer is as [`kbm_listener`]'s.
fn on_event(event: Event) -> u64 {
    let key = event.id >> 8;
    if !Sources::keeps(key) {
        return hand_on(&event).1;
    }
    let level = if event.flags & FLAG_RELEASED != 0 {
        0.0
    } else {
        event.value
    };
    if level > 0.0 && withheld() {
        return 0;
    }
    deliver(key, level, event)
}

/// Sends `key` at `level` as the number it is down as, or the one its route
/// says now. The answer is as [`kbm_listener`]'s.
fn deliver(key: u32, level: f32, event: Event) -> u64 {
    let down_as = lock(&SOURCES).held(key, level);
    let param = match down_as {
        Some(param) => param,
        None if level > 0.0 => route(key),
        // Down since before the device was attached: up as itself.
        None => key,
    };
    if crate::full::fishing_mouse::KEYS.contains(&key)
        && down_as.is_none()
        && reel::key_edge(key, param, level > 0.0)
    {
        lock(&SOURCES).forget(key);
        return 0;
    }
    if crate::full::fishing_mouse::KEYS.contains(&key) && level == 0.0 && down_as.is_some() {
        reel::key_edge(key, key, false);
    }
    if (down_as.is_none() || level == 0.0) && crate::full::carryprobe::takes_key(key, level > 0.0) {
        lock(&SOURCES).forget(key);
        return 0;
    }
    let (queued, answer) = hand_on(&Event {
        id: (param << 8) | (event.id & 0xff),
        ..event
    });
    if queued {
        lock(&SOURCES).queued(key, param, level);
    }
    answer
}

/// Sends again what the mapper dropped or still has down.
fn deliver_due(device: u32) {
    let due = lock(&SOURCES).due();
    for d in due {
        let flags = crate::full::triggerpressure::flags_for(d.level);
        deliver(
            d.key,
            d.level,
            Event {
                id: device,
                flags,
                zero: 0,
                value: d.level,
            },
        );
    }
}

/// Where Esc goes now: a screen's "back" or the pause.
pub(crate) fn esc_route() -> u32 {
    use crate::full::keymap::{KEY_ESC_GAME, KEY_ESCAPE};
    let back =
        crate::full::inputcontexts::esc_route_now().is_some() || ui::esc_option_now().is_some();
    if back { KEY_ESCAPE } else { KEY_ESC_GAME }
}

fn contexts_on() -> Arc<[u32]> {
    crate::full::inputcontexts::active_contexts()
        .unwrap_or_else(|| crate::full::inputcontexts::contexts_now(ASKED_WITHIN_US).into())
}

/// The number a press of `key` goes as.
fn route(key: u32) -> u32 {
    if !crate::full::keymap::live() {
        key
    } else if key == crate::full::keymap::KEY_ESCAPE {
        esc_route()
    } else {
        crate::full::keymap::press_param(key, &contexts_on())
    }
}

// ---------------------------------------------------------------------------
// The device's update.
// ---------------------------------------------------------------------------

const BUTTONS: [u32; 5] = [
    BUTTON_LEFT,
    BUTTON_RIGHT,
    BUTTON_MIDDLE,
    BUTTON_X1,
    BUTTON_X2,
];
/// The buttons the last update sent as down.
static SENT_BUTTONS: AtomicU32 = AtomicU32::new(0);
/// The cursor events went out at the last update.
static CURSOR_OURS: AtomicBool = AtomicBool::new(false);

/// The buttons sent as a trigger's partial pressure (`crate::full::triggerpressure`)
/// and the wheel's notches.
#[derive(Clone, Copy)]
struct Hands {
    ramp: [crate::full::triggerpressure::Ramp; 5],
    rearm: [crate::full::triggerpressure::Rearm; 5],
    /// The button goes as a value now.
    analog: [bool; 5],
    /// Held on from a time as a value: a key again only once let go.
    held_over: [bool; 5],
    /// The value button pressed last: the wheel sets its value.
    last_pressed: Option<usize>,
    last: Option<Instant>,
    /// The notch pressed at the last update, per way (up, down).
    notch: [bool; 2],
}

impl Hands {
    const NEW: Self = Self {
        ramp: [crate::full::triggerpressure::Ramp {
            level: 0.0,
            set: false,
        }; 5],
        rearm: [crate::full::triggerpressure::Rearm::new(); 5],
        analog: [false; 5],
        held_over: [false; 5],
        last_pressed: None,
        last: None,
        notch: [false; 2],
    };
}

/// Used by the device's update alone; copied out while the title runs.
static HANDS: Mutex<Hands> = Mutex::new(Hands::NEW);
/// The value the title's sender keeps per button: it compares, then writes it.
static STORED_BUTTONS: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];

/// Whether the key is down in the half of the key table in use.
fn key_down(key: usize) -> bool {
    let half = (read_u32(KEY_HALF) & 1) as usize;
    read_u8(KEY_TABLE + half * KEY_HALF_SIZE + key) != 0
}

/// In place of [`KBM_UPDATE`]. The caller gets the title's answer; 0 where the
/// update is ours and the title's does not run.
unsafe extern "C" fn kbm_update_hook(device: usize, arg: usize) -> u64 {
    let on = plays();
    let index = if on {
        device_index().filter(|_| device == base() + KBM_DEVICE)
    } else {
        None
    };
    let Some(index) = index else {
        if on && input::let_go_asked() {
            guarded(let_go);
        }
        if !on && ENDING.load(Ordering::Relaxed) != 0 && device == base() + KBM_DEVICE {
            guarded(end_of_the_mode);
        }
        let original = ORIGINAL_UPDATE.load(Ordering::Acquire);
        // SAFETY: the loader stored the moved entry of `KBM_UPDATE` before
        // the hook could be reached; its own arguments.
        return unsafe { std::mem::transmute::<usize, UpdateFn>(original)(device, arg) };
    };
    guarded(|| update_device(index));
    0
}

/// Updates that let go of what the mapper has from us, once the mode ended:
/// the title drops an event whose kind it does not take in an update.
const ENDS_IN: u32 = 60;
static ENDING: AtomicU32 = AtomicU32::new(0);
/// Our own events of such an update pass the listener.
static RESTING: AtomicBool = AtomicBool::new(false);

/// The mode ends ([`crate::full::give_up`]).
pub(crate) fn end() {
    ENDING.store(ENDS_IN, Ordering::Relaxed);
}

/// One update after the mode ended: every key, button and axis goes to rest.
/// On the title's input thread, as [`update_device`].
fn end_of_the_mode() {
    ENDING.fetch_sub(1, Ordering::Relaxed);
    let Some(index) = device_index() else { return };
    let _resting = Resting::new();
    let send = Sender { base: base() };
    let_go();
    let mut hands = *lock(&HANDS);
    send_buttons(send, &mut hands, 0, false, &[]);
    send_notches(send, &mut hands, false);
    *lock(&HANDS) = hands;
    reel::send_motion(0, 0, reel::Owner::Nobody);
    send.axis(STORED_MOUSE_X, MOUSE_X, 0.0);
    send.axis(STORED_MOUSE_Y, MOUSE_Y, 0.0);
    deliver_due(index);
}

/// [`RESTING`] while it lives, a panic included: left on, the title's device
/// would say every key beside the stand-in pad.
struct Resting;

impl Resting {
    fn new() -> Self {
        RESTING.store(true, Ordering::Relaxed);
        Self
    }
}

impl Drop for Resting {
    fn drop(&mut self) {
        RESTING.store(false, Ordering::Relaxed);
    }
}

/// Nothing counts as held or moving any more.
fn let_go() {
    lock(&SOURCES).let_go();
    input::motion();
    *lock(&MOTION_REST) = [0.0; 2];
    crate::full::carryprobe::on_focus_lost();
    crate::full::fishing_mouse::consumer::clear();
    lock(&STICK).rest();
    lock(&FLIGHT).rest();
    input::clear_notches();
    reel::let_go();
}

fn update_device(index: u32) {
    let send = Sender { base: base() };
    let withheld = withheld();
    if input::let_go_asked() || withheld {
        let_go();
    }
    deliver_due(index);
    // The keys, as the title's loop: those whose two halves differ.
    for key in 0..KEY_COUNT as usize {
        if read_u8(KEY_TABLE + key) != read_u8(KEY_TABLE + KEY_HALF_SIZE + key) {
            send.key(key as u32, key_down(key));
        }
    }
    let mouse = input::mouse_now();
    let ours = matches!(
        mouse.whose,
        Whose::Camera | Whose::Pointer(_) | Whose::OnMap
    ) && !withheld;
    let mut hands = *lock(&HANDS);
    let on = if crate::full::keymap::live() {
        contexts_on()
    } else {
        Arc::default()
    };
    send_buttons(
        send,
        &mut hands,
        if ours { mouse.down | mouse.pressed } else { 0 },
        ours,
        &on,
    );
    send_notches(send, &mut hands, ours);
    *lock(&HANDS) = hands;
    let cursor = match mouse.whose {
        Whose::Pointer(at) => Some(at),
        _ => None,
    };
    let was = CURSOR_OURS.swap(cursor.is_some(), Ordering::Relaxed);
    if let Some([x, y]) = cursor {
        // At the first update the mouse is let go, the cursor is where the
        // capture left it: nobody moved it there.
        CURSOR_SYNC.with(|s| s.set(!was));
        send.axis(STORED_CURSOR_X, CURSOR_X, x);
        send.axis(STORED_CURSOR_Y, CURSOR_Y, y);
        CURSOR_SYNC.with(|s| s.set(false));
    }
}

/// The notches the wheel turned since the last update, up as positive.
fn take_all_notches() -> i32 {
    let mut n = 0;
    while input::take_notch(true) {
        n += 1;
    }
    while input::take_notch(false) {
        n -= 1;
    }
    n
}

/// Sends the buttons `want`. One bound to a pad trigger in a minigame that
/// is on (one of the contexts `on`) goes as a value, stepped at every update.
fn send_buttons(send: Sender, hands: &mut Hands, want: u32, ours: bool, on: &[u32]) {
    let cfg = &*crate::full::triggerpressure::CONFIG;
    let now = Instant::now();
    let dt = hands
        .last
        .replace(now)
        .map_or(0.0, |t| now.duration_since(t).as_secs_f32());
    let on = if cfg.on { on } else { &[] };
    let keys = crate::full::keymap::in_mapper();
    // While a value button is held the wheel sets its value.
    let held: [bool; 5] = std::array::from_fn(|i| hands.analog[i] && want & BUTTONS[i] != 0);
    let first_held = held.iter().position(|&h| h);
    let notches = if first_held.is_none() || !ours {
        0
    } else {
        take_all_notches()
    };
    let on_wheel = hands.last_pressed.filter(|&p| held[p]).or(first_held);
    let mut sent = SENT_BUTTONS.load(Ordering::Relaxed);
    for (i, bit) in BUTTONS.into_iter().enumerate() {
        let down = want & bit != 0;
        let param = MOUSE_LEFT + i as u32;
        let stored = STORED_BUTTONS[i].as_ptr() as usize;
        let mut actions = keys.analog_trigger_actions(param, on).peekable();
        let analog = actions.peek().is_some();
        if analog != hands.analog[i] {
            hands.analog[i] = analog;
            hands.ramp[i] = Default::default();
            if analog {
                // What it held as a key is let go first.
                if sent & bit != 0 {
                    send.key(param, false);
                    sent &= !bit;
                }
            } else {
                send.value_at(stored, param, FLAGS_RELEASED, 0.0);
                hands.held_over[i] = down;
            }
        }
        if analog {
            if down && hands.ramp[i].level == 0.0 {
                hands.last_pressed = Some(i);
            }
            let wheel = if on_wheel == Some(i) { notches } else { 0 };
            let mut level = hands.ramp[i].step(down, dt, wheel, cfg);
            if !ours {
                // No slow fall for a window without the focus.
                hands.ramp[i] = Default::default();
                level = 0.0;
            }
            // A script that waits for the trigger's release reads 0 while it
            // is held: one release, then the press starts again.
            let read = if down && cfg.rearm {
                crate::full::triggerpressure::title_reads(
                    actions.map(|a| crate::full::triggerpressure::action_state(send.base, a)),
                )
            } else {
                None
            };
            if hands.rearm[i].observe(level, read) {
                hands.ramp[i].rearm();
                level = 0.0;
            }
            send.value_at(
                stored,
                param,
                crate::full::triggerpressure::flags_for(level),
                level,
            );
            continue;
        }
        hands.held_over[i] &= down;
        if !hands.held_over[i] && down != (sent & bit != 0) {
            send.key(param, down);
            sent ^= bit;
        }
    }
    SENT_BUTTONS.store(sent, Ordering::Relaxed);
}

/// A notch is a press at one update and its release at the next.
fn send_notches(send: Sender, hands: &mut Hands, ours: bool) {
    for (i, param) in [MOUSE_WHEEL_UP, MOUSE_WHEEL_DOWN].into_iter().enumerate() {
        if hands.notch[i] {
            send.key(param, false);
            hands.notch[i] = false;
        } else if ours && input::take_notch(i == 0) {
            send.key(param, true);
            hands.notch[i] = true;
        }
    }
    if !ours {
        input::clear_notches();
    }
}

// ---------------------------------------------------------------------------
// The plan.
// ---------------------------------------------------------------------------

/// The device, the mapper and their hooks.
pub(crate) const PART: Part = Part {
    name: "keyboard device",
    plan,
    placed,
};

fn plan(image: &Image, set: &mut HookSet) -> Result<(), String> {
    set.expect("the mapper's update", TICK, TICK_CODE);
    set.expect("the title's lock", LOCK, LOCK_CODE);
    set.expect("the title's unlock", UNLOCK, UNLOCK_CODE);
    set.expect("the mapper's attach", ATTACH, ATTACH_CODE);
    set.expect("a device's place", DEVICE_INDEX, DEVICE_INDEX_CODE);
    set.expect("the mapper's listener", QUEUE_EVENT, QUEUE_EVENT_CODE);
    set.expect("the keyboard device's update", KBM_UPDATE, KBM_UPDATE_CODE);
    set.expect("the key sender", KEY_EVENT, KEY_EVENT_CODE);
    set.expect("the value sender", VALUE_EVENT, VALUE_EVENT_CODE);
    set.expect(
        "the keyboard device's table",
        KBM_VTABLE + VTABLE_UPDATE,
        &(image.base + KBM_UPDATE).to_le_bytes(),
    );
    set.within("the mapper's lock", MAPPER_LOCK, 0x20);
    set.within("the mapper's queue", QUEUE_COUNT, 2);
    set.within("the mapper's places", SLOTS, SLOT_COUNT * SLOT_SIZE);
    set.within("the keyboard device", KBM_DEVICE, 0x40);
    set.within("the key table", KEY_TABLE, 2 * KEY_HALF_SIZE);
    set.within("the key table's half", KEY_HALF, 4);
    set.within("the last input", LAST_INPUT_FRAME, 4);
    set.detour(
        "the mapper's update",
        TICK,
        TICK_PROLOGUE,
        &[],
        tick_hook as *const () as usize,
        &ORIGINAL_TICK,
    );
    set.detour(
        "the keyboard device's update",
        KBM_UPDATE,
        KBM_UPDATE_PROLOGUE,
        &[],
        kbm_update_hook as *const () as usize,
        &ORIGINAL_UPDATE,
    );
    Ok(())
}

/// The device's function table of a copy of the title, as the loader leaves it.
#[cfg(test)]
pub(crate) fn put_device_table(title: &crate::full::testtitle::Title) {
    title.put(KBM_VTABLE + VTABLE_UPDATE, title.base + KBM_UPDATE);
}

fn placed(image: &Image) {
    let base = image.base;
    input_state::set_mapper_lock(base + LOCK, base + UNLOCK, base + MAPPER_LOCK);
    crate::full::vehicle::know_image(base);
    crate::full::keymap::read_files();
    BASE.store(base, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hooks that could not be taken out again run with the mode off and
    /// without the image's address: they do nothing but the title's part.
    #[test]
    fn with_the_mode_off_the_updates_are_the_titles() {
        static TICKS: AtomicU32 = AtomicU32::new(0);
        static UPDATED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn title_tick() -> u64 {
            TICKS.fetch_add(1, Ordering::Relaxed);
            ANSWER + 1
        }
        const ANSWER: u64 = 0xA5A5_0004_0000_0002;
        unsafe extern "C" fn title_update(device: usize, arg: usize) -> u64 {
            UPDATED.store(device + arg, Ordering::Relaxed);
            ANSWER
        }
        // (The device's update counts ENDING down, which another test does too.)
        let _lock = crate::full::testtitle::test_lock();
        assert!(!on(), "no test turns the mode on");
        ORIGINAL_TICK.store(title_tick as *const () as usize, Ordering::Release);
        ORIGINAL_UPDATE.store(title_update as *const () as usize, Ordering::Release);
        // SAFETY: the originals are the two above, which take any numbers.
        unsafe {
            assert_eq!(tick_hook(), ANSWER + 1);
            // The device's own address too, with the image at 0.
            assert_eq!(kbm_update_hook(KBM_DEVICE, 5), ANSWER);
        }
        assert_eq!(TICKS.load(Ordering::Relaxed), 1);
        assert_eq!(UPDATED.load(Ordering::Relaxed), KBM_DEVICE + 5);
    }

    /// Without this a key would do its action twice: once by the title's
    /// device and once by the stand-in pad.
    #[test]
    fn with_the_mode_off_the_device_says_no_key() {
        let _lock = crate::full::testtitle::test_lock();
        let key = Event {
            id: 0x57 << 8 | 3,
            flags: 0,
            zero: 0,
            value: 1.0,
        };
        lock(&SOURCES).detached();
        lock(&SOURCES).let_go();
        // SAFETY: an event of this frame.
        assert_eq!(unsafe { kbm_listener(0, &key) }, 0, "nobody's event");
        assert!(lock(&SOURCES).due().is_empty(), "it went on to the mapper");
    }

    /// The key to pick up is also reload's: one that went down for reload
    /// stays the title's to its release, whatever prompt comes up meanwhile
    /// and however often it is sent again.
    #[test]
    fn a_key_the_title_has_down_is_not_taken_by_a_prompt() {
        use crate::full::carryprobe::put_key;
        use crate::full::testtitle::{Title, test_lock};
        const R: u32 = 0x52;
        static HEARD: Mutex<Vec<(u32, bool)>> = Mutex::new(Vec::new());
        /// The answer to an event: its number, and bits above the low half.
        fn answer_to(id: u32) -> u64 {
            0xA5A5_0000_0000_0000 | u64::from(id)
        }
        unsafe extern "C" fn queued(mapper: usize, event: *const Event) -> u64 {
            // SAFETY: the event `forward` hands on, and the count of the
            // test's image.
            unsafe {
                let event = event.read();
                lock(&HEARD).push((event.id >> 8, event.flags & FLAG_RELEASED == 0));
                *((mapper + QUEUE_COUNT - MAPPER) as *mut u16) += 1;
                answer_to(event.id)
            }
        }
        unsafe extern "C" fn nothing(_: usize) {}
        let _lock = test_lock();
        let on = crate::full::on_in_this_test();
        let title = Title::new();
        title.put_function(QUEUE_EVENT, queued as *const () as usize);
        title.put(QUEUE_COUNT, 0u16);
        let was = BASE.swap(title.base, Ordering::AcqRel);
        let nothing = nothing as *const () as usize;
        input_state::set_mapper_lock(nothing, nothing, title.base + MAPPER_LOCK);
        lock(&SOURCES).detached();
        lock(&SOURCES).let_go();
        let send = |pressed: bool| {
            let level = if pressed { 1.0 } else { 0.0 };
            let event = Event {
                id: R << 8 | 3,
                flags: if pressed { 0 } else { FLAG_RELEASED },
                zero: 0,
                value: level,
            };
            let answer = deliver(R, level, event);
            let heard = std::mem::take(&mut *lock(&HEARD));
            let titles = if heard.is_empty() { 0 } else { answer_to(event.id) };
            assert_eq!(answer, titles, "the title's answer, or 0 where it was not asked");
            heard
        };
        // One of the nine actions goes on by the listener itself, mode or no mode.
        let action = Event { id: 0x1020 << 8 | 3, flags: 0, zero: 0, value: 1.0 };
        // SAFETY: an event of this frame; the mapper's number is not used.
        assert_eq!(unsafe { kbm_listener(0, &action) }, answer_to(action.id));
        assert_eq!(std::mem::take(&mut *lock(&HEARD)), [(0x1020, true)]);
        put_key(Some(R), false);
        assert_eq!(send(true), [(R, true)], "reload");
        put_key(Some(R), true);
        assert_eq!(send(true), [(R, true)], "held on under the prompt");
        assert_eq!(send(false), [(R, false)], "and let go");
        assert_eq!(send(true), [], "pressed anew it is the prompt's");
        put_key(Some(R), false);
        assert_eq!(send(false), [], "to its release");
        put_key(None, false);
        lock(&SOURCES).detached();
        input_state::set_mapper_lock(0, 0, 0);
        BASE.store(was, Ordering::Release);
        drop(on);
    }

    /// The nine actions that take over come by the same device.
    #[test]
    fn with_the_mode_off_the_other_modes_actions_go_on() {
        assert_eq!(heard(0x57, true), Heard::Ours);
        assert_eq!(heard(0x57, false), Heard::Nobodys);
        assert_eq!(heard(MOUSE_LEFT, false), Heard::Nobodys);
        for source in [0x1020, 0x1028, 0x2200, 0x2208] {
            assert_eq!(heard(source, false), Heard::Directs, "{source:#x}");
        }
        for source in [0x101f, 0x1029, 0x21ff, 0x2209] {
            assert_eq!(heard(source, false), Heard::Nobodys, "{source:#x}");
        }
    }

    #[test]
    fn a_device_that_cannot_be_attached_ends_the_mode() {
        let _lock = crate::full::testtitle::test_lock();
        let on = crate::full::on_in_this_test();
        for _ in 0..2 {
            (1..REFUSED_MOST).for_each(|_| refused(NotYet::Refused("a test")));
            refused(NotYet::Waits("the title is starting"));
        }
        assert!(crate::full::on(), "a start that takes long is no refusal");
        drop(on);
        let why = crate::full::ended_by(|| {
            (0..REFUSED_MOST).for_each(|_| refused(NotYet::Refused("a test")));
        });
        assert_eq!(why, "the title's keyboard device: a test");
    }

    #[test]
    fn a_panic_at_rest_does_not_leave_the_device_talking() {
        let _lock = crate::full::testtitle::test_lock();
        guarded(|| {
            let _resting = Resting::new();
            assert!(RESTING.load(Ordering::Relaxed));
            panic!("on purpose");
        });
        assert!(!RESTING.load(Ordering::Relaxed));
    }

    #[test]
    fn the_mode_that_ended_lets_go_for_a_while() {
        let _lock = crate::full::testtitle::test_lock();
        end();
        (0..ENDS_IN).for_each(|_| end_of_the_mode());
        assert_eq!(ENDING.load(Ordering::Relaxed), 0);
        assert!(!RESTING.load(Ordering::Relaxed));
    }

    #[test]
    fn the_last_input_names_the_device_in_use() {
        const KBM: u32 = 1;
        assert_eq!(used((0x45 << 8) | KBM, KBM), USED_KEYBOARD);
        assert_eq!(used((MOUSE_X << 8) | KBM, KBM), USED_KEYBOARD);
        assert_eq!(used(0x0030_0200, KBM), USED_PAD);
        assert_eq!(used(0x0030_1300, KBM), USED_PAD);
        assert_eq!(used(0x0000_0d00, KBM), USED_NONE, "a key of another device");
        assert_eq!(used(0x00f0_00ff, NO_DEVICE), USED_NONE, "no input yet");
        assert_eq!(used((0x45 << 8) | 0xff, NO_DEVICE), USED_NONE);
    }

    #[test]
    fn a_panic_stays_out_of_the_title() {
        let mut after = false;
        guarded(|| panic!("on purpose"));
        guarded(|| after = true);
        assert!(after);
    }

    /// A held button whose action reads 0 lets go every third update; neither
    /// that nor holding it allocates.
    #[test]
    fn a_held_trigger_that_rearms_allocates_nothing() {
        crate::full::sample::needs_sample!();
        use crate::full::testtitle::{Title, allocations, test_lock};
        use crate::full::triggerpressure as tp;
        let drill = crate::full::sample::id("drill");
        static PRESSED: AtomicU32 = AtomicU32::new(0);
        static RELEASED: AtomicU32 = AtomicU32::new(0);
        unsafe extern "C" fn value_event(
            _: usize,
            _: usize,
            param: u32,
            _: *const u32,
            value: f32,
        ) {
            // The right button is a trigger there too: it stays at 0.
            if param == MOUSE_LEFT {
                (if value > 0.0 { &PRESSED } else { &RELEASED }).fetch_add(1, Ordering::Relaxed);
            }
        }
        let _lock = test_lock();
        let title = Title::new();
        title.put_function(VALUE_EVENT, value_event as *const () as usize);
        // The script's action, on and without a value: it reads 0.
        const RECORDS: usize = 0x1_0000;
        title.put(tp::ACTION_RECORDS, title.base + RECORDS);
        title.put(tp::ACTION_RECORDS_COUNT, 2u32);
        title.put(
            RECORDS + tp::RECORD_SIZE + tp::RECORD_HASH,
            crate::full::namehash::joaat("INPUT_SCRIPT_RT"),
        );
        title.put(RECORDS + tp::RECORD_SIZE + tp::RECORD_FLAGS, 2u32);
        let mut hands = Hands::NEW;
        let mut update = || {
            // Where the wheel set it, so that no clock counts here.
            hands.ramp[0] = tp::Ramp {
                level: 0.5,
                set: true,
            };
            send_buttons(
                Sender { base: title.base },
                &mut hands,
                BUTTON_LEFT,
                true,
                &[drill],
            );
        };
        // The first ones look the action up and start the ramp.
        (0..3).for_each(|_| update());
        PRESSED.store(0, Ordering::Relaxed);
        RELEASED.store(0, Ordering::Relaxed);
        assert_eq!(allocations(|| (0..90).for_each(|_| update())), 0);
        assert_eq!(
            (
                PRESSED.load(Ordering::Relaxed),
                RELEASED.load(Ordering::Relaxed)
            ),
            (60, 30)
        );
    }

    /// A slow motion is a part of a count at each update and still arrives.
    #[test]
    fn slow_motion_adds_up_to_whole_counts() {
        let mut rest = [0.0; 2];
        let sent: Vec<_> = (0..8)
            .map(|_| whole_counts(&mut rest, [0.25, -0.5]))
            .collect();
        assert_eq!(sent.iter().map(|c| c[0]).sum::<i32>(), 2);
        assert_eq!(sent.iter().map(|c| c[1]).sum::<i32>(), -4);
        assert_eq!(whole_counts(&mut rest, [7.0, 0.0]), [7, 0]);
    }
}
