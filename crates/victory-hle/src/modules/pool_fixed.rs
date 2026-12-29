//! mac (`VICTORY_POOL_PRIORITY=fixed`, off by default): the threads of the title's job pool have macOS's priority 41 and are
//! not lowered for the time they run.
//!
//! Why: the title's main thread waits most of a frame for the jobs of its pool. The title sets those threads to highest (13
//! of them in a run of 28 December, and no other), which Wine's server makes macOS's 40, timeshared: macOS lowers such a
//! thread for the time it runs, so that a job stands behind the recording threads (41 with
//! `VICTORY_THREAD_PRIORITY=record_fixed`) and may stand behind threads of ours that sleep more. Level with the recording
//! threads they take turns with them. What that takes from streaming, from the recording and from the sound is what a run
//! is to say; the XMA decoder is at 36, so `VICTORY_THREAD_CLASS=xma=45` belongs with it.
//!
//! How: a thread's level can be set only through its Mach port, which it has to ask for itself (the Metal bridge). So the
//! title's import of `WaitForSingleObject`, by which its workers wait for work, is this module's: before the wait the
//! calling thread looks, at its first call and every [`EVERY`]th, whether the title set it to highest and it still is
//! (`super::priority`, through which the title's `SetThreadPriority` passes then), and sets itself where macOS has another
//! level for it: Wine's server puts 40 back whenever the title sets the thread. A thread the title sets otherwise has what it
//! asked. The wait itself is the host's, with the title's arguments and result.
//!
//! With `VICTORY_METAL_AB=pool` in half A 40, timeshared, as without the switch, and in half B 41; each thread turns
//! itself at its next wait.
//!
//! Every 5 s a line: how many threads were set so far and, by half, how often one looked and how many of the looks found
//! it below its level (it is running then: that is what macOS lowered), those set again and those macOS refused.
//!
//! Not beside `VICTORY_POOL_WAIT=1`, `VICTORY_SLEEP_DIRECT=waits` or `VICTORY_PAUSE_WATCH=1` with
//! `VICTORY_DSTORAGE_STATS=1`, which take the same import: this one is off then, and says so.
//!
//! The way is `record_fixed`'s; the proposal to do so with the pool is of 25 December.
#![allow(non_snake_case)]
#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::OnceLock;

/// The switch.
const SWITCH: &str = "VICTORY_POOL_PRIORITY";
/// A thread looks at its level at its first wait and at every this many.
const EVERY: u32 = 256;

/// The switch's value: whether it asks for the level; `Err`: not a value of its.
fn named(value: Option<&str>) -> Result<bool, ()> {
    match value.map(str::trim) {
        None | Some("" | "0") => Ok(false),
        Some("fixed") => Ok(true),
        Some(_) => Err(()),
    }
}

/// The switch, and nothing else that takes the same import; read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var(SWITCH).ok();
        let wanted = named(value.as_deref()).unwrap_or_else(|()| {
            tracing::warn!("{SWITCH}={}: not fixed; off", value.as_deref().unwrap_or_default());
            false
        });
        if !wanted || cfg!(not(windows)) {
            return false;
        }
        #[cfg(windows)]
        if super::pool_wait::on() || super::event_watch::on() || super::wait_lag::on() {
            tracing::warn!("{SWITCH}: off: VICTORY_POOL_WAIT, VICTORY_SLEEP_DIRECT=waits or the event watch takes the same call of the title");
            return false;
        }
        // (Read here, before any wait of the title's: reading the environment changes the last error.)
        let halves = halves();
        tracing::info!(halves, "{SWITCH}: the title's threads at highest get macOS's 41, not timeshared");
        true
    })
}

/// `VICTORY_METAL_AB=pool`, read once.
fn halves() -> bool {
    static HALVES: OnceLock<bool> = OnceLock::new();
    *HALVES.get_or_init(|| std::env::var("VICTORY_METAL_AB").is_ok_and(|ab| ab.trim() == "pool"))
}

/// Whether a thread looks at its `n`th wait (from 0): at the first, every [`EVERY`]th, and where it `has` a level that is
/// not the one it is to have now (`fixed`; a turn of the halves).
fn looks(n: u32, has: Option<bool>, fixed: bool) -> bool {
    n.is_multiple_of(EVERY) || has.is_some_and(|has| has != fixed)
}

