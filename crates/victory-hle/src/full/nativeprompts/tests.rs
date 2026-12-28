//! The prompts' side of the title, checked without it.

use super::*;
use crate::full::sample::needs_sample;
use crate::full::testtitle::{Title, test_lock};

#[test]
fn a_ringed_list_gets_the_round_caps_there_are() {
    let list: IconList = [1024, 7, 1025, 99, 0, 0, 3, 0, 0xAB, 0xCD, 0, 0x0102_0304];
    let round = |icon| (icon >= 1024).then_some(icon + 1000);
    assert_eq!(
        with_round_caps(&list, round),
        Some([2024, 7, 2025, 99, 0, 0, 3, 0, 0xAB, 0xCD, 0, 0x0102_0304]),
        "only the icons counted, and nothing else of the list"
    );
    assert_eq!(with_round_caps(&list, |_| None), None);
}

#[test]
fn a_list_with_an_impossible_count_goes_through() {
    for count in [0, 7, u32::MAX] {
        let mut list: IconList = [1024; 12];
        list[ICON_COUNT] = count;
        assert_eq!(
            with_round_caps(&list, |icon| Some(icon + 1)),
            None,
            "{count}"
        );
    }
}

/// [`update_entry`] stops at `element`.
fn stops_at(gate: &Gate, element: usize) -> bool {
    gate.is_open() && gate.places[gate_place(element)].load(Ordering::Relaxed) != 0
}

/// One frame of the game: the device hook, then the text's update.
fn one_frame(texts: &mut Texts, gate: &Gate, frame: u64, element: usize) -> Option<u32> {
    gate.follow(texts);
    stops_at(gate, element)
        .then(|| texts.take_due(element, frame))
        .flatten()
}

#[test]
fn a_text_with_icons_is_laid_out_at_once_and_once_more() {
    let (mut texts, gate) = (Texts::new(), Gate::new());
    texts.drew_icons(0x1000, 0x21);
    assert_eq!(texts.take_due(0x1000, 5), None, "nothing changed yet");
    texts.lay_out_again(10);
    assert_eq!(
        one_frame(&mut texts, &gate, 10, 0x2000),
        None,
        "a text without icons"
    );
    let laid_out: Vec<_> = (10..100)
        .filter(|&n| one_frame(&mut texts, &gate, n, 0x1000) == Some(0x21))
        .collect();
    assert_eq!(laid_out, [10, 14]);
    assert!(!gate.is_open(), "nothing is left to look for");
    let none_due = |place: &AtomicU8| place.load(Ordering::Relaxed) == 0;
    assert!(gate.places.iter().all(none_due));
}

#[test]
fn a_frame_number_left_out_costs_no_layout() {
    let (mut texts, gate) = (Texts::new(), Gate::new());
    texts.drew_icons(0x1000, 0x21);
    texts.lay_out_again(10);
    let laid_out = |frames: &[u64], texts: &mut Texts| -> Vec<u64> {
        let due = |n: &u64| one_frame(texts, &gate, *n, 0x1000).is_some();
        frames.iter().copied().filter(due).collect()
    };
    assert_eq!(laid_out(&[10, 13, 15, 16, 40], &mut texts), [10, 15]);
    // Also with the whole time around the change left out.
    texts.lay_out_again(50);
    assert_eq!(laid_out(&[90, 91, 120], &mut texts), [90]);
}

/// Whichever frame it comes back in, its first update there has the icons of
/// the device in use.
#[test]
fn a_text_shown_again_much_later_is_laid_out_at_its_first_update() {
    for back in 300..320 {
        let (mut texts, gate) = (Texts::new(), Gate::new());
        texts.drew_icons(0x1000, 0x21);
        texts.lay_out_again(10);
        // Hidden, and so not updated, until then; the rest of the interface is.
        for n in 10..back {
            assert_eq!(one_frame(&mut texts, &gate, n, 0x2000), None);
        }
        let laid_out: Vec<_> = (back..back + 100)
            .filter(|&n| one_frame(&mut texts, &gate, n, 0x1000) == Some(0x21))
            .collect();
        assert_eq!(laid_out, [back]);
        assert!(!gate.is_open());
    }
}

#[test]
fn a_freed_text_stops_few_of_the_other_updates() {
    let (mut texts, gate) = (Texts::new(), Gate::new());
    texts.drew_icons(0x1000, 0x21);
    texts.lay_out_again(10);
    gate.follow(&texts);
    assert!(stops_at(&gate, 0x1000));
    let stopped = (1..=4096)
        .filter(|n| stops_at(&gate, 0x1000 + n * 0x160))
        .count();
    assert!(stopped <= 4096 / 100, "{stopped}");
}

