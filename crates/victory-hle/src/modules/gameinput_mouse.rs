//! macOS port (`VICTORY_MOUSE=direct`): the mouse of `crate::mouse` beside
//! the pads. A child of `gameinput`.
//!
//! [`Pointer`] takes what the mouse did since the last poll and gives it to
//! whom the title's screen says ([`Pointer::step`], which touches nothing
//! outside: what the title's side is to do comes back as [`Orders`]); its
//! buttons and wheel become the pad's. [`Last`] says who gave input last,
//! the pad or keyboard and mouse, by new presses only: a pad left with a
//! worn stick or a key held does not take over. That one answer decides
//! both whose buttons the title gets and whether the mouse is held
//! (`State::poll`).
//!
//! In the world: left button the right trigger (fire), right the left (aim),
//! middle the right stick's press; at the wheel of a vehicle left and right
//! are the shoulders, for W and S are the triggers there. The wheel swaps
//! weapons while aiming (Y), steps through an open weapon wheel (the
//! shoulders), else is the d-pad's left and right. A trackpad's scroll does
//! that only in menus and on the map.
//!
//! Keys and buttons that are for an action go where the title's own settings
//! have it ([`typed`], [`routed`]), and a drill gets its triggers squeezed
//! bit by bit ([`Squeeze`]); both after vodka-macos
//! (`crates/larp-hle/src/modules/gameinput/mnk.rs`, GPL-3.0-or-later).
//!
//! The controllers are after Florida v0.10.2
//! (`crates/fds-hle/src/modules/gameinput_bindings.rs`, GPL-3.0-or-later).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use victory_gpu::{MousePoll, MouseScreen};

use super::*;
use crate::mouse::actions;
use crate::mouse::layout::{self, Layout};
use crate::mouse::menu::{Ask, Found};
use crate::mouse::screens::{Screens, Stick, Triggers};
use crate::mouse::{Seat, look, map, menu as title_menu, screens};

const LMB: u32 = 1;
const RMB: u32 = 2;
const MMB: u32 = 4;
const BACK: u32 = 8;
const FORWARD: u32 = 16;

/// The mouse's part of one poll.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Direct {
    pub(super) pad: PadState,
    /// The mouse was used in this poll.
    pub(super) used: bool,
    /// Command is down: the keys are the system's.
    pub(super) command: bool,
    /// `VICTORY_MOUSE=full`: keys and mouse are the title's own, no pad's.
    pub(super) full: bool,
    /// The player is at the wheel: W and S are the pedals.
    pub(super) driver: bool,
    /// Where the title has the actions of the keys.
    pub(super) layout: Layout,
    /// The actions that are not the pad's now ([`own_actions`]).
    pub(super) own: u32,
}

/// Actions of the title's on keys and a button of their own
/// (`VICTORY_MOUSE_ACTIONS=1`, `crate::mouse::actions`): the key, the
/// action, at the wheel or on foot, and whether the key is then no longer
/// the pad's.
const OWN: [(u8, u32, bool, bool); 6] = [
    (b'H', actions::HEADLIGHTS, true, true),
    (b'G', actions::THROW, true, false),
    (b'G', actions::THROW, false, false),
    (b'X', actions::SHOULDER, false, true),
    // (Crouch as well: the dive is the crouch of a run.)
    (0xA2, actions::DIVE, false, false),
    (0xA3, actions::DIVE, false, false),
];

/// The actions of `bound` that keys may have in this seat.
fn own_actions(bound: u32, seat: Seat) -> u32 {
    let mine = |driving: bool| {
        OWN.iter()
            .filter(|k| k.2 == driving)
            .fold(0, |all, k| all | k.1)
    };
    bound
        & match seat {
            Seat::None => mine(false),
            Seat::Driver => mine(true),
            Seat::Passenger | Seat::Pilot => 0,
        }
}

impl Direct {
    /// The actions of their own whose keys are down.
    fn held(&self, keys: &[KeyState]) -> u32 {
        OWN.iter()
            .filter(|o| o.2 == self.driver && keys.iter().any(|k| k.virtual_key == o.0))
            .fold(0, |all, o| all | o.1 & self.own)
    }

    /// The keys that are the pad's.
    pub(super) fn pads(&self, keys: &[KeyState]) -> Vec<KeyState> {
        if self.command {
            return Vec::new(); // the system's
        }
        let own = |k: &KeyState| {
            OWN.iter()
                .any(|o| o.0 == k.virtual_key && o.2 == self.driver && o.3 && self.own & o.1 != 0)
        };
        keys.iter().filter(|k| !own(k)).copied().collect()
    }
}

/// The pad's buttons by the title's numbers for them ([`layout`]).
const BUTTONS: [(u8, u32); 8] = [
    (layout::Y, Y),
    (layout::B, B),
    (layout::A, A),
    (layout::X, X),
    (layout::LB, LEFT_SHOULDER),
    (layout::LS, LEFT_STICK),
    (layout::RB, RIGHT_SHOULDER),
    (layout::RS, RIGHT_STICK),
];

/// `pad` with every button and trigger where the title has its action. A
/// trigger that comes to a button presses it past half its way.
fn routed(pad: PadState, layout: Layout) -> PadState {
    if layout == Layout::default() {
        return pad;
    }
    let all = BUTTONS.iter().fold(0, |all, b| all | b.1);
    let mut to = PadState {
        buttons: pad.buttons & !all,
        left_trigger: 0.0,
        right_trigger: 0.0,
        ..pad
    };
    let pressed = BUTTONS
        .iter()
        .map(|&(from, bit)| (from, f32::from(u8::from(pad.buttons & bit != 0))))
        .chain([
            (layout::LT, pad.left_trigger),
            (layout::RT, pad.right_trigger),
        ]);
    for (from, how) in pressed {
        match layout.of(from) {
            layout::LT => to.left_trigger = to.left_trigger.max(how),
            layout::RT => to.right_trigger = to.right_trigger.max(how),
            at if how > 0.5 => {
                to.buttons |= BUTTONS.iter().find(|b| b.0 == at).map_or(0, |b| b.1);
            }
            _ => {}
        }
    }
    to
}

/// The keys that are for an action, not for a button of the pad's: jump,
/// crouch, sprint, reload, in and out, cover, the look behind, the pedals.
const ACTIONS: [u8; 14] = [
    0x20, 0xA2, 0xA0, b'R', b'E', b'F', b'Q', b'C', b'H', 0x04, b'W', b'A', b'S', b'D',
];

/// The keyboard's pad with its actions where the title has them.
pub(super) fn typed(keys: &[KeyState], driving: bool, layout: Layout) -> PadState {
    if layout == Layout::default() {
        return fallback(keys, driving);
    }
    let (actions, buttons): (Vec<_>, Vec<_>) = keys
        .iter()
        .copied()
        .partition(|k| ACTIONS.contains(&k.virtual_key));
    merge_pad(
        fallback(&buttons, driving),
        routed(fallback(&actions, driving), layout),
    )
}

/// The layout the keys work by. A new one waits until no action is held, or
/// a key held on would let one button go and press another.
#[derive(Debug, Default)]
struct Routes {
    layout: Layout,
    seat: Seat,
}

