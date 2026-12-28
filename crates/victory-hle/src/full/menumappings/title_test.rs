//! The title's own code run on control data of a test's: what the player has
//! on the gamepad, and what the title keeps of the player's own choice, is
//! after our mappings what it was before them.
//!
//! [`ACTIVATE_SET`], [`COMPILE`] and [`BUILD_SOURCE`] are the title's, from
//! the image `VICTORY_TEST_TITLE_IMAGE` names; only its allocator is ours.
//! Without that image the test says so and does nothing.

use std::collections::HashSet;
use std::sync::atomic::AtomicU64;

use windows_sys::Win32::System::Memory::{
    GetProcessHeap, HeapAlloc, PAGE_READONLY, PAGE_READWRITE, VirtualProtect,
};

use super::*;
use crate::full::keymap::Dir;
use crate::full::testtitle::{Title, test_lock};

/// The pages those three functions run through, their constants, and the
/// number of the title's TLS block.
const PAGES: [std::ops::Range<usize>; 20] = [
    0x6..0x7,
    0x19..0x1a,
    0x88..0x89,
    0x1ec..0x1ed,
    0x374..0x375,
    0x438..0x439,
    0x1405..0x1406,
    0x16be..0x16c0,
    0x180b..0x180d,
    0x1c82..0x1c83,
    0x290f..0x2910,
    0x41c6..0x41ca,
    0x5647..0x5648,
    0x57b7..0x57b8,
    0x5895..0x5897,
    0x5f04..0x5f06,
    0x5f40..0x5f42,
    0x6159..0x615a,
    0x4d9c..0x4d9d,
    0x6e08..0x6e09,
];
const ALLOCATE: usize = 0x04d9_c140;
const FREE: usize = 0x04d9_c130;
const TLS_INDEX: usize = 0x06e0_8b2c;
/// In the title's TLS block: its thread-locals are made.
const TLS_READY: usize = 8;

/// The image with the title's code in it.
static CODE: AtomicUsize = AtomicUsize::new(0);
/// The title's TLS array, of one block.
static TLS: AtomicUsize = AtomicUsize::new(0);
static TOLD: AtomicUsize = AtomicUsize::new(0);
/// What the title's compile answered last.
static ANSWERED: AtomicU64 = AtomicU64::new(0);

/// Runs `f`, code of the title's, with the title's thread-locals. Nothing in
/// it may use one of Rust's.
///
/// # Safety
/// `f` returns, and does not unwind.
unsafe fn as_title(f: impl FnOnce()) {
    let ours: usize;
    // SAFETY: the thread's TLS array in its TEB, put back below.
    unsafe {
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) ours);
        std::arch::asm!("mov gs:[0x58], {}", in(reg) TLS.load(Ordering::Relaxed));
    }
    f();
    // SAFETY: as above.
    unsafe { std::arch::asm!("mov gs:[0x58], {}", in(reg) ours) };
}

unsafe extern "C" fn allocate(_align: usize, size: usize) -> *mut std::ffi::c_void {
    // SAFETY: a heap block, 16-aligned as the title's maps want it. It is
    // filled, so that a field the title does not set shows.
    unsafe {
        let at = HeapAlloc(GetProcessHeap(), 0, size.max(16));
        std::ptr::write_bytes(at.cast::<u8>(), 0xcc, size);
        at
    }
}

/// Nothing is given back: what the title let go stays to be looked at.
unsafe extern "C" fn free(_: usize) {}

fn code(rva: usize) -> usize {
    CODE.load(Ordering::Relaxed) + rva
}

unsafe extern "C" fn activate(resolver: usize, set: u32) {
    // SAFETY: the title's function with its own arguments.
    unsafe {
        as_title(|| std::mem::transmute::<usize, ActivateSetFn>(code(ACTIVATE_SET))(resolver, set))
    }
}

unsafe extern "C" fn build(
    resolver: usize,
    count: u32,
    items: *const SourceItem,
    key: u32,
    own: usize,
) {
    // SAFETY: as above.
    unsafe {
        as_title(|| {
            std::mem::transmute::<usize, BuildSourceFn>(code(BUILD_SOURCE))(
                resolver, count, items, key, own,
            );
        });
    }
}

unsafe extern "C" fn compile(resolver: usize) -> u64 {
    // SAFETY: as above.
    unsafe {
        let mut answer = 0;
        as_title(|| answer = std::mem::transmute::<usize, CompileFn>(code(COMPILE))(resolver));
        ANSWERED.store(answer, Ordering::Relaxed);
        answer
    }
}

unsafe extern "C" fn told(_: usize) {
    TOLD.fetch_add(1, Ordering::Relaxed);
}

