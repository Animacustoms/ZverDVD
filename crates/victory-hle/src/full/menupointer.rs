//! The mouse on the title's menus, in the native keyboard and mouse mode
//! (build 1.0.2.1; offsets in the image).
//!
//! The menus know a focus, which the D-pad moves, and no cursor. So the
//! thread that asks the Metal bridge only notes what the mouse did
//! ([`poll`]), and once a frame, inside the title's own interface update and
//! on its thread, a look ([`look`]) does it with the title's functions: the
//! item under the mouse gets the focus, a click is the pad's A on it, the
//! wheel a step of the list, and tab bars, values, the world map's side bar
//! and the weapon wheel take the mouse too. No pad input is made up. A click
//! or a notch that did something here is not the title's as well; one that
//! did nothing goes on to the title's own keys ([`left_press`], [`poll`]).
//!
//! The look runs right after the interface's message queue was drained,
//! where the title itself moves the focus. Two places drain it: the
//! interface's update, and its manager's update on the screens where the
//! first does not run ([`manager_leaves_it`]). No lock is held while the
//! title's functions run.
//!
//! Addresses of the title's objects live for one look. The few kept longer
//! are only compared with this look's objects, or asked for again through
//! the widget tree ([`title::Ui::still_there`]) before they are used.
//!
//! From larp-macos (7ee22266, `crates/larp-hle/src/menupointer.rs`,
//! GPL-3.0-or-later), where the window's messages say what the mouse did.
//! The mouse handling that grew from is Darner's (GPL-3.0, TrustNo1,
//! release v2026.12.04.01).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use victory_loader::callhook::{self, Regs};
use victory_loader::hook_set::{Hashed, HookSet};

use crate::full::core::ui::LeftPress;
use crate::full::core::{guarded, pad_in_use};
use crate::full::input::{self, BUTTON_LEFT, BUTTON_RIGHT};
use crate::full::{Image, menucursor, plays};

mod geometry;
mod known;
mod look;
mod map;
mod tabs;
mod title;
mod wheel;

use geometry::{Point, Rect, contains};
use title::{Sections, Ui};
#[allow(unused_imports)] // The prompts ask it.
pub(crate) use wheel::click_alternative_for;
pub(crate) use wheel::{wheel_cursor_on, wheel_owns_buttons};

/// The interface's update and its call that drains the message queue.
const FRAME_UPDATE: usize = 0x0031_f560;
const FRAME_UPDATE_CODE: Hashed = Hashed::new(9, "41a222f6d70abc6d");
const FRAME_DRAIN_SITE: usize = 0x0031_f5f2;
/// The manager's update and the same call in it.
const MANAGER_UPDATE: usize = 0x00ca_b0f0;
const MANAGER_UPDATE_CODE: Hashed = Hashed::new(13, "e785d04d3cd3daaf");
const MANAGER_DRAIN_SITE: usize = 0x00ca_b13e;
/// `(queue)`.
const QUEUE_DRAIN: usize = 0x0031_f670;
const QUEUE_DRAIN_CODE: Hashed = Hashed::new(5, "56374ae85960fd53");

/// At most one look in this time.
const LOOK_EVERY_US: u64 = 8_000;
/// A click or a notch waits at most this long for a look: one that no look
/// took must not press something in a later menu. Without a look for this
/// long none is waited for.
const CLICK_US: u64 = 500_000;
/// The mouse moves the hover again only after a move of this share of the
/// picture.
const MOVE: f32 = 0.0015;
/// The most notches one look gets.
const NOTCHES_MAX: i32 = 8;
/// The map's covered rects count this long after the look that found them.
const COVERED_US: u64 = 500_000;
/// Navigations remembered, and how long one without a call stays when the
/// room is needed.
const LIVE_MAX: usize = 64;
const LIVE_US: u64 = 3_000_000;

/// What a look needs of the image; set once every hook is in.
static TITLE: OnceLock<(usize, Sections)> = OnceLock::new();
/// The image, for the calls that come to our functions.
static IMAGE: AtomicUsize = AtomicUsize::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Microseconds since the first call, never 0.
fn now_us() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_micros() as u64 + 1
}

fn warn_once(what: &'static str) {
    static SAID: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let mut said = lock(&SAID);
    if !said.contains(&what) {
        said.push(what);
        drop(said);
        tracing::warn!("menu pointer: {what} (said once)");
    }
}

// ---------------------------------------------------------------------------
// The mouse, from the polls to the looks.
// ---------------------------------------------------------------------------

/// What the mouse did since the last look. Positions are shares of the
/// picture, which the interface's canvas fills.
#[derive(Clone, Copy, Debug)]
struct Mouse {
    at: Point,
    /// It really moved, not by a pixel or two.
    moved: bool,
    click: Option<Point>,
    right: Option<Point>,
    /// Notches of the wheel, up is positive.
    notches: i32,
    /// The left button is down.
    held: bool,
    /// The keys, the pad or the wheel moved the focus last: the mouse at rest
    /// does not take it back.
    suspended: bool,
}