impl Routes {
    /// `literal`: the title reads the buttons themselves (a wheel, a
    /// mini-game).
    fn step(&mut self, now: Layout, seat: Seat, literal: bool, held: bool) -> Layout {
        let same = std::mem::replace(&mut self.seat, seat) == seat;
        if literal {
            return Layout::default();
        }
        if !same || !held {
            self.layout = now;
        }
        self.layout
    }
}

/// The mouse's buttons as triggers squeezed bit by bit, for the drill: a
/// full squeeze takes 1.25 s, letting go a little longer (vodka-macos).
#[derive(Debug, Default)]
struct Squeeze {
    level: [f32; 2],
    last: Option<Instant>,
    /// Held as the drill ended: no shot until let go.
    over: [bool; 2],
}

impl Squeeze {
    fn step(&mut self, now: Instant, triggers: Triggers, held: [bool; 2]) -> [f32; 2] {
        if triggers != Triggers::Drill {
            (self.level, self.last) = ([0.0; 2], None);
        }
        let full = held.map(|held| f32::from(u8::from(held)));
        match triggers {
            Triggers::Usual => {
                for (over, held) in self.over.iter_mut().zip(held) {
                    *over &= held;
                }
                std::array::from_fn(|i| if self.over[i] { 0.0 } else { full[i] })
            }
            Triggers::Pair => {
                self.over = held;
                full
            }
            Triggers::Drill => {
                self.over = held;
                let since = self
                    .last
                    .replace(now)
                    .map_or(0.0, |last| {
                        now.saturating_duration_since(last).as_secs_f32()
                    })
                    .min(0.1);
                for (level, held) in self.level.iter_mut().zip(held) {
                    let rate = if held { 0.8 } else { -0.6 };
                    *level = (*level + rate * since).clamp(0.0, 1.0);
                }
                self.level
            }
        }
    }
}

/// Who gave input last.
#[derive(Debug, Default)]
pub(super) struct Last {
    buttons: [u32; PADS],
    rests: [Rests; PADS],
    keys: Vec<u8>,
    pad: bool,
}

/// Where a pad's sticks and triggers rest, by their readings: a worn stick
/// rests off the middle and trembles there. A rest has some play and is
/// pulled along past it (after larp-macos, `PadRests`, GPL-3.0-or-later;
/// there a stick held still counts as well, here only a push).
#[derive(Clone, Copy, Debug, Default)]
struct Rests(Option<[f32; 6]>);

impl Rests {
    /// Nearer to the middle than this nothing is pushed.
    const OFF: f32 = 0.25;
    const PLAY: f32 = 0.05;

    /// Whether one of them was pushed further out. (The way back is none: a
    /// stick let go as a key is pressed must not take over.) The first
    /// reading of a pad is its rest.
    fn pushed(&mut self, p: &PadState) -> bool {
        let axes = [
            p.left_x,
            p.left_y,
            p.right_x,
            p.right_y,
            p.left_trigger,
            p.right_trigger,
        ];
        let mut pushed = false;
        for (rest, axis) in self.0.get_or_insert(axes).iter_mut().zip(axes) {
            let pulled = rest.max(axis - Self::PLAY).min(axis + Self::PLAY);
            pushed |= pulled.abs() > rest.abs() && axis.abs() > Self::OFF;
            *rest = pulled;
        }
        pushed
    }
}

impl Last {
    /// Whether the pad did.
    pub(super) fn is_pad(&self) -> bool {
        self.pad
    }

    pub(super) fn step(
        &mut self,
        pads: &[Option<PadState>; PADS],
        keys: &[KeyState],
        mouse: bool,
    ) -> bool {
        let mut pad = false;
        for (i, now) in pads.iter().enumerate() {
            let buttons = now.map_or(0, |p| p.buttons);
            pad |= buttons & !std::mem::replace(&mut self.buttons[i], buttons) != 0;
            match now {
                Some(now) => pad |= self.rests[i].pushed(now),
                None => self.rests[i] = Rests::default(),
            }
        }
        let key = keys.iter().any(|k| !self.keys.contains(&k.virtual_key));
        self.keys = keys.iter().map(|k| k.virtual_key).collect();
        self.pad = (pad || self.pad && !key && !mouse) && pads.iter().any(Option::is_some);
        self.pad
    }
}

/// Presses of the pad made one after another, each long enough for a slow
/// frame to see it and the release after it.
#[derive(Debug, Default)]
struct Presses {
    waiting: VecDeque<u32>,
    /// The button down until the first, all up until the second.
    now: Option<(u32, Instant, Instant)>,
}

impl Presses {
    const HOLD: Duration = Duration::from_millis(70);
    const GAP: Duration = Duration::from_millis(50);
    /// Tabs slide: the next is taken only once the last is there.
    const TAB_GAP: Duration = Duration::from_millis(250);
    const MOST: usize = 16;

    fn add(&mut self, button: u32, times: u32) {
        for _ in 0..times {
            if self.waiting.len() < Self::MOST {
                self.waiting.push_back(button);
            }
        }
    }

    fn idle(&self) -> bool {
        self.waiting.is_empty() && self.now.is_none()
    }

    fn step(&mut self, now: Instant) -> u32 {
        if self.now.is_some_and(|(_, _, free)| now >= free) {
            self.now = None;
        }
        if self.now.is_none()
            && let Some(button) = self.waiting.pop_front()
        {
            let tab = button & (LEFT_SHOULDER | RIGHT_SHOULDER) != 0;
            let up = now + Self::HOLD;
            self.now = Some((button, up, up + if tab { Self::TAB_GAP } else { Self::GAP }));
        }
        self.now
            .map_or(0, |(button, up, _)| if now < up { button } else { 0 })
    }
}

/// The weapon a step of the wheel goes to.
fn weapon(up: bool) -> u32 {
    if up {
        actions::PREVIOUS_WEAPON
    } else {
        actions::NEXT_WEAPON
    }
}

/// The wheel in steps, up positive. A notch is a step however slowly it was
/// turned (macOS gives a slow one as a tenth); a trackpad's points add up.
fn steps(rest: &mut f64, mouse: &MousePoll) -> i32 {
    let by = mouse.scroll_y;
    if !by.is_finite() || by == 0.0 {
        return 0;
    }
    if !mouse.scroll_precise {
        return (by.abs().trunc().clamp(1.0, 8.0) * by.signum()) as i32;
    }
    const POINTS: f64 = 18.0;
    *rest += by;
    let steps = (*rest / POINTS).trunc();
    *rest -= steps * POINTS;
    steps.clamp(-8.0, 8.0) as i32
}

/// A stick the mouse pushes and that stays where it is left: a dial, a lock,
/// the slice of a wheel.
#[derive(Clone, Copy, Debug, Default)]
struct Held(f64, f64);

impl Held {
    /// `range`: points from the middle to the edge.
    fn push(&mut self, mouse: &MousePoll, range: f64) {
        let (x, y) = (self.0 + mouse.dx / range, self.1 - mouse.dy / range);
        let length = x.hypot(y).max(1.0);
        (self.0, self.1) = (x / length, y / length);
    }

    /// The stick, from `start` of its way on: the title's dead zone takes
    /// what is under a quarter.
    fn stick(self, start: f64) -> (f32, f32) {
        let length = self.0.hypot(self.1);
        if length < 0.02 {
            return (0.0, 0.0);
        }
        let by = (start + (1.0 - start) * length) / length;
        ((self.0 * by) as f32, (self.1 * by) as f32)
    }
}

