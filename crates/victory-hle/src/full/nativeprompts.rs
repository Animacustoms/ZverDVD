//! The prompts on the title's screens, in the native keyboard and mouse mode
//! (build 1.0.2.1; offsets in the image).
//!
//! [`crate::prompts::keys`] draws the keys' pictures and picks which of them a
//! prompt shows. What is left is here:
//!
//! - where the title turns a prompt's text into icon numbers, it gets those of
//!   the keys ([`resolve`]);
//! - an icon the title frames with its round hold ring gets a round cap
//!   ([`draw_hook`]);
//! - when the player goes from pad to keyboard or back, or binds a key, the
//!   prompts on screen are built again: the title's prompt list is told it
//!   changed, and each text that drew icons is laid out once more
//!   ([`device_hook`], [`update_entry`]);
//! - the title announces a change of device only for the pad, so the
//!   change to the keyboard is announced the way it does it;
//! - the stick panels of a few minigames set their picture by a fixed number
//!   ([`stick_panel_hook`]).
//!
//! While a pad is in use every icon number goes through as the title gave it.
//!
//! From larp-macos (7ee22266, `crates/larp-hle/src/nativeprompts.rs`,
//! GPL-3.0-or-later).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::{Image, Part, guarded, on, plays, ui};
use crate::full::firstbinding;
use crate::full::fishing_mouse;
use crate::full::frame;
use crate::full::inputrules::{self, AxisMode, AxisRow, MouseAxis};
use crate::full::keymap::{self, Dir};
use crate::full::memcheck;
use crate::full::namehash::joaat;
use crate::full::promptwatch::{self, Built, Watcher};
use crate::prompts::keys::{self, Direction, KeyRow, Sources, Stick};

mod resolve;

/// `push r15; push r14; push r13`.
const THREE_PUSHES: Hashed = Hashed::new(6, "3d55bbeaa91b99fa");
/// `push r14; push rsi; push rdi; push rbx`.
const FOUR_PUSHES: Hashed = Hashed::new(5, "5fd475451c47f0c5");
/// Draws a list of input icons.
const DRAW: usize = 0x02a5_2d80;
const DRAW_CODE: Hashed = Hashed::new(19, "fbc8468c1bb688aa");
/// Lays a text element out: (element, `&mut u32` of what to lay out).
const LAYOUT: usize = 0x0059_13a0;
const LAYOUT_CODE: Hashed = Hashed::new(32, "4700c8b95f62d3fc");
/// Inside an element's update, which runs every frame: from the read of the
/// flags that ask for a layout (`mov edi, [rcx+0x14c]`, the element in `rcx`)
/// to the write of those left.
const ELEMENT_UPDATE: usize = 0x0530_d7c8;
const ELEMENT_UPDATE_CODE: Hashed = Hashed::new(112, "f7c3847e4034906d");
const ELEMENT_UPDATE_DISPLACED: Hashed = Hashed::new(6, "a8d96192fb6bdfc8");
const ELEMENT_FLAGS: usize = 0x14c;
/// Announces a change of the device in use, once a frame.
const DEVICE_EVENT: usize = 0x0085_ea30;
/// Up to and including the send of the event and the write of
/// [`ANNOUNCED_DEVICE`].
const DEVICE_EVENT_CODE: Hashed = Hashed::new(334, "ca03aa4abd770817");
/// In it: the number of the event a change of device is, as an instruction
/// has it.
const DEVICE_CHANGED: usize = DEVICE_EVENT + 0x133;
/// Whether a user is signed in to play.
const ENGAGED: usize = 0x0038_84a0;
const ENGAGED_CODE: Hashed = Hashed::new(34, "fbd2bbe98280613e");
/// A device's object by its number.
const DEVICE_OBJECT: usize = 0x0074_a830;
const DEVICE_OBJECT_CODE: Hashed = Hashed::new(65, "97af47490eb67711");
/// The kind of a device: (out `u32`, object).
const DEVICE_KIND: usize = 0x0085_ece0;
const DEVICE_KIND_CODE: Hashed = Hashed::new(108, "8f239cb28f727dc4");
/// Sends an event: (event, 0, `&u64` argument, 0). [`DEVICE_EVENT`] calls it.
const SEND_EVENT: usize = 0x00d8_f300;
const SEND_EVENT_CODE: Hashed = Hashed::new(64, "0958c6170bc5ca54");
/// The number of the device announced last.
const ANNOUNCED_DEVICE: usize = 0x068b_ecc4;
/// Pointers to devices.
const DEVICES: usize = 0x09ab_14c8;
const MOST_DEVICES: u8 = 32;
/// The last input: its source above the number of its device.
const LAST_INPUT: usize = 0x0ab7_b114;
const NO_DEVICE: u8 = 0xFF;

