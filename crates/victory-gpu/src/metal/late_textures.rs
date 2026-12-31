//! mac: `VICTORY_METAL_LATE_TEXTURES=1` (log only, off by default): how many
//! of the textures the slots show are behind the title's memory when a
//! frame's first submission goes to the GPU, how far, and which.
//!
//! Why: with `VICTORY_METAL_BG_REFRESH=1` the look through the viewed textures
//! begins at the present before (`super::texture::background`). What the title
//! writes between that look and the frame's first submission waits for the
//! next frame's look, and with `VICTORY_METAL_BG_NO_WAIT=1` the uploads of a
//! look still running wait for a later submission. Where the title draws a
//! small picture itself every frame and a program picks by it what is drawn
//! (BareMetalVI names a 128x72 one, its #1204), an old one may leave a thing
//! out for a frame.
//!
//! Counted once a frame, after everything its first submission uploads:
//! - `written`: the write watch says the title wrote the texture's memory
//!   since the look took it;
//! - `left`: a look the submission did not wait for goes through it.
//!
//! How late: from the first such frame to the first one whose first
//! submission had the bytes. One frame is the least; a later submission of
//! the same frame may have brought them sooner.
//!
//! What it cannot tell: whether the frame's draws read the texture at all,
//! and whether the texture's own bytes changed: the watch is by pages, and
//! small textures share them. So the counts are the most there can be.
//! Textures with no write watch are not counted (the line says how many they
//! are), nor is a write later in the frame than its first submission.
//! Nothing the game shows changes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use super::texture::MetalTexture;

/// The size named apart in the lines.
const WATCHED_SIZE: (u32, u32) = (128, 72);
/// Up to this many bytes of memory a texture is a small one.
const SMALL: usize = 64 << 10;
/// The most kinds kept in a window, and said of it.
const KEPT: usize = 512;
const SAID: usize = 10;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_METAL_LATE_TEXTURES"))
}

/// What a texture is, for the lines: width, height, depth or slices, and the
/// Metal pixel format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct What {
    pub(crate) size: (u32, u32, u32),
    pub(crate) format: u64,
}

/// A texture behind its memory at a frame's first submission.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Late {
    pub(crate) key: usize,
    pub(crate) what: What,
    /// The bytes of memory it is made from.
    pub(crate) bytes: usize,
    /// A look left running goes through it (else: written since the look).
    pub(crate) left: bool,
}

/// One that was late and whose bytes have not come yet.
struct Open {
    what: What,
    since: u64,
    /// The first look (by its frame) that brings the bytes.
    need: u64,
}

#[derive(Default)]
struct Window {
    frames: u64,
    frames_late: u64,
    most: usize,
    written: u64,
    left: u64,
    small: u64,
    named: u64,
    /// Bytes that came one, two, three or more frames later.
    came: [u64; 3],
    longest: u64,
    gone: u64,
    /// Times late, and the longest wait that ended.
    kinds: HashMap<What, (u64, u64)>,
}

#[derive(Default)]
struct State {
    open: HashMap<usize, Open>,
    window: Window,
}

impl State {
    /// Frame `now`'s first submission has gone, with `late` behind their
    /// memory. `looked`: the frame of a texture's last look, `None` once it is
    /// gone. `running`: the frame of the look left running, if one was.
    fn frame(&mut self, now: u64, late: &[Late], running: Option<u64>, looked: impl Fn(usize) -> Option<u64>) {
        let w = &mut self.window;
        w.frames += 1;
        w.frames_late += u64::from(!late.is_empty());
        w.most = w.most.max(late.len());
        let left: HashMap<usize, bool> = late.iter().map(|l| (l.key, l.left)).collect();
        self.open.retain(|key, o| {
            let Some(looked) = looked(*key) else {
                w.gone += 1;
                return false;
            };
            // The look that is running has brought nothing yet; the one before it has (one is taken before the next begins).
            let came = match (left.get(key), running) {
                (Some(true), Some(look)) => o.need < look,
                _ => looked >= o.need,
            };
            if came {
                let frames = now.saturating_sub(o.since).max(1);
                w.came[(frames - 1).min(2) as usize] += 1;
                w.longest = w.longest.max(frames);
                if let Some(kind) = w.kinds.get_mut(&o.what) {
                    kind.1 = kind.1.max(frames);
                }
                return false;
            }
            // Neither looked at nor behind any more: no slot shows it now, or the GPU writes it.
            let still = left.contains_key(key);
            w.gone += u64::from(!still);
            still
        });
        for l in late {
            *(if l.left { &mut w.left } else { &mut w.written }) += 1;
            w.small += u64::from(l.bytes <= SMALL);
            w.named += u64::from((l.what.size.0, l.what.size.1) == WATCHED_SIZE);
            if w.kinds.len() < KEPT || w.kinds.contains_key(&l.what) {
                w.kinds.entry(l.what).or_default().0 += 1;
            }
            let need = if l.left { running.unwrap_or(now) } else { now + 1 };
            self.open.entry(l.key).or_insert(Open { what: l.what, since: now, need });
        }
    }