/// What the title's side is to do after a poll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Orders {
    /// The motion that is the camera's.
    camera: Option<(f64, f64)>,
    ask: Option<(Ask, (f32, f32))>,
    /// On the map: the pointer's place, a drag from and to, the wheel.
    point: Option<[f32; 2]>,
    drag: Option<([f32; 2], [f32; 2])>,
    zoom: i32,
    /// Actions held that are not the pad's.
    actions: u32,
}

/// What one poll sees.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    screens: Screens,
    /// The map is open.
    map: bool,
    /// A camera takes the mouse; the title has switched every look off.
    live: bool,
    locked: bool,
    /// The answer to the last [`Orders::ask`].
    answer: Option<Found>,
    /// The key of the weapon wheel is down.
    wheel_key: bool,
    /// Where the title has the actions.
    layout: Layout,
    /// The actions the title takes from us beside the pad's.
    bound: u32,
    mouse: MousePoll,
}

#[derive(Debug, Default)]
pub(super) struct Pointer {
    menu: Option<Menu>,
    map: Option<Map>,
    /// The mini-game's stick, the open wheel's.
    game: Option<Held>,
    wheel: Option<Held>,
    presses: Presses,
    /// The same for actions that are not the pad's.
    acts: Presses,
    /// The motion as a speed, where no camera takes it.
    speed: Speed,
    squeeze: Squeeze,
    routes: Routes,
    /// Buttons and pointer at the last poll.
    buttons: u32,
    cursor: Option<(f32, f32)>,
    /// `VICTORY_MOUSE=full` read it at the last poll.
    full: bool,
    /// The menu over the game has the mouse, or had it when the buttons
    /// that are down went down.
    rest: bool,
}

impl Pointer {
    /// One poll: asks the title and the bridge, does what comes of it.
    /// `pad_last`: the pad is in use. With no window yet the mouse did nothing.
    /// `rest`: the menu over the game has the input, the title nothing.
    pub(super) fn read(&mut self, pad_last: bool, keys: &[KeyState], rest: bool) -> Direct {
        self.full = false;
        let screens = screens::look_again();
        let map = map::open();
        let screen = MouseScreen {
            menu: map || screens.menu,
            pad: pad_last,
            blocked: !screens.world && !screens.menu && !map,
        };
        let driver = screens.seat == Seat::Driver && !map;
        let Some(mouse) = victory_gpu::metal_poll_mouse(screen) else {
            actions::want(0);
            return Direct {
                driver,
                ..Direct::default()
            };
        };
        if self.resting(rest, Some(&mouse)) {
            self.leave();
            (self.full, self.rest) = (false, true);
            return Direct { driver, command: mouse.command, ..Direct::default() };
        }
        let wheel_key = keys.iter().any(|k| k.virtual_key == 0x09);
        let literal = !screens.world
            || screens.menu
            || map
            || screens.wheel
            || wheel_key
            || screens.triggers != Triggers::Usual
            || screens.stick == Stick::Game;
        let held = mouse.captured && mouse.buttons & (LMB | RMB | MMB) != 0
            || keys.iter().any(|k| ACTIONS.contains(&k.virtual_key));
        let layout = self
            .routes
            .step(screens.layout, screens.seat, literal, held);
        let seen = Seen {
            screens,
            map,
            live: look::live(),
            locked: look::locked(),
            answer: title_menu::answer(),
            wheel_key,
            layout,
            bound: actions::bound(),
            mouse,
        };
        let used = self.used(&mouse);
        let (pad, orders) = self.step(Instant::now(), &seen);
        look::give(
            mouse.captured && !mouse.command,
            orders.camera.is_some(),
            orders.camera.unwrap_or_default(),
        );
        match orders.ask {
            Some((what, at)) => title_menu::ask(what, at),
            None if self.menu.is_none() => title_menu::forget(),
            None => {}
        }
        if self.map.is_none() {
            map::forget();
        } else if pad_last {
            map::leave_to_pad();
        }
        if let Some(at) = orders.point {
            map::point(at);
        }
        if let Some((from, to)) = orders.drag {
            map::drag(from, to);
        }
        if orders.zoom != 0 {
            map::wheel(orders.zoom);
        }
        let play = screens.world && !screens.menu && !map && !screens.wheel && !mouse.command;
        let own = if play {
            own_actions(seen.bound, screens.seat)
        } else {
            0
        };
        let direct = Direct {
            pad,
            used,
            command: mouse.command,
            full: false,
            driver,
            layout,
            own,
        };
        // Whoever gave input last has these as well.
        actions::want(if pad_last && !used {
            0
        } else {
            orders.actions | direct.held(keys)
        });
        direct
    }

    /// One poll of `VICTORY_MOUSE=full`: the mouse goes to `crate::full`, and
    /// no stand-in pad has anything of it. `focused`: the title's window has
    /// the keyboard.
    pub(super) fn read_full(&mut self, pad_last: bool, focused: bool, rest: bool) -> Direct {
        let mouse = victory_gpu::metal_poll_mouse(MouseScreen {
            menu: crate::full::pointer_wanted(),
            pad: pad_last,
            ..MouseScreen::default()
        });
        if !std::mem::replace(&mut self.full, true) {
            self.leave();
        }
        let rest = self.resting(rest, mouse.as_ref());
        crate::full::input::note(mouse.as_ref(), focused && !rest);
        Direct {
            used: mouse.is_some_and(|m| self.used(&m)),
            command: mouse.is_some_and(|m| m.command),
            full: true,
            ..Direct::default()
        }
    }

    /// Whether the title gets nothing of the mouse: `rest`, and then until
    /// the buttons that are down are let go.
    fn resting(&mut self, rest: bool, mouse: Option<&MousePoll>) -> bool {
        self.rest = rest || self.rest && mouse.is_some_and(|m| m.buttons != 0);
        self.rest
    }

    /// The first poll of `VICTORY_MOUSE=full` after this module's own:
    /// nothing it held or asked for stays with the title.
    fn leave(&mut self) {
        let (buttons, cursor) = (self.buttons, self.cursor);
        *self = Pointer {
            buttons,
            cursor,
            full: true,
            ..Pointer::default()
        };
        look::give(false, false, (0.0, 0.0));
        title_menu::forget();
        map::forget();
        actions::want(0);
    }

    /// The first poll after `VICTORY_MOUSE=full` ended with nothing in its
    /// place: the bridge lets the mouse go and does not take it again, the
    /// stick reads it from Windows.
    pub(super) fn end_full(&mut self) {
        if !std::mem::take(&mut self.full) {
            return;
        }
        for pad in [false, true] {
            // It lets go when a pad comes into use, so first there is none.
            victory_gpu::metal_poll_mouse(MouseScreen {
                pad,
                blocked: true,
                ..MouseScreen::default()
            });
        }
    }

    /// Whether the player used the mouse since the last poll.
    fn used(&mut self, mouse: &MousePoll) -> bool {
        let pressed = mouse.buttons & !std::mem::replace(&mut self.buttons, mouse.buttons) != 0;
        let moved = match (mouse.cursor, self.cursor) {
            (Some(now), Some(was)) => (now.0 - was.0).hypot(now.1 - was.1) > 0.002,
            _ => false,
        };
        if moved || self.cursor.is_none() || mouse.cursor.is_none() {
            self.cursor = mouse.cursor;
        }
        !mouse.command
            && (pressed
                || moved
                || mouse.scroll_y != 0.0
                || mouse.captured && mouse.dx.abs() + mouse.dy.abs() > 4.0)
    }