/// The data source of the menus' prompt list, and its function that says it
/// changed, which is also at `+0x20` of its table of functions.
const PROMPT_LIST: usize = 0x074d_bb28;
const PROMPT_LIST_BYTES: usize = 0xa4;
const PROMPT_LIST_VTABLE: usize = 0x0619_5cd0;
const PROMPT_LIST_SLOT: usize = PROMPT_LIST_VTABLE + 0x20;
const PROMPT_LIST_CHANGED: usize = 0x0226_03d0;
const PROMPT_LIST_CHANGED_CODE: Hashed = Hashed::new(15, "6bfff60ae5cdda7d");

/// Sets the stick picture of a minigame's panel: (panel, slot, icon).
const STICK_PANEL: usize = 0x0227_1c80;
const STICK_PANEL_CODE: Hashed = Hashed::new(34, "9262f80481eabe97");
const STICK_PANEL_DISPLACED: Hashed = Hashed::new(18, "4c214e9ea2be5ad2");
const LEFT_STICK_ICON: u32 = 17;
const RIGHT_STICK_ICON: u32 = 26;

/// How long after its request a context counts as on: a prompt is built in
/// the frame that asks for its context.
const CONTEXT_FRESH_US: u64 = 250_000;

pub(crate) const PART: Part = Part {
    name: "prompts",
    plan,
    placed,
};

static BASE: AtomicUsize = AtomicUsize::new(0);
/// The event of a change of device, read from the title's code; 0: not known.
static DEVICE_CHANGED_EVENT: AtomicU32 = AtomicU32::new(0);
static ORIGINAL_DRAW: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_LAYOUT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_ELEMENT_UPDATE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_DEVICE_EVENT: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_STICK_PANEL: AtomicUsize = AtomicUsize::new(0);

fn plan(image: &Image, set: &mut HookSet) -> Result<(), String> {
    resolve::plan(image, set);
    for (what, at, code) in [
        ("the drawing of icons", DRAW, DRAW_CODE),
        ("the layout of a text", LAYOUT, LAYOUT_CODE),
        ("the update of a text", ELEMENT_UPDATE, ELEMENT_UPDATE_CODE),
        (
            "the announcement of a device",
            DEVICE_EVENT,
            DEVICE_EVENT_CODE,
        ),
        ("the test for a signed-in user", ENGAGED, ENGAGED_CODE),
        ("the object of a device", DEVICE_OBJECT, DEVICE_OBJECT_CODE),
        ("the kind of a device", DEVICE_KIND, DEVICE_KIND_CODE),
        ("the sending of an event", SEND_EVENT, SEND_EVENT_CODE),
        (
            "the change of the prompt list",
            PROMPT_LIST_CHANGED,
            PROMPT_LIST_CHANGED_CODE,
        ),
        (
            "the picture of a stick panel",
            STICK_PANEL,
            STICK_PANEL_CODE,
        ),
    ] {
        set.expect(what, at, code);
    }
    set.expect(
        "the functions of the prompt list",
        PROMPT_LIST_SLOT,
        &(image.base + PROMPT_LIST_CHANGED).to_le_bytes(),
    );
    set.within("the device announced last", ANNOUNCED_DEVICE, 1);
    set.within(
        "the devices",
        DEVICES,
        usize::from(MOST_DEVICES) * size_of::<usize>(),
    );
    set.within("the last input", LAST_INPUT, size_of::<u32>());
    set.within("the prompt list", PROMPT_LIST, PROMPT_LIST_BYTES);
    for (what, at, displaced, hook, original) in [
        (
            "the drawing of icons",
            DRAW,
            THREE_PUSHES,
            draw_hook as *const () as usize,
            &ORIGINAL_DRAW,
        ),
        (
            "the layout of a text",
            LAYOUT,
            FOUR_PUSHES,
            layout_hook as *const () as usize,
            &ORIGINAL_LAYOUT,
        ),
        (
            "the update of a text",
            ELEMENT_UPDATE,
            ELEMENT_UPDATE_DISPLACED,
            update_entry_at(),
            &ORIGINAL_ELEMENT_UPDATE,
        ),
        (
            "the announcement of a device",
            DEVICE_EVENT,
            FOUR_PUSHES,
            device_hook as *const () as usize,
            &ORIGINAL_DEVICE_EVENT,
        ),
        (
            "the picture of a stick panel",
            STICK_PANEL,
            STICK_PANEL_DISPLACED,
            stick_panel_hook as *const () as usize,
            &ORIGINAL_STICK_PANEL,
        ),
    ] {
        // (0: a routine this build does not have, `update_entry_at`.)
        if hook == 0 {
            continue;
        }
        set.detour(what, at, displaced, &[], hook, original);
    }
    Ok(())
}

/// The pointers of a copy of the title, as the loader leaves them.
#[cfg(test)]
pub(crate) fn put_slots(title: &crate::full::testtitle::Title) {
    title.put(PROMPT_LIST_SLOT, title.base + PROMPT_LIST_CHANGED);
    resolve::put_slot(title);
}

