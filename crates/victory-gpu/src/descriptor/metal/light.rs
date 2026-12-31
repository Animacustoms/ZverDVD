//! mac: `VICTORY_SLOT_LIGHT=1|check` (off by default; needs `VICTORY_SLOT_DIRECT=1`): a slot made from its record's words is
//! written with its nine words and no more.
//!
//! A slot of a constant buffer view, or of a plain buffer's, that a wrap holds whole names no texture. The usual writing
//! ([`super::MetalHeap::write_made_in_stripe`]) serves every kind of slot: such a one is first put together as what any slot
//! may be, some 200 bytes most of which are "none", handed on, taken apart, and asked for a texture, a depth texture, a copy
//! back, a mip handle, a view to let go. Here what the record gave ([`super::direct::Plain`]) goes to the slot at once.
//!
//! What is written is the same, in the same order: the stand-in and the wrap (by which a wrap's release finds the slot), the
//! texture's resource and the mip handle's texture (none), the entry, the address words, the stride, and the key last. So
//! are the pin, the naming of the pages and the note of the wrap's use. A slot that held a texture, a depth texture or a
//! copy back, or has an entry the GPU has yet to write, goes the usual way.
//!
//! `=check`: the slots are made as without the switch; before, for one in [`ONE_IN`] of a thread's, this writing is done to
//! a copy of the slot, and the copy is compared with the slot after. (Never for a slot `VICTORY_TABLE_REPEATS=1` times: one
//! run gives the check and where a slot's time goes.) With `VICTORY_METAL_AB=slot_light` half B alone writes light.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::direct::{self, Plain};
use super::{Entry, FORGOTTEN_KEY, MetalHeap, write_entry};
use crate::table_repeats::{self, Parts, part};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    On,
    Halves,
    Check,
}

/// What a slot made now does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Now {
    Off,
    On,
    Check,
}

fn mode_of(value: Option<&str>, ab: Option<&str>) -> Mode {
    match value.map(str::trim) {
        Some("1") if ab.is_some_and(|ab| ab.trim() == "slot_light") => Mode::Halves,
        Some("1") => Mode::On,
        Some("check") => Mode::Check,
        _ => Mode::Off,
    }
}

/// Tests set the mode for the process (0: the environment's; 1: on, 2: check).
pub(super) static TEST_MODE: AtomicU8 = AtomicU8::new(0);

fn mode() -> Mode {
    if cfg!(test) {
        match TEST_MODE.load(Ordering::Relaxed) {
            1 => return Mode::On,
            2 => return Mode::Check,
            _ => {}
        }
    }
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let ab = std::env::var("VICTORY_METAL_AB").ok();
        let mode = mode_of(std::env::var("VICTORY_SLOT_LIGHT").ok().as_deref(), ab.as_deref());
        match mode {
            Mode::Off => {
                if ab.is_some_and(|ab| ab.trim() == "slot_light") {
                    tracing::warn!("VICTORY_METAL_AB=slot_light does nothing: its switch (VICTORY_SLOT_LIGHT=1) is off, or =check, which has no halves");
                }
            }
            _ if direct::mode() != direct::Mode::On => {
                tracing::warn!("VICTORY_SLOT_LIGHT does nothing without VICTORY_SLOT_DIRECT=1");
                return Mode::Off;
            }
            _ => tracing::info!(?mode, "VICTORY_SLOT_LIGHT: slots made from their records' words are written with their own words alone (the \"slots written light\" line)"),
        }
        mode
    })
}

#[inline]
pub(super) fn now() -> Now {
    match mode() {
        Mode::Off => Now::Off,
        Mode::On => Now::On,
        Mode::Halves if crate::frame::half_b(crate::frame::current()) => Now::On,
        Mode::Halves => Now::Off,
        Mode::Check => Now::Check,
    }
}

pub(super) fn on() -> bool {
    mode() != Mode::Off
}

/// With the check one slot in this many of a thread's is compared (in tests every one).
const ONE_IN: u32 = 8;

/// The check: whether the thread's next slot is compared.
pub(super) fn compares() -> bool {
    thread_local! {
        static MET: Cell<u32> = const { Cell::new(0) };
    }
    let met = MET.get();
    MET.set(met.wrapping_add(1));
    cfg!(test) || met.is_multiple_of(ONE_IN)
}

