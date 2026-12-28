//! The mouse on the title's map: its own pointer goes where the mouse is, a
//! drag moves the map under it, the wheel zooms at it.
//!
//! The map's input handler belongs to the title's own thread. The poll
//! thread only leaves what is wanted ([`State`]); it is done from inside the
//! handler's update, at the call that asks for the map's camera, with the
//! title's own functions for a pad's pointer, pan and zoom. From Florida
//! v0.10.2 (`apps/fds-run/src/map_mouse.rs`), there from Darner by TrustNo1
//! by way of larp; all GPL-3.0-or-later.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use victory_loader::callhook::{Regs, hook_entry};
use victory_loader::detour::call_site;
use victory_loader::hook_set::{Hashed, HookSet};

use super::memory::{follow, pointer, read};
use super::{Place, bytes, screens};

/// The map's manager; its input handler's vtable.
const MANAGER: usize = 0x74f_c260;
const HANDLER: usize = 0x61b_ae50;
/// What the call at [`ASKS_CAMERA`] calls: `(holder) -> camera`, with what the
/// handler holds at +0x30.
const CAMERA: usize = 0x232_4020;

/// Entries hooked: the handler `(handler, ..)` works, gets the input, gives
/// it back, is no more.
const UPDATE: Place = Place {
    name: "the map's update",
    rva: 0x232_2ea0,
    len: 8,
    hash: "e1eb1ca684404cc7",
};
const BIND: Place = Place {
    name: "the map takes the input",
    rva: 0x232_3df0,
    len: 7,
    hash: "183c2e9371bdb247",
};
const UNBIND: Place = Place {
    name: "the map gives the input back",
    rva: 0x232_2a20,
    len: 5,
    hash: "688a422707096942",
};
const END: Place = Place {
    name: "the map's handler ends",
    rva: 0x232_2dc0,
    len: 6,
    hash: "f66cd1c11b5a3cd7",
};
/// Calls that go to a function of ours, which calls the title's.
const ASKS_CAMERA: Place = Place {
    name: "the map's camera asked for",
    rva: 0x232_2ec3,
    len: 5,
    hash: "0e466651cc4b4e22",
};
const CENTRES: Place = Place {
    name: "the map's pointer centred",
    rva: 0x232_3392,
    len: 5,
    hash: "9aba04b7060be63c",
};
/// Functions called: `(camera, by) -> done`, `(camera, factor, at) -> done`,
/// `(view, at, height, out) -> hit`, `(camera, inside, now)`, `(camera)`,
/// then of the handler `(handler, at)`, `(handler)`, `(handler, on)`,
/// `(handler, on)`, and `(manager)`.
const PAN: Place = Place {
    name: "the map's pan",
    rva: 0x22d_aac0,
    len: 5,
    hash: "81c891ff0b6e37fe",
};
const ZOOM: Place = Place {
    name: "the map's zoom",
    rva: 0x22d_af20,
    len: 12,
    hash: "fc5019fd7f4c32cd",
};
const TO_WORLD: Place = Place {
    name: "the map's point under the pointer",
    rva: 0x22d_a8c0,
    len: 8,
    hash: "6a14335f7de1d4a4",
};
const INSIDE: Place = Place {
    name: "the map of a building",
    rva: 0x22d_a980,
    len: 8,
    hash: "c7098ceb59fc3534",
};
const PANNED: Place = Place {
    name: "after the map's pan",
    rva: 0x22c_9be0,
    len: 8,
    hash: "da38aea83cbc0077",
};
const SET_POINTER: Place = Place {
    name: "the map's pointer set",
    rva: 0x232_46d0,
    len: 8,
    hash: "5c3fbfadc16d6c94",
};
const MAKE_POINTER: Place = Place {
    name: "the map's pointer made",
    rva: 0x232_4060,
    len: 8,
    hash: "39a5b229a1db642b",
};
const SHOW_POINTER: Place = Place {
    name: "the map's pointer shown",
    rva: 0x232_40c0,
    len: 8,
    hash: "b1f435faa82484a2",
};
const MOVED: Place = Place {
    name: "the map marked as moved",
    rva: 0x232_4120,
    len: 8,
    hash: "78e55b3c2f279205",
};
const AWAKE: Place = Place {
    name: "the map's idle time",
    rva: 0x22d_dfc0,
    len: 8,
    hash: "66b56d45f2349b11",
};

