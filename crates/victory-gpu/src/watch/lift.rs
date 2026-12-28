//! mac: `VICTORY_GUARD_LIFT` (off by default): who holds the guards' lock while others wait for it long.
//!
//! In runs of 27 December one thread waited 208 and 119 ms for the lock, once a run, the frame with it, where a hold is
//! microseconds long. Nothing said who held it. The title sets some of its threads idle (-15), which Wine's server makes
//! macOS's priority 0: one taken off its core with the lock in hand gets none while busier threads want them all, and the
//! lock does not hand its waiters' priority on. Whether that is it, `=count` is to say.
//!
//! `=count`: whoever holds a part of the lock for writing leaves word of it (its Mach port, what it took the lock for, a
//! number that is odd while it holds), and who has to wait says that it does. A thread of ours looks every [`TICK`] at the
//! parts somebody waits for, and asks macOS about the holder at every look at one hold: at what priority it is, whether it
//! is ready to run or waits for something, and how long it ran. A hold it saw for [`SAID_FROM`] or longer has a line of its
//! own; so has a part whose last holder had left word of its end that long ago though somebody waited for it (who waits may
//! be awake late then; or a holder stands between the lock and its word, some instructions on either side). Every 5 s there
//! is a line with the sums. The lock and the threads are left as they are; the looking thread itself is one more, at the
//! highest priority, awake 500 times a second: no run with it is to be taken for the frame rate.
//!
//! `=1`: all that, and a holder found ready to run whose time stood still since the look before gets macOS's 47, not
//! timeshared ([`Lifts`]): above the title's recording threads (41), so it has a core at once and lets go. The looking
//! thread alone lifts, and alone gives back what the thread had, at the first look at which that hold is over: so a holder
//! runs lifted for some 2 ms past its hold, and longer only where the looking thread comes late. One that has not let go in
//! [`LIFT_MOST`] is given back too, and not lifted again for that hold: it is not a core it wants. Only what is still as it
//! was lifted is given back: what the title or Wine's server set meanwhile stays (Wine 11.23's server makes no 47 of its
//! own: 45 and 49 are its nearest). A thread that ended is refused by macOS, and its port's name is no other's. Which
//! holders have no core is told from one look to the next: where macOS counts a running thread's time late (below), one that
//! runs is lifted too. That does no harm, but then the number of lifts proves nothing; `=count` is to say that first.
//!
//! Two of the sums say how far the others are to be trusted. The waits of [`SAID_FROM`] or longer, as who waited timed them:
//! where there is one and no line of a hold or of a part without a holder's word, the lock went from hand to hand and one
//! that waited came too late each time. And the longest time from one look to the next: where that is long, the looking
//! thread had no core itself, and that it saw no long hold means nothing.
//!
//! What a take costs with it: a few thread-locals looked at, four plain stores into the part's own cache lines at the take
//! and one at the end; nothing is locked and no clock is read. Without the switch: a load at either. A wait costs two atomic
//! steps and two looks at the clock more, a long one two atomic steps besides.
//!
//! macOS may count a thread's time only as it leaves its core or its turn there ends: a look at which the time stood still
//! does not prove that the thread was on none. The time over the whole hold does, where the hold is much longer than a turn
//! (some 10 ms).
//!
//! Not seen: holds that share the lock (`VICTORY_NMT_COPIES=locks`, and the count of `VICTORY_NMT_PAGES`' line; a part held
//! so and waited for counts as held by nobody), a hold that ends between two looks, and whatever was before the first frame
//! summary, with which the looking begins.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::*, fence};
use std::time::{Duration, Instant};

use super::parts::MOST;
use crate::delivery_log::{WHO_NAMES, Who};

const SWITCH: &str = "VICTORY_GUARD_LIFT";

/// Between two looks.
const TICK: Duration = Duration::from_millis(2);
/// A hold seen this long is said by itself.
const SAID_FROM: Duration = Duration::from_millis(20);
/// Between two lines with the sums.
const LINE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    Count,
    Lift,
}

fn mode_of(value: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("count") => Mode::Count,
        Some("1") => Mode::Lift,
        _ => Mode::Off,
    }
}

/// The thread that looks is there, and the bridge answers it: until then nobody leaves word.
static LOOKED_AT: AtomicBool = AtomicBool::new(false);