    fn step(&mut self, now: Instant, seen: &Seen) -> (PadState, Orders) {
        let mouse = &seen.mouse;
        let to_map = seen.map && !mouse.command;
        let to_menu = seen.screens.menu && !seen.map && !mouse.command;
        if !to_map {
            self.map = None;
        }
        if !to_menu {
            self.menu = None;
        }
        if to_map || to_menu || mouse.command || !mouse.captured {
            (self.game, self.wheel) = (None, None);
            self.presses = Presses::default();
            self.acts = Presses::default();
            self.speed = Speed::default();
            self.squeeze = Squeeze::default();
        }
        if to_map {
            return match &mut self.map {
                Some(map) => map.step(now, mouse),
                none => {
                    *none = Some(Map::new(mouse));
                    Default::default()
                }
            };
        }
        if to_menu {
            return match &mut self.menu {
                Some(menu) => menu.step(now, mouse, seen.answer),
                none => {
                    *none = Some(Menu::new(mouse));
                    Default::default()
                }
            };
        }
        if mouse.command || !mouse.captured {
            return Default::default();
        }
        self.world(now, seen)
    }

    fn world(&mut self, now: Instant, seen: &Seen) -> (PadState, Orders) {
        let (mouse, screens) = (&seen.mouse, &seen.screens);
        let held = |button: u32| mouse.buttons & button != 0;
        let mut pad = PadState {
            buttons: if held(MMB) { RIGHT_STICK } else { 0 },
            ..PadState::default()
        };
        let mut orders = Orders::default();
        let vehicle = screens.seat != Seat::None;
        if vehicle && held(RMB) && !screens.wheel {
            orders.actions |= seen.bound & actions::VEHICLE_AIM;
        }
        if screens.seat == Seat::Driver {
            let aim = held(RMB) && orders.actions == 0;
            pad.buttons |=
                if held(LMB) { RIGHT_SHOULDER } else { 0 } | if aim { LEFT_SHOULDER } else { 0 };
        } else {
            [pad.left_trigger, pad.right_trigger] =
                self.squeeze
                    .step(now, screens.triggers, [held(RMB), held(LMB)]);
        }
        let aiming = pad.left_trigger > 0.0 && screens.triggers == Triggers::Usual;
        // (The wheel's presses below are for the buttons themselves.)
        let mut pad = routed(pad, seen.layout);
        let wheel = screens.wheel || seen.wheel_key;

        if !mouse.scroll_precise {
            let steps = steps(&mut 0.0, mouse);
            let times = steps.unsigned_abs().min(3);
            let (button, action) = match (wheel, aiming, steps > 0) {
                (true, _, true) => (LEFT_SHOULDER, actions::PREVIOUS_ITEM),
                (true, _, false) => (RIGHT_SHOULDER, actions::NEXT_ITEM),
                (false, true, up) => (Y, weapon(up)),
                (false, false, true) => (LEFT, weapon(true)),
                (false, false, false) => (RIGHT, weapon(false)),
            };
            // (Weapons are for the feet: at the wheel it is the radio's.)
            if seen.bound & action != 0 && (wheel || !vehicle) {
                self.acts.add(action, times);
            } else {
                self.presses.add(button, times);
            }
        }
        orders.actions |= self.acts.step(now);
        pad.buttons |= self.presses.step(now);

        // A look switched off, or the right stick read by something not
        // known, is a mini-game's on foot; in a vehicle and while aiming the
        // title does that for reasons of its own.
        let guess = screens.seat == Seat::None && !aiming;
        let game = match screens.stick {
            Stick::Game => true,
            Stick::Radio => false,
            Stick::Unknown => guess,
            Stick::Look => guess && seen.locked,
        };
        self.game = (game && !wheel).then(|| self.game.unwrap_or_default());
        self.wheel = wheel.then(|| self.wheel.unwrap_or_default());
        let stick = if let Some(game) = &mut self.game {
            game.push(mouse, 200.0);
            game.stick(0.24)
        } else if let Some(wheel) = &mut self.wheel {
            wheel.push(mouse, 135.0);
            wheel.stick(0.0)
        } else if seen.live {
            orders.camera = Some((mouse.dx, mouse.dy));
            (0.0, 0.0)
        } else {
            orders.camera = Some((0.0, 0.0));
            self.speed
                .stick(now, mouse, look::sensitivity(), look::inverted())
        };
        if self.game.is_some() || self.wheel.is_some() || seen.live {
            self.speed = Speed::default();
        }
        (pad.right_x, pad.right_y) = stick;
        (pad, orders)
    }
}

/// The mouse as the right stick, as the old mouse has it: its speed, smoothed
/// (points a second), from past the title's dead zone on.
#[derive(Debug, Default)]
struct Speed {
    speed: (f32, f32),
    last: Option<Instant>,
}

impl Speed {
    const SMOOTH: f32 = 0.06;
    const FULL: f32 = 900.0;
    const START: f32 = 0.18;

    fn stick(
        &mut self,
        now: Instant,
        mouse: &MousePoll,
        sensitivity: f32,
        inverted: bool,
    ) -> (f32, f32) {
        let last = self.last.replace(now);
        let since = last
            .map_or(0.008, |l| now.saturating_duration_since(l).as_secs_f32())
            .clamp(0.001, 0.1);
        let k = 1.0 - (-since / Self::SMOOTH).exp();
        self.speed.0 += (mouse.dx as f32 / since - self.speed.0) * k;
        self.speed.1 += (-mouse.dy as f32 / since - self.speed.1) * k;
        let axis = |v: f32| {
            let t = (v.abs() * sensitivity / Self::FULL).min(1.0);
            if t < 0.01 {
                0.0
            } else {
                (Self::START + (1.0 - Self::START) * t).copysign(v)
            }
        };
        (
            axis(self.speed.0),
            axis(if inverted {
                -self.speed.1
            } else {
                self.speed.1
            }),
        )
    }
}

/// The pointer in a menu. The row under it gets the focus by steps of the
/// d-pad; a click is A once the title says that its row has the focus, or
/// steps of the shoulders on a tab; the right button is B, the wheel up and
/// down.
#[derive(Debug)]
struct Menu {
    /// Where the pointer was when a row was last asked for.
    at: Option<(f32, f32)>,
    buttons: u32,
    asked: Option<Ask>,
    /// A click not carried out, and how many times its row was asked for.
    click: Option<u32>,
    /// The row with the focus is not the one under the pointer.
    elsewhere: bool,
    /// A is down with the left button, until that is let go.
    hold: bool,
    presses: Presses,
    /// No question before this: the focus is still on its way.
    rest: Instant,
    scroll: f64,
}

impl Menu {
    const SETTLE: Duration = Duration::from_millis(80);
    const TRIES: u32 = 4;

    /// Buttons held as the menu opens are no clicks in it.
    fn new(mouse: &MousePoll) -> Menu {
        Menu {
            at: mouse.cursor,
            buttons: mouse.buttons,
            asked: None,
            click: None,
            elsewhere: false,
            hold: false,
            presses: Presses::default(),
            rest: Instant::now(),
            scroll: 0.0,
        }
    }