/// What a click on the map does, by the title's own input events; only
/// `VICTORY_MOUSE=full` asks for it (with `direct` a click is the pad's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Click {
    /// The destination, or what is under the pointer.
    Waypoint,
    Marker,
}

/// The handler gets an event `(handler, &event) -> _`: [`Event`], by its
/// vtable, whose first two functions are these. From larp-macos (7ee22266,
/// `crates/larp-hle/src/mapmouse.rs`, GPL-3.0-or-later).
const ON_EVENT: usize = 0x232_36e0;
const ON_EVENT_CODE: Hashed = Hashed::new(17, "600858876a41b484");
const WAYPOINT: (usize, [usize; 2]) = (0x631_7e90, [0x2a5_3e50, 0x2a5_3e90]);
const MARKER: (usize, [usize; 2]) = (0x631_7f30, [0x2a5_3eb0, 0x2a5_3ef0]);

#[repr(C)]
struct Event {
    vtable: usize,
    payload: u64,
}

/// Clicks waiting for the map, at most: more are an impatient hand.
const CLICKS_MAX: usize = 4;

/// The map is open while its handler worked this lately (µs).
const LIVE: u64 = 500_000;
/// A notch of the wheel, and the zoom of one.
pub(crate) const NOTCH: i32 = 120;
const ZOOM_NOTCH: f32 = 1.24;

type Point = [f32; 2];

struct State {
    handler: u64,
    camera: u64,
    worked: u64,
    /// The pointer (0 to 1 over the picture), once it moved on this map.
    pointer: Option<Point>,
    /// A drag not made yet: from, to.
    drag: Option<(Point, Point)>,
    wheel: i32,
    /// Clicks not made yet, the first first.
    clicks: VecDeque<(Click, Point)>,
}

impl State {
    const NEW: State = State {
        handler: 0,
        camera: 0,
        worked: 0,
        pointer: None,
        drag: None,
        wheel: 0,
        clicks: VecDeque::new(),
    };

    /// The pad has the pointer again, from where it is.
    fn leave(&mut self) {
        self.pointer = None;
    }

    /// What the mouse asked for and the map has not done.
    fn drop_wishes(&mut self) {
        (self.pointer, self.drag, self.wheel) = (None, None, 0);
        self.clicks.clear();
    }

    fn click(&mut self, what: Click, at: Point) {
        if self.clicks.len() < CLICKS_MAX && at.iter().all(|v| v.is_finite()) {
            self.clicks.push_back((what, at.map(|v| v.clamp(0.0, 1.0))));
        }
    }
}

static STATE: Mutex<State> = Mutex::new(State::NEW);
/// The image, set before the first hook: the calls that come here go on to
/// the title's functions whether or not the rest was hooked.
static IMAGE: AtomicUsize = AtomicUsize::new(0);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The map is on show and takes the input.
pub(crate) fn open() -> bool {
    let Some(base) = screens::base() else {
        return false;
    };
    let (handler, camera) = {
        let state = state();
        if state.worked == 0 || screens::now().saturating_sub(state.worked) > LIVE {
            return false;
        }
        (state.handler, state.camera)
    };
    // SAFETY: read with care.
    unsafe { bound(base, handler) && on_show(camera) }
}

/// The map's input handler while the map is [`open`].
pub(crate) fn handler() -> Option<u64> {
    open().then(|| state().handler).filter(|&h| h != 0)
}

/// A click on the map at `at` (0 to 1 over the picture). Only where
/// [`expect_clicks`] was asked and held.
pub(crate) fn click(what: Click, at: Point) {
    state().click(what, at);
}