fn placed(image: &Image) {
    BASE.store(image.base, Ordering::Release);
    // SAFETY: four bytes of the code whose hash was compared, none of them
    // among those a hook replaced; no thread of the title runs yet.
    let event = unsafe { memcheck::read::<u32>(image.base + DEVICE_CHANGED) };
    DEVICE_CHANGED_EVENT.store(event.unwrap_or_default(), Ordering::Release);
    show_keys();
    let answers = ui::Prompts {
        esc_option_now: firstbinding::option_on_esc,
        option_tested_within: firstbinding::option_tested_within,
        reel_icon_ready: keys::turn_icon_ready,
        keyboard_shown: keyboard_in_use,
        keys_changed: || KEYS_CHANGED.store(true, Ordering::Release),
    };
    let watcher = Watcher {
        wants: |action| {
            keymap::prompt_watched(action) || [fishing_mouse::X, fishing_mouse::Y].contains(&action)
        },
        seen: prompt_built,
        shown_instead: |_| None,
    };
    if ui::PROMPTS.set(answers).is_err() || !promptwatch::watch(watcher) {
        tracing::warn!(
            "prompts: another part answers for them, so keys do not follow the prompt on screen"
        );
    }
}

/// Tells the key routes which prompt the title is building.
fn prompt_built(built: &Built) {
    if keymap::prompt_watched(built.action) {
        keymap::note_prompt_from(built.action, &built.text, (built.widget, built.world));
    }
    if let [first, second] = built.actions[..]
        && (built.widget != 0 || built.world != 0)
        && fishing_mouse::pair([first, second])
        && fishing_mouse::context_now()
    {
        keymap::note_fishing_prompt(built.widget, built.world);
    }
}

fn base() -> usize {
    BASE.load(Ordering::Acquire)
}

/// The keyboard or the mouse was used last, and the mode's prompts and key
/// bindings are the ones to show and read.
pub(crate) fn keyboard_in_use() -> bool {
    plays() && crate::full::core::keyboard_mouse_in_use()
}

/// Has the prompts show the mode's keys. The mapper has none yet: the first
/// table is the player's file, for the pictures of keys that go together, as
/// the title may load its icon movie before it has said what its actions are.
fn show_keys() {
    let rows = key_rows(keymap::list(), inputrules::axis_lines());
    let count = rows.len();
    let sources = Sources {
        keyboard_in_use,
        contexts_on: || crate::full::inputcontexts::contexts_now(CONTEXT_FRESH_US),
        routed_key: |action| keymap::prompt_alias_on_screen(action).and_then(keymap::alias_key),
        with_click: |action, key| crate::full::menupointer::click_alternative_for(action, &[key]),
        turned,
        sign: printed_sign,
    };
    if keys::use_keys(rows, sources) {
        tracing::info!(rows = count, "prompts: they follow the mode's key table");
    }
}

/// The minigames that read the right stick's position while no button has to
/// be held for it: there the mouse goes round.
fn turned(context: u32) -> bool {
    inputrules::mouse_axis_position_contexts().contains(&context)
        && !inputrules::mouse_axis_click_contexts().contains(&context)
}

/// What the layout of the player's keyboard has on a key of signs. Layouts are
/// per thread, and the one the player switches is the game window's.
fn printed_sign(key: u8) -> Option<char> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, MAPVK_VK_TO_CHAR, MapVirtualKeyExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    const SIGNS: [u8; 13] = [
        0xBA, 0xBB, 0xBC, 0xBD, 0xBE, 0xBF, 0xC0, 0xDB, 0xDC, 0xDD, 0xDE, 0xDF, 0xE2,
    ];
    if !SIGNS.contains(&key) {
        return None;
    }
    // SAFETY: plain queries. No foreground window gives thread 0, which
    // GetKeyboardLayout reads as this thread.
    let mapped = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut());
        MapVirtualKeyExW(u32::from(key), MAPVK_VK_TO_CHAR, GetKeyboardLayout(thread))
    };
    // The top bit marks a dead key (`´`, `^`); the character is in the low word.
    char::from_u32(mapped & 0xFFFF).filter(|&c| c != '\0')
}

const MOUSE_X: u32 = 0x100A;
const MOUSE_Y: u32 = 0x100B;

/// The key table as the prompts read it, with the mouse where it does what
/// the pad's right stick does. An axis that never had a key is left out: its
/// prompt keeps the title's stick, and `--` would say that nothing moves it.
fn key_rows(bindings: &[keymap::Binding], axes: &[AxisRow]) -> Vec<KeyRow> {
    let mouse_rows = axes
        .iter()
        .filter(|row| row.mode != AxisMode::Flight)
        .map(|row| mouse_row(joaat(row.action), mouse_source(row.axis), &row.contexts));
    bindings
        .iter()
        .filter_map(key_row)
        .chain(mouse_rows)
        .collect()
}

fn mouse_source(axis: MouseAxis) -> u32 {
    match axis {
        MouseAxis::X => MOUSE_X,
        MouseAxis::Y => MOUSE_Y,
    }
}

