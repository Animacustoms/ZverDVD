//! mac: `VICTORY_SLOT_TEXTURES=1` (off by default): a slot whose record names a read-only view of a title texture is written
//! from what that record was made before.
//!
//! The usual way pins the view, looks for the title's resource, for its texture and for the texture's view, and works the
//! entry and the words out, for every slot the title copies the record to. Here each thread keeps what its last records gave
//! ([`PLACES`] of them), and writes the next slot of the same record from it, with the book-keeping of every other slot
//! ([`super::MetalHeap::write_made_in_stripe`]).
//!
//! **What must not happen is a slot that names another texture than the usual way would give it.** A record's words name one
//! view for good (a shape's number is never given to another shape, an entry of the view table that comes back has a new
//! generation, which is part of the key), and the view names one resource, one description and one key among the Metal
//! textures. What can change is asked at every use, under the slot's lock ([`usable`]):
//!
//! - the texture was let go, replaced by one with more usage, or taken out as one of an earlier placement of the render
//!   targets' pool: `MetalTexture::still_found`. It is held weakly: what is kept here keeps no texture alive;
//! - it was promoted (`VICTORY_METAL_RT_LAZY_USAGE`): the same. A promotion that comes after the asking finds the slot, as it
//!   finds one made the usual way: the slot's lock is held from the asking to the writing (`super::repoint`);
//! - the title released the view's resource: the record is spent, and the usual way leaves such a slot unwritten
//!   ([`spent`]). What is kept is kept while the view's pin holds the resource, so a release cannot fall before it.
//!
//! Not kept, and left to the usual way:
//!
//! - views shaders write (making one marks the texture and may promote it), views of mip handles, whose texture changes under
//!   them, and views that gave no texture;
//! - placed views whose resource is not told by the address and the shape alone: with `VICTORY_PLACED_TWIN=1` one of automatic
//!   layout goes to whatever texture the title writes at that address, and that comes and goes
//!   (`crate::resource::placed_alone`).
//!
//! `=check`: every such slot is worked out so, made the usual way and compared; differences are counted and the first said.
//! `VICTORY_METAL_AB=slot_textures` with `=1`: in every other 64 frames.
//!
//! After the idea of HybridMac's `WINMAC_METAL_VIEW_CACHE` and `WINMAC_METAL_PLACED_CACHE`
//! (`crates/winmac-gpu/src/descriptor/metal.rs` and `run.rs`, GPL-3.0-or-later). Not theirs: one table by thread and not
//! two shared ones, the texture that says itself that it is no longer found, the twins, and the check.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use super::{Entry, MadeSlot, SlotMeta};
use crate::descriptor::{View, inline};
use crate::metal::texture::MetalTexture;
use crate::metal::upload_stats::kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    On,
    /// On in half B of `VICTORY_METAL_AB=slot_textures`.
    Halves,
    Check,
}

fn mode_of(value: Option<&str>, ab: Option<&str>) -> Mode {
    match (value.map(str::trim), ab.map(str::trim)) {
        (Some("check"), _) => Mode::Check,
        (Some("1"), Some("slot_textures")) => Mode::Halves,
        (Some("1"), _) => Mode::On,
        _ => Mode::Off,
    }
}

#[cfg(test)]
thread_local! {
    static FORCED: Cell<Option<Mode>> = const { Cell::new(None) };
}

fn mode() -> Mode {
    #[cfg(test)]
    if let Some(mode) = FORCED.get() {
        return mode;
    }
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let (value, ab) = (std::env::var("VICTORY_SLOT_TEXTURES").ok(), std::env::var("VICTORY_METAL_AB").ok());
        let mode = mode_of(value.as_deref(), ab.as_deref());
        match mode {
            Mode::Off if value.as_deref().is_some_and(|v| !matches!(v.trim(), "" | "0")) => {
                tracing::warn!(?value, "VICTORY_SLOT_TEXTURES is 1 or check: it does nothing");
            }
            Mode::Off if ab.is_some_and(|ab| ab.trim() == "slot_textures") => {
                tracing::warn!("VICTORY_METAL_AB=slot_textures does nothing: its switch (VICTORY_SLOT_TEXTURES=1) is off");
            }
            Mode::Off => {}
            _ => tracing::info!(
                ?mode,
                "VICTORY_SLOT_TEXTURES: slots of texture views are written from what their records were made before \
                 (the \"kept textures\" line after the frame summary)"
            ),
        }
        mode
    })
}