/// What [`click`] relies on, for the image at `base`.
pub(crate) fn expect_clicks(base: usize, set: &mut HookSet) {
    set.expect("the map's input event", ON_EVENT, ON_EVENT_CODE);
    for (what, (vtable, functions)) in [("waypoint event", WAYPOINT), ("marker event", MARKER)] {
        for (slot, function) in functions.into_iter().enumerate() {
            let function = ((base + function) as u64).to_le_bytes();
            set.expect(what, vtable + slot * 8, &function);
        }
    }
}

/// The vtables of a copy of the title, as the loader leaves them.
#[cfg(test)]
pub(crate) fn put_clicks(base: usize, put: impl Fn(usize, usize)) {
    for (vtable, functions) in [WAYPOINT, MARKER] {
        for (slot, function) in functions.into_iter().enumerate() {
            put(vtable + slot * 8, base + function);
        }
    }
}

/// The pointer moved to `at` (0 to 1 over the picture).
pub(crate) fn point(at: Point) {
    if at.iter().all(|v| v.is_finite()) {
        state().pointer = Some(at.map(|v| v.clamp(0.0, 1.0)));
    }
}

/// The map is dragged from `from` to `to`.
pub(crate) fn drag(from: Point, to: Point) {
    match &mut state().drag {
        Some((_, last)) => *last = to,
        none => *none = Some((from, to)),
    }
}

/// The wheel turned by so many 120ths of a notch, up to zoom in.
pub(crate) fn wheel(by: i32) {
    let mut state = state();
    state.wheel = (state.wheel + by).clamp(-20 * NOTCH, 20 * NOTCH);
}

/// The pad gave input last: the title's pointer is no longer put where the
/// mouse left it.
pub(crate) fn leave_to_pad() {
    state().leave();
}

/// The map closed.
pub(crate) fn forget() {
    state().drop_wishes();
}

/// `handler` is the map's, and has the input.
///
/// # Safety
/// `base` is the image of build 1.0.2.1.
unsafe fn bound(base: usize, handler: u64) -> bool {
    // SAFETY: the caller's promise.
    unsafe {
        pointer(handler)
            && read::<u64>(handler) == Some((base + HANDLER) as u64)
            && read::<u8>(handler + 0x3c).is_some_and(|b| b != 0)
            && follow(handler + 0x48).is_some()
    }
}

/// `camera` is a map's camera with a view, on show.
///
/// # Safety
/// As [`bound`].
unsafe fn on_show(camera: u64) -> bool {
    // SAFETY: the caller's promise.
    unsafe {
        pointer(camera)
            && camera & 15 == 0
            && read::<u32>(camera + 0x148).is_some_and(|flags| flags & 0x400 == 0)
            && read::<u8>(camera + 0x153) == Some(1)
            && read::<u8>(camera + 0x155) == Some(1)
            && follow(camera + 0x1c0).is_some()
    }
}

/// The map's handler works or has got the input.
unsafe extern "C" fn working(regs: *mut Regs) {
    let Some(base) = screens::base() else { return };
    // SAFETY: the saved registers.
    let handler = unsafe { (*regs).rcx };
    // SAFETY: read with care.
    let bound = unsafe { bound(base, handler) };
    let mut state = state();
    if bound {
        (state.handler, state.worked) = (handler, screens::now());
    } else if state.handler == handler {
        *state = State::NEW;
    }
}