/// What was due for the text before does not pass to the one that takes its
/// place.
#[test]
fn a_text_that_gives_way_takes_what_was_due_with_it() {
    let mut texts = Texts::new();
    texts.drew_icons(0x1000, 0x21);
    texts.lay_out_again(10);
    for n in 1..=MOST_TEXTS {
        texts.drew_icons(0x1000 + n * 0x100, 1);
    }
    assert_eq!(texts.take_due(0x1000, 20), None);
    assert_eq!(texts.take_due(0x1000 + MOST_TEXTS * 0x100, 20), None);
}

#[test]
fn the_oldest_text_gives_way_and_the_last_flags_count() {
    let mut texts = Texts::new();
    for n in 1..=MOST_TEXTS + 1 {
        texts.drew_icons(n * 0x100, 1);
    }
    texts.drew_icons(0x300, 0x80);
    texts.drew_icons(0x400, 0);
    texts.lay_out_again(0);
    assert_eq!(texts.take_due(0x100, 0), None);
    assert_eq!(texts.take_due(0x200, 0), Some(1));
    assert_eq!(texts.take_due(0x300, 0), Some(0x80));
    let kept = "a layout that asked for nothing changes nothing";
    assert_eq!(texts.take_due(0x400, 0), Some(1), "{kept}");
}

const STEP: DeviceStep = DeviceStep {
    before: Some(0),
    now: 1,
    title_did: false,
    listed: true,
    engaged: true,
    by_key: true,
};

#[test]
fn a_change_the_title_leaves_out_is_announced_once() {
    assert!(STEP.announce());
    let nobody = DeviceStep {
        by_key: false,
        engaged: false,
        ..STEP
    };
    assert!(nobody.announce(), "nobody signed in");
    let not = |change: fn(&mut DeviceStep)| {
        let mut step = STEP;
        change(&mut step);
        !step.announce()
    };
    assert!(not(|s| s.title_did = true), "the title did");
    assert!(not(|s| s.before = Some(1)), "no change");
    assert!(not(|s| s.before = None), "the first look");
    assert!(not(|s| s.now = NO_DEVICE), "no device");
    assert!(not(|s| s.listed = false), "not in the list");
    assert!(not(|s| s.by_key = false), "a pad's: the title announces it");
}

fn default_rows() -> Vec<KeyRow> {
    // Not the table in use: another test may have fitted that to its own data.
    let table: Vec<keymap::Binding> = keymap::list()
        .iter()
        .cloned()
        .map(|b| keymap::Binding {
            keys: b.defaults,
            ..b
        })
        .collect();
    key_rows(&table, inputrules::mouse_axis_rows())
}

fn rows_of(rows: &[KeyRow], action: &str) -> Vec<KeyRow> {
    let hash = joaat(action);
    rows.iter()
        .filter(|row| row.action == hash)
        .cloned()
        .collect()
}

#[test]
fn the_default_table_moves_with_wasd() {
    needs_sample!();
    let mut ahead: Vec<_> = rows_of(&default_rows(), "INPUT_MOVE_UD")
        .into_iter()
        .map(|row| (row.direction.unwrap() as usize, row.keys[0], row.stick))
        .collect();
    ahead.sort_by_key(|&(direction, ..)| direction);
    let (w, s) = (Some(u32::from(b'W')), Some(u32::from(b'S')));
    assert_eq!(
        ahead,
        [(0, w, Some(Stick::Left)), (2, s, Some(Stick::Left))]
    );
}

#[test]
fn what_the_mouse_moves_shows_the_mouse() {
    needs_sample!();
    let all = default_rows();
    for (action, source) in [
        ("INPUT_LOOK_LR", MOUSE_X),
        ("INPUT_LOOK_UD", MOUSE_Y),
        ("INPUT_LOCKPICK_SINGLE_STICK_LR", MOUSE_X),
        ("INPUT_LOCKPICK_RIGHT_UD", MOUSE_Y),
        // Moved by the mouse by its row of the key table alone.
        ("INPUT_MINIGAME_POOL_ADJUST_AIM_LR", MOUSE_X),
    ] {
        let rows = rows_of(&all, action);
        assert!(!rows.is_empty(), "{action}");
        for row in rows {
            let shown = (row.direction, row.keys[0], row.stick);
            assert_eq!(shown, (None, Some(source), Some(Stick::Right)), "{action}");
        }
    }
}

