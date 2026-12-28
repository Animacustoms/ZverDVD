//! The pointer on the title's menus: which row of a list or which tab is
//! under it, and how many steps of the pad away.
//!
//! The input's thread asks ([`ask`]); the title's interface thread answers
//! from the function that hands every screen on show its focus, once a frame,
//! where the widgets are the thread's own and cannot go away meanwhile. The
//! way over the widgets is Florida's (`camera_look.rs`, v0.10.2, after vodka;
//! GPL-3.0-or-later), which asks from the input's thread. Nothing of the
//! menu is written: the steps go to the title as presses of the pad.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use victory_loader::callhook::{Regs, hook_entry};

use super::memory::{follow, pointer, read};
use super::{Place, bytes, screens};

/// `(focus list, ..)`: a screen's list takes the focus's input.
const FOCUS: Place = Place {
    name: "the menus' focus",
    rva: 0x232_e970,
    len: 6,
    hash: "d2da0c519aa527d9",
};
/// `(widget, out)`: a widget's rectangle (x, y, width, height).
const BOUNDS: Place = Place {
    name: "a widget's bounds",
    rva: 0x108_abf0,
    len: 8,
    hash: "8015dd1ea787092a",
};
/// The vtable of the highlight each row of a list has as a child, and the
/// highlight's state (+0x12c) on the row that has the focus.
const HIGHLIGHT: usize = 0x61a_0f90;
const FOCUSED: u32 = 0x4f96_f920;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// The row under the pointer: steps up (or, below 0, down) to it.
    Row,
    /// The tab under the pointer: steps right (or, below 0, left) to it.
    Tab,
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// No row, or no tab.
    Nothing,
    Steps(i32),
    /// A row, but not which one has the focus now (it is just moving).
    Unsure,
    /// A row has the focus and the pointer is on none: a press would take
    /// the wrong one.
    Elsewhere,
    /// No answer in time from an interface that worked a moment ago: a
    /// hitch, which says nothing of what is under the pointer.
    Late,
}

/// How long an answer is waited for (µs).
const PATIENCE: u64 = 150_000;
/// A screen without a list never answers. It is taken for one only after
/// no list took the focus, and no menu opened, for this long: better a click
/// lost than another row taken.
const QUIET: u64 = 2_000_000;
/// When a list last took the focus or no menu was open.
static WORKED: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
struct Question {
    what: Ask,
    at: (f32, f32),
    asked: u64,
    /// The first screen that did not know. At its next turn all have been
    /// asked.
    first: Option<u64>,
    /// One of them said [`Found::Elsewhere`].
    elsewhere: bool,
}

struct Desk {
    question: Option<Question>,
    answer: Option<Found>,
}

static DESK: Mutex<Desk> = Mutex::new(Desk {
    question: None,
    answer: None,
});
/// There is a question: the only thing read when there is none.
static ASKED: AtomicBool = AtomicBool::new(false);

fn desk() -> MutexGuard<'static, Desk> {
    DESK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asks for what is under the pointer at `at` (0 to 1 over the screen), in
/// place of any question before.
pub(crate) fn ask(what: Ask, at: (f32, f32)) {
    let mut desk = desk();
    *desk = Desk {
        question: Some(Question {
            what,
            at,
            asked: screens::now(),
            first: None,
            elsewhere: false,
        }),
        answer: None,
    };
    ASKED.store(true, Ordering::Release);
}

/// The answer to the last question, once; `None` while it is still open.
pub(crate) fn answer() -> Option<Found> {
    let mut desk = desk();
    desk.expire(screens::now(), WORKED.load(Ordering::Relaxed));
    desk.answer.take()
}

/// No menu is open.
pub(crate) fn forget() {
    WORKED.store(screens::now(), Ordering::Relaxed);
    let mut desk = desk();
    *desk = Desk {
        question: None,
        answer: None,
    };
    ASKED.store(false, Ordering::Release);
}

impl Desk {
    fn settle(&mut self, answer: Found) {
        *self = Desk {
            question: None,
            answer: Some(answer),
        };
        ASKED.store(false, Ordering::Release);
    }

    /// Ends a question not answered in time; `worked` is [`WORKED`].
    fn expire(&mut self, now: u64, worked: u64) {
        let Some(question) = self.question else {
            return;
        };
        if now.saturating_sub(question.asked) <= PATIENCE {
            return;
        }
        self.settle(if now.saturating_sub(worked) < QUIET {
            Found::Late
        } else {
            question.none()
        });
    }