/// A map of arrays in the title's layout, as [`named_map`] makes the other.
fn array_map<T>(entries: &[(u32, Vec<T>)]) -> Vec<SetGroup> {
    let groups = entries.len().div_ceil(8).next_power_of_two();
    let none = SetEntry {
        key: 0,
        pad: 0,
        capacity: 0,
        count: 0,
        items: std::ptr::null(),
    };
    let empty = || SetGroup {
        control: [EMPTY; 16],
        entries: [none; 16],
    };
    let mut map: Vec<SetGroup> = std::iter::repeat_with(empty).take(groups).collect();
    for (key, items) in entries {
        let mut g = (*key as usize >> 7) & (groups - 1);
        let slot = loop {
            match map[g].control.iter().position(|&c| c == EMPTY) {
                Some(slot) => break slot,
                None => g = (g + 1) & (groups - 1),
            }
        };
        let count = items.len() as u32;
        map[g].control[slot] = (key & 0x7f) as u8;
        map[g].entries[slot] = SetEntry {
            key: *key,
            pad: 0,
            capacity: count,
            count,
            items: items.as_ptr().cast(),
        };
    }
    map
}

/// The bytes of a slice.
fn bytes_of<T>(of: &[T]) -> Vec<u8> {
    // SAFETY: memory of the slice; its padding was written with it or is
    // only compared with itself.
    unsafe { std::slice::from_raw_parts(of.as_ptr().cast::<u8>(), size_of_val(of)).to_vec() }
}

/// Everything the resolver has compiled for a source: per binding its
/// `(parameter, 2nd parameter, flags)`.
fn bindings(resolver: usize, key: u32) -> Vec<Vec<(u32, u32, u8)>> {
    let map = Map::read(resolver + RESOLVER_COMPILED, 0x18).expect("the map");
    let (count, at) = map.array(key).expect("the source");
    // SAFETY: what the title's code just made.
    unsafe {
        (0..count as usize)
            .map(|b| {
                let at = at + b * 0x20;
                let items = memcheck::read::<usize>(at + 8).unwrap();
                (0..memcheck::read::<u32>(at + 4).unwrap() as usize)
                    .map(|i| {
                        let [a, b] = memcheck::read::<[u32; 2]>(items + i * 12).unwrap();
                        (a, b, memcheck::read::<u8>(items + i * 12 + 8).unwrap())
                    })
                    .collect()
            })
            .collect()
    }
}

/// The title's code in one image, and the image our functions call: there
/// each of the title's runs with the title's thread-locals.
fn images(path: &std::ffi::OsStr) -> [Title; 2] {
    let title = Title::new();
    title.put_pages(&std::fs::read(path).expect("the image"), &PAGES);
    title.put_function(ALLOCATE, allocate as *const () as usize);
    title.put_function(FREE, free as *const () as usize);
    title.put(TLS_INDEX, 0u32);
    let block = Vec::leak(vec![0u8; 0x4000]);
    block[TLS_READY] = 1;
    TLS.store(
        Box::leak(Box::new(block.as_mut_ptr() as usize)) as *const usize as usize,
        Ordering::Relaxed,
    );
    CODE.store(title.base, Ordering::Relaxed);
    let calls = Title::new();
    calls.put_function(ACTIVATE_SET, activate as *const () as usize);
    calls.put_function(BUILD_SOURCE, build as *const () as usize);
    calls.put_function(NOTIFY, told as *const () as usize);
    [title, calls]
}