impl Mouse {
    fn acted(&self) -> bool {
        self.moved || self.click.is_some() || self.right.is_some() || self.notches != 0
    }
}

/// Whose the last press of the left button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Titles,
    /// No look decided yet, since when.
    Asked(u64),
    /// A look owns this press until its result is known.
    Taken,
    /// A look clicked something with it.
    Pointers,
}

/// One poll of the bridge, and what is on the screen.
#[derive(Clone, Copy, Debug, Default)]
struct Polled {
    /// Where the mouse is; `None` while the camera has it or it is not over
    /// the picture.
    at: Option<Point>,
    buttons: u32,
    notches: i32,
    /// The mouse may act on a menu ([`menu_on`]).
    menu: bool,
    /// The weapon wheel is open.
    wheel: bool,
    /// The world map is, and the mouse is not on one of its bars.
    map: bool,
    /// Looks are running, one will decide on a press.
    looks: bool,
}

/// [`Mouse`] as the polls gather it.
struct Gathered {
    mouse: Mouse,
    /// The buttons at the last poll.
    buttons: u32,
    clicked_at: u64,
    turned_at: u64,
    press: Press,
    /// Where the last move that counted ended.
    anchor: Option<Point>,
}

static GATHERED: Mutex<Gathered> = Mutex::new(Gathered::new());

impl Gathered {
    const fn new() -> Self {
        Self {
            mouse: Mouse {
                at: [-1.0; 2],
                moved: false,
                click: None,
                right: None,
                notches: 0,
                held: false,
                suspended: false,
            },
            buttons: 0,
            clicked_at: 0,
            turned_at: 0,
            press: Press::Titles,
            anchor: None,
        }
    }

    /// One poll. True: a look gets the notches, and hands those it has no use
    /// for back to the title.
    fn poll(&mut self, polled: &Polled, now: u64) -> bool {
        let new = polled.buttons & !std::mem::replace(&mut self.buttons, polled.buttons);
        self.mouse.held &= polled.buttons & BUTTON_LEFT != 0;
        let clicks = polled.wheel || polled.menu && !polled.map;
        let Some(at) = polled.at else {
            if new & BUTTON_LEFT != 0 {
                self.press = Press::Titles;
            }
            return false;
        };
        self.moved(at, polled.menu || polled.wheel);
        for button in [BUTTON_LEFT, BUTTON_RIGHT] {
            if new & button == 0 {
                continue;
            }
            if clicks {
                self.pressed(button == BUTTON_LEFT, at, now, polled.looks);
            } else if button == BUTTON_LEFT {
                self.press = Press::Titles;
            }
        }
        let ours = polled.menu && !polled.map && polled.looks;
        if ours {
            self.turned(polled.notches, now);
        }
        ours
    }

    /// The window has no keyboard, or Command is down.
    fn away(&mut self) {
        self.forget_acts();
        (self.press, self.mouse.held, self.buttons) = (Press::Titles, false, 0);
    }

    fn moved(&mut self, at: Point, in_menu: bool) {
        self.mouse.at = at;
        let far = self
            .anchor
            .is_none_or(|a| (a[0] - at[0]).abs() >= MOVE || (a[1] - at[1]).abs() >= MOVE);
        if in_menu && far {
            self.anchor = Some(at);
            self.mouse.moved = true;
            self.mouse.suspended = false;
        }
    }

    /// `looks`: looks are running, one will decide on the press.
    fn pressed(&mut self, left: bool, at: Point, now: u64, looks: bool) {
        self.mouse.at = at;
        self.mouse.suspended = false;
        self.clicked_at = now;
        if left {
            self.mouse.click = looks.then_some(at);
            self.mouse.held = true;
            self.press = if looks {
                Press::Asked(now)
            } else {
                Press::Titles
            };
        } else {
            self.mouse.right = Some(at);
        }
    }

    fn turned(&mut self, notches: i32, now: u64) {
        if notches != 0 {
            // The wheel moves the focus now, not the item under the mouse.
            self.turned_at = now;
            self.mouse.suspended = true;
            self.mouse.notches = (self.mouse.notches + notches).clamp(-NOTCHES_MAX, NOTCHES_MAX);
        }
    }