#[test]
fn an_axis_that_never_had_a_key_stays_the_titles_and_one_that_lost_it_does_not() {
    needs_sample!();
    let mut table = keymap::list().to_vec();
    for binding in table.iter_mut().filter(|b| b.action == "INPUT_MOVE_UD") {
        binding.keys = [None; 2];
    }
    let lost = rows_of(&key_rows(&table, &[]), "INPUT_MOVE_UD");
    assert_eq!(lost.len(), 2);
    assert!(lost.iter().all(|row| row.keys == [None; 2]));
    for binding in table.iter_mut().filter(|b| b.action == "INPUT_MOVE_UD") {
        binding.defaults = [None; 2];
    }
    assert!(rows_of(&key_rows(&table, &[]), "INPUT_MOVE_UD").is_empty());
}

/// Before the title has said anything of its actions, and once it has.
#[test]
fn the_default_tables_key_groups_are_all_drawn() {
    needs_sample!();
    for rows in [
        key_rows(keymap::list(), inputrules::axis_lines()),
        default_rows(),
    ] {
        let (groups, most) = keys::groups_of(rows);
        assert!((10..=most).contains(&groups), "{groups} of {most}");
    }
}

#[test]
fn a_menus_rows_are_marked_and_know_their_pad_button() {
    needs_sample!();
    let rows = default_rows();
    let accept = rows_of(&rows, "INPUT_FRONTEND_ACCEPT");
    let of_a_menu = |row: &KeyRow| row.menu && !row.buttons.is_empty();
    assert!(
        !accept.is_empty() && accept.iter().all(of_a_menu),
        "{accept:?}"
    );
    let jump = rows_of(&rows, "INPUT_JUMP");
    assert!(jump.iter().all(|row| !row.menu && !row.buttons.is_empty()));
}

/// Only keys of signs are asked for: a letter's cap says the key's name.
#[test]
fn the_layout_is_asked_for_signs_alone() {
    for key in [b'W', 0x20, 0x70, 0xA0, 0x26] {
        assert_eq!(printed_sign(key), None, "{key:#x}");
    }
}

mod titles {
    //! Stand-ins for the title's functions.

    use super::*;

    pub static EVENTS: AtomicU32 = AtomicU32::new(0);

    #[allow(clippy::too_many_arguments)]
    pub unsafe extern "system" fn draw(
        this: usize,
        list: usize,
        a3: usize,
        a4: usize,
        a5: u8,
        a6: u8,
        a7: u8,
        a8: u8,
        a9: u8,
        a10: usize,
        a11: usize,
    ) -> usize {
        assert_eq!([a5, a6, a7, a8, a9], [RINGED, 6, 7, 8, 9]);
        this + list + a3 + a4 + a10 + a11
    }

    /// Draws icons.
    pub unsafe extern "system" fn layout(
        element: usize,
        mask: usize,
        a3: usize,
        a4: usize,
    ) -> usize {
        DREW.set(true);
        element + mask + a3 + a4
    }

    /// What [`event`] answers.
    pub const ANSWER: u64 = 0xA5A5_0004_0000_0003;

    pub unsafe extern "system" fn event() -> u64 {
        EVENTS.fetch_add(1, Ordering::Relaxed);
        ANSWER
    }

    pub unsafe extern "system" fn panel(panel: usize, slot: u32, icon: u32, a4: usize) -> usize {
        panel + slot as usize + icon as usize + a4
    }

    /// Somebody is signed in.
    pub unsafe extern "system" fn engaged() -> u8 {
        1
    }

    /// The sum of `1000 * event + kind` over what was sent.
    pub static SENT: AtomicU32 = AtomicU32::new(0);

    pub unsafe extern "system" fn object(device: u32) -> usize {
        device as usize + 100
    }

    pub unsafe extern "system" fn kind(out: *mut u32, object: usize) {
        assert_eq!(object, 102);
        // SAFETY: the caller's own variable.
        unsafe { out.write(5) };
    }

    pub unsafe extern "system" fn send(
        event: u32,
        nothing: usize,
        argument: *const u64,
        flags: usize,
    ) -> usize {
        assert_eq!((nothing, flags), (0, 0));
        // SAFETY: the caller's own variable.
        let kind = unsafe { argument.read() } as u32;
        SENT.fetch_add(event * 1000 + kind, Ordering::AcqRel);
        0
    }