/// An action the mouse's movement does.
fn mouse_row(action: u32, source: u32, contexts: &[u32]) -> KeyRow {
    KeyRow {
        action,
        direction: None,
        keys: [Some(source), None],
        contexts: contexts.to_vec(),
        stick: Some(Stick::Right),
        buttons: Vec::new(),
        pad_sources: Vec::new(),
        menu: false,
    }
}

fn key_row(binding: &keymap::Binding) -> Option<KeyRow> {
    let axis = binding.pad.split('/').next().unwrap_or_default();
    let stick = stick_of(axis);
    if stick.is_some() && binding.keys == [None; 2] {
        if binding.origin == "mouse" {
            let source = if axis == "PAD_RX" { MOUSE_X } else { MOUSE_Y };
            return Some(mouse_row(
                binding.action_hash,
                source,
                &binding.own_contexts,
            ));
        }
        if binding.defaults == [None; 2] {
            return None;
        }
    }
    let mut buttons: Vec<u32> = binding.buttons.iter().map(|name| joaat(name)).collect();
    buttons.sort_unstable();
    buttons.dedup();
    Some(KeyRow {
        action: binding.action_hash,
        direction: match binding.dir {
            Dir::Up => Some(Direction::Up),
            Dir::Left => Some(Direction::Left),
            Dir::Down => Some(Direction::Down),
            Dir::Right => Some(Direction::Right),
            Dir::Button => None,
        },
        keys: binding.keys,
        contexts: binding.own_contexts.clone(),
        stick,
        buttons,
        pad_sources: binding.sources.clone(),
        menu: binding.group == "FrontendMenu",
    })
}

/// The stick of a pad axis.
fn stick_of(axis: &str) -> Option<Stick> {
    match axis {
        "PAD_LX" | "PAD_LY" => Some(Stick::Left),
        "PAD_RX" | "PAD_RY" => Some(Stick::Right),
        _ => None,
    }
}

/// The title has another key table than the prompts.
static KEYS_CHANGED: AtomicBool = AtomicBool::new(false);

/// Gives the prompts the title's key table when it got another one; `true`
/// when that changed what they show.
fn follow_key_table() -> bool {
    KEYS_CHANGED.swap(false, Ordering::AcqRel)
        && keys::set_keys(key_rows(
            &keymap::bindings_in_mapper(),
            inputrules::mouse_axis_rows(),
        ))
}

// The hold ring.

/// The title's list of icons: six numbers, then counts, a pointer and flags.
type IconList = [u32; 12];
const ICONS: usize = keys::MAX_ICONS;
const ICON_COUNT: usize = 6;
/// In the fifth argument of [`DRAW`]: the title puts its hold ring round the
/// icon.
const RINGED: u8 = 1;

type Draw = unsafe extern "system" fn(
    usize,
    usize,
    usize,
    usize,
    u8,
    u8,
    u8,
    u8,
    u8,
    usize,
    usize,
) -> usize;

/// The list with the round caps for its icons; `None` when none has one.
fn with_round_caps(list: &IconList, round: impl Fn(u32) -> Option<u32>) -> Option<IconList> {
    let count = usize::try_from(list[ICON_COUNT])
        .ok()
        .filter(|count| (1..=ICONS).contains(count))?;
    let mut rounded = *list;
    for icon in &mut rounded[..count] {
        *icon = round(*icon).unwrap_or(*icon);
    }
    (rounded != *list).then_some(rounded)
}

/// In place of [`DRAW`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn draw_hook(
    this: usize,
    list: usize,
    a3: usize,
    a4: usize,
    ring: u8,
    a6: u8,
    a7: u8,
    a8: u8,
    a9: u8,
    a10: usize,
    a11: usize,
) -> usize {
    DREW.set(true);
    let mut rounded = None;
    if ring & RINGED != 0 && keyboard_in_use() {
        guarded(|| {
            // SAFETY: the caller's list, alive for this call.
            rounded = unsafe { memcheck::read::<IconList>(list) }
                .and_then(|list| with_round_caps(&list, keys::round_icon));
        });
    }
    // The function reads the list and keeps no pointer to it.
    let list = rounded.as_ref().map_or(list, |list| list.as_ptr() as usize);
    // SAFETY: the detour stored the copy before the hook could run; the
    // title's own arguments, the list or our copy of it.
    unsafe {
        std::mem::transmute::<usize, Draw>(ORIGINAL_DRAW.load(Ordering::Acquire))(
            this, list, a3, a4, ring, a6, a7, a8, a9, a10, a11,
        )
    }
}

// Texts laid out again.

thread_local! {
    /// Icons were drawn in the layout this thread is in.
    static DREW: Cell<bool> = const { Cell::new(false) };
}

/// Texts remembered: more than a screen shows with icons in them.
const MOST_TEXTS: usize = 32;
/// The menus fill their lists after the frame of a change, so a text is laid
/// out at once and again this many frames later.
const SECOND_LAYOUT_FRAMES: u64 = 4;

const AT_ONCE: u32 = 1;
const LATER: u32 = 2;