/// What a slot of a texture view does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Now {
    Off,
    On,
    Check,
}

#[inline]
pub(super) fn now() -> Now {
    match mode() {
        Mode::Off => Now::Off,
        Mode::On => Now::On,
        Mode::Check => Now::Check,
        Mode::Halves if crate::frame::half_b(crate::frame::current()) => Now::On,
        Mode::Halves => Now::Off,
    }
}

/// How many entries of the view table were let go, by the entry's number modulo this many: another entry's step costs a
/// making, never a wrong slot.
const SPENT: usize = 4096;
static SPENT_BY: [AtomicU32; SPENT] = [const { AtomicU32::new(0) }; SPENT];

fn spent(index: u32) -> u32 {
    SPENT_BY[index as usize & (SPENT - 1)].load(Ordering::Acquire)
}

/// Entry `index` of the view table is let go (`crate::descriptor::forget`: its resource is released).
pub(super) fn forget(index: u32) {
    SPENT_BY[index as usize & (SPENT - 1)].fetch_add(1, Ordering::AcqRel);
}

/// What a record was made.
struct Kept {
    /// The record: generation << 32 | index (0: nothing kept here).
    key: u64,
    entry: Entry,
    words: [u32; 4],
    stride: u32,
    /// [`spent`] of the record's entry, of a record of the view table.
    spent: u32,
    /// The title's resource (`SlotMeta::tex_root`).
    root: u64,
    /// The texture the entry views, and whether it has depth or stencil (`SlotMeta::depth`).
    texture: Weak<MetalTexture>,
    depth: bool,
    /// The level the view begins with (`SlotMeta::tex_level`).
    level: u8,
}

/// Records a thread keeps, each in the one place its key has.
const PLACES: usize = 8192;