/// What the holder of one part leaves of itself. Written by who holds the part alone, but for `waiting`.
#[repr(align(128))]
struct Place {
    /// Odd while the part is held; two further with every hold.
    hold: AtomicU64,
    port: AtomicU64,
    thread: AtomicU32,
    who: AtomicU8,
    /// Threads waiting for the part.
    waiting: AtomicU32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hold {
    number: u64,
    port: u64,
    thread: u32,
    who: u8,
}

impl Place {
    const NEW: Place = Place { hold: AtomicU64::new(0), port: AtomicU64::new(0), thread: AtomicU32::new(0), who: AtomicU8::new(0), waiting: AtomicU32::new(0) };

    /// The part is held by the calling thread now.
    fn begin(&self, port: u64, thread: u32, who: Who) {
        // (Release, for who reads one of the three and then the number: the end of the hold before is seen with it.)
        self.port.store(port, Release);
        self.thread.store(thread, Release);
        self.who.store(who as u8, Release);
        // (Nobody else writes it: whoever does holds the part.)
        self.hold.store(self.hold.load(Relaxed).wrapping_add(1) | 1, Release);
    }

    /// It is about to let go. Nothing where its beginning was not noted.
    fn end(&self) {
        let hold = self.hold.load(Relaxed);
        if hold & 1 != 0 {
            self.hold.store(hold.wrapping_add(1), Release);
        }
    }

    fn waited_for(&self) -> bool {
        self.waiting.load(Relaxed) != 0
    }

    /// The hold there is now, with what its holder left.
    fn held(&self) -> Option<Hold> {
        let number = self.hold.load(Acquire);
        let hold = Hold { number, port: self.port.load(Relaxed), thread: self.thread.load(Relaxed), who: self.who.load(Relaxed) };
        // The three are of that hold only if it still is.
        fence(Acquire);
        (number & 1 != 0 && hold.port != 0 && self.hold.load(Relaxed) == number).then_some(hold)
    }

    /// The number of the last hold, where that is over and none has begun; none before the first.
    fn free(&self) -> Option<u64> {
        let number = self.hold.load(Relaxed);
        (number & 1 == 0 && number != 0).then_some(number)
    }
}

static PLACES: [Place; MOST] = [const { Place::NEW }; MOST];

thread_local! {
    /// This thread's Mach port, with a right to it that is never given back: so the name is no other thread's after this
    /// one's end either, and what is asked of it then is refused. 0: not asked yet; [`NONE`]: there is none.
    static PORT: Cell<u64> = const { Cell::new(0) };
}
const NONE: u64 = u64::MAX;

/// The calling thread's port, 0 where there is none.
fn port() -> u64 {
    let known = PORT.with(Cell::get);
    if known != 0 {
        return if known == NONE { 0 } else { known };
    }
    let port = crate::metal::thread_port_for_good();
    PORT.with(|p| p.set(port.unwrap_or(NONE)));
    port.unwrap_or(0)
}

/// The calling thread is about to take parts for writing: its port is asked for now, once a thread, not with the lock in
/// hand (a call into the bridge).
#[inline]
pub(super) fn about_to_hold() {
    if LOOKED_AT.load(Relaxed) {
        port();
    }
}

/// The calling thread holds `part` for writing now.
#[inline]
pub(super) fn held(part: usize) {
    if LOOKED_AT.load(Relaxed) {
        // SAFETY: a plain call.
        let thread = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
        PLACES[part].begin(port(), thread, crate::delivery_log::who(super::IN_FAULT.with(Cell::get)));
    }
}

/// The calling thread, which holds `part`, is about to let it go.
#[inline]
pub(super) fn gone(part: usize) {
    if LOOKED_AT.load(Relaxed) {
        PLACES[part].end();
    }
}

/// The waits of [`SAID_FROM`] or longer that ended since the last line, as who waited timed them.
struct Waits {
    long: AtomicU32,
    /// In nanoseconds.
    longest: AtomicU64,
}

impl Waits {
    const NEW: Waits = Waits { long: AtomicU32::new(0), longest: AtomicU64::new(0) };

    fn add(&self, waited: Duration) {
        if waited >= SAID_FROM {
            self.long.fetch_add(1, Relaxed);
            self.longest.fetch_max(waited.as_nanos() as u64, Relaxed);
        }
    }