/// The map's handler gives the input back or is no more.
unsafe extern "C" fn ending(regs: *mut Regs) {
    // SAFETY: the saved registers.
    let handler = unsafe { (*regs).rcx };
    let mut state = state();
    if state.handler == handler {
        *state = State::NEW;
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Vector([f32; 4]);

/// In place of the title's call that puts its pointer in the middle: where
/// the mouse is, once it moved. The answer is that call's.
unsafe extern "C" fn centre(handler: u64, at: *mut Point) -> u64 {
    let title = Title {
        base: IMAGE.load(Ordering::Acquire),
    };
    let mouse = state().pointer;
    // SAFETY: the title's own call with its arguments; `at` is its caller's
    // variable.
    unsafe {
        if let Some(mouse) = mouse {
            at.write_unaligned(mouse);
            title.show_pointer(handler);
        }
        title.set_pointer(handler, at)
    }
}

/// In place of the title's call that asks for the map's camera, once an
/// update: what the mouse asked for is done first. The handler is the one
/// whose update this is ([`working`] has just seen it).
unsafe extern "C" fn camera(holder: u64) -> u64 {
    let title = Title {
        base: IMAGE.load(Ordering::Acquire),
    };
    // SAFETY: the title's own call with its argument.
    let camera = unsafe {
        std::mem::transmute::<usize, unsafe extern "C" fn(u64) -> u64>(title.base + CAMERA)(holder)
    };
    if screens::base().is_none() {
        return camera;
    }
    // SAFETY: read with care; the map's own thread, in its update, so the
    // handler and the camera stay.
    unsafe {
        let handler = state().handler;
        let ready = bound(title.base, handler) && on_show(camera);
        // The title has not taken its last event yet.
        let busy = ready && read::<u8>(handler + 0xb0) != Some(0);
        let (wishes, click) = {
            let mut state = state();
            if !ready {
                state.drop_wishes();
                return camera;
            }
            (state.camera, state.worked) = (camera, screens::now());
            // The map is still opening: the drag and the wheel wait.
            if read::<u32>(camera + 0x450) != Some(0) {
                return camera;
            }
            let click = if busy { None } else { state.clicks.pop_front() };
            let wishes = (
                state.pointer,
                state.drag.take(),
                std::mem::take(&mut state.wheel),
            );
            (wishes, click)
        };
        title.carry_out(handler, camera, wishes);
        if let Some((what, at)) = click {
            title.click(handler, what, at);
        }
    }
    camera
}

/// The title's functions for the map.
struct Title {
    base: usize,
}

/// # Safety (of every function here)
/// On the map's thread with its handler and camera; the functions' bytes are
/// those [`check`] knows.
#[allow(clippy::missing_safety_doc)]
impl Title {
    /// What the function leaves in `rax`: [`centre`] hands it on.
    unsafe fn set_pointer(&self, handler: u64, at: *const Point) -> u64 {
        // SAFETY: the caller's promise.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(u64, *const Point) -> u64>(
                self.base + SET_POINTER.rva,
            )(handler, at)
        }
    }

    /// `(what, on)` of the handler.
    unsafe fn switch(&self, place: &Place, handler: u64) {
        // SAFETY: the caller's promise.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(u64, u8)>(self.base + place.rva)(
                handler, 1,
            )
        }
    }

    unsafe fn call(&self, place: &Place, object: u64) {
        // SAFETY: the caller's promise.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "C" fn(u64)>(self.base + place.rva)(object)
        }
    }

    /// Shows the title's pointer if the pad has not yet.
    unsafe fn show_pointer(&self, handler: u64) {
        // SAFETY: the caller's promise.
        unsafe {
            if read::<u8>(handler + 0x159) == Some(0) {
                self.switch(&SHOW_POINTER, handler);
            }
        }
    }

    unsafe fn carry_out(
        &self,
        handler: u64,
        camera: u64,
        (pointer, drag, wheel): (Option<Point>, Option<(Point, Point)>, i32),
    ) {
        if pointer.is_none() && drag.is_none() && wheel == 0 {
            return;
        }
        // SAFETY: the caller's promise; the camera's fields as the title
        // writes them for a pad.
        unsafe {
            if read::<u8>(handler + 0x159) == Some(0) {
                self.call(&MAKE_POINTER, handler);
                self.switch(&SHOW_POINTER, handler);
            }
            if let Some(at) = pointer {
                ((camera + 0x48b) as *mut u8).write(2);
                self.set_pointer(handler, &at);
                self.switch(&SHOW_POINTER, handler);
            }
            if drag.is_some() || wheel != 0 {
                // A pan of the title's own under way ends.
                if read::<u32>(camera + 0x350) != Some(0) {
                    ((camera + 0x350) as *mut u32).write_unaligned(0);
                    ((camera + 0x478) as *mut u32).write_unaligned(0);
                }
            }
            if let Some((from, to)) = drag {
                let by = self.dragged(camera, from, to).unwrap_or_else(|| {
                    let field = |at: u64| read::<f32>(camera + at).unwrap_or(f32::NAN);
                    turned(from, to, field(0x238), field(0x314))
                });
                if by.iter().all(|v| v.is_finite()) && by != [0.0; 2] {
                    let by = Vector([by[0], by[1], 0.0, 0.0]);
                    let pan: unsafe extern "C" fn(u64, *const Vector) -> u8 =
                        std::mem::transmute(self.base + PAN.rva);
                    pan(camera, &by);
                    self.moved(handler, camera);
                }
            }
            if wheel != 0 {
                self.zoom(handler, camera, pointer.unwrap_or([0.5; 2]), wheel);
            }
        }
    }

    /// Also: [`expect_clicks`] held.
    unsafe fn click(&self, handler: u64, what: Click, at: Point) {
        let (vtable, _) = match what {
            Click::Waypoint => WAYPOINT,
            Click::Marker => MARKER,
        };
        let event = Event {
            vtable: self.base + vtable,
            payload: 0,
        };
        // SAFETY: the caller's promise; the event is read during the call.
        unsafe {
            if read::<u8>(handler + 0x159) == Some(0) {
                self.call(&MAKE_POINTER, handler);
                self.switch(&SHOW_POINTER, handler);
            }
            self.set_pointer(handler, &at);
            let on_event: unsafe extern "C" fn(u64, *const Event) -> u64 =
                std::mem::transmute(self.base + ON_EVENT);
            on_event(handler, &event);
        }
    }

    unsafe fn zoom(&self, handler: u64, camera: u64, at: Point, wheel: i32) {
        // SAFETY: the caller's promise.
        unsafe {
            if read::<u8>(camera + 0x3cc) != Some(0) {
                // A building's map has no zoom: down leaves it, unless the
                // title holds it there.
                let held = follow((self.base + MANAGER) as u64)
                    .is_some_and(|m| read::<u8>(m + 0x486) != Some(0));
                if wheel < 0 && !held {
                    let inside: unsafe extern "C" fn(u64, u8, u8) =
                        std::mem::transmute(self.base + INSIDE.rva);
                    inside(camera, 0, 1);
                    self.switch(&SHOW_POINTER, handler);
                    self.awake(handler);
                }
                return;
            }
            let factor = ZOOM_NOTCH.powf((wheel as f32 / NOTCH as f32).clamp(-12.0, 12.0));
            let at = Vector([at[0], at[1], 0.0, 0.0]);
            let zoom: unsafe extern "C" fn(u64, f32, *const Vector) -> u8 =
                std::mem::transmute(self.base + ZOOM.rva);
            zoom(camera, factor, &at);
            self.moved(handler, camera);
        }
    }

    unsafe fn moved(&self, handler: u64, camera: u64) {
        // SAFETY: the caller's promise.
        unsafe {
            ((camera + 0x48b) as *mut u8).write(2);
            self.call(&PANNED, camera);
            self.awake(handler);
        }
    }

    unsafe fn awake(&self, handler: u64) {
        // SAFETY: the caller's promise.
        unsafe {
            if let Some(manager) = follow((self.base + MANAGER) as u64) {
                self.call(&AWAKE, manager);
            }
            self.switch(&MOVED, handler);
        }
    }

    /// How far the map goes so that what was at `from` is at `to`: the
    /// places of the world under both.
    unsafe fn dragged(&self, camera: u64, from: Point, to: Point) -> Option<Point> {
        // SAFETY: the caller's promise.
        unsafe {
            let view = follow(camera + 0x1c0)?;
            let height = read::<f32>(camera + 0x308).filter(|h| h.is_finite())?;
            let under: unsafe extern "C" fn(u64, *const Vector, f32, *mut Vector) -> u8 =
                std::mem::transmute(self.base + TO_WORLD.rva);
            let place = |at: Point| {
                let mut place = Vector([f32::NAN; 4]);
                let hit = under(view, &Vector([at[0], at[1], 0.0, 0.0]), height, &mut place) != 0;
                hit.then_some(place.0)
            };
            let (from, to) = off_the_edge(from, to);
            let (a, b) = (place(from)?, place(to)?);
            let by = [a[0] - b[0], a[1] - b[1]];
            // (Near the horizon a small step is a world away.)
            (by.iter().all(|v| v.is_finite()) && by[0].hypot(by[1]) <= 8_000.0).then_some(by)
        }
    }
}

