//! mac (`VICTORY_LOADER_PRIORITY=27|36|40|41`, off by default): macOS's priority of the title's thread that brings the world's
//! memory in.
//!
//! Why: the title sets that thread below normal, which Wine's server makes macOS's 27. It handed out 41 of the 64 steps of
//! the arena in seven runs of 30 December, and in runs of 22 December the thread the title set so was the one that held the
//! title's lock of its reads and did nearly all of the mapping. With `VICTORY_POOL_PRIORITY=fixed` 13 threads of the title's
//! pool, and with `VICTORY_THREAD_PRIORITY=record_fixed` its 6 recording threads, are at 41 and not lowered by use, on 10
//! cores; in such runs the title read less and the world came in incomplete. That this thread goes hungry then is a guess:
//! this switch is to say. It took 7 percent of a core in runs of 27 and 28 December, at the most half of one.
//!
//! Which thread: not by its number or its place among the title's threads. It is the calling one if it asks the layer's
//! allocator for a map's memory (so `VICTORY_PAGER_ARENA=1` is needed), the title's last ask for it was below normal, it is
//! at that still, and no lift of `super::priority` is on it. The title's main thread and its pool ask for maps too; they are
//! set otherwise and stay as they are.
//!
//! How: the thread sets itself, before the hand-out: at its first one, after any `SetThreadPriority` of the title's, and at
//! every [`EVERY`]th, where macOS has another level for it. 36 and 40 are Wine's, timeshared: macOS lowers such a thread for
//! the time it runs. 41 is through the thread's Mach port, not timeshared, as the pool's; the bridge has no other level of
//! that kind. The title reads below normal as before, since Wine keeps that apart, and what it asks next is what the thread
//! has: another level ends this one's.
//!
//! What it may cost: the thread holds the title's lock of its reads and the allocator's own while it works; sooner on a core
//! it gives them back sooner. But it also waits for reads in a loop, and at 41 nothing lowers it for that: 40 is the mild
//! value. With 36 and 40 it is still behind the pool's 41.
//!
//! 27 sets nothing: the thread stays as the title has it and is only watched, for the run the others are compared with.
//!
//! Whether it goes hungry: a thread of ours looks at it every [`STEP_MS`] ms from outside, as macOS has it: whether it is
//! ready (on a core or waiting for one; looked at twice, [`AGAIN_US`] apart) and its processor time so far. The share of looks that found it ready, less the share
//! of the time it ran, is what it waited for a core. Every 5 s a line. That thread is time critical (63), so as not to wait
//! for a core itself; it runs some microseconds a look.
//!
//! No halves of `VICTORY_METAL_AB`: the world that did not come in stays out in the next half too. Off, with a warning, beside `VICTORY_THREAD_PRIORITY=title` and `title_ds`, which lift the same thread.
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::OnceLock;

/// The switch.
const SWITCH: &str = "VICTORY_LOADER_PRIORITY";
/// A thread looks at its level at its first hand-out and at every this many.
const EVERY: u32 = 64;
/// The title's own level for the thread, as macOS has it: with it the thread is watched and not set.
const AS_IT_IS: u8 = 27;
/// How often the thread is looked at from outside, ms.
const STEP_MS: u64 = 5;
/// How long after a look that found the thread ready it is looked at again, us: it counts if it is ready still. macOS wakes
/// threads whose timers are near one another together, so a thread that sleeps most of the time and works some
/// microseconds was found just woken in 14 to 46 percent of single looks (a native program, 30 December 2026, M1 Max),
/// and with the second in about none. A shorter wait than this is not seen.
const AGAIN_US: u64 = 100;

/// The switch's value: macOS's priority; `Err`: not a value of its.
fn named(value: Option<&str>) -> Result<Option<u8>, ()> {
    match value.map(str::trim) {
        None | Some("" | "0") => Ok(None),
        Some("27") => Ok(Some(AS_IT_IS)),
        Some("36") => Ok(Some(36)),
        Some("40") => Ok(Some(40)),
        Some("41") => Ok(Some(41)),
        Some(_) => Err(()),
    }
}