    /// How many, and the longest; begun anew.
    fn take(&self) -> (u32, Duration) {
        (self.long.swap(0, Relaxed), Duration::from_nanos(self.longest.swap(0, Relaxed)))
    }
}

static WAITS: Waits = Waits::NEW;

/// The calling thread waits for a part, from when, while this lives.
pub(super) struct Waiting(Option<(usize, Instant)>);

pub(super) fn waiting(part: usize) -> Waiting {
    Waiting(LOOKED_AT.load(Relaxed).then(|| {
        PLACES[part].waiting.fetch_add(1, Relaxed);
        (part, Instant::now())
    }))
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some((part, since)) = self.0 {
            PLACES[part].waiting.fetch_sub(1, Relaxed);
            WAITS.add(since.elapsed());
        }
    }
}

/// What macOS says of a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    /// Its priority, and the one it is scheduled at now.
    pub(crate) base: u32,
    pub(crate) current: u32,
    /// Its processor time so far, in nanoseconds.
    pub(crate) ran: u64,
    /// Whether it runs or could (macOS has one state for the two); else it waits for something.
    pub(crate) ready: bool,
}

/// The looks at a hold after the first, by what the holder did since the one before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Looks {
    /// Its time had grown.
    ran: u32,
    /// Its time stood still though it was ready to run.
    no_core: u32,
    /// Its time stood still and it waited for something.
    waits: u32,
}

impl Looks {
    /// Whether it was ready and had not run is given back.
    fn add(&mut self, before: Look, now: Look) -> bool {
        // (A tenth of the time between two looks or more: a thread that only woke for a moment did not run.)
        let grown = now.ran.saturating_sub(before.ran) >= TICK.as_nanos() as u64 / 10;
        *match (grown, now.ready) {
            (true, _) => &mut self.ran,
            (false, true) => &mut self.no_core,
            (false, false) => &mut self.waits,
        } += 1;
        !grown && now.ready
    }
}

/// One hold watched from the first look at it on.
#[derive(Clone, Copy, Debug)]
struct Watched {
    hold: Hold,
    since: Instant,
    /// The last look at it: it was longer than from the first to there, by less than two looks' distance.
    until: Instant,
    first: Look,
    last: Look,
    looks: Looks,
    /// At the last look it was ready and had not run since the one before.
    no_core: bool,
}

/// A part that is waited for and held by nobody: after which hold, and the first and the last look at it so.
type Free = (u64, Instant, Instant);

/// Since the last line.
struct Sums {
    /// Holds somebody waited for that were seen at two looks, and those said by themselves.
    holds: u32,
    said: u32,
    looks: Looks,
    longest: Duration,
    /// Parts that nobody held for as long as is said, though somebody waited.
    free: u32,
    /// Looks macOS refused.
    refused: u32,
    /// The longest time from one look to the next.
    apart: Duration,
}

impl Sums {
    const NEW: Sums =
        Sums { holds: 0, said: 0, looks: Looks { ran: 0, no_core: 0, waits: 0 }, longest: Duration::ZERO, free: 0, refused: 0, apart: Duration::ZERO };

    fn add(&mut self, looks: Looks, held: Duration) {
        self.holds += 1;
        self.said += u32::from(held >= SAID_FROM);
        self.looks.ran += looks.ran;
        self.looks.no_core += looks.no_core;
        self.looks.waits += looks.waits;
        self.longest = self.longest.max(held);
    }

    /// With the long waits of the same time ([`Waits::take`]).
    fn text(&self, (long_waits, longest_wait): (u32, Duration)) -> String {
        let Looks { ran, no_core, waits } = self.looks;
        format!(
            "guard lock ({SWITCH}, 5 s): {} holds that others waited for were seen at two looks or more, 2 ms apart, {} of them for 20 ms or longer, \
             the longest for {:.0} ms; of the looks the holder had run at {ran}, its time stood still though it was ready at {no_core}, it waited for \
             something at {waits}; parts without a holder's word for 20 ms or longer though waited for: {}; looks refused by macOS: {}; waits that took \
             20 ms or longer: {long_waits}, the longest {:.0} ms; the longest from one look to the next: {:.0} ms",
            self.holds,
            self.said,
            ms(self.longest),
            self.free,
            self.refused,
            ms(longest_wait),
            ms(self.apart)
        )
    }
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1e3
}