/// A drag near the edge of the picture as the same drag about its middle: at
/// the top the map is seen so flat that a point there is no measure.
fn off_the_edge(from: Point, to: Point) -> (Point, Point) {
    let fits = |p: Point| (0.02..=0.98).contains(&p[0]) && (0.12..=0.98).contains(&p[1]);
    if fits(from) && fits(to) {
        return (from, to);
    }
    let x = (to[0] - from[0]).clamp(-0.8, 0.8) / 2.0;
    let y = (to[1] - from[1]).clamp(-0.7, 0.7) / 2.0;
    ([0.5 - x, 0.5 - y], [0.5 + x, 0.5 + y])
}

/// The same from the map's heading and zoom alone, where the pointer hits
/// nothing.
fn turned(from: Point, to: Point, heading: f32, zoom: f32) -> Point {
    let zoom = if zoom.is_finite() && zoom > 0.05 {
        zoom
    } else {
        1.0
    };
    let (sin, cos) = if heading.is_finite() {
        heading.to_radians().sin_cos()
    } else {
        (0.0, 1.0)
    };
    let (x, y) = (
        (from[0] - to[0]) * 1280.0 * 2.5 / zoom,
        (to[1] - from[1]) * 720.0 * 2.5 / zoom,
    );
    [x * cos + y * sin, y * cos - x * sin]
}