/// The level asked for; `None`: off. Read once.
pub(crate) fn level() -> Option<u8> {
    static LEVEL: OnceLock<Option<u8>> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        let value = std::env::var(SWITCH).ok();
        let level = named(value.as_deref()).unwrap_or_else(|()| {
            tracing::warn!("{SWITCH}={}: not 27, 36, 40 or 41; off", value.as_deref().unwrap_or_default());
            None
        })?;
        if cfg!(not(windows)) {
            return None;
        }
        if super::priority::lifts_below_normal() {
            tracing::warn!("{SWITCH}: off: VICTORY_THREAD_PRIORITY=title or title_ds lifts the same thread");
            return None;
        }
        tracing::info!(
            "{SWITCH}: the title's thread at below normal that hands out the world's memory {} (it needs VICTORY_PAGER_ARENA=1)",
            match level {
                AS_IT_IS => "stays at macOS's 27 and is watched".to_owned(),
                41 => "gets macOS's 41, not timeshared".to_owned(),
                _ => format!("gets macOS's {level}, timeshared"),
            }
        );
        Some(level)
    })
}

/// Whether a thread looks at its `n`th hand-out (from 0); `asked`: the title asked a priority since it last looked.
fn looks(n: u32, asked: bool) -> bool {
    asked || n.is_multiple_of(EVERY)
}

/// Of the time `ns`, in percent: ready (`ready` of `looks` looks), on a core (`ran` ns), and ready without a core.
fn shares(ready: u32, looks: u32, ran: u64, ns: u64) -> [f64; 3] {
    let ready = 100.0 * f64::from(ready) / f64::from(looks.max(1));
    let ran = 100.0 * ran as f64 / ns.max(1) as f64;
    [ready, ran, (ready - ran).max(0.0)]
}

/// The calling thread, one of the title's, is about to ask the layer's allocator for a map's memory. One load without the
/// switch.
pub fn hand_out() {
    #[cfg(windows)]
    if let Some(level) = level() {
        host::hand_out(level);
    }
}