fn hold_text(part: usize, w: &Watched, held: Duration) -> String {
    let Looks { ran, no_core, waits } = w.looks;
    format!(
        "guard lock ({SWITCH}): part {part} was seen held for {:.0} ms with others waiting, by thread {} ({}), which macOS has at priority {}, \
         scheduled at {}; it ran for {:.2} ms of them; of the looks it had run at {ran}, its time stood still though it was ready at {no_core}, it waited \
         for something at {waits}",
        ms(held),
        w.hold.thread,
        WHO_NAMES.get(usize::from(w.hold.who)).unwrap_or(&"?"),
        w.last.base,
        w.last.current,
        w.last.ran.saturating_sub(w.first.ran) as f64 / 1e6
    )
}

fn free_text(part: usize, free: Duration) -> String {
    format!("guard lock ({SWITCH}): no holder's word on part {part} for {:.0} ms though somebody waited for it", ms(free))
}

/// What the looking thread knows between two looks.
struct Watch {
    watched: [Option<Watched>; MOST],
    free: [Option<Free>; MOST],
    sums: Sums,
    /// When it last looked.
    looked: Option<Instant>,
}

impl Watch {
    const fn new() -> Self {
        Self { watched: [None; MOST], free: [None; MOST], sums: Sums::NEW, looked: None }
    }

    /// One look at `places` at `now`; `ask`: macOS about a port; `say`: a line for one long hold.
    fn look(&mut self, places: &[Place], now: Instant, ask: impl Fn(u64) -> Option<Look>, mut say: impl FnMut(String)) {
        if let Some(before) = self.looked.replace(now) {
            self.sums.apart = self.sums.apart.max(now.duration_since(before));
        }
        for (part, place) in places.iter().enumerate() {
            let waited_for = place.waited_for();
            self.look_free(part, place.free().filter(|_| waited_for), now, &mut say);
            // (A hold once watched is watched to its end, whether or not the last one waiting has gone.)
            let hold = if waited_for || self.watched[part].is_some() { place.held() } else { None };
            if let Some(w) = self.watched[part]
                && hold.is_none_or(|h| h.number != w.hold.number)
            {
                self.watched[part] = None;
                if w.looks != Looks::default() {
                    let held = w.until.duration_since(w.since);
                    self.sums.add(w.looks, held);
                    if held >= SAID_FROM {
                        say(hold_text(part, &w, held));
                    }
                }
            }
            let Some(hold) = hold else { continue };
            let Some(look) = ask(hold.port) else {
                self.sums.refused += 1;
                continue;
            };
            match &mut self.watched[part] {
                Some(w) => {
                    w.no_core = w.looks.add(w.last, look);
                    (w.last, w.until) = (look, now);
                }
                none => *none = Some(Watched { hold, since: now, until: now, first: look, last: look, looks: Looks::default(), no_core: false }),
            }
        }
    }

    /// The part is waited for and nobody held it since hold `after`; `None`: it is not so.
    fn look_free(&mut self, part: usize, after: Option<u64>, now: Instant, say: &mut impl FnMut(String)) {
        let free = &mut self.free[part];
        if let (Some((number, _, until)), Some(after)) = (free.as_mut(), after)
            && *number == after
        {
            *until = now;
            return;
        }
        if let Some((_, since, until)) = free.take() {
            let long = until.duration_since(since);
            if long >= SAID_FROM {
                self.sums.free += 1;
                say(free_text(part, long));
            }
        }
        *free = after.map(|after| (after, now, now));
    }
}

/// What a lifted holder has on macOS (`THREAD_LIFTED` in tools/macos/metal-bridge-mach.sh, over 31).
const LIFTED: u32 = 47;

/// What sets a thread's priority: macOS through the bridge, or a test.
trait Levels {
    /// Lifts the thread of `port` to [`LIFTED`]: what it had. `None`: refused, nothing changed.
    fn lift(&self, port: u64) -> Option<u64>;
    /// What it `had` again: `Some(false)` where it was set otherwise meanwhile and is left so; `None`: refused.
    fn give_back(&self, port: u64, had: u64) -> Option<bool>;
}

struct Host;

impl Levels for Host {
    fn lift(&self, port: u64) -> Option<u64> {
        crate::metal::thread_lift(port)
    }
    fn give_back(&self, port: u64, had: u64) -> Option<bool> {
        crate::metal::thread_give_back(port, had)
    }
}

#[derive(Clone, Copy)]
struct Lifted {
    hold: Hold,
    had: u64,
    since: Instant,
    /// Its priority before.
    base: u32,
}

/// One lift that is over: `lifted` for how long, whether it had let go by then, and what came of the giving back.
struct Over {
    part: usize,
    of: Lifted,
    lifted: Duration,
    let_go: bool,
    back: Option<bool>,
}