pub(super) struct Checked {
    entries: Vec<(&'static Place, Vec<u8>)>,
    calls: Vec<(&'static Place, [u8; 5])>,
}

/// # Safety
/// As [`super::at_start`].
pub(super) unsafe fn check(base: usize, size: usize) -> Result<Checked, String> {
    const CALLED: [&Place; 10] = [
        &PAN,
        &ZOOM,
        &TO_WORLD,
        &INSIDE,
        &PANNED,
        &SET_POINTER,
        &MAKE_POINTER,
        &SHOW_POINTER,
        &MOVED,
        &AWAKE,
    ];
    // SAFETY: the caller's promise.
    unsafe {
        for place in CALLED {
            bytes(place, base, size)?;
        }
        let entries = [&UPDATE, &BIND, &UNBIND, &END].map(|p| bytes(p, base, size).map(|b| (p, b)));
        let calls = [&ASKS_CAMERA, &CENTRES].map(|p| {
            bytes(p, base, size).map(|b| {
                (
                    p,
                    <[u8; 5]>::try_from(b.as_slice()).expect("a call's five bytes"),
                )
            })
        });
        Ok(Checked {
            entries: entries.into_iter().collect::<Result<_, _>>()?,
            calls: calls.into_iter().collect::<Result<_, _>>()?,
        })
    }
}

/// # Safety
/// As [`super::at_start`].
pub(super) unsafe fn hook(base: usize, checked: &Checked) -> Result<(), String> {
    IMAGE.store(base, Ordering::Release);
    for (place, entry) in &checked.entries {
        let before = if [UPDATE.rva, BIND.rva].contains(&place.rva) {
            working
        } else {
            ending
        };
        // SAFETY: whole instructions with no relative operand (the
        // disassembly).
        unsafe { hook_entry(base + place.rva, entry, before) }
            .map_err(|e| format!("{}: {e}", place.name))?;
    }
    for (place, call) in &checked.calls {
        let ours = if place.rva == ASKS_CAMERA.rva {
            camera as *const ()
        } else {
            centre as *const ()
        };
        // SAFETY: a direct call, whose function ours has the arguments and
        // the result of.
        unsafe { call_site(base + place.rva, call, ours as usize) }
            .map_err(|e| format!("{}: {e}", place.name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointers_call_gives_the_titles_answer() {
        const ANSWER: u64 = 0xA5A5_0004_0000_0007;
        unsafe extern "C" fn set(handler: u64, at: *const Point) -> u64 {
            // SAFETY: the test's own point.
            assert_eq!((handler, unsafe { at.read_unaligned() }), (9, [0.5; 2]));
            ANSWER
        }
        let mut title = crate::mouse::test_title::Title::new();
        title.code(SET_POINTER.rva, set as *const () as usize);
        assert_eq!(state().pointer, None, "no test moves the mouse on the map");
        let was = IMAGE.swap(title.base, Ordering::AcqRel);
        let mut at: Point = [0.5; 2];
        // SAFETY: the function above, a handler it only compares, and a local.
        let answer = unsafe { centre(9, &mut at) };
        IMAGE.store(was, Ordering::Release);
        assert_eq!((answer, at), (ANSWER, [0.5; 2]));
    }

    #[test]
    fn a_drag_at_the_edge_is_measured_in_the_middle() {
        assert_eq!(
            off_the_edge([0.4, 0.5], [0.6, 0.5]),
            ([0.4, 0.5], [0.6, 0.5])
        );
        let (a, b) = off_the_edge([0.0, 0.05], [0.1, 0.15]);
        assert!((b[0] - a[0] - 0.1).abs() < 1e-5 && (b[1] - a[1] - 0.1).abs() < 1e-5);
        assert!(a[1] > 0.12);
    }

    #[test]
    fn the_map_follows_the_drag_by_its_heading() {
        // To the right: the map's middle goes west; turned a quarter, along
        // the other axis; zoomed in twice, half as far.
        let west = turned([0.5, 0.5], [0.6, 0.5], 0.0, 1.0);
        assert!(west[0] < -1.0 && west[1].abs() < 1e-3);
        let quarter = turned([0.5, 0.5], [0.6, 0.5], 90.0, 2.0);
        assert!(quarter[0].abs() < 1e-3 && (quarter[1] + west[0] / 2.0).abs() < 1e-2);
        assert_eq!(turned([0.5, 0.5], [0.6, 0.5], f32::NAN, f32::NAN), west);
    }

    #[test]
    fn the_pad_gets_the_pointer_and_the_map_stays_known() {
        let mut state = State {
            handler: 1,
            camera: 2,
            worked: 3,
            pointer: Some([0.3; 2]),
            ..State::NEW
        };
        state.leave();
        assert_eq!(state.pointer, None);
        assert_eq!((state.handler, state.camera, state.worked), (1, 2, 3));
    }

    #[test]
    fn a_closed_map_keeps_no_wish() {
        let mut state = State {
            drag: Some(([0.1; 2], [0.2; 2])),
            pointer: Some([0.3; 2]),
            wheel: 5,
            ..State::NEW
        };
        state.click(Click::Marker, [0.5; 2]);
        state.drop_wishes();
        assert!(state.drag.is_none() && state.pointer.is_none() && state.wheel == 0);
        assert!(state.clicks.is_empty());
    }

    #[test]
    fn a_few_clicks_wait_on_the_picture() {
        let mut state = State::NEW;
        state.click(Click::Waypoint, [f32::NAN, 0.5]);
        state.click(Click::Waypoint, [1.5, -0.5]);
        assert_eq!(state.clicks, [(Click::Waypoint, [1.0, 0.0])]);
        for _ in 0..10 {
            state.click(Click::Marker, [0.5; 2]);
        }
        assert_eq!(state.clicks.len(), CLICKS_MAX);
        assert_eq!(state.clicks[0].0, Click::Waypoint, "the first is first");
    }
}