    /// The window's lines, and a new window. `shown`: of the viewed textures
    /// those with a write watch and without, then the same of the size named.
    fn lines(&mut self, shown: [usize; 4]) -> Vec<String> {
        let w = std::mem::take(&mut self.window);
        if w.frames == 0 {
            return Vec::new();
        }
        let a = |n: u64| n as f64 / w.frames as f64;
        let all = w.written + w.left;
        let (x, y) = WATCHED_SIZE;
        let mut out = vec![format!(
            "late textures (behind the title's memory at a frame's first submission; the most there can be): {:.2} a frame \
             (written since the look {:.2}, look left running {:.2}), {:.0} % of {} frames with any, {} at most; up to 64 KiB {:.2}, \
             larger {:.2}; came 1 frame later {}, 2 {}, 3 or more {}, longest {}, no longer shown {}, waiting {}; {x}x{y}: {:.2} a frame, \
             {} shown and {} with no write watch; all shown {}, not counted for want of a write watch {}",
            a(all),
            a(w.written),
            a(w.left),
            a(w.frames_late) * 100.0,
            w.frames,
            w.most,
            a(w.small),
            a(all - w.small),
            w.came[0],
            w.came[1],
            w.came[2],
            w.longest,
            w.gone,
            self.open.len(),
            a(w.named),
            shown[2] + shown[3],
            shown[3],
            shown[0] + shown[1],
            shown[1],
        )];
        let mut kinds: Vec<_> = w.kinds.into_iter().collect();
        kinds.sort_unstable_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
        let (n, mut at) = (kinds.len(), 0);
        // The size named is said however seldom it was late.
        kinds.retain(|(what, _)| {
            at += 1;
            at <= SAID || (what.size.0, what.size.1) == WATCHED_SIZE
        });
        if n > 0 {
            let text = |(what, (times, longest)): &(What, (u64, u64))| {
                let (w, h, d) = what.size;
                format!("{w}x{h}x{d}:f{} {times} times, longest {longest}", what.format)
            };
            out.push(format!("late textures by size and Metal format, {n} kinds: {}", kinds.iter().map(text).collect::<Vec<_>>().join("; ")));
        }
        out
    }
}

/// The last background look: its frame, and what it goes through.
static LOOK: Mutex<(u64, Vec<Weak<MetalTexture>>)> = Mutex::new((0, Vec::new()));

/// The look of frame `frame` goes through `todo` (`super::texture::background`,
/// before any page is taken).
pub(crate) fn look(frame: u64, todo: &[Arc<MetalTexture>]) {
    if on() {
        *LOOK.lock().unwrap_or_else(|e| e.into_inner()) = (frame, todo.iter().map(Arc::downgrade).collect());
    }
}

/// The state, and the textures it follows (weak: none is kept by it).
static STATE: Mutex<Option<(State, HashMap<usize, Weak<MetalTexture>>)>> = Mutex::new(None);

/// Everything the first submission of frame `frame` uploads is queued;
/// `running`: but for a look it left running.
pub(crate) fn submitted(frame: u64, running: bool) {
    let mut found: Vec<Arc<MetalTexture>> = Vec::new();
    super::texture::written_since_look(&mut found);
    let (mut look, mut left) = (None, HashSet::new());
    if running {
        let g = LOOK.lock().unwrap_or_else(|e| e.into_inner());
        look = Some(g.0);
        for t in g.1.iter().filter_map(Weak::upgrade).filter(|t| t.late_counted()) {
            left.insert(Arc::as_ptr(&t) as usize);
            found.push(t);
        }
    }
    let mut seen = HashSet::new();
    found.retain(|t| seen.insert(Arc::as_ptr(t) as usize));
    let late: Vec<Late> = found
        .iter()
        .map(|t| {
            let key = Arc::as_ptr(t) as usize;
            let (what, bytes) = t.late_what();
            Late { key, what, bytes, left: left.contains(&key) }
        })
        .collect();
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let (state, textures) = g.get_or_insert_with(Default::default);
    state.frame(frame, &late, look, |key| textures.get(&key)?.upgrade().map(|t| t.look_frame()));
    for t in &found {
        textures.insert(Arc::as_ptr(t) as usize, Arc::downgrade(t));
    }
    textures.retain(|key, _| state.open.contains_key(key));
}