#[test]
fn the_players_gamepad_and_its_settings_stay_as_they_were() {
    const NAME: &str = "VICTORY_TEST_TITLE_IMAGE";
    let Some(path) = std::env::var_os(NAME).filter(|p| !p.is_empty()) else {
        println!(
            "SKIPPED the_players_gamepad_and_its_settings_stay_as_they_were: {NAME} names no image"
        );
        return;
    };
    crate::full::sample::needs_sample!();
    const LAYOUT: u32 = 0x1a40_0001;
    const PADS: u32 = 20;
    let _lock = test_lock();
    let [_title, calls] = images(&path);

    // Every action we have a mapping for is on the pad too, and one of a
    // press of two buttons.
    let ours = crate::full::keymap::plan_with_reel(
        &|_| vec![SEQ_DIRECT],
        &|_, _| Some(FLAGS_WHOLE_AXIS),
        true,
    );
    let mut actions: Vec<u32> = mouse_mappings()
        .iter()
        .map(|m| m.0)
        .chain(ours.mappings.iter().map(|m| m.0))
        .collect();
    actions.sort_unstable();
    actions.dedup();
    assert!(actions.len() > 300, "{}", actions.len());

    // The control data: a source per pad button and stick, one of a chord.
    let name = |i: u32| joaat(&format!("pad_name_{i}"));
    let source = |i: u32| joaat(&format!("pad_source_{i}"));
    let item = |i: u32, j: u32| SourceItem {
        named: name(i),
        named2: j,
        flags: if i >= 16 { 3 } else { 0 },
        pad: [0; 3],
    };
    let names: Vec<[u32; 3]> = (0..PADS)
        .map(|i| [name(i), 0x3000 + i, INVALID_SOURCE])
        .collect();
    let named = named_map(&names);
    let mut data: Vec<(u32, Vec<SourceItem>)> =
        (0..PADS).map(|i| (source(i), vec![item(i, 0)])).collect();
    data.push((source(PADS), vec![item(1, name(2)), item(4, 0)]));
    let sources = array_map(&data);
    // An action of two directions is on a stick, or its keys are left out.
    let stick: std::collections::HashMap<u32, u32> = crate::full::keymap::list()
        .iter()
        .filter_map(|b| match b.dir {
            Dir::Button => None,
            Dir::Left | Dir::Right => Some((b.action_hash, 16)),
            Dir::Up | Dir::Down => Some((b.action_hash, 17)),
        })
        .collect();
    let mapping = |(n, &action): (usize, &u32)| Mapping {
        action,
        sequence: if n % 7 == 0 { SEQ_DOUBLE } else { SEQ_DIRECT },
        source: source(stick.get(&action).copied().unwrap_or(n as u32 % (PADS + 1))),
    };
    let all: Vec<Mapping> = actions.iter().enumerate().map(mapping).collect();
    let (first, second) = all.split_at(all.len() / 2);
    let set_data = [
        (joaat("title_set_a"), first.to_vec()),
        (joaat("title_set_b"), second.to_vec()),
    ];
    let sets = array_map(&set_data);
    let mut root = Box::new(FakeRoot([0; ROOT_SIZE]));
    let header = |groups: usize, count: usize, data: usize| MapHeader {
        groups: groups as u32,
        count: count as u32,
        data,
    };
    root.set_map(
        ROOT_NAMED,
        header(named.len(), names.len(), named.as_ptr() as usize),
    );
    root.set_map(
        ROOT_SOURCES,
        header(sources.len(), data.len(), sources.as_ptr() as usize),
    );
    root.set_map(
        ROOT_SETS,
        header(sets.len(), set_data.len(), sets.as_ptr() as usize),
    );

    // The player's own choice in this layout: button 3 is button 9. This is
    // the part of the resolver the title fills from the player's settings.
    let own = named_map(&[[name(3), 0x3009, INVALID_SOURCE]]);
    #[repr(C)]
    struct Own(MapHeader, u32, u32);
    let own_layouts = [Own(header(own.len(), 1, own.as_ptr() as usize), LAYOUT, 0)];
    // (On a page of its own, which is made read-only further on.)
    let page = Title::new();
    page.put(0, [0u64; 0x20]);
    // SAFETY: the page just made, which nothing else uses.
    let resolver = unsafe { std::slice::from_raw_parts_mut(page.base as *mut u64, 0x20) };
    resolver[0] = &raw const *root as u64;
    resolver[1] = 1 | 1 << 32;
    resolver[2] = own_layouts.as_ptr() as u64;
    resolver[RESOLVER_LAYOUT / 8] = u64::from(LAYOUT);
    resolver[RESOLVER_LAYOUT / 8 + 1] = 0x5555_5555_5555_5555;
    let at = resolver.as_mut_ptr() as usize;

    let at_root = &raw mut *root as usize;

    // What no function here may change: the control data, the player's
    // choice, and every field of the resolver but its two maps.
    let kept = || {
        let fields = (0..0x20).filter(|i| ![3, 4, 5, 6].contains(i));
        // SAFETY: the resolver's words, which the title's code writes.
        let fields: Vec<u64> = fields
            .map(|i| unsafe { ((at + i * 8) as *const u64).read_volatile() })
            .collect();
        [
            bytes_of(&fields),
            root.0.to_vec(),
            bytes_of(&named),
            bytes_of(&sources),
            bytes_of(&sets),
            data.iter().flat_map(|(_, items)| bytes_of(items)).collect(),
            bytes_of(&all),
            bytes_of(first),
            bytes_of(&own),
            bytes_of(&own_layouts),
        ]
    };
    let pad = || {
        let sources: Vec<_> = (0..=PADS).map(|i| bindings(at, source(i))).collect();
        let pairs: Vec<_> = actions.iter().map(|&a| action_pairs(at, a)).collect();
        (sources, pairs)
    };

    // The title by itself.
    let start = kept();
    // SAFETY: the title's code on the data above.
    unsafe {
        activate(at, set_data[0].0);
        activate(at, set_data[1].0);
        compile(at);
    }
    assert_eq!(kept(), start);
    let (pad_sources, pad_pairs) = pad();
    assert_eq!(pad_sources[2], [[(0x3002, INVALID_SOURCE, 0)]]);
    assert_eq!(
        pad_sources[3],
        [[(0x3009, INVALID_SOURCE, 0)]],
        "the player's choice counts"
    );
    assert_eq!(pad_sources[17], [[(0x3011, INVALID_SOURCE, 3)]]);
    assert!(pad_pairs.iter().all(|p| p.len() == 1));

    // The same with ours, and once more, as after a change of the keys.
    ORIGINAL_COMPILE.store(compile as *const () as usize, Ordering::Release);
    BASE.store(calls.base, Ordering::Release);
    let _on = crate::full::on_in_this_test();
    crate::full::keys_are_in(false);
    // A slot of a key the player took away since: the title keeps its pair.
    let (gone, gone_name) = (joaat("test_gone_source"), joaat("test_gone_name"));
    let known = || KEY_SOURCES.lock().unwrap_or_else(|e| e.into_inner());
    known().insert(gone, gone_name);
    let mut last = None;
    for round in 0..3 {
        // SAFETY: as above; the hook calls the title's compile first.
        let answer = unsafe { compile_hook(at) };
        assert_eq!(answer, ANSWERED.load(Ordering::Relaxed), "round {round}");
        assert_eq!(kept(), start, "round {round}");
        assert_eq!(
            compiled_single_source(at, gone),
            Some((NO_KEY, INVALID_SOURCE, 0)),
            "round {round}"
        );
        let (sources, pairs) = pad();
        assert_eq!(sources, pad_sources, "round {round}");
        let mut added = HashSet::new();
        for ((action, now), before) in actions.iter().zip(&pairs).zip(&pad_pairs) {
            assert!(
                now.starts_with(before),
                "{action:#x} in round {round}: {now:x?}, was {before:x?}"
            );
            assert!(now.len() > before.len(), "{action:#x}: no key and no mouse");
            added.extend(now[before.len()..].iter().map(|p| p.1));
        }
        // What came is on the keyboard and mouse only.
        for source in added {
            for (param, param2, _) in bindings(at, source).into_iter().flatten() {
                assert!(
                    param < 0x3000 && (param2 < 0x3000 || param2 == INVALID_SOURCE),
                    "{param:#x} {param2:#x}"
                );
            }
        }
        assert_eq!(
            *last.get_or_insert_with(|| pairs.clone()),
            pairs,
            "round {round} added more"
        );
    }
    known().remove(&gone);
    assert!(crate::full::plays(), "the keys are in");
    // The title's data is not there yet: the mode waits, and plays again from
    // the next compile that has it.
    let groups = (at_root + ROOT_SOURCES) as *mut u32;
    // SAFETY: the control data above, on this thread alone.
    unsafe {
        let whole = groups.replace(0);
        inject(at);
        assert!(crate::full::on() && !crate::full::plays());
        groups.write(whole);
        compile_hook(at);
    }
    assert!(crate::full::on() && crate::full::plays());
    // The mode ended: the title's own compile and nothing else.
    drop(_on);
    // SAFETY: as above.
    unsafe { compile_hook(at) };
    assert_eq!(compiled_single_source(at, gone), None);
    assert_eq!(pad().0, pad_sources);
    // The three rounds and the compile after the wait; while it waited nothing
    // of the title's changed.
    assert_eq!(TOLD.load(Ordering::Relaxed), 4);

    // What ends the mode here. Ours are in already:
    // SAFETY: as above.
    let why = crate::full::ended_by(|| unsafe {
        compile_hook(at);
        inject(at);
    });
    assert_eq!(why, "the title already has a source with a key of ours");
    // The resolver cannot be written:
    // SAFETY: as above, and the test's own page.
    let why = crate::full::ended_by(|| unsafe {
        compile(at);
        let mut was = 0;
        assert_ne!(
            VirtualProtect(at as *const _, 8, PAGE_READONLY, &mut was),
            0
        );
        inject(at);
        assert_ne!(
            VirtualProtect(at as *const _, 8, PAGE_READWRITE, &mut was),
            0
        );
    });
    assert_eq!(why, "the title's list of mappings could not be written");
    keyed(at, false);
    BASE.store(0, Ordering::Release);
    crate::full::fishing_mouse::set_layout(None, false);
    drop((sources, sets, named, own));
}
