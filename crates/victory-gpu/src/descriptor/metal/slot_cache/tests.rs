use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualFree};

use super::super::{MetalHeap, made};
use super::*;
use crate::descriptor::slot_late::tests::makes_held;
use crate::descriptor::{VIEW_TAG, record_as};
use crate::mac_switches::ViewInline;

/// Memory below 2^40, as title memory is: a view of memory past it is not
/// named whole in its record, and Wine now and then gives such memory where
/// no place is asked for (its addresses begin at a random one below 1 TiB in
/// each process and go up: one that begins just below has some past it).
pub(in crate::descriptor::metal) fn title_memory(bytes: usize) -> u64 {
    let at = alloc_in(bytes, crate::watch::title_floor(), (1 << 40) - 1);
    assert!(at != 0 && at + bytes as u64 <= 1 << 40, "memory below 2^40: {at:#x}");
    at
}

/// Fresh memory of ours from `lowest` on, and up to `highest` (0: anywhere); 0 where there is none.
fn alloc_in(bytes: usize, lowest: usize, highest: usize) -> u64 {
    alloc_as(MEM_RESERVE | MEM_COMMIT, bytes, lowest, highest)
}

fn alloc_as(kind: u32, bytes: usize, lowest: usize, highest: usize) -> u64 {
    use windows_sys::Win32::System::Memory::{MEM_ADDRESS_REQUIREMENTS, MEM_EXTENDED_PARAMETER, MemExtendedParameterAddressRequirements, VirtualAlloc2};
    let mut requirements = MEM_ADDRESS_REQUIREMENTS { LowestStartingAddress: lowest as *mut _, HighestEndingAddress: highest as *mut _, Alignment: 0 };
    let mut parameter = MEM_EXTENDED_PARAMETER::default();
    parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
    parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
    let process = windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a fresh allocation of ours; the parameter points at `requirements`, which outlives the call.
    unsafe { VirtualAlloc2(process(), std::ptr::null(), bytes, kind, PAGE_READWRITE, &mut parameter, 1) as u64 }
}

/// A structured view (32 records of 16 bytes from the fourth) of the placed buffer at `at`.
fn placed(at: u64) -> View {
    let mut resource = [0u32; 14];
    (resource[0], resource[4]) = (1, 0x8000);
    let mut desc = [0u32; 16];
    (desc[1], desc[2], desc[4], desc[6], desc[7]) = (1, 0x1688, 4, 32, 16);
    (desc[10], desc[11]) = (at as u32, (at >> 32) as u32);
    View::Placed(false, resource, desc)
}

/// The switches off again, whatever the test's end.
struct Modes;
impl Modes {
    fn set(cache: u8, direct_mode: u8) {
        TEST_MODE.store(cache, Ordering::Relaxed);
        direct::TEST_MODE.store(direct_mode, Ordering::Relaxed);
    }
}
impl Drop for Modes {
    fn drop(&mut self) {
        Modes::set(0, 0);
    }
}

#[test]
fn the_switch_and_its_halves_are_read_from_their_values() {
    assert_eq!([None, Some(""), Some("0"), Some("2")].map(|v| mode_of(v, Some("slot_cache"))), [None; 4]);
    assert_eq!(mode_of(Some("1"), Some("typed")), Some(Mode { check: false, halves: false }));
    assert_eq!(mode_of(Some(" check "), Some(" slot_cache ")), Some(Mode { check: true, halves: true }));
}

/// The mark tells the bytes of one record from any other's, and from bytes with a word changed.
#[test]
fn the_mark_is_of_the_record_and_of_every_word() {
    let ours = bytes([7, 9], (3, 44, 0x1_0000_0040));
    assert_eq!(ours[1..], [3, 44, 0x40, 1]);
    assert_ne!(ours[0], bytes([8, 9], (3, 44, 0x1_0000_0040))[0]);
    for other in [(4, 44, 0x1_0000_0040), (3, 45, 0x1_0000_0040), (3, 44, 0x1_0000_0041), (3, 44, 0x40), (0, 0, 0)] {
        assert_ne!(ours[0], bytes([7, 9], other)[0]);
    }
    assert_ne!(bytes([7, 9], (0, 0, 0)), [0; 5], "a record with no wrap is told from bytes never written");
}

