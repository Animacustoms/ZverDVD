use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};

use super::*;
use crate::descriptor::metal::{FORGOTTEN_KEY, made};
use crate::descriptor::{VIEW_TAG, View, inline};

#[test]
fn the_switch_is_read() {
    assert_eq!([None, Some("0"), Some("on")].map(|v| mode_of(v, Some("slot_light"))), [Mode::Off; 3]);
    assert_eq!([None, Some("slot_run"), Some("slot_light")].map(|ab| mode_of(Some("1"), ab)), [Mode::On, Mode::On, Mode::Halves]);
    assert_eq!(mode_of(Some(" check "), Some("slot_light")), Mode::Check);
}

#[test]
fn the_line_says_what_was_done() {
    let said = |mode| text(mode, 2.0, [20, 4, 3, 1]);
    assert!(said(Mode::On).contains("=1): 10 a frame written with their own words alone, 2 left") && !said(Mode::On).contains("expected"));
    assert!(said(Mode::Check).contains("compared, 2 left") && said(Mode::Check).ends_with("; 3 of them not the same (0 expected), 1 marked meanwhile to be made again (no fault)"), "{}", said(Mode::Check));
}

/// A slot written light is the slot the usual writing leaves, in all that is written of it, whatever it held before; one
/// that holds more than words, or waits for an entry of the GPU's, goes the usual way, which clears it; the check compares
/// and tells a slot that differs; a wrap's release takes a slot written light with it.
#[test]
fn a_slot_written_light_is_the_slot_the_usual_writing_leaves() {
    let name = "a_slot_written_light_is_the_slot_the_usual_writing_leaves";
    if crate::metal::metal().is_none() {
        println!("SKIPPED {name}: no Metal bridge");
        return;
    }
    // (The switches are the process's while this runs.)
    let _alone = made::RING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    if direct::mode() != direct::Mode::Off || on() || made::on() {
        println!("SKIPPED {name}: VICTORY_SLOT_DIRECT, VICTORY_SLOT_LIGHT or VICTORY_HEAP_SYNC_CACHE is on for the process");
        return;
    }
    /// The switches off again for the process, whatever the test's end.
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            TEST_MODE.store(0, Ordering::Relaxed);
            direct::TEST_MODE.store(0, Ordering::Relaxed);
        }
    }
    let _off = Off;
    // (Below 2^40, as title memory is: a placed view past it is not named whole.)
    let alloc = || crate::descriptor::metal::slot_cache::tests::title_memory(1 << 16);
    let (data, records) = (alloc(), alloc());
    assert!(data != 0 && records != 0);
    crate::metal::memory::wrap(data as usize, 1 << 16);
    // A structured buffer of placed memory: 32 records of 16 bytes from the fourth.
    let placed = |at: u64| {
        let mut resource = [0u32; 14];
        (resource[0], resource[4]) = (1, 0x8000);
        let mut desc = [0u32; 16];
        (desc[1], desc[2], desc[4], desc[6], desc[7]) = (1, 0x1688, 4, 32, 16);
        (desc[10], desc[11]) = (at as u32, (at >> 32) as u32);
        View::Placed(false, resource, desc)
    };
    // Two of each kind; the last two slots are made to hold more first.
    let views = [View::Constant(data + 0x100, 256), placed(data + 0x1000), View::Constant(data + 0x400, 512), placed(data + 0x2000)];
    let put = |shift: u64| {
        for (slot, view) in views.iter().enumerate() {
            let [i, generation] = inline::words(view, true).expect("named whole in its record");
            // SAFETY: inside `records`, 16 bytes a record.
            unsafe { ((records + (slot as u64 ^ shift) * 16) as *mut [u32; 3]).write([VIEW_TAG, i, generation]) };
        }
    };
    let made_in = |mode: u8| {
        direct::TEST_MODE.store(1, Ordering::Relaxed);
        TEST_MODE.store(mode, Ordering::Relaxed);
        let heap = MetalHeap::new(false, 4).expect("a view heap");
        put(0);
        heap.sync_ranges(&[(0, 4)], records, 16);
        // Over slots that hold another view each, and numbers a texture's slot would have.
        for (slot, bits) in [&heap.depth_bits, &heap.texback_bits].into_iter().enumerate() {
            bits[0].fetch_or(1 << (slot + 2), Ordering::Release);
        }
        for i in 0..4 {
            let roots = heap.slot_tex_root.as_ref().expect("kept in tests");
            roots[i].store(7, Ordering::Relaxed);
            if let Some(mip) = heap.slot_mip_idents.get(i) {
                mip.store(9, Ordering::Relaxed);
            }
        }
        put(1);
        heap.sync_ranges(&[(0, 4)], records, 16);
        TEST_MODE.store(0, Ordering::Relaxed);
        direct::TEST_MODE.store(0, Ordering::Relaxed);
        let slots: Vec<Held> = (0..4)
            .map(|i| {
                // (Places are given of a slot that holds no more: so neither bit is left.)
                let places = heap.light_places(i).unwrap_or_else(|| panic!("{name}: mode {mode}: slot {i} still holds more"));
                // SAFETY: nobody writes this heap's slots now.
                unsafe { places.read() }
            })
            .collect();
        (heap, slots)
    };
    let _ = take();
    let (usual_heap, usual) = made_in(0);
    // (Heaps of other tests may make slots meanwhile, light while the switch is on: at least this heap's.)
    assert_eq!(take(), [0; 4], "{name}: counted without the switch");
    let (light_heap, light) = made_in(1);
    let [n, more, wrong, _] = take();
    assert!(n >= 6 && more >= 2 && wrong == 0, "{name}: {n} light, {more} held more, {wrong}");
    assert_eq!(light, usual, "{name}");
    let gpu = crate::metal::memory::translate(data, 1).expect("wrapped").gpu;
    assert_eq!((light[1].entry.gpu, light[1].entry.metadata), (gpu + 0x100, 256));
    assert_eq!((light[0].entry.gpu, light[0].entry.metadata), (gpu + 0x1000 + 64, 512));
    assert!(light.iter().all(|s| s.wrap != 0 && s.root == 0 && s.mip == 0 && s.key != 0), "{name}: {light:?}");

    // The check writes the usual way and finds the same.
    let (check_heap, checked) = made_in(2);
    let [n, more, wrong, _] = take();
    assert!(n >= 6 && more >= 2, "{name}: {n} compared, {more} held more");
    assert_eq!((wrong, &checked), (0, &usual), "{name}: the check found slots that differ");
    // One that differs in any of what is written is told.
    let differ: [fn(&mut Held); 8] = [
        |s| s.entry.gpu += 1,
        |s| s.words[3] += 1,
        |s| s.stride += 1,
        |s| s.key += 1,
        |s| s.wrap += 1,
        |s| s.null_view += 1,
        |s| s.root += 1,
        |s| s.mip += 1,
    ];
    for change in differ {
        let mut other = usual[0];
        change(&mut other);
        compare(1, (usual[0], None), (other, None), false);
    }
    compare(1, (usual[0], Some((1, 0))), (usual[0], Some((2, 0))), false);
    compare(1, (usual[0], None), (usual[0], None), true);
    // (Another thread noted the use meanwhile: no difference.)
    compare(1, (usual[0], Some((1, 0))), (usual[0], None), false);
    // (And a wrap that came marked it to be made again: told apart, unless something else differs too.)
    let marked = Held { key: FORGOTTEN_KEY, ..usual[0] };
    compare(1, (usual[0], None), (marked, None), false);
    compare(1, (usual[0], None), (Held { stride: marked.stride + 1, ..marked }, None), false);
    let [_, _, wrong, marked] = take();
    assert_eq!((wrong, marked), (11, 1), "{name}: differences told");

    // A slot that waits for an entry of the GPU's is not written light.
    light_heap.late_bits[0].fetch_or(1, Ordering::Release);
    assert!(light_heap.light_places(0).is_none() && light_heap.light_places(1).is_some());
    light_heap.late_bits[0].fetch_and(!1, Ordering::Release);

    crate::metal::memory::unwrap(data as usize, 0);
    for (what, heap) in [("light", &light_heap), ("usual", &usual_heap), ("check", &check_heap)] {
        for slot in 0..4 {
            assert_eq!(heap.keys[slot].load(Ordering::Acquire), FORGOTTEN_KEY, "{name}: {what}: slot {slot} still names the wrap released");
        }
    }
    drop((usual_heap, light_heap, check_heap));
    for at in [data, records] {
        // SAFETY: ours, no longer used.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
}