fn place(key: u64) -> usize {
    (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as usize & (PLACES - 1)
}

thread_local! {
    /// Empty until the thread keeps its first.
    static KEPT: RefCell<Vec<Option<Kept>>> = const { RefCell::new(Vec::new()) };
}

/// The texture of `kept`, if the usual way would still give it for the record.
fn usable(kept: &Kept) -> Option<Arc<MetalTexture>> {
    if inline::kind((kept.key >> 32) as u32) == 0 && spent(kept.key as u32) != kept.spent {
        return None;
    }
    kept.texture.upgrade().filter(|t| t.still_found())
}

/// The slot of record `key` from what it was made before, for a view heap with its address and stride tables; `BUILDING`
/// and the slot's stripe lock are held until it is written.
pub(super) fn slot(key: u64) -> Option<MadeSlot> {
    let found = KEPT.with_borrow_mut(|kept| {
        let place = kept.get_mut(place(key))?;
        let one = place.as_ref().filter(|one| one.key == key)?;
        let Some(texture) = usable(one) else {
            *place = None;
            return Some(None);
        };
        Some(Some((one.entry, one.words, one.stride, one.root, (one.depth, one.level), texture)))
    });
    let Some((entry, words, stride, root, (depth, tex_level), texture)) = found? else {
        count(STALE);
        return None;
    };
    let meta = SlotMeta {
        depth: depth.then(|| (texture.clone(), false)),
        // (As the usual way: a target's slot holds it with `VICTORY_METAL_TARGET_EVICT`.)
        texture: (!texture.target || crate::metal::texture::dead_targets::on()).then(|| texture.clone()),
        viewed: Some(texture),
        tex_root: root,
        tex_level,
        kind: kind::TEXTURE,
        ..SlotMeta::default()
    };
    Some(MadeSlot { entry, meta, words, stride, has_view: true, epoch_before: 0 })
}

/// Whether what `view` names is told by its record for as long as the record is not spent; `pinned`: its resource is held.
fn lasts(view: &View, pinned: bool) -> bool {
    match view {
        View::Shader(resource, _) => *resource != 0 && pinned,
        View::Placed(false, resource, _) => resource[0] != 1 && crate::resource::placed_alone(resource),
        _ => false,
    }
}

/// Record `key` was just made `slot` the usual way from `view`: kept, if it may be. The view's pin is still held.
pub(super) fn keep(key: u64, view: &View, pinned: bool, slot: &MadeSlot) {
    let meta = &slot.meta;
    let Some(texture) = meta.viewed.as_ref().filter(|_| meta.kind == kind::TEXTURE) else { return };
    let alone = (meta.wrap_id, meta.wrap_handle, meta.null_view, meta.missed_va) == (0, 0, 0, 0)
        && meta.texback.is_none()
        && meta.named.is_none()
        && meta.unkept == 0
        && !meta.mip
        && !meta.mip_null
        && slot.has_view
        && slot.entry.view != 0;
    if key == 0 || !alone || !lasts(view, pinned) {
        count(LEFT);
        return;
    }
    let one = Kept {
        key,
        entry: slot.entry,
        words: slot.words,
        stride: slot.stride,
        spent: spent(key as u32),
        root: meta.tex_root,
        texture: Arc::downgrade(texture),
        depth: meta.depth.is_some(),
        level: meta.tex_level,
    };
    KEPT.with_borrow_mut(|kept| {
        if kept.is_empty() {
            kept.resize_with(PLACES, || None);
        }
        kept[place(key)] = Some(one);
    });
    count(MADE);
}

const FOUND: usize = 0;
const MADE: usize = 1;
const STALE: usize = 2;
const LEFT: usize = 3;
const COUNTS: usize = 4;
/// Since the last [`log`]: slots written from what was kept; made the usual way and kept; found kept and no longer good;
/// read-only texture views made and not to be kept.
static SAID: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// With the check: slots compared and those that differed since the last line, those that differed since the start, and
/// those the usual way did not come to make.
static CHECKED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

thread_local! {
    /// `VICTORY_SLOT_COUNT_LOCAL=1`: this thread's, not poured out yet.
    static LOCAL: Cell<[u64; COUNTS]> = const { Cell::new([0; COUNTS]) };
    /// The check: what was worked out for the slots this thread is about to make the usual way.
    static EXPECTED: RefCell<Vec<(u64, MadeSlot)>> = const { RefCell::new(Vec::new()) };
}

fn count(what: usize) {
    if super::count_local() {
        LOCAL.with(|c| {
            let mut counts = c.get();
            counts[what] += 1;
            c.set(counts);
        });
    } else {
        SAID[what].fetch_add(1, Ordering::Relaxed);
    }
}

/// A slot was written from what was kept.
pub(super) fn found() {
    count(FOUND);
}

/// The thread's counts go into the shared ones (`super::CountsPoured`).
pub(super) fn pour() {
    for (shared, n) in SAID.iter().zip(LOCAL.with(|c| c.replace([0; COUNTS]))) {
        if n != 0 {
            shared.fetch_add(n, Ordering::Relaxed);
        }
    }
}

/// The check: the slot of record `key` is made the usual way next, on this thread.
pub(super) fn expect(key: u64, slot: MadeSlot) {
    EXPECTED.with_borrow_mut(|e| e.push((key, slot)));
}

/// The check: the slot of record `key` was just made the usual way as `usual`.
pub(super) fn check(key: u64, usual: &MadeSlot) {
    let Some((_, kept)) = EXPECTED.with_borrow_mut(|e| e.iter().position(|x| x.0 == key).map(|i| e.swap_remove(i))) else { return };
    CHECKED[0].fetch_add(1, Ordering::Relaxed);
    let one_texture = match (&kept.meta.viewed, &usual.meta.viewed) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    };
    if one_texture && super::direct::same(&kept, usual) {
        return;
    }
    CHECKED[1].fetch_add(1, Ordering::Relaxed);
    if CHECKED[2].fetch_add(1, Ordering::Relaxed) < 8 {
        tracing::warn!(
            key = format_args!("{key:#x}"),
            one_texture,
            kept = ?(kept.entry, kept.words, kept.stride, kept.meta.tex_root),
            usual = ?(usual.entry, usual.words, usual.stride, usual.meta.tex_root, usual.meta.kind, usual.has_view),
            "VICTORY_SLOT_TEXTURES=check: a texture's slot made the usual way is not what was kept of its record"
        );
    }
}

/// The slots this thread expected of the usual way are all made: one it did not come to make was not compared.
pub(super) fn all_made() {
    let unmet = EXPECTED.with_borrow_mut(|e| if e.is_empty() { 0 } else { std::mem::take(e).len() });
    if unmet != 0 {
        CHECKED[3].fetch_add(unmet as u64, Ordering::Relaxed);
    }
}