/// The holders lifted now, a part each, and what came of those before. Known to the looking thread alone.
struct Lifts<L: Levels> {
    levels: L,
    now: [Option<Lifted>; MOST],
    /// The holds that did not end in [`LIFT_MOST`], for as long as they last: their threads are not lifted again.
    stuck: [Option<Hold>; MOST],
    counts: LiftCounts,
    /// Over and not said yet. Its place is there from the beginning: nothing is allocated while somebody is lifted.
    over: Vec<Over>,
    /// Lines said of single lifts so far, [`LIFTS_SAID`] at the most.
    said: u32,
}

const LIFTS_SAID: u32 = 200;

/// A holder that has not let go by then is not kept from it by the want of a core: it is given back what it had.
const LIFT_MOST: Duration = Duration::from_millis(100);

/// Since the last line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct LiftCounts {
    lifted: u32,
    refused: u32,
    given_back: u32,
    /// Set otherwise meanwhile, and left so.
    changed: u32,
    /// Refused as it was to be given back: the thread has ended, or macOS refuses for another reason.
    not_back: u32,
    /// Had not let go in [`LIFT_MOST`].
    stuck: u32,
    /// From the lift until it was given back.
    longest: Duration,
}

impl LiftCounts {
    fn text(&self) -> String {
        format!(
            "guard lock ({SWITCH}=1, 5 s): holders lifted to {LIFTED}: {} (refused {}), given back what they had: {}, set otherwise meanwhile and left so: {}, \
             refused to be given back (ended?): {}; had not let go in 100 ms: {}; the longest lift: {:.1} ms",
            self.lifted,
            self.refused,
            self.given_back,
            self.changed,
            self.not_back,
            self.stuck,
            ms(self.longest)
        )
    }
}

impl<L: Levels> Lifts<L> {
    fn new(levels: L) -> Self {
        Self { levels, now: [None; MOST], stuck: [None; MOST], counts: LiftCounts::default(), over: Vec::with_capacity(MOST), said: 0 }
    }

    /// The first thing at every look, before macOS is asked anything: who has let go is given back what it had, and who has
    /// not for too long.
    fn back(&mut self, places: &[Place], clock: impl Fn() -> Instant) {
        for (part, place) in places.iter().enumerate() {
            let number = place.hold.load(Acquire);
            if self.stuck[part].is_some_and(|h| h.number != number) {
                self.stuck[part] = None;
            }
            let Some(l) = self.now[part] else { continue };
            let let_go = number != l.hold.number;
            if let_go || clock().duration_since(l.since) >= LIFT_MOST {
                self.give_back(part, let_go, &clock);
            }
        }
    }

    /// After a look at `places`: who holds, is `watched` and has no core is lifted.
    fn lift(&mut self, places: &[Place], watched: &[Option<Watched>; MOST], clock: impl Fn() -> Instant) {
        for (part, place) in places.iter().enumerate() {
            let Some(w) = watched[part].filter(|w| w.no_core && w.last.base < LIFTED) else { continue };
            // (One that holds several parts is lifted once; let go of that one, it is looked at anew for the others.)
            let known = self.now.iter().flatten().map(|l| l.hold.port).chain(self.stuck.iter().flatten().map(|h| h.port)).any(|port| port == w.hold.port);
            if known || place.hold.load(Acquire) != w.hold.number {
                continue;
            }
            let Some(had) = self.levels.lift(w.hold.port) else {
                self.counts.refused += 1;
                continue;
            };
            self.counts.lifted += 1;
            self.now[part] = Some(Lifted { hold: w.hold, had, since: clock(), base: w.last.base });
            // It may have let go before it was lifted: then it is given back at once.
            if place.hold.load(Acquire) != w.hold.number {
                self.give_back(part, true, &clock);
            }
        }
    }

    fn give_back(&mut self, part: usize, let_go: bool, clock: &impl Fn() -> Instant) {
        let Some(of) = self.now[part].take() else { return };
        let back = self.levels.give_back(of.hold.port, of.had);
        let lifted = clock().duration_since(of.since);
        *match back {
            Some(true) => &mut self.counts.given_back,
            Some(false) => &mut self.counts.changed,
            None => &mut self.counts.not_back,
        } += 1;
        self.counts.longest = self.counts.longest.max(lifted);
        if !let_go {
            self.counts.stuck += 1;
            self.stuck[part] = Some(of.hold);
        }
        if self.over.len() < self.over.capacity() {
            self.over.push(Over { part, of, lifted, let_go, back });
        }
    }