/// A text element that drew icons. Its address is only compared with that of
/// an element the title is updating, never followed: the title may have
/// freed it. Another element at the same address is laid out once for
/// nothing.
#[derive(Clone, Copy)]
struct Text {
    element: usize,
    /// What the title asked for at its last layout with icons.
    flags: u32,
    /// Which of its two layouts it still has to get. It waits for them however
    /// long it is hidden: the title does not update it then.
    due: u32,
}

/// Behind a lock, as a text and what is due for it belong together whichever
/// threads the title lays out and updates its texts on.
struct Texts {
    texts: [Text; MOST_TEXTS],
    /// Where the next one goes: the oldest gives way.
    next: usize,
    /// The frame from which the later layout is due.
    later_from: u64,
}

static TEXTS: Mutex<Texts> = Mutex::new(Texts::new());

fn texts() -> MutexGuard<'static, Texts> {
    TEXTS.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Texts {
    const fn new() -> Self {
        Self {
            texts: [Text {
                element: 0,
                flags: 0,
                due: 0,
            }; MOST_TEXTS],
            next: 0,
            later_from: 0,
        }
    }

    fn find(&mut self, element: usize) -> Option<&mut Text> {
        self.texts.iter_mut().find(|text| text.element == element)
    }

    fn drew_icons(&mut self, element: usize, flags: u32) {
        if element == 0 || flags == 0 {
            return;
        }
        if let Some(text) = self.find(element) {
            text.flags = flags;
            return;
        }
        self.texts[self.next] = Text {
            element,
            flags,
            due: 0,
        };
        self.next = (self.next + 1) % MOST_TEXTS;
    }

    fn lay_out_again(&mut self, frame: u64) {
        self.later_from = frame.saturating_add(SECOND_LAYOUT_FRAMES);
        for text in self.texts.iter_mut().filter(|text| text.element != 0) {
            text.due = AT_ONCE | LATER;
        }
    }

    /// The flags to add to those of `element`, which is being updated.
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (its caller is x86-64 assembly: `update_entry`)
    fn take_due(&mut self, element: usize, frame: u64) -> Option<u32> {
        let now = if frame >= self.later_from {
            AT_ONCE | LATER
        } else {
            AT_ONCE
        };
        let text = self.find(element).filter(|text| text.due & now != 0)?;
        text.due &= !now;
        Some(text.flags)
    }
}

/// The places of [`Gate`], one for each value of the hash's top byte.
const GATE_PLACES: usize = 256;
const GATE_HASH: u32 = 0x9E37_79B1;

/// The place of an element in [`Gate`]; [`update_entry`] works it out the same way.
fn gate_place(element: usize) -> usize {
    ((element as u32).wrapping_mul(GATE_HASH) >> 24) as usize
}

/// Which of the title's elements [`update_entry`] stops at: the texts that are
/// due and the few others with the same place. So a text shown again after a
/// long time gets its icons at its first update, and one that was freed, which
/// stays due, does not slow the rest of the interface down.
#[repr(C)]
struct Gate {
    /// A text is due.
    open: AtomicBool,
    /// 1: a text of this place is due.
    places: [AtomicU8; GATE_PLACES],
}
const _: () = assert!(std::mem::offset_of!(Gate, open) == 0);

/// Only the device hook writes it, once a frame.
static GATE: Gate = Gate::new();

impl Gate {
    const fn new() -> Self {
        Self {
            open: AtomicBool::new(false),
            places: [const { AtomicU8::new(0) }; GATE_PLACES],
        }
    }

    /// A place that stays due is never taken back in between.
    fn follow(&self, texts: &Texts) {
        let mut due = [0u8; GATE_PLACES];
        let mut open = false;
        for text in texts.texts.iter().filter(|text| text.due != 0) {
            due[gate_place(text.element)] = 1;
            open = true;
        }
        if !open && !self.is_open() {
            return;
        }
        for (place, due) in self.places.iter().zip(due) {
            if place.load(Ordering::Relaxed) != due {
                place.store(due, Ordering::Relaxed);
            }
        }
        self.open.store(open, Ordering::Release);
    }

    fn is_open(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }
}

type Layout = unsafe extern "system" fn(usize, usize, usize, usize) -> usize;

/// In place of [`LAYOUT`]. Texts are noted before the mode plays too: the
/// prompts then on screen are the first it has built again.
///
/// # Safety
/// The title's call.
unsafe extern "system" fn layout_hook(element: usize, mask: usize, a3: usize, a4: usize) -> usize {
    let flags = if on() {
        // SAFETY: the element being laid out, alive for this call.
        unsafe { memcheck::read::<u32>(element.wrapping_add(ELEMENT_FLAGS)) }
    } else {
        None
    };
    let outer = DREW.replace(false);
    // SAFETY: as in `draw_hook`.
    let given = unsafe {
        std::mem::transmute::<usize, Layout>(ORIGINAL_LAYOUT.load(Ordering::Acquire))(
            element, mask, a3, a4,
        )
    };
    let drew = DREW.replace(outer);
    if drew && let Some(flags) = flags {
        guarded(|| texts().drew_icons(element, flags));
    }
    given
}

