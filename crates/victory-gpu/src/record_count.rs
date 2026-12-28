//! mac: `VICTORY_RECORD_COUNT=1` (off by default), log only, Metal's lists.
//!
//! Two counts that say what two changes to the recording could give:
//!
//! - The title's calls of its lists that take the list's lock, by the thread
//!   that recorded: of the state (`list::metal::with_state`: a root table,
//!   constants, viewports) and of work (`with`: a draw, a dispatch, a
//!   barrier, a copy, which also pin what they name). A call of a list is
//!   one lock taken and freed. And the lists whose calls came from more than
//!   one thread between a Reset and a Close: handed over or shared, which of
//!   the two it does not say.
//! - The views the title makes, by kind, and for constant buffers and
//!   buffers whether a wrap holds the view's memory at that moment: all of
//!   it, its start alone, or none. A view made before its memory is wrapped
//!   cannot be given its GPU address there and then. Also how many are
//!   written where the same view was already, and how many straight into a
//!   shader-visible heap. How often the views are then laid out in the heaps
//!   is in the "metal heap sync split" line ("slots made, by kind").
//!
//! Not counted: calls that take no lock of a list (hints, a shading rate, a
//! query's begin), views the title copies, and time.
//!
//! A list keeps its own counts, under the lock its recording has anyway, and
//! adds them to the shared ones at its Close. Off, a call of a list tests one
//! pointer, and a view made reads one value.

// Reached from the Windows build's lists and views (Metal's).
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const NAME: &str = "VICTORY_RECORD_COUNT";

/// Threads named in a line.
const TOP: usize = 8;

/// Whether the switch is on, read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(NAME);
        if on {
            tracing::info!("{NAME}=1: the title's calls of its lists by thread, and the views it makes, are counted and logged at each frame line; nothing else changes");
        }
        on
    })
}

/// A list's own counts since its Reset.
#[derive(Debug, Default)]
pub(crate) struct Calls {
    state: u32,
    work: u32,
    /// The thread of the first call (0: none yet), and whether another called.
    thread: u32,
    shared: bool,
}

/// A new recording's counts: `None` without the switch.
pub(crate) fn new_list() -> Option<Box<Calls>> {
    on().then(Box::default)
}

impl Calls {
    /// A call by `thread`, of work or of the state alone.
    pub(crate) fn call(&mut self, thread: u32, work: bool) {
        if work {
            self.work += 1;
        } else {
            self.state += 1;
        }
        if self.thread == 0 {
            self.thread = thread;
        }
        self.shared |= self.thread != thread;
    }

    /// The list's Close: its counts go to the shared ones.
    pub(crate) fn close(&mut self) {
        pour(&mut THREADS.lock().unwrap_or_else(|e| e.into_inner()), std::mem::take(self));
    }
}

/// Of one thread since the last line: lists, calls of the state, calls of
/// work, lists another thread called too.
type OfThread = [u64; 4];
static THREADS: Mutex<Option<HashMap<u32, OfThread>>> = Mutex::new(None);

fn pour(threads: &mut Option<HashMap<u32, OfThread>>, list: Calls) {
    let of = threads.get_or_insert_with(HashMap::new).entry(list.thread).or_default();
    let add = [1, u64::from(list.state), u64::from(list.work), u64::from(list.shared)];
    of.iter_mut().zip(add).for_each(|(sum, n)| *sum += n);
}

/// What a view made is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Made {
    Constants(Held),
    Buffer(Held),
    Texture,
    Sampler,
    /// No resource, or memory at address 0.
    Empty,
}

/// How much of a view's memory a wrap holds when the view is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    Whole,
    Start,
    Not,
}

/// What a wrap with `left` bytes from the view's start (`None`: no wrap
/// there) holds of its `len`.
pub(crate) fn held(left: Option<u64>, len: u64) -> Held {
    match left {
        Some(left) if left >= len => Held::Whole,
        Some(_) => Held::Start,
        None => Held::Not,
    }
}

const SAME: usize = 9;
const IN_HEAP: usize = 10;
static VIEWS: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

fn place(made: Made) -> usize {
    match made {
        Made::Constants(h) => h as usize,
        Made::Buffer(h) => 3 + h as usize,
        Made::Texture => 6,
        Made::Sampler => 7,
        Made::Empty => 8,
    }
}

/// The title made a view: over the same one (`same`), and in a
/// shader-visible heap (`in_heap`).
pub(crate) fn view(made: Made, same: bool, in_heap: bool) {
    let add = |at: usize| VIEWS[at].fetch_add(1, Ordering::Relaxed);
    add(place(made));
    if same {
        add(SAME);
    }
    if in_heap {
        add(IN_HEAP);
    }
}