    /// Screen `root` was looked at and gave `found`.
    fn looked(&mut self, root: u64, found: Option<Found>) {
        let Some(question) = &mut self.question else {
            return;
        };
        match found {
            Some(Found::Elsewhere) => question.elsewhere = true,
            Some(found) => return self.settle(found),
            None => {}
        }
        if question.first == Some(root) {
            let none = question.none();
            self.settle(none);
        } else {
            question.first.get_or_insert(root);
        }
    }
}

impl Question {
    /// The answer once no screen has the row or the tab.
    fn none(&self) -> Found {
        if self.elsewhere {
            Found::Elsewhere
        } else {
            Found::Nothing
        }
    }
}

unsafe extern "C" fn focus(regs: *mut Regs) {
    WORKED.store(screens::now(), Ordering::Relaxed);
    if !ASKED.load(Ordering::Acquire) {
        return;
    }
    let Some(base) = screens::base() else { return };
    let mut desk = desk();
    let Some(question) = desk.question else {
        return;
    };
    // SAFETY: the saved registers; the list and its widgets are this
    // thread's, and are read with care; the bounds function's bytes are
    // known.
    unsafe {
        let walk = Walk {
            base,
            bounds: std::mem::transmute::<usize, Bounds>(base + BOUNDS.rva),
        };
        let Some(root) = walk.root((*regs).rcx) else {
            return;
        };
        let found = match question.what {
            Ask::Row => walk.row(root, question.at),
            Ask::Tab => walk.tab(root, question.at).map(Found::Steps),
        };
        desk.looked(root, found);
    }
}

pub(super) struct Checked {
    focus: Vec<u8>,
}

/// # Safety
/// As [`super::at_start`].
pub(super) unsafe fn check(base: usize, size: usize) -> Result<Checked, String> {
    // SAFETY: the caller's promise.
    unsafe {
        bytes(&BOUNDS, base, size)?;
        Ok(Checked {
            focus: bytes(&FOCUS, base, size)?,
        })
    }
}

