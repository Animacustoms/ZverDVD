//! The state the parts of the mode share: each writes its own here and reads
//! the others' here.
//!
//! - The device ([`super::core`]): whether it is in the mapper, and the
//!   mapper's lock.
//! - The gain of the minigames' mouse (`VICTORY_MINIGAME_MOUSE_GAIN`).
//! - The player's state ([`super::playerstate`]).
//!
//! The mouse itself is [`super::input`]'s. From larp-macos
//! (`crates/larp-hle/src/input_state.rs`, GPL-3.0-or-later).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError};

static ATTACHED: AtomicBool = AtomicBool::new(false);
static MAPPER_UPDATES: AtomicU64 = AtomicU64::new(0);
static LOCK_FN: AtomicUsize = AtomicUsize::new(0);
static UNLOCK_FN: AtomicUsize = AtomicUsize::new(0);
static MAPPER_LOCK: AtomicUsize = AtomicUsize::new(0);

/// The title's keyboard and mouse device is in its mapper.
pub(crate) fn keyboard_attached() -> bool {
    ATTACHED.load(Ordering::Relaxed)
}

pub(crate) fn set_keyboard_attached(on: bool) {
    ATTACHED.store(on, Ordering::Release);
}

/// The mapper updates once more.
pub(crate) fn note_mapper_update() {
    MAPPER_UPDATES.fetch_add(1, Ordering::Relaxed);
}

/// The updates of the mapper so far.
pub(crate) fn mapper_updates() -> u64 {
    MAPPER_UPDATES.load(Ordering::Relaxed)
}

type LockFn = unsafe extern "C" fn(usize);

/// The title's lock functions and the mapper's lock, once their bytes were
/// compared (`super::core::PART`).
pub(crate) fn set_mapper_lock(lock: usize, unlock: usize, mapper_lock: usize) {
    LOCK_FN.store(lock, Ordering::Relaxed);
    UNLOCK_FN.store(unlock, Ordering::Relaxed);
    MAPPER_LOCK.store(mapper_lock, Ordering::Release);
}

/// Gives the title's lock back, also when a panic goes past.
struct Unlock {
    unlock: LockFn,
    at: usize,
}

impl Drop for Unlock {
    fn drop(&mut self) {
        // SAFETY: the title's unlock function (its bytes were compared) with
        // the lock this thread took in `with_mapper_lock`.
        unsafe { (self.unlock)(self.at) };
    }
}

/// Runs `f` with the mapper's lock held (the title's own, recursive);
/// `None`: the lock is not known, as the mode is off.
pub(crate) fn with_mapper_lock<R>(f: impl FnOnce() -> R) -> Option<R> {
    let at = MAPPER_LOCK.load(Ordering::Acquire);
    if at == 0 {
        return None;
    }
    // SAFETY: the title's lock functions, whose bytes were compared before
    // `set_mapper_lock`.
    let (lock, unlock) = unsafe {
        (
            std::mem::transmute::<usize, LockFn>(LOCK_FN.load(Ordering::Relaxed)),
            std::mem::transmute::<usize, LockFn>(UNLOCK_FN.load(Ordering::Relaxed)),
        )
    };
    // SAFETY: the title's lock object inside the image; `Unlock` gives it back.
    unsafe { lock(at) };
    let _held = Unlock { unlock, at };
    Some(f())
}

/// The title's action bindings: read by the camera (`super::mouselook`), made
/// again by a compile of ours. The mapper's lock is not taken for that: what
/// the title holds or waits for on the camera's thread is not known, so
/// neither side ever waits for the other.
static BINDINGS: RwLock<()> = RwLock::new(());

/// Held while a thread other than the mapper's reads the action bindings.
pub(crate) struct ReadBindings(#[allow(dead_code)] RwLockReadGuard<'static, ()>);

/// `None`: they are being made again now, nobody may read them.
pub(crate) fn read_bindings() -> Option<ReadBindings> {
    match BINDINGS.try_read() {
        Ok(held) => Some(ReadBindings(held)),
        Err(TryLockError::Poisoned(e)) => Some(ReadBindings(e.into_inner())),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// Held from a compile of ours to the end of the update that makes the
/// bindings again. `None`: somebody reads them now, the compile can wait.
pub(crate) fn change_bindings() -> Option<RwLockWriteGuard<'static, ()>> {
    match BINDINGS.try_write() {
        Ok(held) => Some(held),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// How much the mouse counts in a minigame, and as the centred stick.
pub(crate) fn minigame_mouse_gain() -> f32 {
    static GAIN: LazyLock<f32> = LazyLock::new(|| {
        super::switch::number::<f32>("VICTORY_MINIGAME_MOUSE_GAIN")
            .filter(|g| g.is_finite())
            .map_or(1.0, |g| g.clamp(0.1, 50.0))
    });
    *GAIN
}

static PLAYER_BITS: AtomicU32 = AtomicU32::new(0);
/// The player has a weapon chosen.
pub(crate) const ARMED: u32 = 1 << 0;

pub(crate) fn player_bits() -> u32 {
    PLAYER_BITS.load(Ordering::Relaxed)
}

pub(crate) fn set_player_bits(bits: u32) {
    PLAYER_BITS.store(bits, Ordering::Relaxed);
}