/// At the frame line: logs the counts since the last one, over `frames`
/// presented frames; nothing while the switch is off.
pub(crate) fn log(frames: f64) {
    if !on() {
        return;
    }
    let threads = THREADS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let views = VIEWS.each_ref().map(|n| n.swap(0, Ordering::Relaxed));
    tracing::info!("{}", calls_line(&threads, frames));
    tracing::info!("{}", views_line(&views, frames));
}

fn calls_line(threads: &HashMap<u32, OfThread>, frames: f64) -> String {
    let per = |n: u64| n as f64 / frames.max(1.0);
    let mut by: Vec<_> = threads.iter().map(|(&thread, &of)| (of[1] + of[2], thread, of)).collect();
    by.sort_unstable_by_key(|&(calls, thread, _)| (std::cmp::Reverse(calls), thread));
    let sum = |k: usize| by.iter().map(|(_, _, of)| of[k]).sum::<u64>();
    let most: Vec<String> = by
        .iter()
        .take(TOP)
        .map(|&(calls, thread, of)| format!("{thread}: {:.0} ({:.0} of work, {:.1} lists)", per(calls), per(of[2]), per(of[0])))
        .collect();
    format!(
        "list calls ({NAME}=1; per frame): {:.0} that take a list's lock, {:.0} of the state and {:.0} of work, in {:.1} lists closed by {} threads; \
         {} lists in all called by more than one thread; by thread: {}",
        per(sum(1) + sum(2)),
        per(sum(1)),
        per(sum(2)),
        per(sum(0)),
        by.len(),
        sum(3),
        if most.is_empty() { "none".into() } else { most.join("; ") }
    )
}

fn views_line(views: &[u64; 11], frames: f64) -> String {
    let per = |n: u64| n as f64 / frames.max(1.0);
    let of = |at: usize| {
        let [whole, start, not] = [views[at], views[at + 1], views[at + 2]];
        format!("{:.0} (a wrap holds all of it {:.0}, its start alone {:.0}, none {:.0})", per(whole + start + not), per(whole), per(start), per(not))
    };
    format!(
        "views made ({NAME}=1; per frame): {:.0}; constant buffers {}, buffers {}, textures {:.0}, samplers {:.0}, empty {:.0}; \
         over the same view {:.0}; in a shader-visible heap {:.0}",
        per(views[..SAME].iter().sum()),
        of(0),
        of(3),
        per(views[6]),
        per(views[7]),
        per(views[8]),
        per(views[SAME]),
        per(views[IN_HEAP])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lists_calls_go_to_the_thread_that_called_first() {
        let mut threads = None;
        let mut list = Calls::default();
        [false, false, true].into_iter().for_each(|work| list.call(7, work));
        assert!(!list.shared);
        pour(&mut threads, std::mem::take(&mut list));
        // The next recording starts anew, and another thread joins it.
        assert_eq!((list.state, list.work, list.thread), (0, 0, 0));
        list.call(8, true);
        list.call(7, false);
        assert!(list.shared);
        pour(&mut threads, list);
        let threads = threads.expect("two lists");
        assert_eq!((threads[&7], threads[&8]), ([1, 2, 1, 0], [1, 1, 1, 1]));
        let line = calls_line(&threads, 2.0);
        assert!(line.contains("2 that take a list's lock") && line.contains("closed by 2 threads"), "{line}");
        assert!(line.contains("1 lists in all called by more than one thread"), "{line}");
        assert!(calls_line(&HashMap::new(), 0.0).ends_with("by thread: none"));
    }

    #[test]
    fn a_views_memory_is_held_whole_at_its_start_or_not() {
        assert_eq!([held(Some(256), 256), held(Some(255), 256), held(None, 256), held(Some(0), 0)], [Held::Whole, Held::Start, Held::Not, Held::Whole]);
    }

    #[test]
    fn each_kind_of_view_has_a_place_of_its_own() {
        use Held::{Not, Start, Whole};
        let kinds = [Whole, Start, Not].map(Made::Constants).into_iter().chain([Whole, Start, Not].map(Made::Buffer)).chain([Made::Texture, Made::Sampler, Made::Empty]);
        assert!(kinds.map(place).eq(0..SAME));
        let line = views_line(&[2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22], 2.0);
        assert!(line.contains(": 45; constant buffers 6 (a wrap holds all of it 1, its start alone 2, none 3)"), "{line}");
        assert!(line.contains("buffers 15 (a wrap holds all of it 4, its start alone 5, none 6), textures 7, samplers 8, empty 9"), "{line}");
        assert!(line.ends_with("over the same view 10; in a shader-visible heap 11"), "{line}");
    }
}
