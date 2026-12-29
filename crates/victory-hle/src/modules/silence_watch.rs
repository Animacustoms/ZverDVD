//! mac (`VICTORY_SILENCE_WATCH=1`, off by default; log only): the title's waits of its frame thread, for
//! `victory_gpu::silence`, whose line says what that thread did between a Present and the next submission.
//!
//! With the switch the title's imports of `WaitForSingleObject`, `WaitForSingleObjectEx`, `WaitForMultipleObjects`,
//! `SetEvent` and `ReleaseSemaphore` are this module's, as [`super::event_watch`] takes them. Each calls the host's function
//! with the title's own arguments and gives back its result and its last error. A wait is timed only on the frame thread
//! in a silence; a signal names its thread only if that waits for the object just then. `Sleep` is timed where
//! [`super::sleep_direct`] has it.
//!
//! Off beside the four others that take the same imports, and says so.
#![allow(non_snake_case)]

use std::sync::OnceLock;

use victory_gpu::silence::SWITCH;

/// The switch, and nothing else that takes the same imports; read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if !victory_gpu::silence::on() {
            return false;
        }
        if super::pool_wait::on() || super::event_watch::on() || super::wait_lag::on() || super::pool_fixed::on() {
            tracing::warn!(
                "{SWITCH}: the frame thread's waits for objects are not seen (they are in the line's rest): VICTORY_POOL_WAIT, VICTORY_POOL_PRIORITY=fixed, \
                 VICTORY_SLEEP_DIRECT=waits or the event watch takes the same calls of the title"
            );
            return false;
        }
        tracing::info!("{SWITCH}: a line for every 60 ms and more between a Present and the next submission: what the title's frame thread did, and whom it waited for");
        true
    })
}

#[cfg(windows)]
mod host {
    use std::ffi::c_void;

    use victory_gpu::silence::{self, CALLERS, Kind};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading as threading;
    use windows_sys::core::BOOL;

    use super::super::wait_lag::LastError;

    fn callers() -> [usize; CALLERS] {
        let all = super::super::event_watch::title_callers();
        std::array::from_fn(|i| all.get(i).copied().unwrap_or(0))
    }

    /// The host's `wait` for `object`, timed on the frame thread in a silence. (A wait of 0 ms only asks.)
    fn timed(object: usize, ms: u32, wait: impl FnOnce() -> u32) -> u32 {
        if ms == 0 || !silence::mine() {
            return wait();
        }
        let began = silence::waits(Kind::Object, object);
        let result = wait();
        let _kept = LastError::keep();
        silence::waited(Kind::Object, began, callers);
        result
    }

    pub(super) extern "system" fn WaitForSingleObject(handle: HANDLE, ms: u32) -> u32 {
        // SAFETY: the title's own arguments, to the host's function.
        timed(handle as usize, ms, || unsafe { threading::WaitForSingleObject(handle, ms) })
    }

    pub(super) extern "system" fn WaitForSingleObjectEx(handle: HANDLE, ms: u32, alertable: BOOL) -> u32 {
        // SAFETY: as above.
        timed(handle as usize, ms, || unsafe { threading::WaitForSingleObjectEx(handle, ms, alertable) })
    }

    /// (Of several objects none is watched: who ended the wait is not said.)
    pub(super) extern "system" fn WaitForMultipleObjects(count: u32, handles: *const *mut c_void, all: BOOL, ms: u32) -> u32 {
        // SAFETY: as above.
        timed(0, ms, || unsafe { threading::WaitForMultipleObjects(count, handles, all, ms) })
    }

    /// (The title's last error stays as it was: the walk of the stack is ours.)
    fn signals(handle: HANDLE) {
        silence::signals(handle as usize, || {
            let _kept = LastError::keep();
            callers()
        });
    }

    pub(super) extern "system" fn SetEvent(handle: HANDLE) -> BOOL {
        signals(handle);
        // SAFETY: the title's own argument, to the host's function.
        unsafe { threading::SetEvent(handle) }
    }

    pub(super) extern "system" fn ReleaseSemaphore(handle: HANDLE, count: i32, previous: *mut i32) -> BOOL {
        signals(handle);
        // SAFETY: the title's own arguments, to the host's function.
        unsafe { threading::ReleaseSemaphore(handle, count, previous) }
    }
}

#[cfg(windows)]
pub(crate) fn module() -> crate::HleModule {
    use crate::hle_export;
    use host::{ReleaseSemaphore, SetEvent, WaitForMultipleObjects, WaitForSingleObject, WaitForSingleObjectEx};
    crate::HleModule {
        name: "silence_watch",
        dlls: &["kernel32.dll", "kernelbase.dll", "api-ms-win-core-synch-*"],
        exports: vec![
            hle_export!(WaitForSingleObject),
            hle_export!(WaitForSingleObjectEx),
            hle_export!(WaitForMultipleObjects),
            hle_export!(SetEvent),
            hle_export!(ReleaseSemaphore),
        ],
    }
}