    fn step(
        &mut self,
        now: Instant,
        mouse: &MousePoll,
        answer: Option<Found>,
    ) -> (PadState, Orders) {
        let new = mouse.buttons & !std::mem::replace(&mut self.buttons, mouse.buttons);
        if new & LMB != 0 && mouse.cursor.is_some() {
            self.click = Some(0);
        }
        for (button, press) in [(RMB, B), (BACK, LEFT_SHOULDER), (FORWARD, RIGHT_SHOULDER)] {
            self.presses.add(press, u32::from(new & button != 0));
        }
        let steps = steps(&mut self.scroll, mouse);
        self.go(steps, UP, DOWN);

        let moved = |was: Option<(f32, f32)>| match (was, mouse.cursor) {
            (Some(was), Some(at)) => (was.0 - at.0).abs().max((was.1 - at.1).abs()) > 0.0015,
            (was, _) => was.is_none(),
        };
        if let Some(answer) = answer {
            match (self.asked.take(), answer) {
                (Some(Ask::Row), Found::Steps(steps)) if steps != 0 => self.go(steps, UP, DOWN),
                (Some(Ask::Row), Found::Unsure) => self.rest = now + Self::SETTLE,
                // Nothing is known: from the start, and no press.
                (Some(_), Found::Late) => (self.at, self.rest) = (None, now + Self::SETTLE),
                (Some(Ask::Row), found) => {
                    self.elsewhere = found == Found::Elsewhere;
                    // (Elsewhere by now: that row is asked for first.)
                    if self.click.is_some() && !moved(self.at) {
                        self.asked = Some(Ask::Tab);
                    }
                }
                (Some(Ask::Tab), Found::Steps(steps)) => {
                    self.click = None;
                    self.go(steps, RIGHT_SHOULDER, LEFT_SHOULDER);
                }
                // Not a tab either: the click is for no row, and lost.
                (Some(Ask::Tab), _) if self.elsewhere => self.click = None,
                (Some(Ask::Tab), _) => {
                    self.click = None;
                    self.presses.add(A, 1);
                    self.hold = mouse.buttons & LMB != 0;
                }
                (None, _) => {}
            }
        }
        self.hold &= mouse.buttons & LMB != 0;
        let buttons = self.presses.step(now) | if self.hold { A } else { 0 };
        if !self.presses.idle() {
            self.rest = now + Self::SETTLE;
        }

        let mut orders = Orders::default();
        if let Some(at) = mouse.cursor {
            if self.asked == Some(Ask::Tab) && answer.is_some() {
                orders.ask = Some((Ask::Tab, at));
            } else if self.asked.is_none() && now >= self.rest {
                if let Some(tries) = &mut self.click {
                    // The row first, until the focus is on it.
                    *tries += 1;
                    if *tries > Self::TRIES {
                        self.click = None; // it would take another row
                    }
                }
                if self.click.is_some() || moved(self.at) {
                    (self.at, self.asked) = (Some(at), Some(Ask::Row));
                    orders.ask = Some((Ask::Row, at));
                }
            }
        } else if self.asked.is_none() {
            self.click = None;
        }
        (
            PadState {
                buttons,
                ..PadState::default()
            },
            orders,
        )
    }

    fn go(&mut self, steps: i32, positive: u32, negative: u32) {
        self.presses.add(
            if steps > 0 { positive } else { negative },
            steps.unsigned_abs(),
        );
    }
}

/// The pointer on the map: a click is A (a waypoint, a place), a drag with
/// the left or the middle button moves the map, the wheel zooms; the middle
/// button X, the right B, the side ones the shoulders.
#[derive(Debug)]
struct Map {
    at: Option<[f32; 2]>,
    /// Buttons since the last poll; those held as the map opened do nothing
    /// until let go.
    buttons: u32,
    ignored: u32,
    /// The button that may drag: which, where it went down, how far the map
    /// has followed.
    grip: Option<(u32, [f32; 2], Option<[f32; 2]>)>,
    presses: Presses,
    scroll: f64,
}

impl Map {
    /// Closer than this (of the picture) a press is a click.
    const CLICK: f32 = 0.004;

    fn new(mouse: &MousePoll) -> Map {
        Map {
            at: mouse.cursor.map(|(x, y)| [x, y]),
            buttons: 0,
            ignored: mouse.buttons,
            grip: None,
            presses: Presses::default(),
            scroll: 0.0,
        }
    }