/// Where the detour of [`ELEMENT_UPDATE`] leads.
#[cfg(target_arch = "x86_64")]
fn update_entry_at() -> usize {
    update_entry as *const () as usize
}

/// In the native ARM64 build of the program (ARM64EC) the routine below, x86-64 assembly in the middle of a function of
/// the title's, cannot be compiled: it is there as bytes in executable memory ([`update_bytes_at`]). 0 where they could
/// not be placed (the log says why), and the detour is left out: the texts on screen are then not laid out again when
/// the player goes from pad to keyboard or binds a key; new texts are right. (Until 27 December 2026 that build had no
/// such routine at all, and said nothing.)
#[cfg(target_arch = "arm64ec")]
fn update_entry_at() -> usize {
    update_bytes_at().unwrap_or(0)
}

/// (A build that is neither has no routine: 0, and the detour is left out.)
#[cfg(not(any(target_arch = "x86_64", target_arch = "arm64ec")))]
fn update_entry_at() -> usize {
    0
}

/// [`update_entry`] as bytes (`tools/macos/x86-blobs.py` writes them from the assembly below).
#[cfg(any(target_arch = "arm64ec", test))]
mod update_bytes;

// mac: [`update_entry`] in the form the native ARM64 build of the program keeps as bytes. The bytes do not know where
// the gate and the word with the function as it was are, and are too far from them for an address from `rip`: each is
// reached by its address, which is a word after the code (`gate_at`, `original_at`), with `rax` for it. `rax` is
// pushed twice on entry: the upper of the two is where the function as it was is put, for the `ret` that goes on to
// it, and the lower is given back before that. Else it is the routine below: the same gate and hash (their numbers are
// written out here: the assertion after it holds them to the program's), the same registers kept around the same
// call; the flags are not kept, as there.
//
// This is the assembly the bytes of `nativeprompts/update_bytes.rs` are made from. The x86-64 build has it for its
// tests alone.
#[cfg(all(test, target_arch = "x86_64"))]
std::arch::global_asm!(
    "
    .globl victory_prompts_update
    .def victory_prompts_update; .scl 2; .type 32; .endef
victory_prompts_update:
    push rax
    push rax
    mov rax, [rip + {gate_at}]
    cmp byte ptr [rax], 0
    jne 2f
1:
    mov rax, [rip + {original_at}]
    mov rax, [rax]
    mov [rsp + 8], rax
    pop rax
    ret
2:
    push rdx
    mov rdx, rax
    imul eax, ecx, -1640531535
    shr eax, 24
    cmp byte ptr [rdx + rax + 1], 0
    pop rdx
    je 1b
    push rbp
    mov rbp, rsp
    push rcx
    push rdx
    push r8
    push r9
    push r10
    push r11
    sub rsp, 136
    and rsp, -16
    movups [rsp + 32], xmm0
    movups [rsp + 48], xmm1
    movups [rsp + 64], xmm2
    movups [rsp + 80], xmm3
    movups [rsp + 96], xmm4
    movups [rsp + 112], xmm5
    call {updated}
    movups xmm0, [rsp + 32]
    movups xmm1, [rsp + 48]
    movups xmm2, [rsp + 64]
    movups xmm3, [rsp + 80]
    movups xmm4, [rsp + 96]
    movups xmm5, [rsp + 112]
    lea rsp, [rbp - 48]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rcx
    pop rbp
    jmp 1b
    ",
    gate_at = sym GATE_AT,
    original_at = sym ORIGINAL_AT,
    updated = sym element_updated,
);

// (The two numbers written out in the assembly above.)
const _: () = assert!(GATE_HASH as i32 == -1640531535 && std::mem::offset_of!(Gate, places) == 1);

/// Where the gate and the word with the function as it was are, for the assembly above as the x86-64 build's tests
/// have it (the bytes have these two as words of their own).
#[cfg(all(test, target_arch = "x86_64"))]
static GATE_AT: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(test, target_arch = "x86_64"))]
static ORIGINAL_AT: AtomicUsize = AtomicUsize::new(0);

#[cfg(all(test, target_arch = "x86_64"))]
unsafe extern "C" {
    fn victory_prompts_update();
}

/// The bytes of [`update_bytes`] in executable memory (`victory_loader::x86_blob`), with the gate's address, the
/// address of the word that holds the function as it was, and [`element_updated`]; placed once. `None`, and said, where
/// they could not be placed.
#[cfg(any(target_arch = "arm64ec", test))]
fn update_bytes_at() -> Option<usize> {
    static PLACED: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *PLACED.get_or_init(|| {
        let words = [
            ("gate_at", &raw const GATE as u64),
            ("original_at", ORIGINAL_ELEMENT_UPDATE.as_ptr() as u64),
            ("updated", element_updated as *const () as u64),
        ];
        victory_loader::x86_blob::place(&update_bytes::UPDATE, &words)
            .inspect_err(|why| tracing::error!("the prompts' update of a text: {why}: the texts on screen are not laid out again"))
            .ok()
            .and_then(|placed| placed.at("victory_prompts_update"))
    })
}