#[cfg(windows)]
mod host {
    use std::cell::Cell;
    use std::sync::Once;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, Sleep, THREAD_PRIORITY_TIME_CRITICAL};

    use super::{AGAIN_US, AS_IT_IS, STEP_MS, SWITCH, looks, shares};
    use crate::modules::priority;

    /// What a thread keeps of itself.
    #[derive(Clone, Copy)]
    struct Mine {
        /// Its hand-outs so far.
        n: u32,
        /// The title's asks when it last looked.
        asks: u64,
        /// Whether it was given the level.
        ours: bool,
    }

    thread_local! {
        static MINE: Cell<Mine> = const { Cell::new(Mine { n: 0, asks: u64::MAX, ours: false }) };
        /// Its port, for 41; kept to the process's end (one thread, that lives as long).
        static PORT: Cell<Option<&'static victory_gpu::MetalThreadPort>> = const { Cell::new(None) };
    }

    static THREADS: AtomicU32 = AtomicU32::new(0);
    /// Hand-outs of the threads that have the level, and of all others.
    static HANDED: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
    /// Looks of a thread that has the level, and those that found it running below it.
    static LOOKS: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
    static AGAIN: AtomicU32 = AtomicU32::new(0);
    static REFUSED: AtomicU32 = AtomicU32::new(0);

    pub(super) fn hand_out(level: u8) {
        let mut mine = MINE.get();
        // (Read before the look: an ask during it is seen at the next hand-out.)
        let asks = priority::asks();
        if looks(mine.n, mine.asks != asks) {
            // SAFETY: plain calls; the title's last error is as it was before the look.
            let error = unsafe { GetLastError() };
            mine.ours = look(level, mine.ours);
            unsafe { SetLastError(error) };
            mine.asks = asks;
        }
        mine.n = mine.n.wrapping_add(1);
        MINE.set(mine);
        HANDED[usize::from(!mine.ours)].fetch_add(1, Relaxed);
    }

    /// Gives the calling thread the level: its priority then as macOS has it; `None`: it does not have it.
    fn give(level: u8) -> Option<[u32; 2]> {
        let after = if level == AS_IT_IS {
            victory_gpu::metal_thread_mac_priority()
        } else if level == 41 {
            let port = PORT.get().or_else(|| {
                let port: &'static _ = Box::leak(Box::new(victory_gpu::metal_thread_port()?));
                PORT.set(Some(port));
                Some(port)
            })?;
            port.set(true)
        } else if victory_gpu::thread_class::set_current(level) {
            victory_gpu::metal_thread_mac_priority()
        } else {
            None
        };
        after.filter(|[base, _]| *base == u32::from(level))
    }

    /// The calling thread's level as it is to be; `ours`: it was given it before. Whether it has it now.
    fn look(level: u8, ours: bool) -> bool {
        let before = victory_gpu::metal_thread_mac_priority();
        let has = ours && before.is_some_and(|[base, _]| base == u32::from(level));
        if has {
            LOOKS[0].fetch_add(1, Relaxed);
            LOOKS[1].fetch_add(u32::from(before.is_some_and(|[_, current]| current < u32::from(level))), Relaxed);
        }
        // (Set where the title's asks wait: a later ask is what the thread has.)
        let given = priority::at_below_normal(|| if has { before } else { give(level) });
        // SAFETY: a plain query.
        let id = unsafe { GetCurrentThreadId() };
        match given {
            None => {
                if ours {
                    tracing::info!(thread = id, has = ?before, "{SWITCH}: the title set the thread otherwise; it has what the title asked");
                }
                false
            }
            Some(None) => {
                static SAID: AtomicU32 = AtomicU32::new(0);
                REFUSED.fetch_add(1, Relaxed);
                if SAID.fetch_add(1, Relaxed) < 4 {
                    tracing::warn!(thread = id, level, ?before, "{SWITCH}: the thread was NOT set (no Metal bridge, or macOS refused)");
                }
                false
            }
            Some(Some(after)) => {
                if ours && !has {
                    AGAIN.fetch_add(1, Relaxed);
                } else if !ours && THREADS.fetch_add(1, Relaxed) < 8 {
                    tracing::info!(thread = id, level, ?before, ?after, "{SWITCH}: the title's loader is set (macOS's priority, base and current)");
                }
                watch(id, level);
                true
            }
        }
    }

    /// The calling thread, `id`, the first that has the level, is looked at from outside from here on.
    fn watch(id: u32, level: u8) {
        static STARTED: Once = Once::new();
        STARTED.call_once(|| {
            // (The right to the port is kept for good: its name is then no other thread's.)
            let Some(port) = victory_gpu::metal_thread_port().map(|port| port.keep()) else { return };
            if std::thread::Builder::new().name("victory loader watch".into()).spawn(move || watching(id, port, level)).is_err() {
                tracing::warn!("{SWITCH}: the thread that watches the loader did not start; no line every 5 s");
            }
        });
    }

    /// The calling thread to macOS's 63, not lowered: whoever looks at others must not wait for a core itself.
    pub(super) fn ahead() -> bool {
        // SAFETY: a plain call on our own thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) != 0 }
    }

    /// A thread looked at from outside, nothing stopped: how long it was ready, and how long it ran.
    pub(super) struct Gauge {
        port: u64,
        began: Instant,
        /// Its processor time at `began` and at the last look, ns.
        ran: [u64; 2],
        ready: u32,
        looks: u32,
        /// The last look, and the longest time between two.
        last: Instant,
        gap: Duration,
        /// The looking thread's own port and its processor time at `began`, ns.
        own: [u64; 2],
    }

    /// What a while of looks found.
    pub(super) struct Seen {
        /// [`shares`].
        pub(super) shares: [f64; 3],
        pub(super) looks: u32,
        /// The longest time between two looks, ms: the shares say nothing of what was shorter than that.
        pub(super) gap: f64,
        /// What the looking took, ms of a core a second.
        pub(super) cost: f64,
    }

    /// The pause between looks. Not `std::thread::sleep`: that makes a timer of Wine's server for each, the server is at 31 like
    /// anyone, and behind twice as many threads at 41 as there are cores the looks came every 115 ms and not 5
    /// (30 December 2026), whatever the priority of the thread that looks. `Sleep` stays in the thread.
    pub(super) fn pause() {
        // SAFETY: a plain call.
        unsafe { Sleep(STEP_MS as u32) }
    }

    impl Gauge {
        /// Of the thread of `port`, to be looked at by the calling one; `None`: it cannot be looked at.
        pub(super) fn of(port: u64) -> Option<Gauge> {
            let [_, ran] = Self::ask(port)?;
            Some(Self::begun(port, ran, victory_gpu::metal_thread_port()?.keep()))
        }

        fn begun(port: u64, ran: u64, own: u64) -> Gauge {
            let now = Instant::now();
            Gauge { port, began: now, ran: [ran; 2], ready: 0, looks: 0, last: now, gap: Duration::ZERO, own: [own, Self::ask(own).map_or(0, |[_, ran]| ran)] }
        }

        /// Its Mach run state and processor time; `None`: it ended, or the bridge does not say.
        fn ask(port: u64) -> Option<[u64; 2]> {
            let mut out = [[0u64; 2]];
            (victory_gpu::metal_thread_times(&[port], &mut out) && out[0] != [0; 2]).then_some(out[0])
        }

        /// One look; `false`: the thread is gone. It counts as ready if it is so twice, [`AGAIN_US`] apart.
        pub(super) fn look(&mut self) -> bool {
            /// `TH_STATE_RUNNING`: on a core, or ready for one.
            const READY: u64 = 1;
            let Some([mut state, mut ran]) = Self::ask(self.port) else { return false };
            if state == READY {
                // (Not a sleep: that would be another common moment to wake at.)
                let from = Instant::now();
                while from.elapsed() < Duration::from_micros(AGAIN_US) {
                    std::hint::spin_loop();
                }
                let Some(again) = Self::ask(self.port) else { return false };
                [state, ran] = again;
            }
            let now = Instant::now();
            self.gap = self.gap.max(now - self.last);
            self.last = now;
            self.looks += 1;
            self.ready += u32::from(state == READY);
            self.ran[1] = ran;
            true
        }

        pub(super) fn took(&self) -> Duration {
            self.began.elapsed()
        }

        /// What was seen since it began; it begins anew.
        pub(super) fn take(&mut self) -> Seen {
            let ns = self.took().as_nanos() as u64;
            let own = Self::ask(self.own[0]).map_or(0, |[_, ran]| ran.saturating_sub(self.own[1]));
            let seen = Seen {
                shares: shares(self.ready, self.looks, self.ran[1].saturating_sub(self.ran[0]), ns),
                looks: self.looks,
                gap: self.gap.as_secs_f64() * 1e3,
                cost: own as f64 * 1e3 / ns.max(1) as f64,
            };
            *self = Self::begun(self.port, self.ran[1], self.own[0]);
            seen
        }
    }

    /// The line's words on it.
    pub(super) fn words(seen: &Seen) -> String {
        let Seen { shares: [ready, on, waits], looks, gap, cost } = seen;
        format!("ready {ready:.1}% of the time, on a core {on:.1}%, waiting for one {waits:.1}% ({looks} looks, {gap:.0} ms apart at most; looking took {cost:.1} ms a second)")
    }

    fn watching(id: u32, port: u64, level: u8) {
        if !ahead() {
            tracing::warn!("{SWITCH}: the thread that watches the loader was not raised: it may count too little waiting");
        }
        let Some(mut gauge) = Gauge::of(port) else {
            tracing::warn!(thread = id, "{SWITCH}: the loader cannot be looked at; no line every 5 s");
            return;
        };
        loop {
            pause();
            if !gauge.look() {
                tracing::info!(thread = id, "{SWITCH}: the loader is gone; it is watched no more");
                return;
            }
            let took = gauge.took();
            if took < Duration::from_secs(5) {
                continue;
            }
            let shares = words(&gauge.take());
            tracing::info!(
                "{SWITCH}={level} ({:.1} s): loader {id}: {shares}; maps it asked for {}, others {}; its own looks {}, running below its level {}; set again {}, not set {}; threads set {}",
                took.as_secs_f64(),
                HANDED[0].swap(0, Relaxed),
                HANDED[1].swap(0, Relaxed),
                LOOKS[0].swap(0, Relaxed),
                LOOKS[1].swap(0, Relaxed),
                AGAIN.swap(0, Relaxed),
                REFUSED.swap(0, Relaxed),
                THREADS.load(Relaxed)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_levels_turn_it_on() {
        for off in [None, Some(""), Some(" 0 ")] {
            assert_eq!(named(off), Ok(None), "{off:?}");
        }
        for (text, level) in [("27", 27), ("36", 36), (" 40 ", 40), ("41", 41)] {
            assert_eq!(named(Some(text)), Ok(Some(level)));
        }
        for bad in ["1", "31", "45", "fixed", "-1"] {
            assert_eq!(named(Some(bad)), Err(()), "{bad}");
        }
    }

    #[test]
    fn a_thread_looks_seldom_and_after_an_ask() {
        assert!(looks(0, false) && looks(EVERY, false) && looks(5, true));
        assert!(!looks(1, false) && !looks(EVERY - 1, false));
    }

    #[test]
    fn what_is_ready_and_did_not_run_waited() {
        assert_eq!(shares(50, 100, 100_000_000, 1_000_000_000), [50.0, 10.0, 40.0]);
        // (Between two looks it ran: never less than nothing.)
        assert_eq!(shares(0, 100, 100_000_000, 1_000_000_000), [0.0, 10.0, 0.0]);
        assert_eq!(shares(0, 0, 0, 0), [0.0; 3]);
    }

    /// The instrument sees (Wine with the bridge, whichever processor that is built for; one that answered nothing went into
    /// a run on 30 December 2026): of three threads at macOS's 27 the one that works with cores to spare hardly waits, the
    /// one that sleeps is not ready, and the one that works under twice as many threads at 41 as there are cores waits.
    #[cfg(windows)]
    #[test]
    fn a_thread_that_goes_hungry_is_seen_to_wait() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        use std::sync::{Arc, mpsc};
        use std::time::{Duration, Instant};
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority as hosts};
        let name = "a_thread_that_goes_hungry_is_seen_to_wait";
        if victory_gpu::metal_thread_port().is_none() {
            println!("SKIPPED {name}: needs the Metal bridge");
            return;
        }
        /// How long the threads over it work: it ends by itself, whatever becomes of the test.
        const HOGS: Duration = Duration::from_millis(1600);
        const LOOKED: Duration = Duration::from_millis(1000);
        let cores = std::thread::available_parallelism().map_or(10, |n| n.get());
        let of = |what: &'static str, hogs: usize, sleeps: bool| {
            let (go, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
            let over: Vec<_> = (0..hogs)
                .map(|_| {
                    let go = go.clone();
                    std::thread::spawn(move || {
                        let set = victory_gpu::metal_thread_port().and_then(|port| port.set(true));
                        while !go.load(SeqCst) {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                        let from = Instant::now();
                        while from.elapsed() < HOGS {
                            std::hint::spin_loop();
                        }
                        set
                    })
                })
                .collect();
            let (send, port) = mpsc::channel();
            let looked_at = {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    // SAFETY: a plain call on this thread.
                    assert_ne!(unsafe { hosts(GetCurrentThread(), -1) }, 0);
                    send.send(victory_gpu::metal_thread_port().unwrap().keep()).unwrap();
                    while !stop.load(SeqCst) {
                        if sleeps {
                            std::thread::sleep(Duration::from_millis(20));
                        } else {
                            std::hint::spin_loop();
                        }
                    }
                })
            };
            let port = port.recv().unwrap();
            // (On a thread of its own at 63: this one, at 31, would wait behind the 41s too.)
            let begin = go.clone();
            let found = std::thread::spawn(move || {
                assert!(host::ahead(), "{name}: not raised");
                let wait = || (0..20).for_each(|_| host::pause());
                wait();
                begin.store(true, SeqCst);
                wait();
                let mut gauge = host::Gauge::of(port).expect("the bridge does not say what a thread does: the instrument is blind");
                while gauge.took() < LOOKED {
                    host::pause();
                    assert!(gauge.look(), "{name}: the thread is gone");
                }
                gauge.take()
            })
            .join();
            // (If it failed before it let them begin, they are waited for below all the same.)
            go.store(true, SeqCst);
            stop.store(true, SeqCst);
            looked_at.join().unwrap();
            for hog in over {
                assert_eq!(hog.join().unwrap().map(|mac| mac[0]), Some(41), "{name}: a thread over it is not at 41");
            }
            let found = found.unwrap();
            println!("{name}: {what}: {}", host::words(&found));
            // (Of the 200 asked for: `Sleep` ends a little late. A gap: the thread that looks went hungry itself.)
            assert!(found.looks > 100, "{name}: {what}: too few looks");
            assert!(found.gap < 50.0, "{name}: {what}: it did not look for {:.0} ms", found.gap);
            assert!(found.cost < 50.0, "{name}: {what}: looking takes {:.1} ms a second", found.cost);
            found.shares
        };
        let [ready, on, free] = of("free", 0, false);
        assert!(ready > 90.0 && on > 60.0, "{name}: it works all the time (or the Mac is busy: run it alone)");
        let [asleep, on, _] = of("asleep", 0, true);
        assert!(asleep < 50.0 && on < 10.0, "{name}: it sleeps");
        let [ready, on, hungry] = of("hungry", 2 * cores, false);
        assert!(ready > 90.0 && on < 50.0 && hungry > 50.0, "{name}: it waits for a core");
        assert!(free < 30.0 && hungry > free + 30.0, "{name}: free {free:.1}%, hungry {hungry:.1}%");
        println!("RAN {name}");
    }

    /// Under Wine with the bridge: a thread the title sets below normal has the level from its first hand-out, and again
    /// after the title asks the same once more; the title reads below normal; what it asks otherwise is what the thread has.
    /// A thread at normal, and one put below normal by another way than the title's, are left alone.
    #[cfg(windows)]
    #[test]
    fn the_thread_below_normal_that_hands_out_gets_the_level() {
        use crate::modules::priority::{GetThreadPriority as reads, SetThreadPriority as titles};
        use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority as hosts};
        let name = "the_thread_below_normal_that_hands_out_gets_the_level";
        if victory_gpu::metal_thread_port().is_none() || crate::modules::priority::lifts_below_normal() {
            println!("SKIPPED {name}: needs the Metal bridge, and no VICTORY_THREAD_PRIORITY=title");
            return;
        }
        for level in [AS_IT_IS, 36, 40, 41] {
            std::thread::spawn(move || {
                // SAFETY: the pseudo-handle of this thread.
                let me = unsafe { GetCurrentThread() };
                let mac = || victory_gpu::metal_thread_mac_priority().unwrap();
                let hand = |n: u32| (0..n).for_each(|_| host::hand_out(level));
                let want = u32::from(level);
                // (What the title asked last is normal: a number of a thread that ended may be this one's.)
                assert_ne!(titles(me, 0), 0);
                // SAFETY: as above; not through the title's call.
                assert_ne!(unsafe { hosts(me, -1) }, 0);
                hand(2 * EVERY);
                assert_eq!(mac()[0], 27, "{name}: not the title's ask");
                for _ in 0..2 {
                    assert_ne!(titles(me, -1), 0);
                    assert_eq!(mac()[0], 27, "{name}: as the title sets it");
                    // SAFETY: plain calls.
                    unsafe { SetLastError(1234) };
                    hand(1);
                    assert_eq!(unsafe { GetLastError() }, 1234);
                    assert_eq!(mac()[0], want, "{name}: from its first hand-out");
                    assert_eq!(reads(me), -1, "{name}: what the title reads");
                }
                hand(2 * EVERY);
                assert_eq!((mac()[0], reads(me)), (want, -1), "{name}: later");
                let began = std::time::Instant::now();
                while began.elapsed() < std::time::Duration::from_millis(300) {
                    std::hint::spin_loop();
                }
                let after = mac();
                assert_eq!(after[0], want, "{name}: after work");
                assert!(level != 41 || after[1] >= 41, "{name}: 41 is lowered by work: {after:?}");
                assert_ne!(titles(me, 0), 0);
                hand(2 * EVERY);
                assert_eq!((mac()[0], reads(me)), (31, 0), "{name}: set to normal by the title");
                println!("{name}: {level}: after 300 ms of work {after:?}");
            })
            .join()
            .unwrap();
        }
        println!("RAN {name}");
    }
}