/// Since the last line: slots written light (with the check: compared), slots that held more, slots that differed, slots
/// marked to be made again before they were compared.
static SAID: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

thread_local! {
    /// The first two, of this thread, not poured out yet.
    static OWN: Cell<[u64; 2]> = const { Cell::new([0; 2]) };
}

/// A slot goes this way, or held more than such a slot does.
#[inline]
pub(super) fn count(light: bool) {
    OWN.with(|own| {
        let mut counts = own.get();
        counts[usize::from(!light)] += 1;
        own.set(counts);
    });
}

/// The thread's counts go into the shared ones (`super::CountsPoured`).
pub(super) fn pour() {
    for (shared, n) in SAID.iter().zip(OWN.replace([0; 2])) {
        if n != 0 {
            shared.fetch_add(n, Ordering::Relaxed);
        }
    }
}

pub(super) fn take() -> [u64; 4] {
    SAID.each_ref().map(|n| n.swap(0, Ordering::Relaxed))
}

/// The line for every frame summary, over its `frames` frames; `None` without the switch.
pub(crate) fn line(frames: f64) -> Option<String> {
    let mode = mode();
    (mode != Mode::Off).then(|| text(mode, frames.max(1.0), take()))
}

fn text(mode: Mode, frames: f64, [light, more, wrong, marked]: [u64; 4]) -> String {
    let (value, what) = match mode {
        Mode::Check => ("check, one in 8", "worked out light, written the usual way and compared"),
        Mode::Halves => ("1, VICTORY_METAL_AB=slot_light: half B alone", "written with their own words alone"),
        _ => ("1", "written with their own words alone"),
    };
    let check = if mode == Mode::Check { format!("; {wrong} of them not the same (0 expected), {marked} marked meanwhile to be made again (no fault)") } else { String::new() };
    format!(
        "slots written light (VICTORY_SLOT_LIGHT={value}): {:.0} a frame {what}, {:.0} left to the usual writing, as the slot held a texture or waits for the GPU{check}",
        light as f64 / frames,
        more as f64 / frames
    )
}

/// All that is written of such a slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Held {
    pub(super) entry: Entry,
    pub(super) words: [u32; 4],
    pub(super) stride: u32,
    pub(super) key: u64,
    pub(super) wrap: u64,
    pub(super) null_view: u64,
    /// (0 where the heap keeps none.)
    pub(super) root: u64,
    pub(super) mip: u64,
}

/// Where it is written: a slot's places, or a copy's.
pub(super) struct Places<'a> {
    entry: *mut Entry,
    words: *mut [u32; 4],
    stride: *mut u32,
    key: &'a AtomicU64,
    wrap: &'a AtomicU64,
    null_view: &'a AtomicU64,
    root: Option<&'a AtomicU64>,
    mip: Option<&'a AtomicU64>,
}

impl Places<'_> {
    /// Writes what record `key` gave, `plain`: as the usual writing does, in its order.
    ///
    /// # Safety
    /// The places are of one slot, writable and its own, and nobody else writes them meanwhile (the slot's stripe is held).
    #[inline(always)]
    pub(super) unsafe fn write(&self, key: u64, plain: &Plain, parts: &mut Option<Parts>) {
        self.null_view.store(plain.stand, Ordering::Relaxed);
        self.wrap.store(plain.wrap_id, Ordering::Relaxed);
        if let Some(root) = self.root {
            root.store(0, Ordering::Relaxed);
        }
        if let Some(mip) = self.mip {
            mip.store(0, Ordering::Relaxed);
        }
        part(parts, table_repeats::SIDE);
        // SAFETY: the caller's.
        unsafe { write_entry(self.entry, plain.entry()) };
        part(parts, table_repeats::ENTRY);
        #[cfg(test)]
        super::stall_point();
        // SAFETY: the caller's.
        unsafe {
            self.words.write(plain.words);
            self.stride.write_volatile(plain.stride);
        }
        part(parts, table_repeats::TABLES);
        self.key.store(key, Ordering::Release);
        part(parts, table_repeats::KEY);
    }

    /// What is there now.
    ///
    /// # Safety
    /// As for [`Self::write`].
    pub(super) unsafe fn read(&self) -> Held {
        let of = |a: Option<&AtomicU64>| a.map_or(0, |a| a.load(Ordering::Relaxed));
        // SAFETY: the caller's.
        let (entry, words, stride) = unsafe { (self.entry.read(), self.words.read(), self.stride.read()) };
        Held {
            entry,
            words,
            stride,
            key: self.key.load(Ordering::Acquire),
            wrap: self.wrap.load(Ordering::Relaxed),
            null_view: self.null_view.load(Ordering::Relaxed),
            root: of(self.root),
            mip: of(self.mip),
        }
    }

    /// The check: what [`Self::write`] would make of the slot, written to a copy of it.
    ///
    /// # Safety
    /// As for [`Self::write`].
    pub(super) unsafe fn worked_out(&self, key: u64, plain: &Plain) -> Held {
        // SAFETY: the caller's.
        let mut held = unsafe { self.read() };
        let [k, wrap, null_view, root, mip] = [held.key, held.wrap, held.null_view, held.root, held.mip].map(AtomicU64::new);
        let copy = Places {
            entry: &raw mut held.entry,
            words: &raw mut held.words,
            stride: &raw mut held.stride,
            key: &k,
            wrap: &wrap,
            null_view: &null_view,
            root: self.root.map(|_| &root),
            mip: self.mip.map(|_| &mip),
        };
        // SAFETY: the copy's places are this function's own.
        unsafe {
            copy.write(key, plain, &mut None);
            copy.read()
        }
    }
}