/// In place of the instruction at [`ELEMENT_UPDATE`], in the middle of the
/// title's function: every register the code after it may read is as it was.
/// The flags are not: the next instruction but one sets them. Runs for every
/// element of the interface, so nothing but a load and a jump is added while
/// no text is due, and a look at [`Gate`] while one is.
#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "system" fn update_entry() {
    core::arch::naked_asm!(
        "cmp byte ptr [rip + {gate}], 0",
        "jne 2f",
        "jmp qword ptr [rip + {original}]",
        "2:",
        "push rax",
        "push rdx",
        "imul eax, ecx, {hash}",
        "shr eax, 24",
        "lea rdx, [rip + {gate}]",
        "cmp byte ptr [rdx + rax + {places}], 0",
        "pop rdx",
        "pop rax",
        "jne 3f",
        "jmp qword ptr [rip + {original}]",
        "3:",
        "push rbp",
        "mov rbp, rsp",
        "push rax",
        "push rcx",
        "push rdx",
        "push r8",
        "push r9",
        "push r10",
        "push r11",
        "sub rsp, 136",
        "and rsp, -16",
        "movups [rsp + 32], xmm0",
        "movups [rsp + 48], xmm1",
        "movups [rsp + 64], xmm2",
        "movups [rsp + 80], xmm3",
        "movups [rsp + 96], xmm4",
        "movups [rsp + 112], xmm5",
        "call {updated}",
        "movups xmm0, [rsp + 32]",
        "movups xmm1, [rsp + 48]",
        "movups xmm2, [rsp + 64]",
        "movups xmm3, [rsp + 80]",
        "movups xmm4, [rsp + 96]",
        "movups xmm5, [rsp + 112]",
        "lea rsp, [rbp - 56]",
        "pop r11",
        "pop r10",
        "pop r9",
        "pop r8",
        "pop rdx",
        "pop rcx",
        "pop rax",
        "pop rbp",
        "jmp qword ptr [rip + {original}]",
        gate = sym GATE,
        places = const std::mem::offset_of!(Gate, places),
        hash = const GATE_HASH as i32,
        original = sym ORIGINAL_ELEMENT_UPDATE,
        updated = sym element_updated,
    )
}

/// The title is about to read the flags of `element`.
///
/// # Safety
/// `element` is the element the title is updating on this thread.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (its caller is x86-64 assembly: `update_entry`)
unsafe extern "system" fn element_updated(element: usize) {
    let mut due = None;
    guarded(|| due = texts().take_due(element, frame()));
    let Some(flags) = due else { return };
    let at = element.wrapping_add(ELEMENT_FLAGS);
    // SAFETY: the flags of a live element, which this thread is updating.
    unsafe {
        if let Some(now) = memcheck::read::<u32>(at) {
            memcheck::write(at, now | flags);
        }
    }
}

// A change of device.

type DeviceEvent = unsafe extern "system" fn() -> u64;
type Engaged = unsafe extern "system" fn() -> u8;
type DeviceObject = unsafe extern "system" fn(u32) -> usize;
type DeviceKind = unsafe extern "system" fn(*mut u32, usize);
type SendEvent = unsafe extern "system" fn(u32, usize, *const u64, usize) -> usize;
type ListChanged = unsafe extern "system" fn(usize);

/// The mode played in the frame before.
static PLAYED: AtomicBool = AtomicBool::new(false);
/// The device of the frame before; above a byte: none yet.
static DEVICE_BEFORE: AtomicU32 = AtomicU32::new(u32::MAX);

/// One frame's look at the device in use.
#[derive(Clone, Copy, Debug)]
struct DeviceStep {
    /// The device of the frame before.
    before: Option<u8>,
    now: u8,
    /// The title announced a device in this frame.
    title_did: bool,
    /// The title's list has the device.
    listed: bool,
    engaged: bool,
    /// The last input is a key or a mouse button, which the title never
    /// announces a device for.
    by_key: bool,
}

impl DeviceStep {
    fn changed(&self) -> bool {
        self.now != NO_DEVICE && self.before.is_some_and(|before| before != self.now)
    }

    /// The title leaves this change without an announcement.
    fn announce(&self) -> bool {
        self.changed() && !self.title_did && self.listed && (self.by_key || !self.engaged)
    }
}