/// The base priority macOS is to have for a thread of the pool.
const fn level(fixed: bool) -> u32 {
    if fixed { 41 } else { 40 }
}

#[cfg(windows)]
mod host {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, WaitForSingleObject as wait};

    use super::{SWITCH, halves, level, looks};

    thread_local! {
        /// Its waits so far; whether it was last given 41 (`None`: neither level is ours).
        static MINE: Cell<(u32, Option<bool>)> = const { Cell::new((0, None)) };
        /// Its port, kept to the process's end (some thirteen threads; they live as long).
        static PORT: Cell<Option<&'static victory_gpu::MetalThreadPort>> = const { Cell::new(None) };
    }

    static THREADS: AtomicU32 = AtomicU32::new(0);
    /// Looks, and those that found the thread below its level: in half A and in half B (or always).
    static LOOKS: [[AtomicU32; 2]; 2] = [const { [const { AtomicU32::new(0) }; 2] }; 2];
    static AGAIN: AtomicU32 = AtomicU32::new(0);
    static REFUSED: AtomicU32 = AtomicU32::new(0);

    pub(super) extern "system" fn WaitForSingleObject(handle: *mut c_void, ms: u32) -> u32 {
        let fixed = !halves() || victory_gpu::ab_half_b();
        let (n, has) = MINE.get();
        if looks(n, has, fixed) {
            // SAFETY: plain calls; the title's last error is as it was before the look.
            let error = unsafe { GetLastError() };
            let now = look(has, fixed);
            unsafe { SetLastError(error) };
            MINE.set((n.wrapping_add(1), now));
        } else {
            MINE.set((n.wrapping_add(1), has));
        }
        // SAFETY: the title's own arguments, passed on.
        unsafe { wait(handle, ms) }
    }

    /// The calling thread's level as it is to be: what it has now, for [`MINE`].
    fn look(has: Option<bool>, fixed: bool) -> Option<bool> {
        if !crate::modules::priority::title_highest() {
            // (Another thread, or one the title set otherwise since: Wine's server has given it that.)
            return None;
        }
        let port = PORT.get().or_else(|| {
            let port: &'static _ = Box::leak(Box::new(victory_gpu::metal_thread_port()?));
            PORT.set(Some(port));
            Some(port)
        });
        let Some(port) = port else {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!("{SWITCH}: no port of a thread of the title's (no Metal bridge?); such threads stay at 40, timeshared"));
            return None;
        };
        let before = port.look();
        if has == Some(fixed) {
            let [looked, below] = &LOOKS[usize::from(fixed)];
            looked.fetch_add(1, Relaxed);
            below.fetch_add(u32::from(before.is_some_and(|[_, current]| current < level(fixed))), Relaxed);
        }
        line();
        if has == Some(fixed) && before.is_some_and(|[base, _]| base == level(fixed)) {
            return has;
        }
        let Some(after) = port.set(fixed) else {
            REFUSED.fetch_add(1, Relaxed);
            return None;
        };
        match has {
            None if THREADS.fetch_add(1, Relaxed) < 32 => {
                // SAFETY: a plain query.
                let id = unsafe { GetCurrentThreadId() };
                tracing::info!(thread = id, ?before, ?after, "{SWITCH}: a thread of the title's at highest is set (macOS's priority, base and current)");
            }
            Some(had) if had == fixed => {
                AGAIN.fetch_add(1, Relaxed);
            }
            _ => {}
        }
        Some(fixed)
    }

    /// The line, at most every 5 s.
    fn line() {
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        let Ok(mut last) = LAST.try_lock() else { return };
        if last.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(5) {
            return;
        }
        *last = Some(Instant::now());
        drop(last);
        let [a, b] = LOOKS.each_ref().map(|half| half.each_ref().map(|n| n.swap(0, Relaxed)));
        tracing::info!(
            "{SWITCH} (5 s): threads set so far {}; at 40, timeshared: looks {}, below it {}; at 41: looks {}, below it {}; set again {}, refused by macOS {}",
            THREADS.load(Relaxed),
            a[0],
            a[1],
            b[0],
            b[1],
            AGAIN.swap(0, Relaxed),
            REFUSED.swap(0, Relaxed)
        );
    }
}