    fn step(&mut self, now: Instant, mouse: &MousePoll) -> (PadState, Orders) {
        let mut orders = Orders::default();
        self.ignored &= mouse.buttons;
        let held = mouse.buttons & !self.ignored;
        let new = held & !std::mem::replace(&mut self.buttons, held);
        for (button, press) in [(RMB, B), (BACK, LEFT_SHOULDER), (FORWARD, RIGHT_SHOULDER)] {
            self.presses.add(press, u32::from(new & button != 0));
        }
        if let Some((x, y)) = mouse.cursor
            && (self.at != Some([x, y]) || new != 0)
        {
            self.at = Some([x, y]);
            orders.point = self.at;
        }
        let at = self.at.unwrap_or([0.5; 2]);
        if self.grip.is_none()
            && let Some(button) = [LMB, MMB].into_iter().find(|b| new & b != 0)
        {
            self.grip = Some((button, at, None));
        }
        if let Some((button, from, followed)) = &mut self.grip {
            let far = (at[0] - from[0]).hypot(at[1] - from[1]) >= Self::CLICK;
            if held & *button == 0 {
                if followed.is_none() {
                    self.presses.add(if *button == LMB { A } else { X }, 1);
                }
                self.grip = None;
            } else if followed.is_some_and(|f| f != at) || followed.is_none() && far {
                orders.drag = Some((followed.unwrap_or(*from), at));
                *followed = Some(at);
            }
        }
        if mouse.scroll_precise && mouse.scroll_y.is_finite() {
            // Two fingers: smooth, ten points a notch.
            self.scroll += mouse.scroll_y * f64::from(map::NOTCH) / 10.0;
            if self.scroll.abs() >= 20.0 {
                orders.zoom = self.scroll.clamp(-1440.0, 1440.0) as i32;
                self.scroll = 0.0;
            }
        } else {
            orders.zoom = steps(&mut 0.0, mouse) * map::NOTCH;
        }
        (
            PadState {
                buttons: self.presses.step(now),
                ..PadState::default()
            },
            orders,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLL: Duration = Duration::from_millis(8);

    fn world() -> Seen {
        Seen {
            screens: Screens {
                world: true,
                ..Screens::default()
            },
            live: true,
            mouse: MousePoll {
                captured: true,
                ..MousePoll::default()
            },
            ..Seen::default()
        }
    }

    fn key(virtual_key: u8) -> KeyState {
        KeyState {
            virtual_key,
            ..KeyState::default()
        }
    }

    #[test]
    fn the_last_new_press_decides() {
        let mut last = Last::default();
        let rest = Some(PadState::default());
        let pads = |p: PadState| [None, Some(p), None, None];
        assert!(!last.step(&pads(PadState::default()), &[], false));
        // A worn stick is no press.
        assert!(!last.step(
            &pads(PadState {
                left_x: 0.2,
                ..PadState::default()
            }),
            &[],
            false
        ));
        let pushed = PadState {
            left_x: 0.9,
            ..PadState::default()
        };
        assert!(last.step(&pads(pushed), &[], false));
        assert!(
            last.step(&pads(PadState::default()), &[], false),
            "still the pad's at rest"
        );
        // The stick stays pushed while a key is pressed: the keyboard's.
        assert!(last.step(&pads(pushed), &[], false));
        assert!(!last.step(&pads(pushed), &[key(b'W')], false));
        assert!(!last.step(&pads(pushed), &[key(b'W')], false));
        // The key stays down while the pad is pressed: the pad's.
        assert!(last.step(
            &pads(PadState {
                buttons: A,
                ..pushed
            }),
            &[key(b'W')],
            false
        ));
        assert!(
            !last.step(&[None, rest, None, None], &[key(b'W')], true),
            "the mouse"
        );
        // The pad goes: nobody else is left.
        assert!(last.step(
            &pads(PadState {
                buttons: A,
                ..pushed
            }),
            &[],
            false
        ));
        assert!(!last.step(&[None; PADS], &[], false));
    }

    #[test]
    fn a_worn_stick_that_trembles_does_not_take_over() {
        for (low, high) in [(0.22, 0.28), (0.41, 0.47), (-0.47, -0.41), (0.47, 0.53)] {
            let mut last = Last::default();
            let at = |x: f32| {
                let pad = PadState {
                    left_x: x,
                    ..PadState::default()
                };
                [Some(pad), None, None, None]
            };
            // (The mouse is in use all along: only a push counts. The first
            // tremble may be taken for one, the rest never.)
            let taken = (0..1000)
                .filter(|i| last.step(&at(if i % 2 == 0 { low } else { high }), &[], true))
                .count();
            assert!(taken <= 1, "{low} to {high}: {taken}");
            // A hand on the same stick does, slowly as well.
            let out = low.abs().max(high.abs()).copysign(low);
            let slow = (1..=20).any(|i| last.step(&at(out * (1.0 + 0.02 * i as f32)), &[], false));
            assert!(slow, "{low} to {high}");
        }
    }

    #[test]
    fn a_stick_let_go_does_not_take_the_input_back() {
        let mut last = Last::default();
        let at = |y: f32| {
            let pad = PadState {
                left_y: y,
                ..PadState::default()
            };
            [Some(pad), None, None, None]
        };
        last.step(&at(0.0), &[], false);
        assert!(last.step(&at(0.9), &[], false));
        assert!(!last.step(&at(0.9), &[key(b'W')], false));
        for y in [0.7, 0.5, 0.3, 0.1, 0.0] {
            assert!(!last.step(&at(y), &[key(b'W')], false), "{y}");
        }
    }

    #[test]
    fn the_motion_is_the_cameras_and_not_the_sticks() {
        let mut pointer = Pointer::default();
        let mut seen = world();
        (seen.mouse.dx, seen.mouse.dy, seen.mouse.buttons) = (12.0, -3.0, LMB | RMB);
        let (pad, orders) = pointer.step(Instant::now(), &seen);
        assert_eq!(orders.camera, Some((12.0, -3.0)));
        assert_eq!(
            pad,
            PadState {
                right_trigger: 1.0,
                left_trigger: 1.0,
                ..PadState::default()
            }
        );
        // Free, or with Command down, nothing of it reaches the title.
        for free in [true, false] {
            seen.mouse.captured = !free;
            seen.mouse.command = !free;
            assert_eq!(pointer.step(Instant::now(), &seen), Default::default());
        }
    }

    #[test]
    fn without_a_camera_the_mouse_is_the_stick() {
        let mut pointer = Pointer::default();
        let mut seen = Seen {
            live: false,
            ..world()
        };
        seen.mouse.dx = 5.0;
        let (pad, orders) = pointer.step(Instant::now(), &seen);
        assert!(pad.right_x > 0.18 && pad.right_y == 0.0);
        assert_eq!(orders.camera, Some((0.0, 0.0)));
    }

    #[test]
    fn a_mini_game_gets_a_stick_that_stays() {
        let mut pointer = Pointer::default();
        let mut seen = world();
        seen.screens.stick = Stick::Game;
        seen.mouse.dx = 20.0;
        let (first, orders) = pointer.step(Instant::now(), &seen);
        assert!(
            (first.right_x - (0.24 + 0.76 * 0.1)).abs() < 1e-5,
            "past the dead zone at once"
        );
        assert_eq!(orders.camera, None);
        seen.mouse.dx = 0.0;
        assert_eq!(pointer.step(Instant::now(), &seen).0, first);
        // Left and begun again: from the middle.
        seen.screens.stick = Stick::Look;
        pointer.step(Instant::now(), &seen);
        seen.screens.stick = Stick::Game;
        assert_eq!(pointer.step(Instant::now(), &seen).0.right_x, 0.0);
    }

    #[test]
    fn a_look_switched_off_is_a_mini_game_only_on_foot() {
        let game = |seat, buttons, stick| {
            let mut seen = Seen {
                live: false,
                locked: true,
                ..world()
            };
            (seen.screens.seat, seen.screens.stick) = (seat, stick);
            (seen.mouse.dx, seen.mouse.buttons) = (20.0, buttons);
            let mut pointer = Pointer::default();
            pointer.step(Instant::now(), &seen);
            pointer.game.is_some()
        };
        assert!(game(Seat::None, 0, Stick::Look));
        assert!(game(Seat::None, 0, Stick::Unknown));
        assert!(!game(Seat::Driver, 0, Stick::Unknown));
        assert!(!game(Seat::None, RMB, Stick::Look), "aiming");
        assert!(!game(Seat::None, 0, Stick::Radio));
        assert!(
            game(Seat::Passenger, 0, Stick::Game),
            "a known one anywhere"
        );
    }

    #[test]
    fn an_open_wheel_takes_the_mouse_and_its_wheel() {
        let mut pointer = Pointer::default();
        let mut seen = world();
        seen.wheel_key = true;
        (seen.mouse.dx, seen.mouse.scroll_y) = (135.0, 1.0);
        let (pad, orders) = pointer.step(Instant::now(), &seen);
        assert_eq!((pad.right_x, orders.camera), (1.0, None));
        assert_eq!(pad.buttons, LEFT_SHOULDER);
    }

    #[test]
    fn at_the_wheel_the_buttons_leave_the_pedals() {
        let mut seen = world();
        seen.screens.seat = Seat::Driver;
        seen.mouse.buttons = LMB;
        let (pad, _) = Pointer::default().step(Instant::now(), &seen);
        assert_eq!(
            pad,
            PadState {
                buttons: RIGHT_SHOULDER,
                ..PadState::default()
            }
        );
    }

    #[test]
    fn a_notch_is_one_press_seen_and_let_go() {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        let mut seen = world();
        // A slow notch as macOS gives it, while aiming.
        (seen.mouse.scroll_y, seen.mouse.buttons) = (-0.1, RMB);
        assert_eq!(pointer.step(start, &seen).0.buttons, Y);
        seen.mouse.scroll_y = 0.0;
        let down = (1..60)
            .filter(|&i| pointer.step(start + i * POLL, &seen).0.buttons == Y)
            .count();
        assert!((7..=9).contains(&down), "about 70 ms: {down}");
        // A trackpad's scroll is none in the world.
        (seen.mouse.scroll_y, seen.mouse.scroll_precise) = (40.0, true);
        assert_eq!(pointer.step(start + 100 * POLL, &seen).0.buttons, 0);
    }

    /// The title's other layout: A sprints, X jumps, B reloads, the left
    /// stick's press crouches.
    fn classic() -> Layout {
        use layout::{A, B, LS, X};
        Layout::with(&[(LS, A), (A, X), (X, B), (B, LS)])
    }

    #[test]
    fn an_actions_key_goes_where_the_title_has_the_action() {
        let one = |k: u8, layout| typed(&[key(k)], false, layout).buttons;
        // Jump, sprint, crouch, reload.
        for (k, standard, other) in [
            (0x20, A, X),
            (0xA0, LEFT_STICK, A),
            (0xA2, B, LEFT_STICK),
            (b'R', X, B),
        ] {
            assert_eq!(one(k, Layout::default()), standard);
            assert_eq!(one(k, classic()), other);
        }
        // A button's own key stays that button's.
        for (k, button) in [(0x0D, A), (0x08, B), (b'X', X), (0x09, LEFT_SHOULDER)] {
            assert_eq!(one(k, classic()), button);
        }
        let run = typed(&[key(b'W'), key(0xA0)], false, classic());
        assert_eq!((run.left_y, run.buttons), (1.0, A));
        // The usual layout is the table as it is, for every key.
        for k in 0..=255 {
            for driving in [false, true] {
                let keys = [key(k)];
                assert_eq!(
                    typed(&keys, driving, Layout::default()),
                    fallback(&keys, driving)
                );
            }
        }
    }

    #[test]
    fn triggers_and_buttons_change_places() {
        use layout::{LT, RB, RT};
        let swapped = Layout::with(&[(RT, RB), (RB, RT)]);
        let mut seen = Seen {
            layout: swapped,
            ..world()
        };
        seen.mouse.buttons = LMB | RMB;
        let (pad, _) = Pointer::default().step(Instant::now(), &seen);
        assert_eq!(
            pad,
            PadState {
                buttons: RIGHT_SHOULDER,
                left_trigger: 1.0,
                ..PadState::default()
            }
        );
        assert_eq!(swapped.of(LT), LT);
        // At the wheel the gun is on RB, W on the right trigger.
        seen.screens.seat = Seat::Driver;
        seen.mouse.buttons = LMB;
        let (pad, _) = Pointer::default().step(Instant::now(), &seen);
        assert_eq!((pad.buttons, pad.right_trigger), (0, 1.0));
        let gas = typed(&[key(b'W')], true, swapped);
        assert_eq!((gas.buttons, gas.right_trigger), (RIGHT_SHOULDER, 0.0));
    }

    /// `VICTORY_MOUSE_ACTIONS=1`: a key leaves the pad once its action is
    /// bound, and where it has one.
    #[test]
    fn an_action_of_its_own_takes_its_key_from_the_pad() {
        let keys = [key(b'H'), key(b'X'), key(b'G'), key(0xA2)];
        let direct = |bound, seat| Direct {
            driver: seat == Seat::Driver,
            own: own_actions(bound, seat),
            ..Direct::default()
        };
        let all = u32::MAX;
        let left = |d: &Direct| {
            let keys = d.pads(&keys).into_iter();
            keys.map(|k| k.virtual_key).collect::<Vec<_>>()
        };
        let unbound = direct(0, Seat::None);
        assert_eq!((left(&unbound).len(), unbound.held(&keys)), (4, 0));
        let foot = direct(all, Seat::None);
        assert_eq!(left(&foot), [b'H', b'G', 0xA2]);
        assert_eq!(
            foot.held(&keys),
            actions::SHOULDER | actions::THROW | actions::DIVE
        );
        let wheel = direct(all, Seat::Driver);
        assert_eq!(left(&wheel), [b'X', b'G', 0xA2]);
        assert_eq!(wheel.held(&keys), actions::HEADLIGHTS | actions::THROW);
        assert_eq!(direct(all, Seat::Passenger).held(&keys), 0);
    }

    #[test]
    fn the_wheel_and_the_aim_are_the_actions_once_bound() {
        let mut seen = world();
        seen.mouse.scroll_y = -1.0;
        let first = |seen: &Seen| {
            let (pad, orders) = Pointer::default().step(Instant::now(), seen);
            (pad.buttons, orders.actions)
        };
        assert_eq!(first(&seen), (RIGHT, 0));
        seen.bound = u32::MAX;
        assert_eq!(first(&seen), (0, actions::NEXT_WEAPON));
        seen.screens.wheel = true;
        assert_eq!(first(&seen), (0, actions::NEXT_ITEM));
        // At the wheel of a vehicle: the radio's, and the aim.
        seen.screens.wheel = false;
        seen.screens.seat = Seat::Driver;
        seen.mouse.buttons = RMB;
        assert_eq!(first(&seen), (RIGHT, actions::VEHICLE_AIM));
        seen.bound = 0;
        assert_eq!(first(&seen), (RIGHT | LEFT_SHOULDER, 0));
    }

    #[test]
    fn a_new_layout_waits_for_the_held_key() {
        let mut routes = Routes::default();
        let usual = Layout::default();
        assert_eq!(routes.step(usual, Seat::None, false, true), usual);
        assert_eq!(routes.step(classic(), Seat::None, false, true), usual);
        assert_eq!(routes.step(classic(), Seat::None, false, false), classic());
        // A mini-game reads the buttons, at once and only while it lasts.
        assert_eq!(routes.step(classic(), Seat::None, true, true), usual);
        assert_eq!(routes.step(usual, Seat::None, false, true), classic());
        // Another seat has other actions.
        assert_eq!(routes.step(usual, Seat::Driver, false, true), usual);
    }

    #[test]
    fn the_drill_is_squeezed_bit_by_bit() {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        let mut seen = world();
        seen.screens.triggers = Triggers::Drill;
        seen.mouse.buttons = LMB;
        let mut pull = |i: u32, seen: &Seen| {
            let pad = pointer.step(start + i * POLL, seen).0;
            (pad.left_trigger, pad.right_trigger)
        };
        assert_eq!(pull(0, &seen), (0.0, 0.0));
        let half = (1..=78).map(|i| pull(i, &seen)).last().unwrap();
        assert!(half.0 == 0.0 && (half.1 - 0.5).abs() < 0.01, "{half:?}");
        seen.mouse.buttons = 0;
        let less = pull(79, &seen).1;
        assert!(less < half.1 && less > 0.45, "let go bit by bit");
        // The end with the button down: no shot until it is let go.
        seen.mouse.buttons = LMB;
        pull(80, &seen);
        seen.screens.triggers = Triggers::Usual;
        assert_eq!(pull(81, &seen).1, 0.0);
        seen.mouse.buttons = 0;
        pull(82, &seen);
        seen.mouse.buttons = LMB;
        assert_eq!(pull(83, &seen).1, 1.0);
        // A workout reads pressed or not.
        seen.screens.triggers = Triggers::Pair;
        assert_eq!(pull(84, &seen).1, 1.0);
    }

    /// Runs a menu against a title whose focus is `focus` steps below the
    /// row under the pointer; every press of the pad in order, and the
    /// focus at the end.
    fn click(mut focus: i32, tab: Found, moves: bool) -> (Vec<u32>, i32) {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        let mut seen = Seen {
            screens: Screens {
                world: true,
                menu: true,
                ..Screens::default()
            },
            ..Seen::default()
        };
        seen.mouse.cursor = Some((0.5, 0.5));
        let (mut presses, mut was) = (Vec::new(), 0);
        for i in 0..250 {
            seen.mouse.buttons = if (10..15).contains(&i) { LMB } else { 0 };
            let (pad, orders) = pointer.step(start + i * POLL, &seen);
            let new = pad.buttons & !was;
            was = pad.buttons;
            if new != 0 {
                presses.push(new);
                focus -= if !moves {
                    0
                } else if new == UP {
                    1
                } else if new == DOWN {
                    -1
                } else {
                    0
                };
            }
            seen.answer = orders.ask.map(|(what, _)| match what {
                Ask::Row => Found::Steps(focus),
                Ask::Tab => tab,
            });
        }
        (presses, focus)
    }

    /// Every press of the pad after a click, by the title's answers to the
    /// questions in order.
    fn click_answered(answer: impl Fn(usize, Ask) -> Found) -> Vec<u32> {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        let mut seen = Seen {
            screens: Screens {
                world: true,
                menu: true,
                ..Screens::default()
            },
            ..Seen::default()
        };
        seen.mouse.cursor = Some((0.5, 0.5));
        let (mut presses, mut was, mut asked) = (Vec::new(), 0, 0);
        for i in 0..400 {
            seen.mouse.buttons = if (10..15).contains(&i) { LMB } else { 0 };
            let (pad, orders) = pointer.step(start + i * POLL, &seen);
            if pad.buttons & !was != 0 {
                presses.push(pad.buttons & !was);
            }
            was = pad.buttons;
            seen.answer = orders.ask.map(|(what, _)| {
                asked += 1;
                answer(asked, what)
            });
        }
        presses
    }

    #[test]
    fn a_click_in_a_hitch_presses_nothing_unless_the_row_is_known() {
        let none: [u32; 0] = [];
        // The interface stands still for good: the click is lost.
        assert_eq!(click_answered(|_, _| Found::Late), none);
        // It answers again: the row's click, from the start.
        let then = |n, _| if n < 3 { Found::Late } else { Found::Steps(0) };
        let row = |n, what| match what {
            Ask::Row => then(n, what),
            Ask::Tab => Found::Nothing,
        };
        assert_eq!(click_answered(row), [A]);
        // The hitch between the two questions.
        let tab = |n, what| match what {
            Ask::Row => Found::Steps(0),
            Ask::Tab if n < 4 => Found::Late,
            Ask::Tab => Found::Nothing,
        };
        assert_eq!(click_answered(tab), [A]);
        assert_eq!(
            click_answered(|_, what| match what {
                Ask::Row => Found::Steps(0),
                Ask::Tab => Found::Late,
            }),
            none
        );
    }

    #[test]
    fn a_click_beside_the_rows_presses_none_of_them() {
        let none: [u32; 0] = [];
        let beside = |tab| {
            click_answered(move |_, what| match what {
                Ask::Row => Found::Elsewhere,
                Ask::Tab => tab,
            })
        };
        assert_eq!(beside(Found::Nothing), none);
        assert_eq!(beside(Found::Steps(1)), [RIGHT_SHOULDER], "a tab");
        // A screen with no row that has the focus: as with the pad.
        assert_eq!(click_answered(|_, _| Found::Nothing), [A]);
    }

    #[test]
    fn a_click_takes_the_row_under_the_pointer() {
        assert_eq!(click(0, Found::Nothing, true), (vec![A], 0));
        assert_eq!(click(2, Found::Nothing, true), (vec![UP, UP, A], 0));
        assert_eq!(click(-1, Found::Nothing, true), (vec![DOWN, A], 0));
    }

    #[test]
    fn a_click_never_takes_another_row() {
        // The focus will not move: no A on the row that has it.
        let (presses, _) = click(1, Found::Nothing, false);
        assert!(
            !presses.is_empty() && presses.iter().all(|&p| p == UP),
            "{presses:?}"
        );
    }

    #[test]
    fn a_click_on_a_tab_steps_to_it() {
        assert_eq!(
            click(0, Found::Steps(2), true).0,
            [RIGHT_SHOULDER, RIGHT_SHOULDER]
        );
        assert_eq!(click(0, Found::Steps(-1), true).0, [LEFT_SHOULDER]);
        assert_eq!(
            click(0, Found::Steps(0), true).0,
            [0u32; 0],
            "on show already"
        );
    }

    #[test]
    fn a_button_held_as_the_menu_opens_is_no_click() {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        let mut seen = Seen {
            screens: Screens {
                world: true,
                menu: true,
                ..Screens::default()
            },
            ..Seen::default()
        };
        (seen.mouse.cursor, seen.mouse.buttons) = (Some((0.5, 0.5)), LMB | RMB);
        for i in 0..20 {
            assert_eq!(pointer.step(start + i * POLL, &seen), Default::default());
        }
    }

    #[test]
    fn the_map_tells_a_click_from_a_drag() {
        let start = Instant::now();
        let mut pointer = Pointer::default();
        let mut seen = Seen {
            map: true,
            ..Seen::default()
        };
        let mut at = 0;
        let mut poll = |x: f32, buttons: u32, scroll: f64| {
            (seen.mouse.cursor, seen.mouse.buttons, seen.mouse.scroll_y) =
                (Some((x, 0.5)), buttons, scroll);
            at += 1;
            pointer.step(start + at * POLL, &seen)
        };
        // Held as the map opened: nothing, let go neither.
        poll(0.5, LMB, 0.0);
        assert_eq!(poll(0.5, 0, 0.0).0.buttons, 0);
        // A press that trembles is a click.
        assert_eq!(poll(0.4, LMB, 0.0).1.point, Some([0.4, 0.5]));
        assert_eq!(poll(0.402, LMB, 0.0).1.drag, None);
        assert_eq!(poll(0.402, 0, 0.0).0.buttons, A);
        for _ in 0..30 {
            poll(0.402, 0, 0.0);
        }
        // A drag: the map follows from where it was taken, and no click.
        poll(0.5, LMB, 0.0);
        assert_eq!(poll(0.55, LMB, 0.0).1.drag, Some(([0.5, 0.5], [0.55, 0.5])));
        assert_eq!(poll(0.6, LMB, 0.0).1.drag, Some(([0.55, 0.5], [0.6, 0.5])));
        assert_eq!(poll(0.6, LMB, 0.0).1.drag, None);
        assert_eq!(poll(0.6, 0, 0.0).0.buttons, 0);
        assert_eq!(poll(0.6, 0, 0.1).1.zoom, map::NOTCH);
        assert_eq!(poll(0.6, RMB, 0.0).0.buttons, B);
    }

    /// The full mode takes over in the middle of a map: nothing of it goes on
    /// when this module has the mouse again, and a button held all along is
    /// no new press.
    #[test]
    fn the_full_mode_finds_nothing_half_done() {
        let mut pointer = Pointer::default();
        let seen = Seen {
            map: true,
            ..Seen::default()
        };
        pointer.step(Instant::now(), &seen);
        assert!(pointer.map.is_some());
        (pointer.buttons, pointer.cursor) = (LMB, Some((0.5, 0.5)));
        pointer.leave();
        assert!(pointer.map.is_none() && pointer.menu.is_none() && pointer.full);
        assert_eq!((pointer.buttons, pointer.cursor), (LMB, Some((0.5, 0.5))));
    }
}