fn text(mode: Mode, frames: f64, in_b: u64, counts: [u64; COUNTS], checked: [u64; 4]) -> String {
    let (setting, over) = match mode {
        Mode::Halves => (format!("=1, VICTORY_METAL_AB=slot_textures; the {in_b} frames of half B"), in_b.max(1) as f64),
        Mode::Check => ("=check".to_owned(), frames),
        _ => ("=1".to_owned(), frames),
    };
    let [found, made, stale, left] = counts.map(|n| n as f64 / over);
    let mut line = format!(
        "kept textures (VICTORY_SLOT_TEXTURES{setting}): {found:.0} slots a frame written from what was kept; {made:.0} made the usual way \
         and kept, {stale:.1} of them found kept and no longer good; {left:.0} made that are not to be kept"
    );
    if mode == Mode::Check {
        line += &format!(
            "; {:.0} a frame made the usual way and compared, {} of them not the same ({} since the start), {} so far not compared",
            checked[0] as f64 / frames,
            checked[1],
            checked[2],
            checked[3]
        );
    }
    line
}

/// The line for every frame summary, over its `frames` frames; nothing without the switch.
pub(crate) fn log(frames: f64) {
    let mode = mode();
    if mode == Mode::Off {
        return;
    }
    static FROM: AtomicU64 = AtomicU64::new(0);
    let now = crate::frame::current();
    let [_, in_b] = crate::list::metal::frames_by_half(FROM.swap(now, Ordering::Relaxed), now);
    let since = |i: usize| CHECKED[i].swap(0, Ordering::Relaxed);
    let checked = [since(0), since(1), CHECKED[2].load(Ordering::Relaxed), CHECKED[3].load(Ordering::Relaxed)];
    let counts = std::array::from_fn(|i| SAID[i].swap(0, Ordering::Relaxed));
    tracing::info!("metal: {}", text(mode, frames.max(1.0), in_b, counts, checked));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::metal::MetalHeap;
    use crate::mac_switches::ViewInline;

    #[test]
    fn the_switch_its_halves_and_its_check() {
        for (value, ab, want) in [
            (None, Some("slot_textures"), Mode::Off),
            (Some("0"), None, Mode::Off),
            (Some("2"), None, Mode::Off),
            (Some(" 1 "), None, Mode::On),
            (Some("1"), Some("typed"), Mode::On),
            (Some("1"), Some("slot_textures"), Mode::Halves),
            (Some("check"), Some("slot_textures"), Mode::Check),
        ] {
            assert_eq!(mode_of(value, ab), want, "{value:?} {ab:?}");
        }
    }

    use crate::metal::texture::dead_targets::FORCED as HELD;

    /// The switches as they were, whatever the test's end.
    struct Unforced;
    impl Drop for Unforced {
        fn drop(&mut self) {
            FORCED.set(None);
            HELD.set(None);
        }
    }

    /// The test's thread has the modes the test gives it, off to begin with, whatever the process has: so a test runs the
    /// same with `VICTORY_SLOT_TEXTURES` or `VICTORY_METAL_TARGET_EVICT` set and without. (What is kept is by thread, and
    /// the slots are made on this one.)
    fn by_its_own_modes() -> Unforced {
        FORCED.set(Some(Mode::Off));
        HELD.set(Some(false));
        Unforced
    }

    /// A shader view's words: `format`, 2D, the identity mapping, one level.
    fn words(format: u32) -> [u32; 10] {
        let mut d = [0u32; 10];
        (d[0], d[1], d[2], d[5]) = (format, 4, 0x1688, 1);
        d
    }

    fn recorded(view: View) -> [u32; 4] {
        let mut record = [0u32; 4];
        crate::descriptor::record_as(std::ptr::from_mut(&mut record) as u64, view, ViewInline::All);
        record
    }

    type Slot = (Entry, [u32; 4], u32, u64, Option<usize>, bool);

    /// The slots of a new heap made of `records` in `mode`, and the heap: while it is there its textures are.
    fn made_in(mode: Mode, records: &[[u32; 4]]) -> (Vec<Slot>, Arc<MetalHeap>) {
        FORCED.set(Some(mode));
        let heap = MetalHeap::new(false, 16).expect("a view heap");
        heap.sync_ranges(&[(0, records.len() as u32)], records.as_ptr() as u64, 16);
        FORCED.set(Some(Mode::Off));
        let slots = (0..records.len())
            .map(|slot| {
                // SAFETY: inside the heap's entries and tables, a slot of the sixteen.
                unsafe {
                    (
                        heap.entries.add(slot).read(),
                        heap.memory.as_ref().expect("tables").1.at.cast::<[u32; 4]>().add(slot).read(),
                        heap.strides.as_ref().expect("strides").at.cast::<u32>().add(slot).read(),
                        heap.keys[slot].load(Ordering::Acquire),
                        heap.slot_texture(slot as u32, |t| std::ptr::from_ref(t) as usize),
                        heap.depth_bits[0].load(Ordering::Acquire) >> slot & 1 != 0,
                    )
                }
            })
            .collect();
        (slots, heap)
    }

    fn since(from: [u64; COUNTS]) -> [u64; COUNTS] {
        super::pour();
        std::array::from_fn(|i| SAID[i].load(Ordering::Relaxed).saturating_sub(from[i]))
    }

    fn counts() -> [u64; COUNTS] {
        since([0; COUNTS])
    }

    /// Slots of texture views are, from what was kept, what the usual way makes of them, in their entries, tables and
    /// book-keeping. When the texture is let go, or the view's resource is released, what was kept is not used.
    #[test]
    fn a_kept_texture_is_written_as_the_usual_way_makes_it_and_not_past_its_end() {
        let name = "a_kept_texture_is_written_as_the_usual_way_makes_it_and_not_past_its_end";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        }
        let _unforced = by_its_own_modes();
        // R8G8B8A8_UNORM through two formats; BC1; a target.
        let plain = crate::resource::test_texture(64, 64, 28, 1);
        let blocks = crate::resource::test_texture(64, 64, 71, 1);
        let target = crate::resource::test_target(64, 64, 28);
        let records = [
            recorded(View::Shader(plain as usize, Some(words(28)))),
            recorded(View::Shader(plain as usize, Some(words(42)))),
            recorded(View::Shader(blocks as usize, Some(words(71)))),
            recorded(View::Shader(target as usize, Some(words(28)))),
        ];
        let n = records.len() as u64;
        let (usual, held) = made_in(Mode::Off, &records);
        assert!(usual.iter().all(|slot| slot.0.view != 0 && slot.3 != 0), "{name}: {usual:?}");
        assert!(usual[..3].iter().all(|slot| slot.4.is_some()) && usual[3].4.is_none(), "{name}: {usual:?}");
        let from = counts();
        assert_eq!(made_in(Mode::On, &records).0, usual, "{name}: the first time");
        assert!(since(from)[MADE] >= n, "{name}: {:?}", since(from));
        let from = counts();
        assert_eq!(made_in(Mode::On, &records).0, usual, "{name}: from what was kept");
        assert!(since(from)[FOUND] >= n, "{name}: {:?}", since(from));
        let differed = CHECKED[2].load(Ordering::Relaxed);
        let compared = CHECKED[0].load(Ordering::Relaxed);
        assert_eq!(made_in(Mode::Check, &records).0, usual, "{name}: with the check");
        assert_eq!(CHECKED[2].load(Ordering::Relaxed), differed, "{name}: the check found a difference");
        assert!(CHECKED[0].load(Ordering::Relaxed) >= compared + n, "{name}: the check compared too few");

        // A record the usual way makes a null view of (a cube of a texture with one slice), with a texture kept for it: the
        // check tells it, and the slot is the usual way's.
        let key_of = |record: &[u32; 4]| u64::from(record[2]) << 32 | u64::from(record[1]);
        let mut cube = words(28);
        cube[1] = 9;
        let bad = [recorded(View::Shader(plain as usize, Some(cube)))];
        let (null, _) = made_in(Mode::Off, &bad);
        // (Such a slot holds the texture all the same, as it did before there was this switch: its entry is what a shader
        // reads, and it names the null texture, no view of the title's.)
        assert_eq!(null[0].0.view, crate::descriptor::metal::null_view(Some(&cube), false).view, "{name}: {null:?}");
        assert!(usual.iter().all(|slot| slot.0.view != null[0].0.view), "{name}: {null:?}");
        // Nothing is kept of it: with the switch on it is made anew each time, and is null each time.
        let from = counts();
        assert_eq!(made_in(Mode::On, &bad).0, null, "{name}: a null view with the switch on");
        assert_eq!(made_in(Mode::On, &bad).0, null, "{name}: a null view with the switch on, again");
        assert!(KEPT.with_borrow(|kept| kept[place(key_of(&bad[0]))].as_ref().is_none_or(|one| one.key != key_of(&bad[0]))), "{name}: kept, {:?}", since(from));
        KEPT.with_borrow_mut(|kept| {
            let of = kept[place(key_of(&records[0]))].as_ref().expect("kept");
            let one = Kept {
                key: key_of(&bad[0]),
                entry: of.entry,
                words: of.words,
                stride: of.stride,
                spent: spent(bad[0][1]),
                root: of.root,
                texture: of.texture.clone(),
                depth: of.depth,
                level: of.level,
            };
            kept[place(key_of(&bad[0]))] = Some(one);
        });
        assert_eq!(made_in(Mode::Check, &bad).0, null, "{name}: the check wrote what was kept");
        assert_eq!(CHECKED[2].load(Ordering::Relaxed), differed + 1, "{name}: a null view against a kept texture was not told");

        // The first texture is let go, still held by the first heap: the next slot names a new one, the usual way's.
        let (memory, _) = crate::resource::texture_memory(plain).expect("memory");
        crate::metal::texture::forget_at(memory as u64);
        let from = counts();
        let (again, _again) = made_in(Mode::On, &records);
        assert!(since(from)[STALE] >= 2, "{name}: {:?}", since(from));
        assert!(again[0].4 != usual[0].4 && again[0].0 != usual[0].0, "{name}: a texture let go was written from what was kept");
        assert_eq!(again[2..], usual[2..], "{name}: the others stay");
        assert_eq!(again, made_in(Mode::Off, &records).0, "{name}: not the usual way's");
        // (What is kept now is of the new one.)
        assert_eq!(made_in(Mode::On, &records).0, again);

        // The title releases the resources: their records are spent, and the usual way leaves such slots unwritten.
        assert_eq!(crate::object::release_ref(blocks), 0, "{name}: something else holds the resource");
        assert_eq!(crate::object::release_ref(target), 0, "{name}: something else holds the resource");
        let (gone, _) = made_in(Mode::Off, &records);
        assert!(gone[2].3 == 0 && gone[3].3 == 0, "{name}: {gone:?}");
        assert_eq!(made_in(Mode::On, &records).0, gone, "{name}: a spent record was written from what was kept");
        drop(held);
    }

    /// mac (`VICTORY_METAL_TARGET_EVICT`): a target the title released stays while a slot still names it, made either
    /// way, and goes once none does. Without the switch such a slot does not hold it.
    #[test]
    fn a_target_a_slot_names_is_not_let_go() {
        use crate::metal::texture::dead_targets::{AGE, State};
        let name = "a_target_a_slot_names_is_not_let_go";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        }
        let _unforced = by_its_own_modes();
        // (A size of this test's own.)
        let target = crate::resource::test_target(88, 56, 28);
        let (memory, _) = crate::resource::texture_memory(target).expect("memory");
        let records = [recorded(View::Shader(target as usize, Some(words(28))))];
        let (slots, unheld) = made_in(Mode::Off, &records);
        assert_eq!(slots[0].4, None, "{name}: held without the switch");
        drop(unheld);
        HELD.set(Some(true));
        let (usual, first) = made_in(Mode::Off, &records);
        made_in(Mode::On, &records);
        let (kept, second) = made_in(Mode::On, &records);
        HELD.set(Some(false));
        assert!(usual[0].4.is_some() && kept == usual, "{name}: {usual:?}, {kept:?}");
        assert_eq!(crate::object::release_ref(target), 0, "{name}: something else holds the resource");
        let place = std::collections::HashSet::from([(memory as usize, 88, 56)]);
        let none = std::collections::HashSet::new();
        let stands = crate::resource::texture_stands_at;
        let from = crate::frame::current();
        let mut state = State::default();
        assert!(state.look(from, &place, true, stands).is_empty());
        assert!(state.look(from + AGE + 1, &none, true, stands).is_empty(), "{name}: let go under two slots");
        drop(first);
        assert!(state.look(from + AGE + 2, &none, true, stands).is_empty(), "{name}: let go under a slot");
        drop(second);
        // (Another test's typed view that goes holds every heap there is for a moment, this one's with them
        // (`super::forget_uses`): the target goes at the next look then, as in the game.)
        let begun = std::time::Instant::now();
        let mut gone = 0;
        while gone == 0 && begun.elapsed() < std::time::Duration::from_secs(10) {
            gone = state.look(from + AGE + 3, &none, true, stands).len();
            std::thread::yield_now();
        }
        let memory = memory as u64;
        assert_eq!(
            gone,
            1,
            "{name}: not let go; at {memory:#x}: {}; a texture of the title's there: {}; frame {from}, now {}",
            state.why(memory as usize),
            stands(memory, 88, 56),
            crate::frame::current()
        );
    }

    /// A placed view is kept by its address and shape, unless its resource depends on what else the title has there.
    #[test]
    fn a_placed_view_is_kept_where_its_resource_is_its_own() {
        let name = "a_placed_view_is_kept_where_its_resource_is_its_own";
        let resource = |layout: u32| {
            let mut words = [0u32; 14];
            (words[0], words[4], words[6], words[7], words[8], words[9], words[11]) = (3, 64, 64, 1 << 16 | 1, 28, 1, layout);
            words
        };
        let placed = |unordered, layout| View::Placed(unordered, resource(layout), [0; 16]);
        assert!(lasts(&placed(false, 1), false), "{name}: linear");
        assert!(!lasts(&placed(true, 1), false), "{name}: one that shaders write");
        assert_eq!(lasts(&placed(false, 0), false), crate::resource::placed_alone(&resource(0)));
        assert!(lasts(&View::Shader(0x1000, None), true) && !lasts(&View::Shader(0x1000, None), false) && !lasts(&View::Shader(0, None), true));
        assert!(!lasts(&View::Unordered(0x1000, 0, None), true) && !lasts(&View::Constant(0x1000, 256), true));
    }

    /// A target promoted after its slot was kept: the next slot names the promoted texture.
    #[test]
    fn a_promoted_target_is_not_written_from_what_was_kept() {
        let name = "a_promoted_target_is_not_written_from_what_was_kept";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        }
        let _unforced = by_its_own_modes();
        let errors = crate::metal::metal().map_or(0, |m| m.errors());
        // (A shape of this test's own: at the address of a 64x64 one another test let go, that one's texture is found,
        // made without `lazily`.)
        let target = crate::resource::test_target(72, 40, 28);
        let t = crate::metal::texture::lazily(|| crate::metal::texture::texture(target)).expect("target");
        let records = [recorded(View::Shader(target as usize, Some(words(28))))];
        let (kept, _kept) = made_in(Mode::On, &records);
        assert_eq!(made_in(Mode::On, &records).0, kept);
        assert!(t.promoted().is_none(), "{name}: promoted by a view in its own format");
        crate::metal::texture::note_unordered(&t);
        assert!(t.promoted().is_some(), "{name}: not promoted by an unordered use");
        let (now, _now) = made_in(Mode::On, &records);
        assert_ne!(now[0].0, kept[0].0, "{name}: the texture before its promotion");
        assert_eq!(now, made_in(Mode::Off, &records).0, "{name}: not the usual way's");
        // The copy into the promoted texture, which nothing had made resident before.
        let m = crate::metal::metal().expect("asked above");
        let serial = m.submit(&mut crate::metal::stream::Stream::default()).expect("an empty submission");
        let started = std::time::Instant::now();
        // (By what the ends of command buffers have told, not by the event: an error is counted before that.)
        while m.completed() < serial && started.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(m.completed() >= serial, "{name}: the copy did not end");
        assert_eq!(m.errors(), errors, "{name}: the copy ended in an error");
    }

    #[test]
    fn the_line_says_what_was_written_from_what_was_kept() {
        let counts = [6000, 300, 30, 600];
        let line = text(Mode::Halves, 100.0, 30, counts, [0; 4]);
        assert!(line.contains("AB=slot_textures; the 30 frames of half B): 200 slots a frame") && line.contains("10 made the usual way"), "{line}");
        let line = text(Mode::Check, 100.0, 0, counts, [4900, 2, 3, 1]);
        assert!(line.contains("; 49 a frame made the usual way and compared, 2 of them not the same (3 since the start), 1 so far"), "{line}");
        assert!(text(Mode::On, 100.0, 0, counts, [0; 4]).ends_with("0.3 of them found kept and no longer good; 6 made that are not to be kept"));
    }
}