impl MetalHeap {
    /// Slot `index`'s places, if it is a view heap's with its tables, holds nothing beside its words and waits for no entry
    /// of the GPU's. The caller holds `BUILDING.read()` and the slot's stripe; `index` is one of the heap's.
    #[inline]
    pub(super) fn light_places(&self, index: u32) -> Option<Places<'_>> {
        let (Some((_, addresses, _)), Some(strides)) = (&self.memory, &self.strides) else { return None };
        if self.sampler {
            return None;
        }
        let i = index as usize;
        let more = self.tex_bits[i >> 6].load(Ordering::Relaxed)
            | self.depth_bits[i >> 6].load(Ordering::Relaxed)
            | self.texback_bits[i >> 6].load(Ordering::Relaxed)
            | self.late_bits[i >> 6].load(Ordering::Acquire);
        if more & 1 << (i & 63) != 0 {
            return None;
        }
        Some(Places {
            // (Inside the entries and the tables, which hold 16 bytes and a dword per slot.)
            entry: self.entries.wrapping_add(i),
            words: addresses.at.cast::<[u32; 4]>().wrapping_add(i),
            stride: strides.at.cast::<u32>().wrapping_add(i),
            key: &self.keys[i],
            wrap: &self.slot_wraps[i],
            null_view: &self.slot_nulls[i],
            root: self.slot_tex_root.as_ref().map(|roots| &roots[i]),
            mip: self.slot_mip_idents.get(i),
        })
    }
}

/// The check: what this way worked out for the slot of record `key` (its words, and the use of the wrap to note), against what
/// the usual way made of it. (`rest`: the usual way had something to let go.) Whether the use is to be noted yet may change
/// between the two, as other threads note theirs of the same chunk: only two that name other uses differ. And a wrap that
/// comes marks slots that waited for its pages to be made again, without their stripe, by a list that may be old: a slot
/// whose key alone is that mark is counted apart.
pub(super) fn compare(key: u64, light: (Held, Option<(u64, u32)>), usual: (Held, Option<(u64, u32)>), rest: bool) {
    let other_use = matches!((light.1, usual.1), (Some(a), Some(b)) if a != b);
    let marked = usual.0.key == FORGOTTEN_KEY && light.0.key != FORGOTTEN_KEY;
    let usual_as_written = if marked { Held { key: light.0.key, ..usual.0 } } else { usual.0 };
    if light.0 == usual_as_written && !other_use && !rest {
        if marked {
            SAID[3].fetch_add(1, Ordering::Relaxed);
        }
        return;
    }
    static LINES: AtomicU64 = AtomicU64::new(0);
    SAID[2].fetch_add(1, Ordering::Relaxed);
    if LINES.fetch_add(1, Ordering::Relaxed) < 8 {
        tracing::warn!(key = format_args!("{key:#x}"), ?light, ?usual, rest, "VICTORY_SLOT_LIGHT=check: a slot written the usual way is not what the light writing gives");
    }
}

#[cfg(test)]
mod tests;