/// # Safety
/// As [`super::at_start`].
pub(super) unsafe fn hook(base: usize, checked: &Checked) -> Result<(), String> {
    // SAFETY: whole instructions that push registers (the disassembly).
    unsafe { hook_entry(base + FOCUS.rva, &checked.focus, focus) }
        .map_err(|e| format!("{}: {e}", FOCUS.name))
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct Rect([f32; 4]);
type Bounds = unsafe extern "C" fn(u64, *mut Rect);

impl Rect {
    fn holds(&self, (px, py): (f32, f32)) -> bool {
        const EDGE: f32 = 0.001;
        let [x, y, w, h] = self.0;
        (x - EDGE..=x + w + EDGE).contains(&px) && (y - EDGE..=y + h + EDGE).contains(&py)
    }
}

/// The way over a screen's widgets.
struct Walk {
    base: usize,
    bounds: Bounds,
}

/// # Safety (of every function here)
/// On the title's interface thread, with a title of build 1.0.2.1 at `base`
/// (or a test's stand-in). A widget is an address [`Walk::sane`] took.
#[allow(clippy::missing_safety_doc)]
impl Walk {
    /// The widget a focus list belongs to, up to the screen's first.
    unsafe fn root(&self, list: u64) -> Option<u64> {
        // SAFETY: the caller's promise.
        unsafe {
            let holder = follow(Some(list).filter(|&l| pointer(l))? + 0x30)?;
            let mut widget = follow(holder + 0x10)?;
            for _ in 0..16 {
                match follow(widget + 0x70) {
                    Some(parent) if parent != widget => widget = parent,
                    _ => break,
                }
            }
            Some(widget).filter(|&w| self.sane(w))
        }
    }

    /// Its vtable is the image's.
    unsafe fn sane(&self, widget: u64) -> bool {
        let image = self.base as u64..(self.base + screens::LAST_RVA) as u64;
        // SAFETY: the caller's promise.
        pointer(widget)
            && unsafe { read::<u64>(widget) }.is_some_and(|table| image.contains(&table))
    }

    unsafe fn visible(&self, widget: u64) -> bool {
        // SAFETY: the caller's promise.
        unsafe {
            read::<u32>(widget + 0x148).is_some_and(|flags| flags & 0x400 == 0)
                && read::<u8>(widget + 0x153) == Some(1)
                && read::<u8>(widget + 0x155) == Some(1)
        }
    }

    unsafe fn children(&self, widget: u64) -> Vec<u64> {
        // SAFETY: the caller's promise.
        unsafe {
            let count = read::<i32>(widget + 0x16c)
                .filter(|n| (1..=64).contains(n))
                .unwrap_or(0);
            let Some(children) = follow(widget + 0x170) else {
                return Vec::new();
            };
            (0..count as u64)
                .filter_map(|i| follow(children + i * 8))
                .filter(|&c| self.sane(c))
                .collect()
        }
    }

    unsafe fn rect(&self, widget: u64) -> Option<Rect> {
        let mut rect = Rect::default();
        // SAFETY: a widget of this thread's; the function writes four floats.
        unsafe { (self.bounds)(widget, &mut rect) };
        let [.., w, h] = rect.0;
        (rect.0.iter().all(|v| v.is_finite()) && w > 1e-4 && h > 1e-4).then_some(rect)
    }

    /// `at` (0 to 1 over the screen) in the widgets' own measure.
    unsafe fn point(&self, root: u64, at: (f32, f32)) -> Option<(f32, f32)> {
        // SAFETY: the caller's promise.
        unsafe {
            if !self.visible(root) {
                return None;
            }
            let Rect([x, y, w, h]) = self.rect(root)?;
            Some((x + at.0 * w, y + at.1 * h))
        }
    }

    unsafe fn highlight(&self, row: u64) -> Option<u64> {
        let table = (self.base + HIGHLIGHT) as u64;
        // SAFETY: the caller's promise.
        unsafe {
            self.children(row)
                .into_iter()
                .find(|&c| read::<u64>(c) == Some(table))
        }
    }

    /// The widgets that have two rows or more.
    unsafe fn lists(&self, widget: u64, depth: u32, found: &mut Vec<u64>) {
        // SAFETY: the caller's promise.
        unsafe {
            if depth > 14 || found.len() >= 16 || !self.visible(widget) {
                return;
            }
            let children = self.children(widget);
            let rows = children
                .iter()
                .filter(|&&c| self.visible(c) && self.highlight(c).is_some());
            if rows.count() >= 2 {
                found.push(widget);
                return;
            }
            for child in children {
                self.lists(child, depth + 1, found);
            }
        }
    }

    /// Steps up to the row at `at` from the one with the focus.
    unsafe fn row(&self, root: u64, at: (f32, f32)) -> Option<Found> {
        // SAFETY: the caller's promise.
        unsafe {
            let at = self.point(root, at)?;
            let mut lists = Vec::new();
            self.lists(root, 0, &mut lists);
            for list in lists {
                let mut rows: Vec<(Rect, bool)> = Vec::new();
                for row in self.children(list) {
                    if !self.visible(row) || self.children(row).len() < 2 {
                        continue;
                    }
                    if let (Some(highlight), Some(rect)) = (self.highlight(row), self.rect(row)) {
                        rows.push((rect, read::<u32>(highlight + 0x12c) == Some(FOCUSED)));
                    }
                }
                rows.sort_by(|a, b| a.0.0[1].total_cmp(&b.0.0[1]));
                // One column, no row over another: else up and down are not
                // what they seem.
                let column = rows
                    .iter()
                    .all(|r| (r.0.0[0] - rows[0].0.0[0]).abs() <= 1.0)
                    && rows
                        .windows(2)
                        .all(|w| w[1].0.0[1] >= w[0].0.0[1] + w[0].0.0[3] - 1.0);
                if rows.len() < 2 || !column {
                    continue;
                }
                let Some(target) = rows.iter().position(|r| r.0.holds(at)) else {
                    continue;
                };
                let mut focused = (0..rows.len()).filter(|&i| rows[i].1);
                return match (focused.next(), focused.next()) {
                    (Some(now), None) => Some(Found::Steps(now as i32 - target as i32)),
                    _ => Some(Found::Unsure),
                };
            }
            // No column has it. In any other order of rows (a grid) only
            // the one with the focus can be pressed.
            let mut left = 512;
            self.focused(root, 0, at, &mut left).map(|on| {
                if on {
                    Found::Steps(0)
                } else {
                    Found::Elsewhere
                }
            })
        }
    }

    /// Whether `at` is on a row that has the focus; `None` where none has.
    /// `left`: how many widgets may still be looked at.
    unsafe fn focused(
        &self,
        widget: u64,
        depth: u32,
        at: (f32, f32),
        left: &mut u32,
    ) -> Option<bool> {
        // SAFETY: the caller's promise.
        unsafe {
            if depth > 14 || *left == 0 || !self.visible(widget) {
                return None;
            }
            *left -= 1;
            let has = self
                .highlight(widget)
                .is_some_and(|h| read::<u32>(h + 0x12c) == Some(FOCUSED));
            if has {
                return Some(self.rect(widget).is_some_and(|r| r.holds(at)));
            }
            let mut found = None;
            for child in self.children(widget) {
                match self.focused(child, depth + 1, at, left) {
                    Some(true) => return Some(true),
                    Some(false) => found = Some(false),
                    None => {}
                }
            }
            found
        }
    }

    /// Steps right to the tab at `at` from the one on show.
    unsafe fn tab(&self, root: u64, at: (f32, f32)) -> Option<i32> {
        // SAFETY: the caller's promise.
        unsafe { self.tab_in(root, 0, self.point(root, at)?) }
    }

    unsafe fn tab_in(&self, widget: u64, depth: u32, at: (f32, f32)) -> Option<i32> {
        // SAFETY: the caller's promise.
        unsafe {
            if depth > 18 || !self.visible(widget) || !self.rect(widget)?.holds(at) {
                return None;
            }
            let children = self.children(widget);
            self.tab_of(widget, &children, at).or_else(|| {
                children
                    .into_iter()
                    .find_map(|c| self.tab_in(c, depth + 1, at))
            })
        }
    }

    /// A bar of tabs: three or more widgets of one kind in one line.
    unsafe fn tab_of(&self, bar: u64, tabs: &[u64], at: (f32, f32)) -> Option<i32> {
        if tabs.len() < 3 {
            return None;
        }
        // SAFETY: the caller's promise.
        unsafe {
            let kind = read::<u64>(tabs[0]);
            let rects = tabs
                .iter()
                .map(|&t| self.rect(t))
                .collect::<Option<Vec<Rect>>>()?;
            let level = rects.iter().all(|r| (r.0[1] - rects[0].0[1]).abs() < 1.0);
            if !level || tabs.iter().any(|&t| read::<u64>(t) != kind) {
                return None;
            }
            let target = rects.iter().position(|r| r.holds(at))?;
            let owner = follow(bar + 0x70).filter(|&o| self.sane(o))?;
            let chosen = read::<u32>(owner + 0x1d0).filter(|&id| id != 0);
            let by_id = tabs
                .iter()
                .position(|&t| chosen.is_some() && read::<u32>(t + 0x134) == chosen);
            let shown = by_id.or_else(|| {
                // Else the one that is drawn with more or fewer parts.
                let parts: Vec<usize> = tabs.iter().map(|&t| self.parts(t, 0)).collect();
                odd_one(&parts)
            })?;
            Some(target as i32 - shown as i32)
        }
    }

    unsafe fn parts(&self, widget: u64, depth: u32) -> usize {
        // SAFETY: the caller's promise.
        unsafe {
            if depth > 4 || !self.visible(widget) {
                return 0;
            }
            1 + self
                .children(widget)
                .into_iter()
                .map(|c| self.parts(c, depth + 1))
                .sum::<usize>()
        }
    }
}

/// The place of the one number that differs from all the others, which are
/// the same.
fn odd_one(numbers: &[usize]) -> Option<usize> {
    (0..numbers.len()).find(|&i| {
        let mut others = numbers
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != i)
            .map(|(_, n)| n);
        let first = others.next();
        first.is_some_and(|f| f != &numbers[i])
            && numbers.len() > 2
            && others.all(|n| Some(n) == first)
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_title::Title;
    use super::*;

    /// Where the test's widgets keep their rectangle.
    const RECT: u64 = 0x200;
    unsafe extern "C" fn bounds(widget: u64, out: *mut Rect) {
        // SAFETY: a widget of `widget` below, and the caller's rectangle.
        unsafe { out.write(Rect(((widget + RECT) as *const [f32; 4]).read_unaligned())) };
    }

    fn widget(title: &mut Title, kind: usize, rect: [f32; 4], children: &[u64]) -> u64 {
        let widget = title.heap(0x220);
        title.write(widget, (title.base + kind) as u64);
        title.write(widget + 0x153, 1u8);
        title.write(widget + 0x155, 1u8);
        title.write(widget + 0x16c, children.len() as i32);
        let list = title.heap(8 * children.len().max(1));
        for (i, &child) in children.iter().enumerate() {
            title.write(list + i as u64 * 8, child);
            title.write(child + 0x70, widget);
        }
        title.write(widget + 0x170, list);
        title.write(widget + RECT, rect);
        widget
    }

    const PLAIN: usize = 0x1000;

    /// A screen of 200 by 100 with a bar of four tabs above a list of three
    /// rows, the second of which has the focus; the highlights.
    fn screen(title: &mut Title) -> (u64, Vec<u64>, u64) {
        let mut highlights = Vec::new();
        let rows: Vec<u64> = (0..3)
            .map(|i| {
                let rect = [20.0, 30.0 + 20.0 * i as f32, 100.0, 20.0];
                let highlight = widget(title, HIGHLIGHT, rect, &[]);
                title.write(highlight + 0x12c, if i == 1 { FOCUSED } else { 7 });
                highlights.push(highlight);
                let text = widget(title, PLAIN, rect, &[]);
                widget(title, PLAIN, rect, &[text, highlight])
            })
            .collect();
        let list = widget(title, PLAIN, [20.0, 30.0, 100.0, 60.0], &rows);
        let tabs: Vec<u64> = (0..4)
            .map(|i| {
                let tab = widget(title, PLAIN + 8, [50.0 * i as f32, 0.0, 50.0, 10.0], &[]);
                title.write(tab + 0x134, 100 + i as u32);
                tab
            })
            .collect();
        let bar = widget(title, PLAIN, [0.0, 0.0, 200.0, 10.0], &tabs);
        let owner = widget(title, PLAIN, [0.0, 0.0, 200.0, 10.0], &[bar]);
        title.write(owner + 0x1d0, 101u32);
        (
            widget(title, PLAIN, [0.0, 0.0, 200.0, 100.0], &[owner, list]),
            highlights,
            owner,
        )
    }

    #[test]
    fn the_row_under_the_pointer_is_so_many_steps_away() {
        let mut title = Title::new();
        let (root, highlights, _) = screen(&mut title);
        let walk = Walk {
            base: title.base,
            bounds,
        };
        // SAFETY: the test's own widgets, here and below.
        let row = |x, y| unsafe { walk.row(root, (x, y)) };
        assert_eq!(row(0.3, 0.35), Some(Found::Steps(1)), "one up");
        assert_eq!(row(0.3, 0.55), Some(Found::Steps(0)), "there already");
        assert_eq!(row(0.3, 0.85), Some(Found::Steps(-1)), "one down");
        // Beside the list a press would take the row with the focus.
        assert_eq!(row(0.9, 0.55), Some(Found::Elsewhere));
        title.write(highlights[1] + 0x12c, 7u32);
        assert_eq!(row(0.9, 0.55), None, "no row has the focus");
        title.write(highlights[1] + 0x12c, FOCUSED);
        // Two rows with the focus (one fades out): no guess.
        title.write(highlights[0] + 0x12c, FOCUSED);
        assert_eq!(row(0.3, 0.85), Some(Found::Unsure));
    }

    /// Rows side by side cannot be stepped through: only the one with the
    /// focus can be clicked.
    #[test]
    fn in_a_grid_only_the_focused_row_is_under_the_pointer() {
        let mut title = Title::new();
        let rows: Vec<u64> = (0..3)
            .map(|i| {
                let rect = [60.0 * i as f32, 0.0, 50.0, 50.0];
                let highlight = widget(&mut title, HIGHLIGHT, rect, &[]);
                title.write(highlight + 0x12c, if i == 1 { FOCUSED } else { 7 });
                let text = widget(&mut title, PLAIN, rect, &[]);
                widget(&mut title, PLAIN, rect, &[text, highlight])
            })
            .collect();
        let grid = widget(&mut title, PLAIN, [0.0, 0.0, 200.0, 100.0], &rows);
        let root = widget(&mut title, PLAIN, [0.0, 0.0, 200.0, 100.0], &[grid]);
        let walk = Walk {
            base: title.base,
            bounds,
        };
        // SAFETY: as above.
        let row = |x, y| unsafe { walk.row(root, (x, y)) };
        assert_eq!(row(0.4, 0.2), Some(Found::Steps(0)));
        assert_eq!(row(0.1, 0.2), Some(Found::Elsewhere));
    }

    #[test]
    fn the_tab_under_the_pointer_is_so_many_steps_away() {
        let mut title = Title::new();
        let (root, _, owner) = screen(&mut title);
        let walk = Walk {
            base: title.base,
            bounds,
        };
        // SAFETY: as above.
        let tab = |x, y| unsafe { walk.tab(root, (x, y)) };
        assert_eq!(tab(0.9, 0.05), Some(2));
        assert_eq!(tab(0.1, 0.05), Some(-1));
        assert_eq!(tab(0.3, 0.55), None, "a row is no tab");
        // The owner names none, and all look the same: no guess.
        title.write(owner + 0x1d0, 0u32);
        assert_eq!(tab(0.9, 0.05), None);
    }

    #[test]
    fn the_root_is_found_from_the_focus_list() {
        let mut title = Title::new();
        let (root, highlights, _) = screen(&mut title);
        let walk = Walk {
            base: title.base,
            bounds,
        };
        let (list, holder) = (title.heap(0x40), title.heap(0x20));
        title.write(list + 0x30, holder);
        title.write(holder + 0x10, highlights[2]);
        // SAFETY: as above; the last leads nowhere.
        unsafe {
            assert_eq!(walk.root(list), Some(root));
            assert_eq!(walk.root(0x7_0000), None);
        }
    }

    #[test]
    fn a_question_ends_when_every_screen_was_looked_at() {
        let question = Question {
            what: Ask::Tab,
            at: (0.5, 0.5),
            asked: 1,
            first: None,
            elsewhere: false,
        };
        let open = || Desk {
            question: Some(question),
            answer: None,
        };
        let mut desk = open();
        desk.looked(1, None);
        desk.looked(2, None);
        assert!(desk.question.is_some() && desk.answer.is_none());
        desk.looked(1, None);
        assert!(desk.question.is_none());
        assert_eq!(desk.answer, Some(Found::Nothing));
        let mut desk = open();
        desk.looked(1, None);
        desk.looked(2, Some(Found::Steps(-3)));
        assert_eq!(desk.answer, Some(Found::Steps(-3)));
        // One screen's focus is elsewhere, another may still have the row.
        let mut other = open();
        other.looked(1, Some(Found::Elsewhere));
        assert!(other.answer.is_none());
        other.looked(2, None);
        other.looked(1, Some(Found::Elsewhere));
        assert_eq!(other.answer, Some(Found::Elsewhere));
        // Nothing asked: nothing changes.
        desk.looked(2, Some(Found::Steps(5)));
        assert_eq!(desk.answer, Some(Found::Steps(-3)));
    }

    #[test]
    fn the_odd_tab_is_the_one_on_show() {
        assert_eq!(odd_one(&[2, 2, 5, 2]), Some(2));
        assert_eq!(odd_one(&[2, 2, 2]), None);
        assert_eq!(odd_one(&[1, 2, 3]), None);
        assert_eq!(odd_one(&[1, 2]), None);
    }

    /// A hitch is no answer: only an interface that long had no list is
    /// taken for a screen without one.
    #[test]
    fn an_answer_that_is_late_is_not_nothing() {
        let after = |now: u64, worked: u64| {
            let mut desk = Desk {
                question: Some(Question {
                    what: Ask::Row,
                    at: (0.5, 0.5),
                    asked: 10_000_000,
                    first: None,
                    elsewhere: false,
                }),
                answer: None,
            };
            desk.expire(now, worked);
            desk.answer
        };
        assert_eq!(after(10_100_000, 9_990_000), None, "still in time");
        assert_eq!(after(10_160_000, 9_990_000), Some(Found::Late));
        assert_eq!(after(11_500_000, 9_990_000), Some(Found::Late));
        assert_eq!(after(10_160_000, 5_000_000), Some(Found::Nothing));
    }
}