    pub fn put() {
        for (original, function) in [
            (&ORIGINAL_DRAW, draw as *const () as usize),
            (&ORIGINAL_LAYOUT, layout as *const () as usize),
            (&ORIGINAL_DEVICE_EVENT, event as *const () as usize),
            (&ORIGINAL_STICK_PANEL, panel as *const () as usize),
        ] {
            original.store(function, Ordering::Release);
        }
        *texts() = Texts::new();
        GATE.follow(&texts());
        PLAYED.store(false, Ordering::Release);
        DEVICE_BEFORE.store(u32::MAX, Ordering::Release);
    }
}

/// With the mode off the hooks do nothing but the title's part, also without
/// the image's address.
#[test]
fn with_the_mode_off_the_title_draws_and_announces() {
    let _lock = test_lock();
    titles::put();
    let before = titles::EVENTS.load(Ordering::Relaxed);
    let element = vec![0x21u32; ELEMENT_FLAGS / 4 + 1];
    let at = element.as_ptr() as usize;
    // SAFETY: the originals are the stand-ins, which take any numbers.
    unsafe {
        let drawn = draw_hook(1, 20, 300, 4000, RINGED, 6, 7, 8, 9, 50_000, 600_000);
        assert_eq!(drawn, 654_321);
        assert_eq!(layout_hook(at, 1, 20, 300), at + 321);
        assert_eq!(device_hook(), titles::ANSWER);
        let icon = LEFT_STICK_ICON as usize;
        assert_eq!(stick_panel_hook(1000, 0, LEFT_STICK_ICON, 0), 1000 + icon);
    }
    assert!(texts().find(at).is_none(), "nothing is remembered");
    assert_eq!(titles::EVENTS.load(Ordering::Relaxed), before + 1);
    let device = DEVICE_BEFORE.load(Ordering::Relaxed);
    assert_eq!(device, u32::MAX, "no device looked at");
}

/// A title image with the last input of `device` and a prompt list of zeros,
/// which the hook leaves alone.
fn title_with(device: u32) -> Title {
    let title = Title::new();
    title.put(LAST_INPUT, 0x0010_0000 | device);
    title.put(ANNOUNCED_DEVICE, 1u8);
    title.put(PROMPT_LIST, 0usize);
    BASE.store(title.base, Ordering::Release);
    title
}

/// The texts on screen are built again when the mode begins, when another
/// device is used and when the mode ends; the second time in the frames after
/// that too, though the mode is off by then.
#[test]
fn the_prompts_on_screen_follow_the_mode_and_the_device() {
    let _lock = test_lock();
    titles::put();
    let base_was = BASE.load(Ordering::Acquire);
    let title = title_with(1);
    title.put(DEVICES, [0usize; 32]);
    title.put_function(ENGAGED, titles::engaged as *const () as usize);
    let element = vec![0x21u32; ELEMENT_FLAGS / 4 + 1];
    let at = element.as_ptr() as usize;
    let due = || texts().find(at).map(|text| text.due);
    let settle = || {
        texts().take_due(at, u64::MAX);
        GATE.follow(&texts());
    };
    // SAFETY: the stand-ins and the test's image, for all that follow.
    let frame = || assert_eq!(unsafe { device_hook() }, titles::ANSWER);

    let on = crate::full::on_in_this_test();
    // SAFETY: as above.
    unsafe { layout_hook(at, 1, 0, 0) };
    assert_eq!(due(), Some(0), "remembered, and right as it is");
    frame();
    assert_eq!(due(), Some(AT_ONCE | LATER), "the mode began");
    assert!(GATE.is_open());
    settle();
    frame();
    assert_eq!(due(), Some(0), "nothing changed");
    title.put(LAST_INPUT, 0x0010_0002u32);
    frame();
    assert_eq!(due(), Some(AT_ONCE | LATER), "another device");
    settle();

    drop(on);
    frame();
    assert_eq!(due(), Some(AT_ONCE | LATER), "the mode ended");
    settle();
    title.put(LAST_INPUT, 0x0010_0003u32);
    frame();
    assert_eq!(due(), Some(0), "not the mode's any more");
    assert!(!GATE.is_open());

    titles::put();
    BASE.store(base_was, Ordering::Release);
}