/// The window's lines, with the frame line's.
pub(crate) fn log() {
    if !on() {
        return;
    }
    let shown = super::texture::viewed_with_watch(WATCHED_SIZE);
    let lines = match STATE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        Some((state, _)) => state.lines(shown),
        None => Vec::new(),
    };
    for line in lines {
        tracing::info!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMED: What = What { size: (128, 72, 1), format: 55 };
    const LARGE: What = What { size: (1024, 1024, 1), format: 130 };

    fn written(key: usize, what: What) -> Late {
        Late { key, what, bytes: if what == NAMED { 36 << 10 } else { 1 << 20 }, left: false }
    }

    #[test]
    fn a_texture_written_every_frame_is_one_frame_late_each_time() {
        let mut s = State::default();
        for now in 10..14 {
            // Each frame's look took what the frame before wrote.
            s.frame(now, &[written(1, NAMED)], None, |_| Some(now));
        }
        assert_eq!((s.window.written, s.window.left, s.window.small, s.window.named), (4, 0, 4, 4));
        assert_eq!((s.window.came, s.window.longest, s.window.gone), ([3, 0, 0], 1, 0));
        assert_eq!(s.open.len(), 1);
    }

    #[test]
    fn a_look_that_passes_a_texture_over_makes_it_wait_longer() {
        let mut s = State::default();
        // Frame 11 had no look of its own (the one of frame 10 was still not taken).
        s.frame(10, &[written(1, LARGE)], None, |_| Some(10));
        s.frame(11, &[written(1, LARGE)], None, |_| Some(10));
        s.frame(12, &[], None, |_| Some(12));
        assert_eq!((s.window.came, s.window.longest), ([0, 1, 0], 2));
        assert!(s.open.is_empty());
        assert_eq!((s.window.frames, s.window.frames_late, s.window.small), (3, 2, 0));
    }

    #[test]
    fn a_look_left_running_brings_its_bytes_to_the_next_frame() {
        let mut s = State::default();
        let left = Late { left: true, ..written(1, LARGE) };
        s.frame(10, &[left], Some(10), |_| Some(10));
        // Written again and in the next look, left running too: the first bytes came between.
        s.frame(11, &[left], Some(11), |_| Some(11));
        assert_eq!((s.window.left, s.window.came), (2, [1, 0, 0]));
        s.frame(12, &[], None, |_| Some(11));
        assert_eq!((s.window.came, s.open.len()), ([2, 0, 0], 0));
        // Written since a look, then in one that is left: two frames.
        s.frame(20, &[written(2, LARGE)], None, |_| Some(20));
        s.frame(21, &[Late { left: true, ..written(2, LARGE) }], Some(21), |_| Some(21));
        s.frame(22, &[], None, |_| Some(21));
        assert_eq!((s.window.came, s.window.longest), ([2, 1, 0], 2));
    }

    #[test]
    fn one_that_is_gone_or_no_longer_shown_is_let_go() {
        let mut s = State::default();
        s.frame(10, &[written(1, LARGE), written(2, NAMED)], None, |_| Some(10));
        s.frame(11, &[], None, |key| (key == 2).then_some(10));
        assert_eq!((s.window.gone, s.window.came, s.open.len()), (2, [0; 3], 0));
    }

    #[test]
    fn the_lines_name_the_size_asked_about_however_seldom_it_was_late() {
        let mut s = State::default();
        assert!(s.lines([0; 4]).is_empty());
        for k in 0..12u32 {
            let what = What { size: (256 + k, 256, 1), format: 70 };
            s.frame(10, &[written(k as usize, what), written(k as usize, what)], None, |_| Some(10));
        }
        s.frame(10, &[written(99, NAMED)], None, |_| Some(10));
        let lines = s.lines([700, 30, 1, 0]);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("128x72: 0.08 a frame, 1 shown and 0 with no write watch; all shown 730"), "{}", lines[0]);
        assert!(lines[1].contains("13 kinds") && lines[1].ends_with("128x72x1:f55 1 times, longest 0"), "{}", lines[1]);
        assert_eq!(lines[1].matches(" times,").count(), 11);
        assert!(s.lines([0; 4]).is_empty(), "a new window");
    }
}