    fn any(&self) -> bool {
        self.now.iter().any(Option::is_some)
    }

    /// The lines of the lifts that are over.
    fn say(&mut self, mut say: impl FnMut(String)) {
        for o in self.over.drain(..) {
            if self.said == LIFTS_SAID {
                continue;
            }
            self.said += 1;
            say(o.text());
        }
    }
}

impl Over {
    fn text(&self) -> String {
        format!(
            "guard lock ({SWITCH}=1): thread {} ({}) held part {}, ready but its time stood still, at priority {}; it was at {LIFTED} for {:.1} ms and {}; {}",
            self.of.hold.thread,
            WHO_NAMES.get(usize::from(self.of.hold.who)).unwrap_or(&"?"),
            self.part,
            self.of.base,
            ms(self.lifted),
            if self.let_go { "has let go" } else { "has NOT let go: it is not lifted again for this hold" },
            match self.back {
                Some(true) => "it has again what it had",
                Some(false) => "it was set otherwise meanwhile and is left so",
                None => "macOS refused to give it back what it had (it has ended?)",
            }
        )
    }
}

/// Nobody stays lifted when the looking ends, however it does.
impl<L: Levels> Drop for Lifts<L> {
    fn drop(&mut self) {
        for l in self.now.iter_mut().filter_map(Option::take) {
            self.levels.give_back(l.hold.port, l.had);
        }
    }
}

/// Begins to look, once, when the bridge is there (the first frame summary); nothing without the switch.
pub(crate) fn start() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let mode = mode_of(std::env::var(SWITCH).ok().as_deref());
        if mode == Mode::Off {
            return;
        }
        if let Err(e) = std::thread::Builder::new().name("victory guard lift".into()).spawn(move || looks(mode)) {
            tracing::warn!("{SWITCH}: no thread to look with: {e}");
        }
    });
}

fn looks(mode: Mode) {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
    // Above whatever keeps a holder off its core. It sleeps nearly all the time.
    // SAFETY: a plain call on the calling thread.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    let own = port();
    let Some(own) = (own != 0).then(|| crate::metal::thread_look(own)).flatten() else {
        tracing::warn!("{SWITCH}: the bridge does not say what a thread does (it is older, or there is none): off");
        return;
    };
    let mut lifts = (mode == Mode::Lift).then(|| Lifts::new(Host));
    // (Wine's server makes time-critical 63 where it can.)
    tracing::info!(
        "{SWITCH}: who holds the guards' lock is looked at every 2 ms while others wait for it, by a thread macOS has at priority {}, scheduled at {}; {}",
        own.base,
        own.current,
        if lifts.is_some() { "a holder that is ready and does not get on has macOS's 47 until it lets go" } else { "nothing is changed" }
    );
    LOOKED_AT.store(true, Release);
    let mut watch = Watch::new();
    let mut said = Instant::now();
    let mut lines: Vec<String> = Vec::new();
    let mut refused = false;
    loop {
        std::thread::sleep(TICK);
        if let Some(lifts) = &mut lifts {
            lifts.back(&PLACES, Instant::now);
        }
        let now = Instant::now();
        watch.look(&PLACES, now, crate::metal::thread_look, |line| lines.push(line));
        if let Some(lifts) = &mut lifts {
            lifts.lift(&PLACES, &watch.watched, Instant::now);
            // (The log has a lock too: nobody stays lifted while this thread waits for it. Unless there is always somebody.)
            if lifts.any() && now.duration_since(said) < 2 * LINE {
                continue;
            }
            lifts.say(|line| lines.push(line));
            if lifts.counts.refused != 0 && !refused {
                refused = true;
                tracing::warn!("{SWITCH}=1: the bridge or macOS refuses to lift a holder (a bridge older than this exe?): then only what =count does is done");
            }
        }
        for line in lines.drain(..) {
            tracing::info!("metal: {line}");
        }
        if now.duration_since(said) >= LINE {
            said = now;
            tracing::info!("metal: {}", std::mem::replace(&mut watch.sums, Sums::NEW).text(WAITS.take()));
            if let Some(lifts) = &mut lifts {
                tracing::info!("metal: {}", std::mem::take(&mut lifts.counts).text());
            }
        }
    }
}

#[cfg(test)]
#[path = "lift_tests.rs"]
mod tests;