    /// For one look: what happened is handed over once.
    fn take(&mut self, now: u64) -> Mouse {
        let mut taken = self.mouse;
        if now.saturating_sub(self.clicked_at) > CLICK_US {
            taken.right = None;
        }
        // Transfer ownership at the same time as the click leaves this lock.
        // An expired queued press can still go to the title; a taken one
        // cannot, because the look may already be inside the title's accept.
        match self.press {
            Press::Asked(at) if now.saturating_sub(at) <= CLICK_US && taken.click.is_some() => {
                self.press = Press::Taken;
            }
            Press::Asked(_) => {
                self.press = Press::Titles;
                taken.click = None;
            }
            _ => taken.click = None,
        }
        if now.saturating_sub(self.turned_at) > CLICK_US {
            taken.notches = 0;
        }
        self.forget_acts();
        taken
    }

    /// The look that took the acts is over; `clicked`: its click did something.
    fn looked(&mut self, clicked: bool) {
        // A press that came meanwhile waits for the next look. Only the
        // one this look took may be completed here.
        if self.press == Press::Taken {
            self.press = if clicked {
                Press::Pointers
            } else {
                Press::Titles
            };
        }
    }

    /// [`left_press`] at `now`.
    fn left_press(&mut self, now: u64) -> LeftPress {
        match self.press {
            Press::Titles => LeftPress::Titles,
            Press::Taken => LeftPress::Undecided,
            Press::Asked(at) if now.saturating_sub(at) <= CLICK_US => LeftPress::Undecided,
            Press::Asked(_) => {
                // The title gets it now, so no late look may click with it.
                self.press = Press::Titles;
                self.mouse.click = None;
                LeftPress::Titles
            }
            // Until the next press ([`Gathered::poll`]) or the end of the
            // menu's hold on the mouse ([`Gathered::away`]), not until the
            // button is up: the device may still hold the press it took
            // before it asked, and must not hand it on.
            Press::Pointers => LeftPress::Pointers,
        }
    }

    fn forget_acts(&mut self) {
        (
            self.mouse.moved,
            self.mouse.click,
            self.mouse.right,
            self.mouse.notches,
        ) = (false, None, None, 0);
    }
}

/// The focus was moved by something else than the mouse.
fn suspend_hover() {
    lock(&GATHERED).mouse.suspended = true;
}

/// What the world map's tab bar and side bar cover, and since when.
static COVERED: Mutex<(Vec<Rect>, u64)> = Mutex::new((Vec::new(), 0));

/// The map screen's tab bar or side bar is at this share of the interface:
/// a press or notch there is not the map's.
pub(crate) fn map_ui_at(share: Point) -> bool {
    let covered = lock(&COVERED);
    now_us().saturating_sub(covered.1) < COVERED_US && covered.0.iter().any(|r| contains(r, share))
}

/// The mouse may act on a menu: one that reads it is up and the camera has
/// not (`captured`) the mouse. Over the world map only its bars are a menu's.
fn menu_on(captured: bool) -> bool {
    TITLE.get().is_some() && plays() && menucursor::in_a_menu() && !captured
}

/// Looks are running.
fn looks_run(now: u64) -> bool {
    let last = LAST_LOOK.load(Ordering::Relaxed);
    last != 0 && now.saturating_sub(last) <= CLICK_US
}

/// Whose the left button's press is. Asked by the title's device once per
/// update.
pub(crate) fn left_press() -> LeftPress {
    lock(&GATHERED).left_press(now_us())
}

/// One poll of the bridge, only noted: where the mouse is, unless the camera
/// has it (`captured`), its buttons and the notches its wheel turned; `map`:
/// the world map is open. True: a look gets the notches, and hands those it
/// has no use for back to the title.
pub(crate) fn poll(
    at: Option<Point>,
    captured: bool,
    buttons: u32,
    notches: i32,
    map: bool,
) -> bool {
    let now = now_us();
    let polled = Polled {
        at: at.filter(|_| !captured),
        buttons,
        notches,
        menu: menu_on(captured),
        wheel: wheel_cursor_on(),
        map: map && !at.is_some_and(map_ui_at),
        looks: looks_run(now),
    };
    lock(&GATHERED).poll(&polled, now)
}

/// The mouse is the system's: nothing of it waits or is held any more.
pub(crate) fn away() {
    lock(&GATHERED).away();
}

// ---------------------------------------------------------------------------
// The navigations the title made.
// ---------------------------------------------------------------------------

/// A navigation behaviour and when the title last called it.
struct Live {
    nav: AtomicU64,
    seen: AtomicU64,
}

static LIVE: [Live; LIVE_MAX] = [const {
    Live {
        nav: AtomicU64::new(0),
        seen: AtomicU64::new(0),
    }
}; LIVE_MAX];
/// The thread the navigations get their events on.
static NAV_THREAD: AtomicU32 = AtomicU32::new(0);

fn remember(live: &[Live], nav: u64, now: u64) {
    let mut free = None;
    for slot in live {
        let held = slot.nav.load(Ordering::Relaxed);
        if held == nav {
            slot.seen.store(now, Ordering::Relaxed);
            return;
        }
        if free.is_none()
            && (held == 0 || now.saturating_sub(slot.seen.load(Ordering::Relaxed)) > LIVE_US)
        {
            free = Some(slot);
        }
    }
    if let Some(slot) = free {
        slot.seen.store(now, Ordering::Relaxed);
        slot.nav.store(nav, Ordering::Relaxed);
    }
}