/// In place of [`DEVICE_EVENT`]. The caller gets the title's answer.
///
/// # Safety
/// The title's call.
unsafe extern "system" fn device_hook() -> u64 {
    // SAFETY: as in `draw_hook`.
    let title_event = || unsafe {
        std::mem::transmute::<usize, DeviceEvent>(ORIGINAL_DEVICE_EVENT.load(Ordering::Acquire))()
    };
    let plays = plays();
    let began_or_ended = PLAYED.swap(plays, Ordering::AcqRel) != plays;
    if !plays && !began_or_ended && !GATE.is_open() {
        return title_event();
    }
    let base = base();
    // SAFETY: a byte of the image, checked to lie in it.
    let announced = || unsafe { memcheck::read::<u8>(base + ANNOUNCED_DEVICE) };
    let before = announced();
    let answer = title_event();
    let after = announced();
    guarded(|| {
        // The prompts on screen are those of the other way to play.
        let mut again = began_or_ended;
        if plays {
            // SAFETY: the title's thread for this work, right after its own.
            again |= unsafe { follow_device(base, before, after) };
        } else {
            // What happens meanwhile is no change once the mode plays again.
            DEVICE_BEFORE.store(u32::MAX, Ordering::Relaxed);
        }
        if again {
            // SAFETY: as above.
            unsafe { prompt_list_changed(base) };
            texts().lay_out_again(frame());
        }
        GATE.follow(&texts());
    });
    answer
}

/// Has the title follow a change of device; `true` when that or another key
/// table changes what the prompts show. `before` and `after`: the device
/// announced last, around the title's own work.
///
/// # Safety
/// Called from [`DEVICE_EVENT`]'s hook, with the image at `base`.
unsafe fn follow_device(base: usize, before: Option<u8>, after: Option<u8>) -> bool {
    let rebound = follow_key_table();
    // SAFETY: a value of the image, checked to lie in it.
    let Some(last) = (unsafe { memcheck::read::<u32>(base + LAST_INPUT) }) else {
        return rebound;
    };
    let now = (last & 0xFF) as u8;
    let mut step = DeviceStep {
        // In the mode's first frame the title still goes by the device it was
        // told of last.
        before: u8::try_from(DEVICE_BEFORE.swap(u32::from(now), Ordering::Relaxed))
            .ok()
            .or(before.filter(|&device| device != NO_DEVICE)),
        now,
        title_did: before != after && after != Some(NO_DEVICE),
        listed: false,
        engaged: false,
        by_key: (last >> 8) & 0xE000 == 0,
    };
    if !step.changed() {
        return rebound;
    }
    // SAFETY: the title's functions, whose code was compared before the hook
    // went in, called where the title calls them.
    unsafe {
        let device = base + DEVICES + usize::from(now) * size_of::<usize>();
        step.listed =
            now < MOST_DEVICES && memcheck::read::<usize>(device).is_some_and(|at| at != 0);
        step.engaged = std::mem::transmute::<usize, Engaged>(base + ENGAGED)() != 0;
        if step.announce() {
            announce_device(base, now);
        }
    }
    true
}

/// Announces `device` as [`DEVICE_EVENT`] does.
///
/// # Safety
/// Called from its hook, with the image at `base`.
unsafe fn announce_device(base: usize, device: u8) {
    let event = DEVICE_CHANGED_EVENT.load(Ordering::Acquire);
    if event == 0 {
        return;
    }
    // SAFETY: the calls of the title's function, in its order; the last is
    // the byte it writes itself after them, on this thread.
    unsafe {
        let object =
            std::mem::transmute::<usize, DeviceObject>(base + DEVICE_OBJECT)(u32::from(device));
        let mut kind = 0u32;
        std::mem::transmute::<usize, DeviceKind>(base + DEVICE_KIND)(&raw mut kind, object);
        let argument = u64::from(kind);
        std::mem::transmute::<usize, SendEvent>(base + SEND_EVENT)(
            event,
            0,
            &raw const argument,
            0,
        );
        memcheck::write(base + ANNOUNCED_DEVICE, device);
    }
    tracing::debug!(device, "prompts: a change of device announced to the title");
}

/// Tells the menus' prompt list that it changed, once the title made it.
///
/// # Safety
/// Called on the title's thread, with the image at `base`.
unsafe fn prompt_list_changed(base: usize) {
    let list = base + PROMPT_LIST;
    // SAFETY: the list lies in the image; its function was compared and is
    // given the object it is for.
    unsafe {
        if memcheck::read::<usize>(list) == Some(base + PROMPT_LIST_VTABLE) {
            std::mem::transmute::<usize, ListChanged>(base + PROMPT_LIST_CHANGED)(list);
        }
    }
}

// The minigames' stick panels.

type StickPanel = unsafe extern "system" fn(usize, u32, u32, usize) -> usize;

/// In place of [`STICK_PANEL`].
///
/// # Safety
/// The title's call.
unsafe extern "system" fn stick_panel_hook(panel: usize, slot: u32, icon: u32, a4: usize) -> usize {
    let stick = match icon {
        LEFT_STICK_ICON => Some(Stick::Left),
        RIGHT_STICK_ICON => Some(Stick::Right),
        _ => None,
    };
    let mut shown = None;
    if plays() {
        guarded(|| shown = stick.and_then(keys::stick_icon));
    }
    let icon = shown.unwrap_or(icon);
    // SAFETY: as in `draw_hook`; only the icon's number can differ.
    unsafe {
        std::mem::transmute::<usize, StickPanel>(ORIGINAL_STICK_PANEL.load(Ordering::Acquire))(
            panel, slot, icon, a4,
        )
    }
}

#[cfg(test)]
mod tests;