/// A slot made by its record's bytes is the slot the lookup makes; and
/// what the bytes say is taken only while the wrap they name is there, was
/// used, and holds the view where they say: else the lookup answers.
#[test]
fn a_records_bytes_give_the_lookups_place_or_none() {
    let name = "a_records_bytes_give_the_lookups_place_or_none";
    if crate::metal::metal().is_none() {
        println!("SKIPPED {name}: no Metal bridge");
        return;
    }
    let _alone = made::RING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    if direct::mode() != direct::Mode::Off || made::on() || on() {
        println!("SKIPPED {name}: VICTORY_SLOT_DIRECT, VICTORY_SLOT_CACHE or VICTORY_HEAP_SYNC_CACHE is on for the process");
        return;
    }
    let _modes = Modes;
    Modes::set(1, 1);
    let (data, slots) = (title_memory(1 << 16), title_memory(1 << 16));
    memory::wrap(data as usize, 1 << 16);
    // As the title does: the view recorded in one slot, all 32 bytes copied to another.
    let (source, copy) = (slots, slots + 0x8000);
    let copied = || unsafe { (copy as *mut [u32; 8]).write((source as *const [u32; 8]).read()) };
    record_as(source, placed(data + 0x1000), ViewInline::All);
    copied();
    // (The view's own range: the fourth record on.)
    let (va, size) = (data + 0x1000 + 64, 512);
    // SAFETY: a slot of ours.
    let [tag, i, generation] = unsafe { (copy as *const [u32; 3]).read() };
    assert_eq!(tag, VIEW_TAG);
    // (All five words where it fails: zeros, nothing was written beside the record; a mark and no wrap's id, it had
    // no wrap, or with 1 before the id no ticket.)
    assert_eq!(read(copy)[3..], [0x1040, 0], "{name}: the view's offset in its wrap: {:08x?}, record {i:#x} {generation:#x}, memory at {data:#x}", read(copy));
    assert_eq!(look(read(copy), va, size).err().map(|c| c as usize), Some(C::Unused as usize), "{name}: a wrap no lookup handed out yet");
    let usual = memory::translate(va, size).expect("wrapped");
    assert_eq!(look(read(copy), va, size).ok(), Some(usual), "{name}: the lookup's place, whole");
    assert!(look(read(copy), va + 16, size).is_err(), "{name}: another address than the one the offset is of");
    assert!(look(read(copy), va, 1 << 16).is_err(), "{name}: a view longer than what is left of the wrap");

    // The slot itself, by the bytes, checked, and without them: the same, and its wrap pinned.
    let made_in = |cache: u8| {
        Modes::set(cache, 1);
        let heap = MetalHeap::new(false, 1).expect("a view heap");
        assert!(makes_held(usual.handle, || heap.sync_ranges(&[(0, 1)], copy, 32)), "{name}: mode {cache}: the slot's wrap is not pinned");
        // SAFETY: the heap's one slot.
        let made = unsafe { (heap.entries.read(), heap.memory.as_ref().expect("tables").1.at.cast::<[u32; 4]>().read()) };
        (made, heap.slot_wraps[0].load(Ordering::Relaxed), heap)
    };
    let _ = take();
    let by_bytes = made_in(1);
    assert!(take()[C::Given as usize] >= 1, "{name}: not given by the bytes");
    let checked = made_in(2);
    let counts = take();
    assert!(counts[C::Told as usize] >= 1 && counts[C::Wrong as usize] == 0, "{name}: {counts:?}");
    // What this thread's look alone counts: the mode is the process's, and other tests' heaps make slots meanwhile,
    // of views recorded while it was off. Those are foreign, as the last one here is, and looked up.
    let counted = |at: u64| {
        OWN.set([0; COUNTS]);
        assert_eq!(translate(at, [i, generation], va, size), Some(usual));
        let own = OWN.replace([0; COUNTS]);
        [C::Compared, C::Told, C::NoWrap, C::Wrong, C::Foreign, C::Torn].map(|c| own[c as usize])
    };
    assert_eq!(counted(copy), [1, 1, 0, 0, 0, 0]);
    TEST_MODE.store(0, Ordering::Relaxed);
    let before = slots + 0x4000;
    record_as(before, placed(data + 0x1000), ViewInline::All);
    TEST_MODE.store(2, Ordering::Relaxed);
    assert_eq!(counted(before), [1, 0, 1, 0, 1, 0]);
    TEST_MODE.store(0, Ordering::Relaxed);
    let looked = made_in(0);
    assert_eq!((by_bytes.0, by_bytes.1), (looked.0, looked.1));
    assert_eq!((checked.0, checked.1), (looked.0, looked.1));

    // Somebody else's bytes: the check says so, and the lookup's place is given.
    Modes::set(2, 1);
    // SAFETY: a slot of ours.
    unsafe { ((copy + 12) as *mut Bytes).write([0x1111_1111, 5, 6, 7, 8]) };
    // (Its wrap's id is no wrap's of this ticket: looked up.)
    assert_eq!(counted(copy), [1, 0, 0, 0, 1, 0]);
    copied();

    // A record written over the first 12 bytes alone: the bytes of the one before it are not taken for it.
    Modes::set(1, 1);
    let [j, other] = inline::words(&placed(data + 0x2000), true).expect("named whole");
    // SAFETY: a slot of ours.
    unsafe { (copy as *mut [u32; 3]).write([VIEW_TAG, j, other]) };
    assert_eq!(look(read(copy), va + 0x1000, size).err().map(|c| c as usize), Some(C::Elsewhere as usize));
    assert_eq!(translate(copy, [j, other], va + 0x1000, size), memory::translate(va + 0x1000, size));
    copied();

    // The wrap goes, and another comes to the same address: the bytes give neither, the lookup the new one.
    memory::unwrap(data as usize, 0);
    assert_eq!(look(read(copy), va, size).err().map(|c| c as usize), Some(C::Gone as usize), "{name}: a wrap that went");
    assert_eq!(translate(copy, [i, generation], va, size), None);
    memory::wrap(data as usize, 1 << 16);
    let new = translate(copy, [i, generation], va, size).expect("wrapped again");
    assert_ne!(new.wrap_id, usual.wrap_id);
    assert!(look(read(copy), va, size).is_err(), "{name}: the old wrap's bytes for the new one");
    // Recorded when the wrap had found no ticket: the bytes say so, and the lookup answers.
    tickets::lose(new.wrap_id);
    record_as(source, placed(data + 0x1000), ViewInline::All);
    assert_eq!(look(read(source), va, size).err().map(|c| c as usize), Some(C::NoTicket as usize));
    // SAFETY: a slot of ours.
    let [_, i, generation] = unsafe { (source as *const [u32; 3]).read() };
    assert_eq!(translate(source, [i, generation], va, size), Some(new));
    // Recorded with no wrap there: the bytes say so.
    memory::unwrap(data as usize, 0);
    record_as(source, placed(data + 0x1000), ViewInline::All);
    assert_eq!(look(read(source), va, size).err().map(|c| c as usize), Some(C::NoWrap as usize));
    drop((by_bytes, checked, looked));
    for at in [data, slots] {
        // SAFETY: ours, no longer used.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
}

/// A view of memory past 2^40 is no placed record: nothing is written
/// beside its record, and the bytes of the view recorded there before it
/// give its slot nothing. (The title's memory lies below.)
#[test]
fn a_view_past_the_records_address_takes_nothing_from_the_bytes_beside_it() {
    let name = "a_view_past_the_records_address_takes_nothing_from_the_bytes_beside_it";
    if crate::metal::metal().is_none() {
        println!("SKIPPED {name}: no Metal bridge");
        return;
    }
    let _alone = made::RING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    if direct::mode() != direct::Mode::Off || made::on() || on() {
        println!("SKIPPED {name}: VICTORY_SLOT_DIRECT, VICTORY_SLOT_CACHE or VICTORY_HEAP_SYNC_CACHE is on for the process");
        return;
    }
    // (Past Metal's own heaps, as `victory-hle`'s own views of a section.)
    let far = alloc_in(1 << 16, 2 << 40, 0);
    if far == 0 {
        println!("SKIPPED {name}: no memory past 2 TiB");
        return;
    }
    assert!(far >= 2 << 40, "{far:#x}");
    let _modes = Modes;
    Modes::set(1, 1);
    let (data, slot) = (title_memory(1 << 16), title_memory(1 << 16));
    for at in [data, far] {
        memory::wrap(at as usize, 1 << 16);
        memory::translate(at, 1).expect("wrapped");
    }
    record_as(slot, placed(data + 0x1000), ViewInline::All);
    let beside = read(slot);
    assert_eq!(beside[3..], [0x1040, 0]);
    assert!(inline::words(&placed(far + 0x1000), true).is_none());
    record_as(slot, placed(far + 0x1000), ViewInline::All);
    assert_eq!(read(slot), beside, "{name}: bytes written beside a record that does not take them");
    let usual = memory::translate(far + 0x1000 + 64, 512).expect("wrapped");
    let made_in = |cache: u8| {
        Modes::set(cache, 1);
        let heap = MetalHeap::new(false, 1).expect("a view heap");
        assert!(makes_held(usual.handle, || heap.sync_ranges(&[(0, 1)], slot, 32)), "{name}: mode {cache}: the slot's wrap is not pinned");
        // SAFETY: the heap's one slot.
        let entry = unsafe { heap.entries.read() };
        assert_eq!((entry.gpu, heap.slot_wraps[0].load(Ordering::Relaxed)), (usual.gpu, usual.wrap_id), "{name}: mode {cache}");
    };
    [0, 1, 2].into_iter().for_each(made_in);
    for at in [data, far] {
        memory::unwrap(at as usize, 0);
    }
    for at in [data, far, slot] {
        // SAFETY: ours, no longer used.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
}

/// What a slot's place costs by the lookup and by the record's bytes, and
/// what writing the bytes costs, over views scattered in few wraps (the
/// lookup's own cache holds them all) and in many (it holds next to none):
/// a game is between the two; and in as many wraps as the title has, where
/// each ticket is a line of memory of its own. (Run with the profile's
/// `VICTORY_METAL_WRAP_CACHE=ring`; the wraps here do not come and go.)
#[test]
#[ignore = "a measurement"]
fn cost_of_a_place_by_the_lookup_and_by_the_records_bytes() {
    if crate::metal::metal().is_none() {
        println!("SKIPPED: no Metal bridge");
        return;
    }
    let _alone = made::RING_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let _modes = Modes;
    for wraps in [32, 1024, 30_000] {
        println!("{wraps} wraps:");
        cost_over(wraps);
    }
}

fn cost_over(wraps: usize) {
    const VIEWS: usize = 1 << 14;
    Modes::set(1, 1);
    // The wraps are views of one buffer at addresses with no memory: only looked up.
    let (one, slots) = (title_memory(1 << 16), title_memory(VIEWS * 32));
    memory::wrap(one as usize, 1 << 16);
    let of = memory::translate(one, 1).expect("wrapped");
    // (Reserved, never read or written; below 2^40, as `title_memory`.)
    let data = alloc_as(MEM_RESERVE, wraps << 16, crate::watch::title_floor(), (1 << 40) - 1);
    assert_ne!(data, 0);
    for k in 0..wraps {
        memory::wrap_slice(data as usize + (k << 16), 1 << 16, of.handle, 0, of.gpu);
        let _ = memory::translate(data + ((k as u64) << 16), 1);
    }
    let at = |n: usize| data + (((n * 7919) % wraps) << 16) as u64 + ((n * 256) & 0x7fff) as u64;
    let views: Vec<View> = (0..VIEWS).map(|n| placed(at(n))).collect();
    let each = |began: Instant, rounds: usize, threads: usize| began.elapsed().as_nanos() as f64 * threads as f64 / (rounds * VIEWS) as f64;
    for cache in [0, 1, 0, 1] {
        TEST_MODE.store(cache, Ordering::Relaxed);
        let began = Instant::now();
        for (n, view) in views.iter().enumerate() {
            record_as(slots + n as u64 * 32, view.clone(), ViewInline::All);
        }
        println!("a view recorded, the bytes {}: {:.0} ns", if cache == 1 { "written" } else { "not written" }, each(began, 1, 1));
    }
    let _ = take();
    for threads in [1, 6] {
        for (what, cache) in [("lookup", 0), ("bytes", 1), ("lookup", 0), ("bytes", 1)] {
            TEST_MODE.store(cache, Ordering::Relaxed);
            let began = Instant::now();
            std::thread::scope(|s| {
                for _ in 0..threads {
                    s.spawn(|| {
                        for _ in 0..20 {
                            for first in (0..VIEWS).step_by(256) {
                                let _building = memory::BUILDING.read().unwrap_or_else(|e| e.into_inner());
                                let _cache = memory::WrapCacheGuard::enter();
                                for n in first..first + 256 {
                                    std::hint::black_box(translate(slots + n as u64 * 32, [0, 0], at(n) + 64, 512));
                                }
                                pour();
                            }
                        }
                    });
                }
            });
            println!("a place by the {what}, {threads} threads: {:.0} ns a slot of one thread", each(began, 20 * threads, threads));
        }
    }
    let counts = take();
    println!("given {}, looked up {:?}", counts[C::Given as usize], &counts[C::NoWrap as usize..=C::Elsewhere as usize]);
    for k in 0..wraps {
        let _ = memory::unwrap_deferred(data as usize + (k << 16), 1 << 16);
    }
    memory::unwrap(one as usize, 0);
    for at in [data, one, slots] {
        // SAFETY: ours, no longer used.
        unsafe { VirtualFree(at as *mut _, 0, MEM_RELEASE) };
    }
}