fn forget(live: &[Live], nav: u64) {
    for slot in live {
        let _ = slot
            .nav
            .compare_exchange(nav, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

fn this_thread() -> u32 {
    // SAFETY: a plain thread query.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// # Safety
/// A thunk calls it with the registers it saved.
unsafe extern "C" fn nav_called(regs: *mut Regs) {
    // SAFETY: by contract; the navigation is the call's first argument.
    remember(&LIVE, unsafe { (*regs).rcx }, now_us());
}

/// # Safety
/// As [`nav_called`].
unsafe extern "C" fn nav_event(regs: *mut Regs) {
    NAV_THREAD.store(this_thread(), Ordering::Relaxed);
    // SAFETY: by contract.
    unsafe { nav_called(regs) };
}

/// # Safety
/// As [`nav_called`].
unsafe extern "C" fn nav_destroyed(regs: *mut Regs) {
    // SAFETY: by contract; the navigation is the call's first argument.
    forget(&LIVE, unsafe { (*regs).rcx });
}

// ---------------------------------------------------------------------------
// The two calls that drain the interface's queue.
// ---------------------------------------------------------------------------

/// The last look from the interface's own update.
#[derive(Clone, Copy, Debug, Default)]
struct Update {
    thread: u32,
    at: u64,
    /// The presented frame it was in.
    frame: u64,
}

static LAST_UPDATE: Mutex<Update> = Mutex::new(Update {
    thread: 0,
    at: 0,
    frame: 0,
});

/// The manager's update leaves the look to the interface's own: that one ran
/// on the same thread, in this presented frame or the one before. The time
/// covers a frame counter that stands still.
fn manager_leaves_it(now: Update, last: Update) -> bool {
    last.at != 0
        && last.thread == now.thread
        && now.frame.saturating_sub(last.frame) <= 1
        && now.at.saturating_sub(last.at) < 500_000
}

fn this_update() -> Update {
    Update {
        thread: this_thread(),
        at: now_us(),
        frame: crate::full::frame(),
    }
}

/// The title's own drain.
///
/// # Safety
/// In place of the title's call of it, with its argument.
unsafe fn drain(queue: u64) -> u64 {
    // SAFETY: the function whose first bytes [`plan`] names, by contract.
    unsafe {
        std::mem::transmute::<usize, unsafe extern "C" fn(u64) -> u64>(
            IMAGE.load(Ordering::Acquire) + QUEUE_DRAIN,
        )(queue)
    }
}

/// In place of the interface update's call: the drain, then a look.
///
/// # Safety
/// The title calls it for its own drain.
unsafe extern "C" fn frame_drain(queue: u64) -> u64 {
    // SAFETY: by contract.
    let result = unsafe { drain(queue) };
    guarded(|| {
        *lock(&LAST_UPDATE) = this_update();
        // SAFETY: inside the interface's update, after its drain.
        unsafe { look() };
    });
    result
}

/// In place of the manager update's call.
///
/// # Safety
/// As [`frame_drain`].
unsafe extern "C" fn manager_drain(queue: u64) -> u64 {
    // SAFETY: by contract.
    let result = unsafe { drain(queue) };
    guarded(|| {
        let now = this_update();
        let last = *lock(&LAST_UPDATE);
        // On another thread than the navigations' the screens are not ours to touch.
        if manager_leaves_it(now, last) || NAV_THREAD.load(Ordering::Relaxed) != now.thread {
            return;
        }
        // SAFETY: inside the manager's update, after its drain, on the
        // thread the navigations run on.
        unsafe { look() };
    });
    result
}

// ---------------------------------------------------------------------------
// The look.
// ---------------------------------------------------------------------------

/// One look: the interface, and what is left of the mouse's acts.
struct Frame<'a> {
    ui: &'a Ui,
    now: u64,
    /// The top widgets of the screens that are on.
    tops: Vec<u64>,
    mouse: Mouse,
    /// What a screen took from `mouse` and could do nothing with.
    unused: Unused,
}

/// See [`Frame::unused`].
#[derive(Clone, Copy, Debug, Default)]
struct Unused {
    click: bool,
    notches: i32,
}

/// What is kept between looks.
#[derive(Default)]
struct State {
    looks: look::Looks,
    tabs: tabs::Tabs,
    map: map::Map,
    wheel: wheel::Wheel,
}

/// `None` while a look has it, and before the first.
static STATE: Mutex<Option<State>> = Mutex::new(None);
static LOOKING: AtomicBool = AtomicBool::new(false);
static LAST_LOOK: AtomicU64 = AtomicU64::new(0);
/// The looks changed what the title shows of its focus and have not given it
/// back: they go on until they have, the mode's end or not.
static RESTLESS: AtomicBool = AtomicBool::new(false);

/// One look at a time, on whatever thread; a look that panicked ends too.
struct Looking {
    took_click: bool,
}

impl Looking {
    fn begin() -> Option<Self> {
        // Acquire pairs with the Release in `drop`: this look sees all of the last one.
        // Construct the RAII guard only on success; a rejected eager guard would release the active one.
        (!LOOKING.swap(true, Ordering::Acquire)).then(|| Self { took_click: false })
    }

    fn finished_click(&mut self, clicked: bool) {
        if self.took_click {
            lock(&GATHERED).looked(clicked);
            self.took_click = false;
        }
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        // On unwind the title may already have accepted the click. Do not
        // replay that uncertain press through its own keys.
        self.finished_click(true);
        // Release pairs with the Acquire in `begin`.
        LOOKING.store(false, Ordering::Release);
    }
}

/// # Safety
/// This thread runs the title's interface update, after its queue drain.
unsafe fn look() {
    let Some(&(base, sections)) = TITLE.get() else {
        return;
    };
    if !plays() && !RESTLESS.load(Ordering::Relaxed) {
        return;
    }
    let now = now_us();
    if now.saturating_sub(LAST_LOOK.load(Ordering::Relaxed)) < LOOK_EVERY_US {
        return;
    }
    let Some(mut looking) = Looking::begin() else {
        return;
    };
    LAST_LOOK.store(now, Ordering::Relaxed);
    let mouse = lock(&GATHERED).take(now);
    looking.took_click = mouse.click.is_some();
    // Taken out, so that no lock is held in the title's functions. After a
    // panic it starts empty.
    let mut state = lock(&STATE).take().unwrap_or_default();
    // SAFETY: by contract; `TITLE` is set only after every byte was compared.
    let ui = unsafe { Ui::enter(base, sections) };
    let mut frame = Frame {
        ui: &ui,
        now,
        tops: Vec::new(),
        mouse,
        unused: Unused::default(),
    };
    state.look(&mut frame);
    let clicked = mouse.click.is_some() && frame.mouse.click.is_none() && !frame.unused.click;
    looking.finished_click(clicked);
    // (On the map no notch is a key's.)
    if !state.map.is_open() {
        input::add_notches(frame.mouse.notches + frame.unused.notches);
    }
    RESTLESS.store(!state.looks.resting(), Ordering::Relaxed);
    *lock(&STATE) = Some(state);
}

impl State {
    fn look(&mut self, f: &mut Frame) {
        let ui = f.ui;
        let navs: Vec<u64> = LIVE
            .iter()
            .map(|l| l.nav.load(Ordering::Relaxed))
            .filter(|&nav| nav != 0 && ui.is_nav(nav))
            .collect();
        let mut roots: Vec<u64> = Vec::new();
        for root in navs.iter().filter_map(|&nav| ui.root_of(nav)) {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        let pad = pad_in_use();
        let captured = input::cameras();
        let on_wheel = plays() && self.wheel.frame(f, &navs, captured, pad);
        if on_wheel || !menu_on(captured) || (pad && !f.mouse.acted()) {
            if !self.looks.resting() {
                let screens: Vec<_> = roots.iter().filter_map(|&root| ui.screen(root)).collect();
                self.looks.rest(ui, &screens);
            }
            self.leave_map();
            return;
        }
        for &root in roots.iter().filter(|&&root| ui.active(root)) {
            if let Some(top) = ui
                .widget_of(root)
                .map(|w| ui.top(w))
                .filter(|top| !f.tops.contains(top))
            {
                f.tops.push(top);
            }
        }
        let map_widget = crate::mouse::map::handler().and_then(|handler| ui.map_widget(handler));
        let on_map = map_widget.is_some();
        match map_widget {
            Some(widget) => {
                for root in self.map.begin(f, widget) {
                    if !roots.contains(&root) {
                        roots.push(root);
                    }
                }
            }
            None => self.leave_map(),
        }
        self.tabs.frame(f, on_map);
        let mut map = on_map.then_some(&mut self.map);
        if let Some(map) = map.as_deref_mut() {
            map.frame(f, &mut self.looks, self.tabs.header());
        }
        // A screen without the focus first: the mouse may give it the focus.
        for &root in &roots {
            if ui.active(root) && !ui.has_focus(root) {
                self.looks.look_aside(f, root, map.as_deref_mut());
            }
        }
        let screens = roots
            .iter()
            .filter(|&&root| ui.has_focus(root))
            .filter_map(|&root| ui.screen(root))
            .collect();
        for screen in self.looks.choose(f, screens) {
            self.looks.look(f, screen, &self.tabs, map.as_deref_mut());
        }
        if let Some(map) = map {
            *lock(&COVERED) = (map.covered(), f.now);
        }
    }

    fn leave_map(&mut self) {
        if self.map.is_open() {
            self.map = map::Map::default();
            lock(&COVERED).0.clear();
        }
    }
}

// ---------------------------------------------------------------------------
// The hooks.
// ---------------------------------------------------------------------------

/// The navigation class' vtable slots that are noted: the slot, the title's
/// function and what notes it. The empty ones are called on every update.
const NAV_SLOTS: [(usize, usize, callhook::Before); 5] = [
    (0, 0x0232_f510, nav_destroyed),
    (8, 0x0186_01e0, nav_event),
    (10, 0x0595_5790, nav_called),
    (13, 0x0000_4380, nav_called),
    (15, 0x0000_4380, nav_called),
];

/// The vtables of a copy of the title, as the loader leaves them.
#[cfg(test)]
pub(crate) fn put_slots(title: &crate::full::testtitle::Title) {
    known::put_slots(title);
    for (slot, function, _) in NAV_SLOTS {
        title.put(known::NAV_CLASS + slot * 8, title.base + function);
    }
}

/// `call to` as it is at `site`.
fn call_bytes(site: usize, to: usize) -> [u8; 5] {
    let [a, b, c, d] = (to as i32 - (site as i32 + 5)).to_le_bytes();
    [0xe8, a, b, c, d]
}

pub(crate) fn plan(image: &Image, set: &mut HookSet) -> Result<(), String> {
    known::expect(image.base, set);
    set.expect("interface update", FRAME_UPDATE, FRAME_UPDATE_CODE);
    set.expect("queue drain", QUEUE_DRAIN, QUEUE_DRAIN_CODE);
    set.expect(
        "interface manager update",
        MANAGER_UPDATE,
        MANAGER_UPDATE_CODE,
    );
    for (what, site, ours) in [
        (
            "interface update's drain",
            FRAME_DRAIN_SITE,
            frame_drain as *const () as usize,
        ),
        (
            "interface manager's drain",
            MANAGER_DRAIN_SITE,
            manager_drain as *const () as usize,
        ),
    ] {
        set.call_site(what, site, &call_bytes(site, QUEUE_DRAIN), ours);
    }
    // The thunks lie near our own code: a pointer reaches any address.
    let near = plan as *const () as usize;
    for (slot, function, before) in NAV_SLOTS {
        let old = ((image.base + function) as u64).to_le_bytes();
        let thunk = callhook::call_thunk(near, image.base + function, before)
            .map_err(|e| format!("{e:#}"))?;
        set.patch(
            "navigation's functions",
            known::NAV_CLASS + slot * 8,
            &old,
            &(thunk as u64).to_le_bytes(),
        );
    }
    Ok(())
}

pub(crate) fn placed(image: &Image) {
    IMAGE.store(image.base, Ordering::Release);
    // SAFETY: the mapped image, by `Part`'s contract.
    let sections = unsafe { Sections::of(image.base, image.size) };
    match sections.filter(|s| Ui::class_test_known(image.base, s)) {
        Some(sections) => {
            let _ = TITLE.set((image.base, sections));
        }
        None => warn_once(
            "the title's interface classes are not laid out as expected, the mouse does nothing in the menus",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manager_looks_only_where_the_interfaces_own_update_does_not() {
        let now = Update {
            thread: 7,
            at: 10_000_000,
            frame: 600,
        };
        let ran = |thread, before, frame| Update {
            thread,
            at: now.at - before,
            frame,
        };
        assert!(!manager_leaves_it(now, Update::default()), "it never ran");
        assert!(
            !manager_leaves_it(now, ran(9, 1_000, 600)),
            "on another thread"
        );
        assert!(manager_leaves_it(now, ran(7, 1_000, 600)));
        assert!(manager_leaves_it(now, ran(7, 16_000, 599)));
        assert!(!manager_leaves_it(now, ran(7, 40_000, 597)), "frames ago");
        assert!(
            !manager_leaves_it(now, ran(7, 600_000, 600)),
            "the counter stands still"
        );
    }

    #[test]
    fn a_click_is_handed_over_once_and_not_late() {
        let mut g = Gathered::new();
        g.pressed(true, [0.5, 0.25], 1_000, true);
        let taken = g.take(2_000);
        assert_eq!((taken.click, taken.held), (Some([0.5, 0.25]), true));
        let next = g.take(3_000);
        assert_eq!(
            (next.click, next.held),
            (None, true),
            "the button is still down"
        );
        g.pressed(false, [0.5, 0.25], 10_000, true);
        assert_eq!(
            g.take(10_001 + CLICK_US).right,
            None,
            "a menu that opened later does not get it"
        );
        g.turned(1, 20_000);
        assert_eq!(g.take(20_001 + CLICK_US).notches, 0, "nor a notch");
    }

    /// The title's own keys on the left button hear of a press only when the
    /// pointer clicked nothing with it.
    #[test]
    fn a_press_is_the_pointers_or_the_titles_never_both() {
        let mut g = Gathered::new();
        // It clicked something: the button is its own until it is up.
        g.pressed(true, [0.5; 2], 1_000, true);
        assert_eq!(g.left_press(2_000), LeftPress::Undecided);
        assert!(g.take(3_000).click.is_some());
        g.looked(true);
        assert_eq!(g.left_press(4_000), LeftPress::Pointers);
        g.mouse.held = false;
        assert_eq!(
            g.left_press(5_000),
            LeftPress::Pointers,
            "the press is still kept for the title: dropped"
        );
        assert_eq!(
            g.left_press(6_000),
            LeftPress::Pointers,
            "a device that took the press late still may not hand it on"
        );
        // The next press is asked for anew, also outside every menu.
        let outside = Polled {
            at: Some([0.5; 2]),
            buttons: BUTTON_LEFT,
            ..Polled::default()
        };
        g.poll(&outside, 7_000);
        assert_eq!(g.left_press(7_500), LeftPress::Titles);
        g.poll(
            &Polled {
                buttons: 0,
                ..outside
            },
            8_000,
        );

        // Nothing was under the mouse.
        g.pressed(true, [0.5; 2], 10_000, true);
        g.take(11_000);
        g.looked(false);
        assert_eq!(g.left_press(12_000), LeftPress::Titles);

        // A second press during a look waits for the next one.
        g.pressed(true, [0.5; 2], 20_000, true);
        g.take(21_000);
        g.pressed(true, [0.6; 2], 21_500, true);
        g.looked(true);
        assert_eq!(g.left_press(22_000), LeftPress::Undecided);

        // No look came: the title's then, and no late look clicks with it.
        assert_eq!(g.left_press(21_501 + CLICK_US), LeftPress::Titles);
        assert_eq!(g.take(21_502 + CLICK_US).click, None);

        // No looks are running: nothing to wait for.
        g.pressed(true, [0.5; 2], 5 * CLICK_US, false);
        assert_eq!(g.left_press(5 * CLICK_US), LeftPress::Titles);
        assert_eq!(
            g.take(5 * CLICK_US + 1).click,
            None,
            "a resumed look must not take the title's press"
        );
    }

    #[test]
    fn a_taken_press_never_expires_while_its_look_can_act() {
        let mut g = Gathered::new();
        g.pressed(true, [0.5; 2], 1, true);
        let taken = g.take(2);
        assert!(taken.click.is_some());
        // The camera/mapper can still ask while the interface thread has
        // the copy and may be inside accept. Timing is supplied, no sleep.
        assert_eq!(g.left_press(CLICK_US + 2), LeftPress::Undecided);
        g.looked(true);
        assert_eq!(g.left_press(CLICK_US + 3), LeftPress::Pointers);

        // A look that did not act returns its press, even if it took time.
        g.pressed(true, [0.6; 2], 2 * CLICK_US, true);
        assert!(g.take(2 * CLICK_US + 1).click.is_some());
        assert_eq!(g.left_press(3 * CLICK_US + 1), LeftPress::Undecided);
        g.looked(false);
        assert_eq!(g.left_press(3 * CLICK_US + 2), LeftPress::Titles);
    }

    #[test]
    fn a_mouse_that_only_shakes_does_not_take_the_focus_back() {
        let mut g = Gathered::new();
        g.moved([0.1, 0.1], true);
        assert!(g.take(1).moved);
        g.turned(1, 1);
        g.moved([0.101, 0.1], true);
        let taken = g.take(2);
        assert!(!taken.moved && taken.suspended);
        assert_eq!(taken.at, [0.101, 0.1], "where it is stays known");
        g.moved([0.102, 0.1], true);
        let taken = g.take(3);
        assert!(taken.moved && !taken.suspended);
        g.moved([0.4, 0.4], false);
        assert!(!g.take(4).moved, "no menu is on");
    }

    #[test]
    fn a_look_gets_only_so_many_notches() {
        let mut g = Gathered::new();
        g.turned(1, 1);
        g.turned(-2, 1);
        assert_eq!(g.take(1).notches, -1);
        g.turned(100, 1);
        assert_eq!(g.take(2).notches, NOTCHES_MAX);
    }

    const MENU: Polled = Polled {
        at: Some([0.5, 0.5]),
        buttons: 0,
        notches: 0,
        menu: true,
        wheel: false,
        map: false,
        looks: true,
    };

    #[test]
    fn a_poll_presses_once_for_every_press() {
        let mut g = Gathered::new();
        // A button held as the menu came up is no press on it.
        g.poll(
            &Polled {
                at: None,
                buttons: BUTTON_LEFT,
                menu: false,
                ..MENU
            },
            1,
        );
        let down = Polled {
            buttons: BUTTON_LEFT,
            ..MENU
        };
        g.poll(&down, 2);
        let taken = g.take(3);
        assert!(taken.click.is_none() && !taken.held && taken.moved);
        g.poll(&MENU, 4);
        g.poll(&down, 5);
        g.poll(&down, 6);
        let taken = g.take(7);
        assert_eq!((taken.click, taken.held), (Some([0.5, 0.5]), true));
        g.looked(true);
        g.poll(&down, 8);
        assert_eq!(g.take(9).click, None, "held, not pressed again");
        g.poll(&MENU, 10);
        assert!(!g.take(11).held);
        g.poll(
            &Polled {
                buttons: BUTTON_RIGHT,
                ..MENU
            },
            12,
        );
        let taken = g.take(13);
        assert_eq!((taken.click, taken.right), (None, Some([0.5, 0.5])));
    }

    /// On the map itself the press and the notch are the map's; over its bars
    /// they are the pointer's.
    #[test]
    fn over_the_map_only_the_bars_are_a_menu() {
        let acts = Polled {
            buttons: BUTTON_LEFT,
            notches: 1,
            ..MENU
        };
        let mut g = Gathered::new();
        assert!(!g.poll(&Polled { map: true, ..acts }, 1));
        let taken = g.take(2);
        assert_eq!((taken.click, taken.notches), (None, 0));
        let mut g = Gathered::new();
        assert!(g.poll(&acts, 1));
        let taken = g.take(2);
        assert_eq!((taken.click, taken.notches), (Some([0.5, 0.5]), 1));
    }

    /// The open weapon wheel takes clicks; its notches are the title's keys.
    #[test]
    fn the_weapon_wheel_takes_no_notches() {
        let mut g = Gathered::new();
        let on_wheel = Polled {
            buttons: BUTTON_LEFT,
            notches: 2,
            menu: false,
            wheel: true,
            ..MENU
        };
        assert!(!g.poll(&on_wheel, 1));
        let taken = g.take(2);
        assert_eq!((taken.click, taken.notches), (Some([0.5, 0.5]), 0));
    }

    #[test]
    fn in_another_window_nothing_is_held() {
        let mut g = Gathered::new();
        g.poll(
            &Polled {
                buttons: BUTTON_LEFT,
                notches: 1,
                ..MENU
            },
            1,
        );
        g.away();
        let taken = g.take(2);
        assert!(!taken.acted() && !taken.held);
        assert_eq!(g.left_press(3), LeftPress::Titles);
    }

    #[test]
    fn a_navigation_is_known_from_its_first_call_to_its_end() {
        let live: [Live; 2] = [const {
            Live {
                nav: AtomicU64::new(0),
                seen: AtomicU64::new(0),
            }
        }; 2];
        let known = || live.each_ref().map(|l| l.nav.load(Ordering::Relaxed));
        remember(&live, 0x10, 1);
        remember(&live, 0x20, 2);
        remember(&live, 0x10, 3);
        assert_eq!(known(), [0x10, 0x20]);
        remember(&live, 0x30, 4);
        assert_eq!(known(), [0x10, 0x20], "no room, and both were just called");
        remember(&live, 0x30, 3 + LIVE_US);
        assert_eq!(
            known(),
            [0x10, 0x30],
            "the one silent for longest is given up"
        );
        forget(&live, 0x10);
        assert_eq!(known(), [0, 0x30]);
    }

    #[test]
    fn the_calls_are_the_ones_in_the_title() {
        // `call rel32`: the target is the next instruction plus the offset.
        let [op, rel @ ..] = call_bytes(FRAME_DRAIN_SITE, QUEUE_DRAIN);
        assert_eq!((op, i32::from_le_bytes(rel)), (0xe8, 0x79));
        let [op, rel @ ..] = call_bytes(MANAGER_DRAIN_SITE, QUEUE_DRAIN);
        assert_eq!(op, 0xe8);
        assert_eq!(0x00ca_b143 + i32::from_le_bytes(rel), 0x0031_f670);
    }

    #[test]
    fn nothing_acts_before_the_hooks_are_in() {
        assert!(!menu_on(false));
        assert!(!poll(Some([0.5; 2]), false, BUTTON_LEFT, 1, false));
        assert!(!map_ui_at([0.5, 0.5]));
        away();
    }

    #[test]
    fn one_look_at_a_time() {
        let first = Looking::begin();
        assert!(first.is_some());
        assert!(Looking::begin().is_none());
        assert!(
            Looking::begin().is_none(),
            "a rejected guard did not release the active look"
        );
        drop(first);
        assert!(Looking::begin().is_some());
    }
}