#[cfg(windows)]
pub(crate) fn module() -> crate::HleModule {
    use crate::hle_export;
    use host::WaitForSingleObject;
    crate::HleModule {
        name: "pool_fixed",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-synch-*"],
        exports: vec![hle_export!(WaitForSingleObject)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_alone_turns_it_on() {
        for off in [None, Some(""), Some(" 0 ")] {
            assert_eq!(named(off), Ok(false), "{off:?}");
        }
        assert_eq!(named(Some(" fixed")), Ok(true));
        for bad in ["1", "41", "high"] {
            assert_eq!(named(Some(bad)), Err(()), "{bad}");
        }
    }

    /// The first wait, every 256th, and the first after a turn; a thread that is none of the pool's does not look for a turn.
    #[test]
    fn a_thread_looks_seldom_and_at_a_turn() {
        assert!(looks(0, None, true) && looks(EVERY, Some(true), true) && looks(5, Some(false), true) && looks(5, Some(true), false));
        assert!(!looks(1, Some(true), true) && !looks(1, None, true) && !looks(EVERY - 1, None, false));
        assert_eq!([level(false), level(true)], [40, 41]);
    }

    /// Under Wine: a wait through the import gives the host's result and leaves the last error, whichever thread calls.
    #[cfg(windows)]
    #[test]
    fn a_wait_is_the_hosts() {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, SetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
        halves(); // (as `on` reads it before the first wait)
        // SAFETY: an event of our own, closed once.
        unsafe {
            let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
            assert!(!event.is_null());
            SetLastError(1234);
            assert_eq!(host::WaitForSingleObject(event, 0), WAIT_TIMEOUT);
            assert_eq!(GetLastError(), 1234);
            SetEvent(event);
            assert_eq!(host::WaitForSingleObject(event, 1000), WAIT_OBJECT_0);
            CloseHandle(event);
        }
    }

    /// Under Wine with the bridge: what macOS has for a thread the title sets to highest: 40, from its first wait 41,
    /// again 41 after the title set it once more; what the title asks where it asks another; nothing of a thread it
    /// never set.
    #[cfg(windows)]
    #[test]
    fn a_thread_the_title_sets_to_highest_gets_41() {
        use crate::modules::priority::SetThreadPriority as titles;
        use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentThread};
        let name = "a_thread_the_title_sets_to_highest_gets_41";
        if victory_gpu::metal_thread_port().is_none() || halves() {
            println!("SKIPPED {name}: needs the Metal bridge, and no VICTORY_METAL_AB=pool");
            return;
        }
        let run = |asked: bool| {
            std::thread::spawn(move || {
                // SAFETY: plain calls on this thread and on an event of its own, kept to the process's end.
                let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) } as usize;
                let waits = |n: u32| (0..n).for_each(|_| drop(host::WaitForSingleObject(event as *mut _, 0)));
                let ask = |level: i32| assert_ne!(titles(unsafe { GetCurrentThread() }, level), 0);
                let mac = || victory_gpu::metal_thread_mac_priority().unwrap()[0];
                if !asked {
                    waits(2 * EVERY);
                    assert_eq!(mac(), 31, "{name}: a thread the title never set");
                    return;
                }
                ask(2);
                assert_eq!(mac(), 40, "{name}: as the title sets it");
                waits(1);
                assert_eq!(mac(), 41, "{name}: at its first wait");
                ask(2);
                assert_eq!(mac(), 40, "{name}: set once more");
                waits(EVERY);
                assert_eq!(mac(), 41, "{name}: within {EVERY} waits");
                ask(1);
                waits(2 * EVERY);
                assert_eq!(mac(), 36, "{name}: another level");
                ask(0);
                waits(2 * EVERY);
                assert_eq!(mac(), 31, "{name}: normal");
            })
            .join()
            .unwrap();
        };
        run(true);
        run(false);
        println!("RAN {name}");
    }
}