/// The keyboard was used last before the mode began, and the title was told
/// of the pad: it is told of the keyboard in the mode's first frame.
#[test]
fn the_device_in_use_as_the_mode_begins_is_announced_once() {
    let _lock = test_lock();
    titles::put();
    let base_was = BASE.load(Ordering::Acquire);
    // A key of device 2; the title was told of device 1.
    let title = title_with(2);
    title.put(LAST_INPUT, 0x0000_0002u32);
    title.put(DEVICES, [0x1_0000usize; 32]);
    for (at, function) in [
        (ENGAGED, titles::engaged as *const () as usize),
        (DEVICE_OBJECT, titles::object as *const () as usize),
        (DEVICE_KIND, titles::kind as *const () as usize),
        (SEND_EVENT, titles::send as *const () as usize),
    ] {
        title.put_function(at, function);
    }
    DEVICE_CHANGED_EVENT.store(77, Ordering::Release);
    titles::SENT.store(0, Ordering::Release);
    let on = crate::full::on_in_this_test();
    for frame in 0..3 {
        // SAFETY: the stand-ins and the test's image.
        assert_eq!(unsafe { device_hook() }, titles::ANSWER);
        let sent = titles::SENT.load(Ordering::Acquire);
        assert_eq!(sent, 77_005, "frame {frame}: the event and the kind, once");
        // SAFETY: a byte of the test's image.
        let told = unsafe { memcheck::read::<u8>(title.base + ANNOUNCED_DEVICE) };
        assert_eq!(told, Some(2));
    }
    drop(on);
    titles::put();
    DEVICE_CHANGED_EVENT.store(0, Ordering::Release);
    BASE.store(base_was, Ordering::Release);
}

/// The bytes the native ARM64 build of the program has for [`update_entry`] are what the assembler made of the
/// assembly they are written from (`victory_prompts_update`, which says how it differs from [`update_entry`]).
#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn the_bytes_are_the_assemblers_routine() {
    let names = [
        ("gate_at", (&raw const GATE_AT) as u64),
        ("original_at", (&raw const ORIGINAL_AT) as u64),
        ("updated", element_updated as *const () as u64),
    ];
    let blob = &update_bytes::UPDATE;
    // SAFETY: the routine's start.
    let same = unsafe { victory_loader::x86_blob::same_as_compiled(blob, victory_prompts_update as *const u8, &names) };
    assert_eq!(same, Ok(49));
    // A word taken for another's is seen.
    let swapped = [("gate_at", names[1].1), ("original_at", names[0].1), names[2]];
    // SAFETY: as above.
    assert!(unsafe { victory_loader::x86_blob::same_as_compiled(blob, victory_prompts_update as *const u8, &swapped) }.is_err());
}

/// A stand-in for the title's code around the place, x86-64 code in a page of ours (so that the native ARM64 build of
/// the program runs it too). At its start `run(element, entry, saw)`: it sets the registers the entry has to keep,
/// calls `entry` and writes down what they are after it. At +0x100 a `ret`: the function as it was.
#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
fn stand_in() -> usize {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
    const RUN: &[&[u8]] = &[
        &[0x53],                                     // push rbx
        &[0x55],                                     // push rbp
        &[0x48, 0x83, 0xEC, 0x18],                   // sub rsp, 24
        &[0x4C, 0x89, 0xC3],                         // mov rbx, r8
        &[0x48, 0x89, 0xD0],                         // mov rax, rdx
        &[0x48, 0xC7, 0xC2, 0x22, 0x00, 0x00, 0x00], // mov rdx, 0x22
        &[0x49, 0xC7, 0xC0, 0x88, 0x00, 0x00, 0x00], // mov r8, 0x88
        &[0x49, 0xC7, 0xC1, 0x99, 0x00, 0x00, 0x00], // mov r9, 0x99
        &[0x49, 0xC7, 0xC2, 0x10, 0x10, 0x00, 0x00], // mov r10, 0x1010
        &[0x49, 0xC7, 0xC3, 0x11, 0x11, 0x00, 0x00], // mov r11, 0x1111
        &[0x48, 0xC7, 0xC5, 0x55, 0x55, 0x00, 0x00], // mov rbp, 0x5555
        &[0x66, 0x49, 0x0F, 0x6E, 0xC2],             // movq xmm0, r10
        &[0x66, 0x49, 0x0F, 0x6E, 0xEB],             // movq xmm5, r11
        &[0xFF, 0xD0],                               // call rax
        &[0x48, 0x89, 0x0B],                         // mov [rbx], rcx
        &[0x48, 0x89, 0x53, 0x08],                   // mov [rbx + 8], rdx
        &[0x4C, 0x89, 0x43, 0x10],                   // mov [rbx + 16], r8
        &[0x4C, 0x89, 0x4B, 0x18],                   // mov [rbx + 24], r9
        &[0x4C, 0x89, 0x53, 0x20],                   // mov [rbx + 32], r10
        &[0x4C, 0x89, 0x5B, 0x28],                   // mov [rbx + 40], r11
        &[0x48, 0x89, 0x6B, 0x30],                   // mov [rbx + 48], rbp
        &[0x66, 0x0F, 0xD6, 0x43, 0x38],             // movq [rbx + 56], xmm0
        &[0x66, 0x0F, 0xD6, 0x6B, 0x40],             // movq [rbx + 64], xmm5
        &[0x48, 0x89, 0x43, 0x48],                   // mov [rbx + 72], rax
        &[0x48, 0x83, 0xC4, 0x18],                   // add rsp, 24
        &[0x5D],                                     // pop rbp
        &[0x5B],                                     // pop rbx
        &[0xC3],                                     // ret
    ];
    let code = RUN.concat();
    assert!(code.len() < 0x100);
    // SAFETY: a fresh page of ours, executable and writable, written within its size.
    unsafe {
        let page = VirtualAlloc(std::ptr::null(), 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE) as usize;
        assert_ne!(page, 0);
        std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
        ((page + 0x100) as *mut u8).write(0xC3);
        page
    }
}

/// Runs the entry as the title would, with a stand-in for the code around it, and looks at the registers after it:
/// the bytes the native ARM64 build of the program has, in both builds, and in the x86-64 build [`update_entry`] too.
#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
#[test]
fn the_entry_in_the_middle_of_a_function_keeps_its_registers() {
    let _lock = test_lock();
    let page = stand_in();
    // SAFETY: the stand-in's start: an element, an entry and ten words to write in, nothing back.
    let run: unsafe extern "system" fn(usize, usize, *mut [u64; 10]) = unsafe { std::mem::transmute(page) };
    ORIGINAL_ELEMENT_UPDATE.store(page + 0x100, Ordering::Release);
    let bytes = update_bytes_at().expect("the bytes are placed");
    #[cfg(target_arch = "x86_64")]
    let entries = [bytes, update_entry as *const () as usize];
    #[cfg(not(target_arch = "x86_64"))]
    let entries = [bytes];
    for entry in entries {
        keeps_its_registers(run, entry);
    }
}

/// The body of the test above for one `entry`.
#[cfg(all(windows, any(target_arch = "x86_64", target_arch = "arm64ec")))]
fn keeps_its_registers(run: unsafe extern "system" fn(usize, usize, *mut [u64; 10]), entry: usize) {
    // Many of them, so that the entry's hash is compared with `gate_place`
    // for many addresses.
    const ELEMENTS: usize = 64;
    const WORDS: usize = ELEMENT_FLAGS / 4 + 1;
    titles::put();
    let mut elements = vec![0u32; ELEMENTS * WORDS];
    let first = elements.as_mut_ptr() as usize;
    for n in 0..ELEMENTS {
        let at = first + n * WORDS * 4;
        texts().drew_icons(at, 0x21);
        // Closed; open for another element's sake; open for this one.
        for (step, flags) in [(0, 0), (1, 0), (2, 0x21)] {
            if step == 1 {
                let elsewhere = &GATE.places[(gate_place(at) + 1) % GATE_PLACES];
                elsewhere.store(1, Ordering::Relaxed);
                GATE.open.store(true, Ordering::Release);
            } else if step == 2 {
                texts().lay_out_again(frame());
                GATE.follow(&texts());
            }
            let mut saw = [0; 10];
            // SAFETY: a stand-in caller and an element as large as the part
            // that is touched.
            unsafe { run(at, entry, &raw mut saw) };
            let want = [
                at as u64,
                0x22,
                0x88,
                0x99,
                0x1010,
                0x1111,
                0x5555,
                0x1010,
                0x1111,
                entry as u64,
            ];
            assert_eq!(saw, want, "{n} {step}");
            // SAFETY: the last word of the element, read through a pointer.
            let left = unsafe { ((at + ELEMENT_FLAGS) as *const u32).read_volatile() };
            assert_eq!(left, flags, "{n} {step}");
        }
        titles::put();
    }
    assert!(!GATE.is_open());
    drop(elements);
}
