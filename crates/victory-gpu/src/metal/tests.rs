//! Tests of the Metal bridge, run under Wine with the bridge on the paths
//! (VICTORY_METAL_DLL, WINEDLLPATH, VICTORY_MSC_LIB; the Wine test runner sets
//! them when the bridge is built). Without it each test prints SKIPPED and
//! passes.

use std::time::{Duration, Instant};

use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

use super::*;

fn bridge(test: &str) -> Option<&'static Metal> {
    let m = metal();
    if m.is_none() {
        println!("SKIPPED {test}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
    }
    m
}

/// Committed memory of our own, 64 KiB aligned as title memory is.
struct Memory {
    at: *mut u8,
    len: usize,
}

impl Memory {
    /// Below 2^40, as title memory is: where Wine gives a place past it (see [`Memory::below`]), another is asked for.
    fn new(len: usize) -> Memory {
        // SAFETY: a plain allocation of fresh pages.
        let at = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        assert!(!at.is_null());
        if at as usize + len <= 1 << 40 {
            return Memory { at: at.cast(), len };
        }
        // SAFETY: the allocation above, unused.
        unsafe { VirtualFree(at, 0, MEM_RELEASE) };
        Memory { at: Self::below(len, MEM_RESERVE | MEM_COMMIT) as *mut u8, len }
    }

    /// `len` bytes of address space, or of memory (`kind`), below 2^40: the page tables pass over a page past it, and
    /// Wine now and then gives one there where no place is asked for.
    fn below(len: usize, kind: u32) -> usize {
        use windows_sys::Win32::System::Memory::{
            MEM_ADDRESS_REQUIREMENTS, MEM_EXTENDED_PARAMETER, MemExtendedParameterAddressRequirements, VirtualAlloc2,
        };
        let mut requirements = MEM_ADDRESS_REQUIREMENTS {
            LowestStartingAddress: crate::watch::title_floor() as *mut _,
            HighestEndingAddress: ((1usize << 40) - 1) as *mut _,
            Alignment: 0,
        };
        let mut parameter = MEM_EXTENDED_PARAMETER::default();
        parameter.Anonymous1._bitfield = MemExtendedParameterAddressRequirements as u64;
        parameter.Anonymous2.Pointer = (&raw mut requirements).cast();
        // SAFETY: a fresh allocation of ours; the parameter points at `requirements`, which outlives the call.
        let at = unsafe {
            VirtualAlloc2(
                windows_sys::Win32::System::Threading::GetCurrentProcess(),
                std::ptr::null(),
                len,
                kind,
                PAGE_READWRITE,
                &mut parameter,
                1,
            )
        } as usize;
        assert!(at != 0 && at + len <= 1 << 40, "memory below 2^40: {at:#x}");
        at
    }

    /// As `new`, at the start of a 4 MiB window that is all this test's and
    /// that the page tables name nothing in: no other test of the process
    /// has memory there to leave a window over it (`pages::name_holding`'s
    /// windows stay for the run), so what is wrapped here is named only when
    /// this test names it. Below 2^40, as title memory is.
    fn apart(len: usize) -> Memory {
        const WINDOW: usize = 4 << 20;
        assert!(len <= WINDOW);
        loop {
            // (One found named stays reserved, so the next is elsewhere.)
            let room = Self::below(2 * WINDOW, MEM_RESERVE);
            let at = (room + WINDOW - 1) & !(WINDOW - 1);
            // (Nor may a wrap begin there: one no page is named by is not seen above, and `memory::wrap` leaves one of the same length.)
            if pages::tests_covered(at as u64, WINDOW as u64) || memory::tests_wrap(at).is_some() {
                continue;
            }
            // SAFETY: inside the reservation above.
            let at = unsafe { VirtualAlloc(at as *const _, len, MEM_COMMIT, PAGE_READWRITE) };
            assert!(!at.is_null());
            return Memory { at: at.cast(), len };
        }
    }

    fn bytes(&self) -> &mut [u8] {
        // SAFETY: our committed pages; tests read them only when the GPU is done.
        unsafe { std::slice::from_raw_parts_mut(self.at, self.len) }
    }

    fn words(&self) -> &mut [u32] {
        // SAFETY: as `bytes`; the allocation is page-aligned.
        unsafe { std::slice::from_raw_parts_mut(self.at.cast(), self.len / 4) }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: our allocation, no longer used.
        unsafe { VirtualFree(self.at.cast(), 0, MEM_RELEASE) };
    }
}

/// mac (`VICTORY_HDR`): without the switch the bridge asks nothing of the
/// screens and says the display has no room (`on` 0); the nits SDR white is
/// shown at are the reference's 203 unless asked for otherwise.
#[test]
fn the_display_has_no_hdr_room_without_the_switch() {
    let Some(m) = bridge("the_display_has_no_hdr_room_without_the_switch") else { return };
    if std::env::var_os("VICTORY_HDR").is_some() || std::env::var_os("VICTORY_HDR_PAPER_WHITE").is_some() {
        return;
    }
    let display = m.bridge.hdr_display();
    assert_eq!((display.on, display.max_nits, display.paper_white), (0, 0.0, 203.0));
}

/// mac (`crate::overlay_picture`, tools/macos/metal-bridge-menu.sh): the menu
/// lies over the middle of the picture, clear past its corners, and nothing
/// of the picture beside it changes; on a PQ layer too.
#[test]
fn the_menu_lies_over_the_middle_of_the_picture_alone() {
    use super::bridge::MenuArgs;
    let Some(m) = bridge("the_menu_lies_over_the_middle_of_the_picture_alone") else { return };
    let says = "P\tКартинка\t1\nR\tСчётчик\ts\tвключён\t1\tn\t1\nA\tслова";
    // The size of a window, and where the menu lies in it: 820 x 546 units of whole halves of a pixel, in the middle.
    for (width, height, unit) in [(1280usize, 720usize, 1.0f64), (1920, 1080, 1.5), (3440, 1876, 2.5)] {
        let (w, h) = ((820.0 * unit) as usize, (546.0 * unit) as usize);
        // (Placed from the lower edge, in whole pixels.)
        let (x, y) = ((width - w) / 2, height - h - (height - h) / 2);
        for pq in [0, 1] {
            let draw = |says: &str| {
                let mut texels = vec![0u32; width * height];
                let mut a = MenuArgs {
                    op: MenuArgs::TEST,
                    slot: pq,
                    value: texels.as_mut_ptr() as u64,
                    text: if says.is_empty() { 0 } else { says.as_ptr() as u64 },
                    bytes: says.len() as u64,
                    width: width as u64,
                    height: height as u64,
                    ..Default::default()
                };
                // SAFETY: the entry's struct; the words and the texels live until it returns.
                unsafe { m.bridge.call(Call::MenuLive, &mut a) };
                assert_eq!(a.ok, 1, "{width} x {height}, PQ {pq}");
                texels
            };
            let (without, with) = (draw(""), draw(says));
            let mut changed = 0;
            for (i, (a, b)) in without.iter().zip(&with).enumerate() {
                let (px, py) = (i % width, i / width);
                let inside = (x..x + w).contains(&px) && (y..y + h).contains(&py);
                assert!(inside || a == b, "{px},{py} of {width} x {height}, PQ {pq}: {a:08x} became {b:08x}");
                changed += usize::from(a != b);
            }
            assert!(changed * 10 > w * h * 9, "{changed} texels of {} changed, PQ {pq}", w * h);
            // Its corner is cut: the picture's own there.
            assert_eq!(with[y * width + x], without[y * width + x], "the corner, PQ {pq}");
        }
    }
}

/// `crate::live`: with no window's layer the numbers of HDR cannot be had,
/// the counter can, and what was asked for is taken back.
#[test]
fn the_menus_options_answer_what_they_are() {
    use super::bridge::MenuArgs;
    let Some(m) = bridge("the_menus_options_answer_what_they_are") else { return };
    let ask = |op, slot, value| {
        let mut a = MenuArgs { op, slot, value, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::MenuLive, &mut a) };
        (a.value, a.ok)
    };
    let was = ask(MenuArgs::LOOK, 0, 0);
    assert_eq!(ask(MenuArgs::SET, 0, 0), (0, 1));
    assert_eq!(ask(MenuArgs::SET, 0, 1), (1, 1));
    assert_eq!(ask(MenuArgs::LOOK, 0, 0), (1, 1));
    assert_eq!(ask(MenuArgs::SET, 0, u64::MAX), was);
    assert_eq!(ask(MenuArgs::LOOK, 4, 300), ask(MenuArgs::LOOK, 4, 0), "a look changes nothing");
    assert_eq!(ask(MenuArgs::LOOK, 7, 0), (0, 0), "no such option");
}

/// `VICTORY_METAL_REFIT_ASK`: the library's entry is the one meant, and with
/// no window's layer it knows nothing, so that a present drains as before.
#[test]
fn a_layer_that_is_not_there_does_not_fit() {
    let Some(m) = bridge("a_layer_that_is_not_there_does_not_fit") else { return };
    let mut a = bridge::LayerFits { ok: 7, fits: 7 };
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(bridge::Call::LayerFits, &mut a) };
    assert_eq!((a.ok, a.fits), (0, 0));
    assert!(!m.bridge.layer_fits());
}

/// mac (`VICTORY_HDR`): the passes of a PQ layer, drawn on the GPU against
/// the same sums on the CPU, in steps of 1,023: the title's HDR10 plane is
/// shown as it is, an SDR picture and the interface are brought to BT.2020
/// PQ with white at 203 nits (code 594, 0.58 of the range), and the picture
/// with the interface in one pass is what two passes give.
#[test]
fn a_pq_layer_shows_the_hdr10_plane_as_it_is_and_brings_sdr_to_it() {
    let Some(m) = bridge("a_pq_layer_shows_the_hdr10_plane_as_it_is_and_brings_sdr_to_it") else { return };
    let mut a = bridge::HdrTestArgs::default();
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::HdrTest, &mut a) };
    println!("{a:?}");
    if std::env::var("VICTORY_METAL_PRESENT_SHARP").is_ok_and(|v| v == "0") {
        println!("SKIPPED a_pq_layer_shows_the_hdr10_plane_as_it_is_and_brings_sdr_to_it: VICTORY_METAL_PRESENT_SHARP=0");
        return;
    }
    assert_eq!(a.ok, 1, "the passes did not build");
    assert_eq!(a.scene, 0, "the HDR10 plane is changed on its way");
    assert!(a.sdr <= 1, "an SDR picture is {} steps off", a.sdr);
    assert!(a.ui <= 1, "the interface is {} steps off", a.ui);
    assert!(a.one <= 1, "one pass is {} steps off two", a.one);
    if std::env::var_os("VICTORY_HDR_PAPER_WHITE").is_none() {
        assert!((593..=595).contains(&a.white), "SDR white is code {}", a.white);
    }
}

/// mac (`VICTORY_HDR_LAYER_WHITE=100`): the title's HDR10 plane, an SDR
/// picture and the interface come out at 100 of 203 of their light, SDR white
/// at 100 nits (code 520), and one pass is still what two give.
#[test]
fn a_pq_layer_with_a_white_of_its_own_has_everything_brought_to_it() {
    let Some(m) = bridge("a_pq_layer_with_a_white_of_its_own_has_everything_brought_to_it") else { return };
    if std::env::var("VICTORY_METAL_PRESENT_SHARP").is_ok_and(|v| v == "0") {
        println!("SKIPPED a_pq_layer_with_a_white_of_its_own_has_everything_brought_to_it: VICTORY_METAL_PRESENT_SHARP=0");
        return;
    }
    let mut a = bridge::HdrTestArgs { most: 100.0, ..Default::default() };
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::HdrTest, &mut a) };
    println!("{a:?}");
    assert_eq!(a.ok, 1, "the passes did not build");
    assert!(a.scene <= 1 && a.sdr <= 1 && a.ui <= 1, "steps off: {a:?}");
    assert!(a.one <= 1, "one pass is {} steps off two", a.one);
    if std::env::var_os("VICTORY_HDR_PAPER_WHITE").is_none() {
        assert!((519..=521).contains(&a.white), "SDR white is code {}", a.white);
    }
}

/// mac (`VICTORY_HDR`): the screen asked is the one the title's window opens
/// on, and only one with 2.5 times SDR white and more is an HDR one.
#[test]
fn hdr_is_decided_by_the_screen_the_window_opens_on() {
    let Some(m) = bridge("hdr_is_decided_by_the_screen_the_window_opens_on") else { return };
    // The first screen, and one to its right whose lower edge is 100 points higher, in the system's coordinates.
    let on = |n: u64, secondary: &str| {
        let mut a = bridge::HdrTestArgs { op: 1, n, ..Default::default() };
        a.frames[..12].copy_from_slice(&[0., 0., 1728., 1117., 1728., 100., 1920., 1080., -1000., 0., 1000., 800.]);
        a.secondary[..secondary.len()].copy_from_slice(secondary.as_bytes());
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::HdrTest, &mut a) };
        a.at
    };
    assert_eq!([on(1, ""), on(2, ""), on(3, "")], [0, 0, 0]);
    assert_eq!([on(1, "1"), on(2, "1"), on(3, "1")], [0, 1, 0], "\"1\" is the only other screen, or the window opens on the first");
    // Points of the Windows desktop go down from the first screen's upper edge: the second spans -63 to 1017.
    assert_eq!([on(3, "1800,-60"), on(3, "1800,1016"), on(3, "1800,1018"), on(3, "-5,400"), on(3, "10,10")], [1, 1, 0, 2, 0]);
    assert_eq!(on(2, "left"), 0, "not a display by the title's window rule: the first screen");
    assert_eq!(on(0, ""), -1);
    let told = |most: f64| {
        let mut a = bridge::HdrTestArgs { op: 2, most, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::HdrTest, &mut a) };
        a.nits.round()
    };
    assert_eq!([told(0.0), told(1.0), told(2.0), told(f64::NAN)], [0.; 4], "no HDR screen");
    assert_eq!([told(2.5), told(5.0), told(16.0), told(32.0)], [250., 500., 1000., 1000.]);
}

/// mac (`VICTORY_HDR=1` set for this test alone, by hand): what this Mac's
/// screen says, through Wine's driver as in a run. Prints; asserts nothing
/// of the screen.
#[test]
fn what_the_screen_says_with_the_switch() {
    let Some(m) = bridge("what_the_screen_says_with_the_switch") else { return };
    if !crate::switch::on("VICTORY_HDR") {
        println!("SKIPPED what_the_screen_says_with_the_switch: VICTORY_HDR is not set");
        return;
    }
    let told = crate::hdr::display_info();
    println!("{told:?}, {:?}", m.bridge.hdr_display());
    assert_eq!(told.is_some(), m.bridge.hdr_display().on != 0);
}

#[test]
fn wrapped_memory_is_filled_then_copied_by_the_gpu_in_order() {
    let Some(m) = bridge("wrapped_memory_is_filled_then_copied_by_the_gpu_in_order") else { return };
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let mut s = Stream::default();
    s.fill(w.handle, 0x1_0000, 0x1_0000, 0xab);
    s.barrier();
    s.copy((w.handle, 0x1_0000), (w.handle, 0x4_0000), 0x100);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    let b = memory.bytes();
    assert!(b[0x1_0000..0x2_0000].iter().all(|&x| x == 0xab));
    assert!(b[0x4_0000..0x4_0100].iter().all(|&x| x == 0xab), "the copy ran before the fill");
    assert_eq!((b[0xffff], b[0x2_0000], b[0x4_0100]), (0, 0, 0));
    assert_eq!(m.errors(), 0);
    m.release(w.handle);
}

/// `VICTORY_METAL_SKIP_DISPATCH`: the dispatches of a pipeline the bridge was
/// told to leave out do not run, direct or from a buffer; those of another
/// pipeline of the same program beside them do, and what stands behind them
/// in the stream too. (count-test.hlsl adds the groups that ran to the first
/// word of a page. With `VICTORY_METAL_AB=skip` in the shell's environment:
/// the first half, where they all run.)
#[cfg(victory_dxc_metal)]
#[test]
fn dispatches_left_out_do_not_run_and_their_neighbours_do() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "dispatches_left_out_do_not_run_and_their_neighbours_do";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let made = || m.compute_pipeline(&container);
    let (kept, left) = match (made(), made()) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        (a, b) => panic!("pipelines: {:?} {:?}", a.err(), b.err()),
    };
    assert_ne!(kept.handle, left.handle);
    m.skip_dispatches(left.handle);
    let runs = !std::env::var("VICTORY_METAL_AB").is_ok_and(|v| v == "skip");
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    const PAGE: usize = 0x1_0000;
    let at = |k: usize| (k * PAGE) as u64;
    // Records of indirect dispatches in page 8: (groups, 1, 1), 16 bytes each.
    let records = |words: &mut [u32], groups: &[u32]| {
        for (i, g) in groups.iter().enumerate() {
            words[8 * PAGE / 4 + 4 * i..][..4].copy_from_slice(&[*g, 1, 1, 0]);
        }
    };
    let words = memory.words();
    words.fill(0);
    records(words, &[3, 4, 5]);
    let mut s = Stream::default();
    let direct = |s: &mut Stream, p: &ComputePipeline, page: usize, groups: u32| {
        s.dispatch(p.handle, p.threads, (0, 0), &(w.gpu + at(page)).to_le_bytes(), [groups, 1, 1]);
    };
    let from_buffer = |s: &mut Stream, p: &ComputePipeline, page: usize, record: u64| {
        let arguments = (w.gpu + at(page)).to_le_bytes();
        let what = stream::Indirect::Dispatch { pipeline: p.handle, threads: p.threads, heaps: (0, 0), arguments: &arguments };
        s.indirect(what, (w.handle, at(8) + 16 * record), 16, 1, None, 1 << 20);
    };
    // Kept and left in turns, with and without barriers between; into pages of their own.
    direct(&mut s, &kept, 0, 2);
    direct(&mut s, &left, 1, 6);
    s.barrier();
    direct(&mut s, &left, 1, 6);
    direct(&mut s, &kept, 0, 7);
    s.barrier();
    from_buffer(&mut s, &kept, 2, 0);
    from_buffer(&mut s, &left, 3, 1);
    from_buffer(&mut s, &kept, 2, 2);
    s.barrier();
    from_buffer(&mut s, &left, 3, 1);
    s.barrier();
    direct(&mut s, &kept, 4, 1);
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let words = memory.words();
    let counted = [0, 1, 2, 3, 4].map(|page| words[page * PAGE / 4]);
    let all = [9, 12, 8, 8, 1];
    assert_eq!(counted, if runs { [9, 0, 8, 0, 1] } else { all }, "{name}: groups counted by page");
    for p in [kept, left] {
        m.release(p.handle);
    }
    m.release(w.handle);
}

/// `VICTORY_METAL_BARRIER_FREE`: between two dispatches of pipelines the
/// bridge was told are of one group, with only barriers between them, the
/// title's barrier is not sent; between two groups, and between a group's
/// dispatch and one of no group, it is. The clamp of indirect dispatches'
/// groups gathers through a barrier not sent: one batch for the run, and each
/// record clamped as without (a record that asks too many groups runs none).
/// What the dispatches count is what they count without the switch: they add
/// with atomics, to pages of their own or to one, so the test also says the
/// list is believed and not checked. With `VICTORY_METAL_BARRIER_FREE_CHECK=1`
/// a dispatch that writes the next one's indirect record is seen: that
/// record differs when the clamp looks again. (With
/// `VICTORY_METAL_AB=barrier_free` in the shell's environment: the first
/// half, where every barrier is sent.)
#[cfg(victory_dxc_metal)]
#[test]
fn barriers_between_dispatches_of_one_group_are_not_sent() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "barriers_between_dispatches_of_one_group_are_not_sent";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let made = || m.compute_pipeline(&container).expect("a pipeline");
    // Two of group 1, one of group 2, one of none.
    let (a, b, other, alone) = (made(), made(), made(), made());
    m.barrier_free(a.handle, 1);
    m.barrier_free(b.handle, 1);
    m.barrier_free(other.handle, 2);
    let halves = std::env::var("VICTORY_METAL_AB").is_ok_and(|v| v == "barrier_free");
    let check = std::env::var("VICTORY_METAL_BARRIER_FREE_CHECK").is_ok_and(|v| v == "1");
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    const PAGE: usize = 0x1_0000;
    let at = |k: usize| (k * PAGE) as u64;
    let direct = |s: &mut Stream, p: &ComputePipeline, page: usize, groups: u32| {
        s.dispatch(p.handle, p.threads, (0, 0), &(w.gpu + at(page)).to_le_bytes(), [groups, 1, 1]);
    };
    // (The record of an indirect dispatch: 16 bytes at `record_at` of the wrap.)
    let from_buffer = |s: &mut Stream, p: &ComputePipeline, page: usize, record_at: u64| {
        let arguments = (w.gpu + at(page)).to_le_bytes();
        let what = stream::Indirect::Dispatch { pipeline: p.handle, threads: p.threads, heaps: (0, 0), arguments: &arguments };
        s.indirect(what, (w.handle, record_at), 16, 1, None, 1 << 20);
    };
    let run = |s: &mut Stream| {
        let before = m.bridge.barrier_free_count();
        let serial = m.submit(s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        // (The check's count comes from the buffer's completed handler.)
        std::thread::sleep(Duration::from_millis(50));
        let after = m.bridge.barrier_free_count();
        [after.skipped - before.skipped, after.joined - before.joined, after.checked - before.checked, after.changed - before.changed]
    };
    let words = memory.words();
    words.fill(0);
    // 1. Direct dispatches: a|b|a of one group (two barriers not sent), then
    // the other group, the one of none, and the group again (all sent).
    let mut s = Stream::default();
    direct(&mut s, &a, 0, 2);
    s.barrier();
    direct(&mut s, &b, 1, 3);
    s.barrier();
    s.barrier();
    direct(&mut s, &a, 0, 4);
    s.barrier();
    direct(&mut s, &other, 2, 5);
    s.barrier();
    direct(&mut s, &alone, 3, 6);
    s.barrier();
    direct(&mut s, &a, 1, 7);
    s.barrier();
    let counted = run(&mut s);
    let words = memory.words();
    assert_eq!([0, 1, 2, 3].map(|page| words[page * PAGE / 4]), [6, 10, 5, 6], "{name}: groups counted by page");
    // (Two barriers in a row are one in the stream.)
    assert_eq!(counted[..2], if halves { [0, 0] } else { [2, 0] }, "{name}: barriers not sent between a, b and a alone");
    // 2. Indirect dispatches of the group with barriers between: one batch
    // of the clamp; the record that asks too many groups runs none; a
    // dispatch that adds to a page another of the group adds to is not kept
    // apart either.
    words.fill(0);
    let record = |words: &mut [u32], k: usize, groups: [u32; 3]| words[8 * PAGE / 4 + 4 * k..][..3].copy_from_slice(&groups);
    record(words, 0, [3, 1, 1]);
    record(words, 1, [0x7fff_ffff, 0x7fff_ffff, 1]);
    record(words, 2, [4, 1, 1]);
    let mut s = Stream::default();
    for (k, p) in [&a, &b, &a].into_iter().enumerate() {
        from_buffer(&mut s, p, if k == 1 { 1 } else { 0 }, at(8) + 16 * k as u64);
        s.barrier();
    }
    let counted = run(&mut s);
    let words = memory.words();
    assert_eq!([words[0], words[PAGE / 4]], [7, 0], "{name}: groups counted, and none for the record past the clamp");
    assert_eq!(counted[..2], if halves { [0, 0] } else { [2, 1] }, "{name}: one batch of the clamp through two barriers");
    if check && !halves {
        assert_eq!(counted[2..], [3, 0], "{name}: three records looked at again, none changed");
    }
    // 3. A dispatch of the group that writes the next one's indirect record
    // (its counter is the record's first word): the list said otherwise, and
    // the check sees it. The record was clamped before that dispatch ran, so
    // the indirect dispatch runs the 2 groups it asked for then.
    words.fill(0);
    record(words, 0, [1, 1, 1]);
    words[9 * PAGE / 4..][..3].copy_from_slice(&[2, 1, 1]);
    let mut s = Stream::default();
    from_buffer(&mut s, &a, 0, at(8));
    s.barrier();
    direct(&mut s, &b, 9, 5);
    s.barrier();
    from_buffer(&mut s, &a, 1, at(9));
    s.barrier();
    let counted = run(&mut s);
    let words = memory.words();
    if halves {
        assert_eq!([words[0], words[PAGE / 4], words[9 * PAGE / 4]], [1, 7, 7], "{name}: in turn, the record is read after it was written");
    } else {
        assert_eq!([words[0], words[PAGE / 4], words[9 * PAGE / 4]], [1, 2, 7], "{name}: the record as it was clamped before the run");
        assert_eq!(counted[..2], [2, 1], "{name}");
        if check {
            assert_eq!(counted[2..], [2, 1], "{name}: the second record changed inside the run");
        }
    }
    for p in [a, b, other, alone] {
        m.release(p.handle);
    }
    m.release(w.handle);
}

/// `VICTORY_METAL_BARRIER_LATE=1`: a barrier that a pass, a copy or the
/// stream's end follows is not sent, one between two dispatches is; and what
/// comes after reads what was written before, with the switch and without:
/// the copy the counted groups, and the pass's indirect draw its record,
/// which our clamp reads ahead of the pass. (That the counts are right does
/// not prove the order by itself: without any barrier the GPU may still run
/// them in turn.)
#[cfg(victory_dxc_metal)]
#[test]
fn a_barrier_that_the_encoders_end_follows_is_not_sent() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_barrier_that_the_encoders_end_follows_is_not_sent";
    let Some(m) = bridge(name) else { return };
    let on = std::env::var("VICTORY_METAL_BARRIER_LATE").is_ok_and(|v| v == "1");
    if std::env::var("VICTORY_METAL_AB").is_ok_and(|v| v == "barrier_late") {
        println!("SKIPPED {name}: the halves of VICTORY_METAL_AB=barrier_late");
        return;
    }
    let layout = |kind, visibility| RootLayout {
        params: vec![Param { kind, register: 0, space: 0, visibility }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let count = layout(ParamKind::Uav, Visibility::All);
    let p = m.compute_pipeline(&with_root_signature(COUNT, &count.serialize()).expect("container")).expect("a pipeline");
    let draws = layout(ParamKind::Constants { dwords: 4 }, Visibility::Pixel);
    let vertex = with_root_signature(DRAW_VS, &draws.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &draws.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let target = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    const PAGE: usize = 0x1_0000;
    let dispatch = |s: &mut Stream, page: usize, groups: u32| {
        s.dispatch(p.handle, p.threads, (0, 0), &(w.gpu + (page * PAGE) as u64).to_le_bytes(), [groups, 1, 1]);
    };
    let words = memory.words();
    words.fill(0);
    // The record at page 2: its count of vertices is what the dispatch counts.
    words[2 * PAGE / 4..][..4].copy_from_slice(&[0, 1, 0, 0]);
    let before = m.bridge.barrier_late_count();
    let mut s = Stream::default();
    // Between two dispatches: sent. Before a copy, a pass and the end: not.
    dispatch(&mut s, 0, 2);
    s.barrier();
    dispatch(&mut s, 0, 3);
    s.barrier();
    s.copy((w.handle, 0), (w.handle, PAGE as u64), 4);
    s.barrier();
    dispatch(&mut s, 2, 3);
    s.barrier();
    let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
    s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
    s.render_pipeline(pipeline.handle, 0);
    s.raster(0, 0, 0, [0.0; 3], 0);
    s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
    s.scissors(&[[0, 0, 64, 64]]);
    let arguments: Vec<u8> = [1.0f32; 4].iter().flat_map(|c| c.to_le_bytes()).collect();
    s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
    s.indirect(stream::Indirect::Draw { primitive: 3 }, (w.handle, 2 * PAGE as u64), 16, 1, None, 1 << 20);
    s.end_pass();
    dispatch(&mut s, 3, 4);
    s.barrier();
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let after = m.bridge.barrier_late_count();
    let left: Vec<u64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
    // (Other tests' streams may add to the counts; with the switch these are at least there, and without it none is.)
    if on {
        assert!(left.iter().all(|&n| n >= 1), "{name}: not sent before a pass, a copy, the end: {left:?}");
    } else {
        assert_eq!(left, [0, 0, 0], "{name}: every barrier is sent without the switch");
    }
    let words = memory.words();
    assert_eq!([0, 1, 2, 3].map(|page| words[page * PAGE / 4]), [5, 5, 3, 4], "{name}: the groups counted, and the copy of the first");
    let mut pixels = vec![0u8; 64 * 64 * 4];
    m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
    let dark = pixels.iter().filter(|&&v| v != 255).count();
    assert_eq!(dark, 0, "{name}: the draw ran the vertices the dispatch before the barrier counted");
    m.release(target.handle);
    m.release(pipeline.handle);
    m.release(p.handle);
    m.release(w.handle);
}

/// `VICTORY_METAL_BARRIER_RUNS=1`: the bridge's two lines on the title's
/// compute dispatches between barriers. Nothing is checked here (the lines go
/// to the bridge's stderr); a frame is three dispatches of a watched
/// pipeline, a barrier, one of another, a barrier, and two of the watched one
/// from a buffer, so the lines are to say, a present: runs of 1, 2 and 3-4
/// one each (1, 2 and 3 dispatches), the title's barriers 2; and of the
/// watched program two encoders a present (the group clamp ends the first,
/// or with `VICTORY_METAL_CLAMP_NO_SPLIT=1` one, with a barrier of the
/// clamp's), an encoder with 2 direct and 1 from a buffer, the longest run
/// 2.5 and the most 3. The first barrier is of a call whose groups say
/// "empty" and the second "writer to reader": the line by the title's groups
/// is to say one of each a present, and the runs without the empty ones 2
/// and 3-4 one each (2 and 4 dispatches).
///
/// The runs of one (series 5): the other pipeline's dispatch is the only run
/// of one, between the title's two barriers: "barrier runs of one" is to say
/// one a present of its hash (the watched one's: the same container), 1.0
/// direct, before 1.0/0.0/0.0/0.0 and after 1.0/0.0/0.0/0.0, others 0.0; and
/// "by their ends" one a present, the title's barriers on both sides 1.0,
/// the clamp's and an edge 0.0, before "empty" 1.0 and after "writer to
/// reader" 1.0.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "6 seconds, read by eye; needs VICTORY_METAL_BARRIER_RUNS=1; alone, with --nocapture"]
fn the_barrier_runs_lines_count_the_dispatches_between_barriers() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "the_barrier_runs_lines_count_the_dispatches_between_barriers";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let (watched, other) = (m.compute_pipeline(&container).expect("a pipeline"), m.compute_pipeline(&container).expect("a pipeline"));
    m.watch_barrier_runs(watched.handle, 0x0123_4567_89ab_cdef);
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    const PAGE: usize = 0x1_0000;
    let words = memory.words();
    words.fill(0);
    for i in 0..2 {
        words[8 * PAGE / 4 + 4 * i..][..4].copy_from_slice(&[2, 1, 1, 0]);
    }
    let start = std::time::Instant::now();
    let mut frames = 0u32;
    while start.elapsed() < Duration::from_millis(5600) {
        let mut shown = PresentArgs::default();
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::Present, &mut shown) };
        let mut s = Stream::default();
        let arguments = w.gpu.to_le_bytes();
        for _ in 0..3 {
            s.dispatch(watched.handle, watched.threads, (0, 0), &arguments, [1, 1, 1]);
        }
        // (As a call of the title's whose groups say "empty", then one that says "writer to reader".)
        s.barrier_class(crate::barrier_classes::EMPTY);
        s.barrier();
        s.dispatch(other.handle, other.threads, (0, 0), &arguments, [1, 1, 1]);
        s.barrier_class(crate::barrier_classes::WRITER_READER);
        s.barrier();
        for record in 0..2u64 {
            let what = stream::Indirect::Dispatch { pipeline: watched.handle, threads: watched.threads, heaps: (0, 0), arguments: &arguments };
            s.indirect(what, (w.handle, (8 * PAGE) as u64 + 16 * record), 16, 1, None, 1 << 20);
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        frames += 1;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    println!("{frames} frames");
    for p in [watched, other] {
        m.release(p.handle);
    }
    m.release(w.handle);
}

/// `VICTORY_METAL_BARRIER_RUNS=1`: our own barriers by cause and by where
/// they stand. A frame is one compute encoder: a dispatch, a clear, a
/// dispatch, the title's barrier, a clear. The clears' barriers between the
/// two dispatches part them alone; those of the second clear stand at the
/// title's barrier and the encoder's end. The line "other ones of ours by
/// cause" is to say, a present, "after a clear 2.0 = 1.0 + 0.0 + 1.0",
/// "before a clear" 1.0 of ours alone (the title's barrier leaves the second
/// clear nothing to wait for), nothing of another cause, and 1.0 places.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "6 seconds, read by eye; needs VICTORY_METAL_BARRIER_RUNS=1; alone, with --nocapture"]
fn our_own_barriers_are_told_by_cause_and_place() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let Some(m) = bridge("our_own_barriers_are_told_by_cause_and_place") else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let p = m.compute_pipeline(&container).expect("a pipeline");
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(5600) {
        let mut shown = PresentArgs::default();
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::Present, &mut shown) };
        let mut s = Stream::default();
        let arguments = w.gpu.to_le_bytes();
        s.dispatch(p.handle, p.threads, (0, 0), &arguments, [1, 1, 1]);
        s.clear_uav(0, w.handle, 0x8000, 16, 1, [0; 4]);
        s.dispatch(p.handle, p.threads, (0, 0), &arguments, [1, 1, 1]);
        s.barrier();
        s.clear_uav(0, w.handle, 0x8000, 16, 1, [0; 4]);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    m.release(p.handle);
    m.release(w.handle);
}

/// `VICTORY_METAL_FENCE_DEPS=causes`: the "fence causes" line of the bridge at
/// set bits. A frame is eight passes, each with one compute encoder after it:
/// 0. told, let go at every step;
/// 1. told, let go from step 3;
/// 2. a dispatch that says nothing;
/// 3. told, let go at every step, the series from the list's start;
/// 4. told, let go at every step, right after a pass of clears put off;
/// 5. one of each of the first two: held as the second;
/// 6. as the first, then an unordered clear in the same encoder: held;
/// 7. indirect, let go from step 1.
///
/// The line (nothing is presented here: its numbers are of the whole five
/// seconds) is to say, for each command buffer it counts: encoders first let go at the steps 3.0 (0, 3,
/// 4), 1.0 (7), 0.0, 2.0 (1, 5), 0.0, 0.0; let go by none 2.0 (2, 6), of
/// those with a dispatch that says nothing 2.0; after clears 1.0; and no
/// self-check failed. (The clamp of an indirect dispatch has an encoder of
/// its own before it where it is not run straight from the title's buffer:
/// then 7 has no pass before it and that encoder is one more that says
/// nothing. So it was on 22 December, before the case below: 3.0, 0.0, 0.0,
/// 2.0, 0.0, 0.0, by none 3.0, all of them with nothing said.)
///
/// Then once more a pass and a dispatch let go at every step, a pass of a
/// clear alone, which has no timestamps here, and such a dispatch: both are
/// let go, so 5.0 at the first step and not 3.0, and one pass a command
/// buffer has no timestamps.
///
/// Then copies of the title's (with `VICTORY_METAL_COPIES_IN_COMPUTE=1`):
/// 10. as the first, then a copy in the same encoder: let go from "other
///     commands" on, and one of the encoders the upper bounds have besides;
/// 11. a copy, then a dispatch told so (let go from "other commands" on);
/// 12. a copy alone, with no compute beside it: a blit encoder.
///
/// So 2.0 at "other commands", and 1.0 encoders with a copy behind their
/// last dispatch; the upper bounds are over the first four sums.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "11 seconds, read by eye; needs VICTORY_METAL_FENCE_DEPS=causes VICTORY_METAL_RR_FRAG_WAIT=3 VICTORY_METAL_GPU_TIMES=1 VICTORY_METAL_COPIES_IN_COMPUTE=1; alone, with --nocapture"]
fn the_fence_causes_line_at_set_bits() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "the_fence_causes_line_at_set_bits";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let p = m.compute_pipeline(&with_root_signature(COUNT, &layout.serialize()).expect("container")).expect("a pipeline");
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    const RECORD: usize = 0x8_0000;
    memory.words()[RECORD / 4..][..4].copy_from_slice(&[64, 1, 1, 0]);
    // (A pass draws draw-test.hlsl's triangle: one with no draw has no timestamps, and is taken as absent.)
    const SIDE: u32 = 2048;
    let (side, usage) = (u64::from(SIDE), 1 | 4);
    const RGBA8_UNORM: u64 = 70;
    let target =
        m.texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: side, height: side, usage, storage: 0, ..Default::default() }).expect("target");
    let draws = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &draws.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &draws.for_stage(Visibility::Pixel).serialize()).unwrap();
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let render = m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]).expect("render pipeline");
    let told = |steps: u64| Stream::RUN_TOLD_BIT | steps << Stream::RUN_STEPS_SHIFT;
    let start = std::time::Instant::now();
    let mut frames = 0u32;
    while start.elapsed() < Duration::from_millis(11_000) {
        let mut shown = PresentArgs::default();
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::Present, &mut shown) };
        let mut s = Stream::default();
        let arguments = w.gpu.to_le_bytes();
        for case in 0..13 {
            let clear = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
            s.pass(&[(clear, [0.0; 4])], None, None, (SIDE, SIDE), 1, 1);
            // (9: the pass of a clear alone.)
            if case != 9 {
                s.render_pipeline(render.handle, 0);
                s.raster(0, 0, 0, [0.0; 3], 0);
                s.viewports(&[[0.0, 0.0, SIDE as f32, SIDE as f32, 0.0, 1.0]]);
                s.scissors(&[[0, 0, SIDE, SIDE]]);
                s.args(stream::RenderStage::Fragment, (0, 0), &[0u8; 16]);
                s.draw(3, 0, 3, 1, 0);
            }
            s.end_pass();
            let dispatches: &[u64] = match case {
                0 | 6 | 8 | 9 => &[told(0b11_1111)],
                1 => &[told(0b11_1000)],
                2 => &[0],
                3 => &[told(0b11_1111) | 0b11_1111 << Stream::RUN_START_SHIFT],
                4 => &[told(0b11_1111) | Stream::RUN_AFTER_CLEARS_BIT],
                5 => &[told(0b11_1111), told(0b11_1000)],
                10 => &[told(0b11_1111)],
                11 => &[told(0b11_0000)],
                _ => &[],
            };
            if matches!(case, 11 | 12) {
                s.copy((w.handle, 0x9000), (w.handle, 0xa000), 64);
            }
            for &bits in dispatches {
                s.run_bits(bits);
                s.dispatch(p.handle, p.threads, (0, 0), &arguments, [64, 1, 1]);
            }
            if case == 6 {
                s.clear_uav(0, w.handle, 0x8000, 16, 1, [0; 4]);
            }
            if case == 10 {
                s.copy((w.handle, 0x9000), (w.handle, 0xa000), 64);
            }
            if case == 7 {
                s.run_bits(told(0b11_1110));
                let what = stream::Indirect::Dispatch { pipeline: p.handle, threads: p.threads, heaps: (0, 0), arguments: &arguments };
                s.indirect(what, (w.handle, RECORD as u64), 16, 1, None, 1 << 20);
            }
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        frames += 1;
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    println!("{frames} frames");
    for h in [p.handle, render.handle, target.handle, w.handle] {
        m.release(h);
    }
}

/// `VICTORY_METAL_COPIES_IN_COMPUTE=1`: copies beside dispatches land as a
/// blit encoder's do: after the work before them, before the work behind, and
/// in their order where one reads what another wrote. Sizes a kernel does not
/// take go the old way. The same without the switch: run the suite both
/// ways. (count-test.hlsl adds the groups that ran to the first word of a
/// page.)
#[cfg(victory_dxc_metal)]
#[test]
fn copies_beside_dispatches_land_in_order() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "copies_beside_dispatches_land_in_order";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let pipeline = match m.compute_pipeline(&container) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    const PAGE: usize = 0x1_0000;
    let at = |k: usize| (k * PAGE) as u64;
    for round in 0..60usize {
        let words = memory.words();
        words.fill(0);
        let n = 4 + (round * 377) % (PAGE / 4 - 8);
        for (i, x) in words[1..PAGE / 4].iter_mut().enumerate() {
            *x = (round * 1000 + i) as u32;
        }
        let bytes = 4 * n as u64;
        let (first, then) = (1 + round as u32 % 50, 2 + round as u32 % 7);
        let count = |s: &mut Stream, page: usize, groups: u32| {
            s.dispatch(pipeline.handle, pipeline.threads, (0, 0), &(w.gpu + at(page)).to_le_bytes(), [groups, 1, 1]);
        };
        let mut s = Stream::default();
        // Counted into page 0; that to 1 and 1 to 2 with no barrier between,
        // and 0 to 3 beside them; counted into 2; that to 4 by a size for a
        // blit encoder, and counted again behind it.
        count(&mut s, 0, first);
        s.barrier();
        s.copy((w.handle, at(0)), (w.handle, at(1)), bytes);
        s.copy((w.handle, at(1)), (w.handle, at(2)), bytes);
        s.copy((w.handle, at(0)), (w.handle, at(3)), bytes);
        // Again behind the title's own barriers: 3 to 5, 5 to 6.
        s.barrier();
        s.copy((w.handle, at(3)), (w.handle, at(5)), bytes);
        s.barrier();
        s.copy((w.handle, at(5)), (w.handle, at(6)), bytes);
        s.barrier();
        count(&mut s, 2, then);
        s.barrier();
        s.copy((w.handle, at(2)), (w.handle, at(4)), bytes - 2);
        s.barrier();
        count(&mut s, 4, 1);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let words = memory.words();
        let of = |page: usize, i: usize| words[page * PAGE / 4 + i];
        assert_eq!([0, 1, 2, 3, 4].map(|p| of(p, 0)), [first, first, first + then, first, first + then + 1], "round {round}: the counts");
        for i in 1..n {
            let x = of(0, i);
            assert_eq!([1, 2, 3, 5, 6].map(|p| of(p, i)), [x; 5], "round {round}, word {i}");
            if i + 1 < n {
                assert_eq!(of(4, i), x, "round {round}, word {i}, by the odd copy");
            }
        }
        assert_eq!([1, 2, 3, 4, 5, 6].map(|p| of(p, n)), [0; 6], "round {round}: no more than asked");
    }
    m.release(w.handle);
    m.release(pipeline.handle);
}

/// `VICTORY_METAL_COPY_OVERLAP`: of two copies one must come after the other
/// where one writes what the other touches: in one buffer always, and in
/// memory the title has at one place under two buffers with the switch.
/// (Run the suite both ways.)
#[test]
fn copies_meet_in_memory_under_two_buffers_with_the_switch() {
    let name = "copies_meet_in_memory_under_two_buffers_with_the_switch";
    let Some(m) = bridge(name) else { return };
    const PAGE: usize = 0x1_0000;
    let memory = Memory::new(4 * PAGE);
    // A piece, the piece behind it, and a span over both.
    let first = m.wrap(memory.at, 2 * PAGE).expect("wrap");
    let second = m.wrap(memory.at.wrapping_add(2 * PAGE), 2 * PAGE).expect("wrap");
    let span = m.wrap(memory.at, 4 * PAGE).expect("wrap");
    let other = m.new_buffer(2 * PAGE).expect("a buffer");
    let page = PAGE as u64;
    let meet = |q: [u64; 5], e: [u64; 5]| {
        let mut a = bridge::OrderTestArgs { q, e, ..Default::default() };
        // SAFETY: the entry's struct; the handles live to the end of the test.
        unsafe { m.bridge.call(Call::OrderTest, &mut a) };
        a.out
    };
    let copy = |from: (u64, u64), to: (u64, u64), bytes: u64| [from.0, from.1, to.0, to.1, bytes];
    let far = if std::env::var("VICTORY_METAL_COPY_OVERLAP").is_ok_and(|v| v == "1" || v == "count") { 2 } else { 0 };
    let (f, s, a, o) = (first.handle, second.handle, span.handle, other.handle);
    // In one buffer: what the copy before wrote is read, written again, or what it read is written.
    let before = copy((f, 0), (f, page), 256);
    assert_eq!(meet(copy((f, page + 252), (o, 0), 256), before), 1);
    assert_eq!(meet(copy((o, 0), (f, page + 4), 256), before), 1);
    assert_eq!(meet(copy((o, 0), (f, 252), 256), before), 1);
    // Beside each other, or both only read: nothing.
    assert_eq!(meet(copy((f, page + 256), (o, 0), 256), before), 0);
    assert_eq!(meet(copy((f, 0), (o, 0), 256), before), 0);
    // The same three through the span, which has another buffer.
    assert_eq!(meet(copy((a, page + 252), (o, 0), 256), before), far, "reads what was written");
    assert_eq!(meet(copy((o, 0), (a, page + 4), 256), before), far, "writes it again");
    assert_eq!(meet(copy((o, 0), (a, 252), 256), before), far, "writes what was read");
    // The second piece's offsets are its own: the span has them two pages on.
    let before = copy((o, 0), (s, 8), 64);
    assert_eq!(meet(copy((a, 2 * page + 8), (o, page), 64), before), far);
    assert_eq!(meet(copy((a, 8), (o, page), 64), before), 0, "the same offset, other memory");
    assert_eq!(meet(copy((a, 2 * page + 72), (o, page), 64), before), 0, "behind it");
    assert_eq!(meet(copy((f, 2 * page - 64), (o, page), 64), before), 0, "the piece before");
    // And what a submit does with it: a copy behind one that wrote its source under the piece's buffer. (A clear
    // opens the compute encoder the copies are made in; other tests may add to the counts, never take from them.)
    let met = || {
        let mut a = bridge::OrderTestArgs { op: 3, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::OrderTest, &mut a) };
        [a.out, a.q[0]]
    };
    let is = |key: &str, value: &str| std::env::var(key).is_ok_and(|v| v == value);
    for (i, x) in memory.words()[..64].iter_mut().enumerate() {
        *x = 0x5a00_0000 + i as u32;
    }
    let was = met();
    let mut stream = Stream::default();
    stream.clear_uav(0, o, page, 4, 0, [0; 4]);
    stream.copy((f, 0), (f, page), 256);
    stream.copy((a, page), (o, 0), 256);
    let serial = m.submit(&mut stream).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let now = met();
    let (on, count) = (is("VICTORY_METAL_COPY_OVERLAP", "1"), is("VICTORY_METAL_COPY_OVERLAP", "count"));
    let in_compute = is("VICTORY_METAL_COPIES_IN_COMPUTE", "1");
    if in_compute && (on || count) {
        assert!(now[0] > was[0], "the copy was not found to meet the one before it: {was:?} {now:?}");
    }
    if in_compute && on {
        assert!(now[1] > was[1], "no barrier before it: {was:?} {now:?}");
        // SAFETY: the GPU has finished; 64 words of a buffer of ours.
        let out = unsafe { std::slice::from_raw_parts(other.cpu as *const u32, 64) };
        assert_eq!(out, &memory.words()[..64], "what was written came through");
    }
    if !on {
        assert_eq!(now[1], 0, "no barrier without the switch, nor with `count`");
    }
    if !on && !count {
        assert_eq!(now[0], 0, "nothing is looked for without the switch");
    }
    // The same with nothing that opens a compute encoder: the copies are Metal's own. Metal 3 runs them one after another,
    // Metal 4 side by side but for the barrier the bridge puts between two that meet.
    let far_on_four = || {
        let mut a = bridge::OrderTestArgs { op: 3, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::OrderTest, &mut a) };
        a.q[1]
    };
    let was = far_on_four();
    for round in 0..64_u32 {
        for (i, x) in memory.words()[..PAGE / 4].iter_mut().enumerate() {
            *x = (round << 20) + i as u32;
        }
        let mut stream = Stream::default();
        stream.copy((f, 0), (f, page), page);
        stream.copy((a, page), (o, 0), page);
        let serial = m.submit(&mut stream).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        // SAFETY: the GPU has finished; a page of a buffer of ours.
        let out = unsafe { std::slice::from_raw_parts(other.cpu as *const u32, PAGE / 4) };
        assert!(out == &memory.words()[..PAGE / 4], "round {round}: the second copy ran before the first was written");
    }
    if std::env::var("VICTORY_METAL4_CMD").is_ok_and(|v| !v.is_empty() && v != "0") {
        assert!(far_on_four() >= was + 64, "Metal 4: the copies were not found to meet: {was} {}", far_on_four());
    }
    for w in [f, s, a, o] {
        m.release(w);
    }
}

/// `VICTORY_METAL_UPSCALE_WAIT=1`: before the plain enlargement of the
/// title's picture (MetalFX's upscaler is still being made) there is a
/// barrier where a dispatch of the same encoder has written since the last
/// one, and none behind a barrier of the title's or with nothing before it;
/// without the switch never. The picture is the same. (Run the suite both
/// ways. Each case has a size of its own, so its upscaler is always new.)
#[cfg(victory_dxc_metal)]
#[test]
fn a_barrier_goes_before_the_plain_enlargement_with_the_switch() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_barrier_goes_before_the_plain_enlargement_with_the_switch";
    let Some(m) = bridge(name) else { return };
    let _alone = upscales_alone();
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let pipeline = match m.compute_pipeline(&container) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let waited = || {
        let mut a = bridge::OrderTestArgs { op: 1, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::OrderTest, &mut a) };
        a.out
    };
    let on = std::env::var("VICTORY_METAL_UPSCALE_WAIT").is_ok_and(|v| v == "1");
    // (Dispatched before it; a barrier between the two; the barriers expected with the switch.)
    for (side, dispatched, barrier, expected) in [(72u64, true, false, 1u64), (80, true, true, 0), (88, false, false, 0)] {
        let made = |format, width, usage, storage| {
            m.texture(TextureArgs { kind: 2, format, width, height: width, usage, storage, ..Default::default() }).expect("a texture")
        };
        let color = made(format::mtl::RGBA16_FLOAT, side, 1 | 4, 0);
        let depth = made(format::mtl::DEPTH32_FLOAT, side, 1 | 4, 2);
        let motion = made(format::mtl::RG16_FLOAT, side, 1 | 4, 0);
        let output = made(format::mtl::RGBA16_FLOAT, 2 * side, 1 | 2, 0);
        let mut s = Stream::default();
        let size = (side as u32, side as u32);
        let cleared = |texture| stream::Attachment { texture, load: 1, ..Default::default() };
        s.pass(
            &[(cleared(color.handle), [0.5, 0.25, 1.0, 1.0]), (cleared(motion.handle), [0.0; 4])],
            Some((cleared(depth.handle), 0.0)),
            None,
            size,
            1,
            1,
        );
        s.end_pass();
        s.barrier();
        if dispatched {
            s.dispatch(pipeline.handle, pipeline.threads, (0, 0), &w.gpu.to_le_bytes(), [1, 1, 1]);
        }
        if barrier {
            s.barrier();
        }
        // The render size, the output's, no jitter, the vectors' scale, automatic exposure, its scale, no sharpening.
        let mut constants = [0u32; 16];
        constants[..4].copy_from_slice(&[size.0, size.1, 2 * size.0, 2 * size.1]);
        (constants[6], constants[7]) = (1f32.to_bits(), 1f32.to_bits());
        (constants[8], constants[9]) = (4, 1f32.to_bits());
        let bytes: Vec<u8> = constants.iter().flat_map(|c| c.to_le_bytes()).collect();
        s.upscale([color.handle, depth.handle, motion.handle, 0, output.handle], &bytes);
        let before = waited();
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        assert_eq!(waited() - before, if on { expected } else { 0 }, "{side}: dispatched {dispatched}, a barrier {barrier}");
        let row = 2 * side as usize;
        let mut pixels = vec![[0u16; 4]; row * row];
        m.texture_region(output.handle, false, (2 * size.0, 2 * size.1), pixels.as_mut_ptr().cast(), row * 8);
        // Half floats: 0.5, 0.25 and 1.
        for at in [0, row - 1, row * row / 2 + row / 2, row * row - 1] {
            assert_eq!(pixels[at][..3], [0x3800, 0x3400, 0x3c00], "{side}: the picture at {at}");
        }
        for t in [color, depth, motion, output] {
            m.release(t.handle);
        }
    }
    m.release(w.handle);
    m.release(pipeline.handle);
}

/// Passes of every shape behind each other, each pair of them: a pass clears its own targets, in their level, layer or depth plane,
/// and nothing else, whatever the pass before it had. (With `VICTORY_METAL4_CMD=1 VICTORY_METAL4_LEAN=1` all are described in one
/// description, which is not to keep a target, a layer, a load or a clear value of the pass before.) Every place of every texture
/// is written over before each pass, and compared to the bit behind it.
#[test]
fn a_pass_takes_nothing_over_from_the_one_before_it() {
    let name = "a_pass_takes_nothing_over_from_the_one_before_it";
    let Some(m) = bridge(name) else { return };
    const ROW: u64 = 256;
    const PLACE: u64 = ROW * 32;
    // `MTLTextureType` and `MTLPixelFormat`; the side, layers, planes and levels.
    const RGBA8: u64 = 70;
    const HALVES: u64 = 115;
    const DEPTH: u64 = 252;
    const STENCIL: u64 = 253;
    let kinds: [(u64, u64, u32, u32, u32, u32); 8] = [
        (2, RGBA8, 32, 1, 1, 1),
        (2, HALVES, 32, 1, 1, 1),
        (3, RGBA8, 32, 3, 1, 2),
        (7, HALVES, 32, 1, 4, 2),
        (2, RGBA8, 16, 1, 1, 1),
        (2, DEPTH, 32, 1, 1, 1),
        (2, STENCIL, 32, 1, 1, 1),
        (3, DEPTH, 32, 2, 1, 2),
    ];
    let textures = kinds.map(|(kind, format, side, layers, planes, levels)| {
        let of = TextureArgs {
            kind,
            format,
            width: side.into(),
            height: side.into(),
            depth: planes.into(),
            layers: layers.into(),
            levels: levels.into(),
            usage: 1 | 4,
            storage: 2,
            ..Default::default()
        };
        m.texture(of).expect("a texture").handle
    });
    // Every place: the texture, the level, the layer or plane.
    let mut places = Vec::new();
    for (t, &(_, _, _, layers, planes, levels)) in kinds.iter().enumerate() {
        for level in 0..levels {
            for at in 0..layers.max(planes >> level) {
                places.push((t, level, at));
            }
        }
    }
    // A pass: colours (the texture, level, layer or plane, whether it clears; none: an empty place), depth, stencil, the side, layers.
    type On = Option<(usize, u16, u16, bool)>;
    let shapes: [(&[On], On, On, u32, u32); 13] = [
        (&[Some((0, 0, 0, true)), Some((1, 0, 0, true)), Some((2, 0, 1, true))], Some((5, 0, 0, true)), Some((6, 0, 0, true)), 32, 1),
        (&[Some((4, 0, 0, true))], None, None, 16, 1),
        (&[Some((0, 0, 0, false))], None, None, 32, 1),
        (&[Some((3, 0, 2, true))], None, None, 32, 1),
        (&[Some((2, 1, 2, true))], None, None, 16, 1),
        (&[Some((2, 0, 0, true))], None, None, 32, 2),
        (&[], Some((5, 0, 0, true)), None, 32, 1),
        (&[None, Some((1, 0, 0, true))], None, None, 32, 1),
        (&[Some((1, 0, 0, false))], Some((5, 0, 0, false)), Some((6, 0, 0, true)), 32, 1),
        (&[], Some((7, 1, 1, true)), None, 16, 1),
        (&[Some((3, 1, 1, true)), Some((4, 0, 0, true))], None, None, 16, 1),
        (&[], None, Some((6, 0, 0, true)), 32, 1),
        (&[None, None, Some((2, 1, 0, true))], None, None, 16, 1),
    ];
    let texel = |format: u64, step: usize| -> Vec<u8> {
        // Clear values, exact in the format, by `step`: a fifth for bytes, a quarter for halves.
        let of = |i: usize| (step + i) % 4 + 1;
        match format {
            RGBA8 => (0..4).map(|i| 51 * of(i) as u8).collect(),
            HALVES => (0..4).flat_map(|i| [0u16, 0x3400, 0x3800, 0x3a00, 0x3c00][of(i)].to_le_bytes()).collect(),
            DEPTH => (of(0) as f32 / 8.0).to_le_bytes().to_vec(),
            _ => vec![0x20 + step as u8],
        }
    };
    let clear = |format: u64, step: usize| -> [f32; 4] {
        std::array::from_fn(|i| ((step + i) % 4 + 1) as f32 / if format == RGBA8 { 5.0 } else { 4.0 })
    };
    let bytes = places.len() * PLACE as usize;
    let from = m.new_buffer(bytes).expect("the places before");
    let back = m.new_buffer(bytes).expect("the places behind");
    let mut wrong = Vec::new();
    let mut before = 0;
    for turn in 0..shapes.len() * shapes.len() {
        // Every shape behind every other: 0 0, 0 1, 0 2 ... (the first of a pair as the second of one, too).
        for shape in [turn / shapes.len(), turn % shapes.len()] {
            let (colours, depth, stencil, side, layers) = shapes[shape];
            let mut expected = vec![0u8; bytes];
            for (k, &(t, ..)) in places.iter().enumerate() {
                // Halves that are numbers, depths from 0 to 1: `0x31nn`.
                let word = [0x3100u16 + (k as u16) * 3 + (turn % 2) as u16; 2].map(u16::to_le_bytes).concat();
                let place = &mut expected[k * PLACE as usize..][..PLACE as usize];
                let word = if kinds[t].1 == DEPTH { (0.75 + k as f32 / 256.0).to_le_bytes().to_vec() } else { word };
                place.chunks_exact_mut(4).for_each(|w| w.copy_from_slice(&word));
            }
            // SAFETY: the GPU is done with the buffer; `bytes` long.
            unsafe { std::ptr::copy_nonoverlapping(expected.as_ptr(), from.cpu as *mut u8, bytes) };
            let mut s = Stream::default();
            let region = |t: usize, level: u32, at: u32| {
                let side = kinds[t].2 >> level;
                let plane = kinds[t].0 == 7;
                (if plane { 0 } else { at }, [0, 0, if plane { at } else { 0 }], [side, side, 1])
            };
            for (k, &(t, level, at)) in places.iter().enumerate() {
                let (slice, origin, size) = region(t, level, at);
                s.upload(from.handle, k as u64 * PLACE, ROW, PLACE, textures[t], level, slice, origin, size);
            }
            s.barrier();
            let on = |(t, level, slice, clears): (usize, u16, u16, bool)| stream::Attachment {
                texture: textures[t],
                level,
                slice,
                load: clears.into(),
                ..Default::default()
            };
            let into: Vec<_> = colours
                .iter()
                .enumerate()
                .map(|(i, c)| c.map_or((stream::Attachment::default(), [0.0; 4]), |c| (on(c), clear(kinds[c.0].1, shape + i))))
                .collect();
            let deep = |at: usize| ((at) % 4 + 1) as f32 / 8.0;
            s.pass(&into, depth.map(|d| (on(d), deep(shape))), stencil.map(|d| (on(d), 0x20 + shape as u8)), (side, side), 1, layers);
            s.end_pass();
            s.barrier();
            for (k, &(t, level, at)) in places.iter().enumerate() {
                let (slice, origin, size) = region(t, level, at);
                s.download(textures[t], level, slice, origin, size, back.handle, k as u64 * PLACE, ROW, PLACE);
            }
            let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            assert!(m.wait(serial, Duration::from_secs(10)) >= serial, "the GPU did not finish");
            assert_eq!(m.errors(), 0, "a command buffer ended in an error");
            let cleared = colours.iter().enumerate().filter_map(|(i, c)| c.map(|c| (c, shape + i)));
            for ((t, level, first, clears), step) in cleared.chain(depth.map(|d| (d, shape))).chain(stencil.map(|d| (d, shape))) {
                for at in u32::from(first)..u32::from(first) + layers {
                    let k = places.iter().position(|&p| p == (t, level.into(), at)).expect("a place");
                    if clears {
                        let is = texel(kinds[t].1, step);
                        expected[k * PLACE as usize..][..PLACE as usize].chunks_exact_mut(is.len()).for_each(|w| w.copy_from_slice(&is));
                    }
                }
            }
            // SAFETY: the GPU is done; `bytes` long.
            let got = unsafe { std::slice::from_raw_parts(back.cpu as *const u8, bytes) };
            for (k, &(t, level, at)) in places.iter().enumerate() {
                let side = (kinds[t].2 >> level) as usize;
                let long = side * texel(kinds[t].1, 0).len();
                let same = (0..side).all(|y| {
                    let row = k * PLACE as usize + y * ROW as usize;
                    got[row..row + long] == expected[row..row + long]
                });
                if !same {
                    wrong.push(format!("shape {shape} behind {before}: texture {t}, level {level}, layer or plane {at}"));
                }
            }
            before = shape;
        }
    }
    for h in textures.into_iter().chain([from.handle, back.handle]) {
        m.release(h);
    }
    println!("{name}: {} passes, {} places each, {} wrong", 2 * shapes.len() * shapes.len(), places.len(), wrong.len());
    assert!(wrong.is_empty(), "{:#?}", &wrong[..wrong.len().min(20)]);
}

/// Two textures over each other, as `VICTORY_METAL_ALIAS_SHARE` lays the title's targets: what was written last is what is
/// read, on the path the switches ask for. With `VICTORY_METAL4_CMD=1 VICTORY_METAL4_OVERLAP=1` the barriers for shared memory
/// do it, and the same is tried by the fences alone: that is printed and judged by the reader, for a fence that held here is
/// no proof that it always does. `VICTORY_TEST_ALIAS_ROUNDS` (4000).
#[test]
#[cfg(victory_dxc_metal)]
fn textures_over_each_other_hold_what_was_written_last() {
    let name = "textures_over_each_other_hold_what_was_written_last";
    let Some(m) = bridge(name) else { return };
    let on = |name: &str| std::env::var(name).is_ok_and(|v| !v.is_empty() && v != "0");
    let rounds = std::env::var("VICTORY_TEST_ALIAS_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4000_u64);
    let four = on("VICTORY_METAL4_CMD");
    let ways = ["a pass after a pass", "each write in a command buffer of its own", "a pass after a kernel", "a kernel after a pass", "two kernels of one encoder"];
    let mut wrong = Vec::new();
    for alone in [0, 1] {
        for (way, said) in ways.iter().enumerate() {
            let mut a = bridge::OrderTestArgs { op: 7, q: [way as u64, alone, rounds, 0, 0], ..Default::default() };
            // SAFETY: the entry's struct.
            unsafe { m.bridge.call(Call::OrderTest, &mut a) };
            let [bad, on_four, barriers, sent, _] = a.e;
            println!(
                "{said}, {}: {bad} wrong texels in {sent} rounds, on Metal {}, {barriers} barriers for shared memory",
                if alone == 1 { "by the fences alone" } else { "as the title's work goes" },
                if on_four == 1 { 4 } else { 3 }
            );
            assert_eq!((a.out, sent), (1, rounds), "{said}: it did not run to its end");
            assert_eq!(on_four == 1, four, "{said}: the path");
            if alone == 0 && bad != 0 {
                wrong.push(*said);
            }
            if alone == 0 && four && on("VICTORY_METAL4_OVERLAP") {
                assert!(barriers > 0, "{said}: no barrier for shared memory was made");
            }
        }
    }
    assert!(wrong.is_empty(), "wrong texels: {wrong:?}");
}

/// Of the upscalings so far (the bridge's `up_ways`): only enlarged; by MetalFX in the title's command buffer on Metal 3;
/// handed over to the Metal 3 queue from Metal 4; in Metal 4's command buffer.
#[cfg(victory_dxc_metal)]
fn upscaled_ways(m: &Metal) -> [u64; 4] {
    let mut a = bridge::OrderTestArgs { op: 6, ..Default::default() };
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::OrderTest, &mut a) };
    [a.q[0], a.q[1], a.q[2], a.q[3]]
}

/// The way MetalFX is to go by this process's switches, of [`upscaled_ways`].
#[cfg(victory_dxc_metal)]
fn upscaled_way_asked() -> usize {
    let on = |name: &str, otherwise: bool| std::env::var(name).ok().filter(|v| !v.is_empty()).map_or(otherwise, |v| v != "0");
    match (on("VICTORY_METAL4_CMD", false), on("VICTORY_METAL4_FX", true)) {
        (false, _) => 1,
        (true, false) => 2,
        (true, true) => 3,
    }
}

/// Held by a test that upscales: another's upscaling between takes its upscaler away.
#[cfg(victory_dxc_metal)]
fn upscales_alone() -> std::sync::MutexGuard<'static, ()> {
    static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The requests for MetalFX's upscaler since the start: asked for, put in place, left out. The threads that make the
/// next `held.1` sleep `held.0` ms first; one is late after `late` ms (0: as in the game).
#[cfg(victory_dxc_metal)]
fn upscaler_requests(m: &Metal, held: (u64, u64), late: u64) -> [u64; 3] {
    let mut a = bridge::OrderTestArgs { op: 11, q: [held.0, held.1, late, 0, 0], ..Default::default() };
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::OrderTest, &mut a) };
    [a.e[0], a.e[1], a.e[2]]
}

/// One upscaling from `side` to twice that, of cleared textures, run to its end; its way, of [`upscaled_ways`].
#[cfg(victory_dxc_metal)]
fn upscale_once(m: &Metal, side: u32) -> usize {
    let made = |format, side: u32, usage, storage| {
        let side = u64::from(side);
        m.texture(TextureArgs { kind: 2, format, width: side, height: side, usage, storage, ..Default::default() }).expect("a texture")
    };
    // (RGBA16Float, Depth32Float, RG16Float.)
    let (color, depth, motion) = (made(115, side, 1 | 4, 2), made(252, side, 1 | 4, 2), made(65, side, 1 | 4, 2));
    let output = made(115, 2 * side, 1 | 2, 2);
    let mut s = Stream::default();
    let cleared = |texture| stream::Attachment { texture, load: 1, ..Default::default() };
    s.pass(
        &[(cleared(color.handle), [0.5, 0.25, 1.0, 1.0]), (cleared(motion.handle), [0.0; 4])],
        Some((cleared(depth.handle), 0.0)),
        None,
        (side, side),
        1,
        1,
    );
    s.end_pass();
    s.barrier();
    let mut constants = [0u32; 16];
    constants[..4].copy_from_slice(&[side, side, 2 * side, 2 * side]);
    (constants[6], constants[7]) = (1f32.to_bits(), 1f32.to_bits());
    (constants[8], constants[9]) = (4, 1f32.to_bits());
    let bytes: Vec<u8> = constants.iter().flat_map(|c| c.to_le_bytes()).collect();
    s.upscale([color.handle, depth.handle, motion.handle, 0, output.handle], &bytes);
    let before = upscaled_ways(m);
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(20)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let after = upscaled_ways(m);
    for h in [color.handle, depth.handle, motion.handle, output.handle] {
        m.release(h);
    }
    (0..4).find(|&i| after[i] != before[i]).expect("an upscaling is counted")
}

/// Upscales until it goes another way than "only enlarged"; that way.
#[cfg(victory_dxc_metal)]
fn upscale_until_made(m: &Metal, side: u32) -> usize {
    let begun = Instant::now();
    loop {
        match upscale_once(m, side) {
            0 => assert!(begun.elapsed() < Duration::from_secs(60), "no upscaler was made within 60 s"),
            way => return way,
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A size changed there and back while the first upscaler is made: the one that comes first for that size is put in place, and the
/// first request's, which comes later, does not take the place of the one in use.
#[cfg(victory_dxc_metal)]
#[test]
fn a_size_changed_there_and_back_has_one_upscaler_put_in_place() {
    let Some(m) = bridge("a_size_changed_there_and_back_has_one_upscaler_put_in_place") else { return };
    let _alone = upscales_alone();
    // (The first request's thread sleeps; the other two are made at once.)
    let before = upscaler_requests(m, (4000, 1), 60_000);
    assert_eq!([96, 104, 96].map(|side| upscale_once(m, side)), [0; 3], "none is there at once");
    assert_eq!(upscale_until_made(m, 96), upscaled_way_asked());
    let begun = Instant::now();
    let after = loop {
        // (In use all the while.)
        assert_eq!(upscale_once(m, 96), upscaled_way_asked());
        let now = upscaler_requests(m, (0, 0), 60_000);
        if now[2] - before[2] == 2 {
            break now;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "the first two are not made: {before:?}, {now:?}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let went: [u64; 3] = std::array::from_fn(|i| after[i] - before[i]);
    assert_eq!(went, [3, 1, 2], "asked for, put in place, left out");
    assert_eq!(upscale_once(m, 96), upscaled_way_asked());
    upscaler_requests(m, (0, 0), 0);
}

/// An upscaler whose making does not end in time is asked for once more, of the same kind, and the first one's, which comes
/// after all, is left out.
#[cfg(victory_dxc_metal)]
#[test]
fn an_upscaler_that_does_not_come_is_asked_for_once_more() {
    let Some(m) = bridge("an_upscaler_that_does_not_come_is_asked_for_once_more") else { return };
    let _alone = upscales_alone();
    let before = upscaler_requests(m, (12_000, 1), 4000);
    let begun = Instant::now();
    assert_eq!(upscale_until_made(m, 112), upscaled_way_asked(), "the second is of the kind asked for");
    let took = begun.elapsed();
    assert!(took > Duration::from_secs(4) && took < Duration::from_secs(12), "it came after {took:?}");
    let after = loop {
        assert_eq!(upscale_once(m, 112), upscaled_way_asked());
        let now = upscaler_requests(m, (0, 0), 4000);
        if now[2] != before[2] {
            break now;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "the first is not made: {before:?}, {now:?}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let went: [u64; 3] = std::array::from_fn(|i| after[i] - before[i]);
    assert_eq!(went, [2, 1, 1], "asked for, put in place, left out");
    upscaler_requests(m, (0, 0), 0);
}

/// A slow one, asked for once more meanwhile, is put in place when it comes, before the second, which is left out then: on a
/// slow Mac neither may be there in time, and the first is as good.
#[cfg(victory_dxc_metal)]
#[test]
fn an_upscaler_that_comes_late_is_put_in_place_all_the_same() {
    let Some(m) = bridge("an_upscaler_that_comes_late_is_put_in_place_all_the_same") else { return };
    let _alone = upscales_alone();
    let before = upscaler_requests(m, (6000, 2), 5000);
    let begun = Instant::now();
    assert_eq!(upscale_until_made(m, 128), upscaled_way_asked(), "the first, of the kind asked for");
    let took = begun.elapsed();
    assert!(took > Duration::from_secs(6) && took < Duration::from_secs(10), "it came after {took:?}");
    let after = loop {
        assert_eq!(upscale_once(m, 128), upscaled_way_asked());
        let now = upscaler_requests(m, (0, 0), 5000);
        if now[2] != before[2] {
            break now;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "the second is not made: {before:?}, {now:?}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let went: [u64; 3] = std::array::from_fn(|i| after[i] - before[i]);
    assert_eq!(went, [2, 1, 1], "asked for, put in place, left out");
    upscaler_requests(m, (0, 0), 0);
}

/// Eight upscalers asked of MetalFX at once are made one at a time (`fx_turn`), and all come. Metal's table of the MPSGraph classes it has
/// looked up has no lock, and is added to by the first ones of a process alone: so each run of this test by itself is one try, and it is to be
/// run many times. `VICTORY_TEST_FX_BESIDE=1`: without the turns, as before 30 December 2026: such a run may lose one, or end. That is what
/// it is to show, so it fails then as well.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "one try a process: alone, many times, with VICTORY_METAL4_CMD=1"]
fn upscalers_asked_for_at_once_are_made_in_turn() {
    let Some(m) = bridge("upscalers_asked_for_at_once_are_made_in_turn") else { return };
    let _alone = upscales_alone();
    let beside = std::env::var("VICTORY_TEST_FX_BESIDE").is_ok_and(|v| v.trim() == "1");
    let mut a = bridge::OrderTestArgs { op: 14, q: [8, u64::from(beside), 60, 0, 0], ..Default::default() };
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::OrderTest, &mut a) };
    println!("beside each other: {beside}; {} of 8 came, {} at once at most, on Metal {}", a.out, a.e[0], 3 + a.e[1]);
    if a.out == u64::MAX {
        println!("SKIPPED: MetalFX has no upscaler on this device");
        return;
    }
    assert_eq!(a.out, 8, "an upscaler did not come within 60 s");
    if beside {
        assert!(a.e[0] > 1, "they were not made at once: the run says nothing");
    } else {
        assert_eq!(a.e[0], 1, "made beside each other");
    }
}

/// Where the second one does not come either, on Metal 4 Metal 3's is asked for, and the title's picture is handed over to that
/// queue. Alone, with `VICTORY_METAL4_CMD=1`: MetalFX stays on Metal 3 for the rest of the process.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "leaves MetalFX on Metal 3 for the rest of the process; alone, with VICTORY_METAL4_CMD=1"]
fn an_upscaler_that_does_not_come_twice_is_metal_3s() {
    let Some(m) = bridge("an_upscaler_that_does_not_come_twice_is_metal_3s") else { return };
    let _alone = upscales_alone();
    assert_eq!(upscaled_way_asked(), 3, "VICTORY_METAL4_CMD=1, and VICTORY_METAL4_FX not 0");
    let before = upscaler_requests(m, (25_000, 2), 6000);
    assert_eq!(upscale_until_made(m, 120), 2, "handed over to the Metal 3 queue");
    let after = upscaler_requests(m, (0, 0), 0);
    assert_eq!((after[0] - before[0], after[1] - before[1]), (3, 1), "asked for, put in place");
}

/// mac (`VICTORY_METAL_WIRED_WHO=1`, with `VICTORY_METAL4_CMD=1`; some 5 s): the instrument sees. The driver's counters are not 0 and
/// follow a buffer of 256 MiB; of two programs that run by turns the one stopped on purpose for 2 s is named as stopped, and
/// by the same handle as back when it runs again, after as long as it was away; the one that never stopped is named neither time.
#[cfg(victory_dxc_metal)]
#[test]
fn a_program_that_stops_and_comes_back_is_named() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_program_that_stops_and_comes_back_is_named";
    let Some(m) = bridge(name) else { return };
    let on = |key: &str| std::env::var(key).is_ok_and(|v| v == "1");
    if !on("VICTORY_METAL_WIRED_WHO") || !on("VICTORY_METAL4_CMD") {
        println!("SKIPPED {name}: needs VICTORY_METAL_WIRED_WHO=1 and VICTORY_METAL4_CMD=1");
        return;
    }
    let ask = |q: [u64; 5]| {
        let mut a = bridge::OrderTestArgs { op: 13, q, ..Default::default() };
        // SAFETY: the entry's struct; q[1], where given, has room for q[2] pairs.
        unsafe { m.bridge.call(Call::OrderTest, &mut a) };
        (a.out, a.e)
    };
    let counters = || {
        let (given, e) = ask([0; 5]);
        assert_eq!(given, 1, "{name}: the driver gives no counters");
        e
    };
    let named = |how: u64| {
        let mut pairs = [[0u64; 2]; 256];
        let n = ask([how, pairs.as_mut_ptr() as u64, pairs.len() as u64, 0, 0]).0;
        pairs[..n as usize].to_vec()
    };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let (stops, stays) = (m.compute_pipeline(&container).expect("a pipeline"), m.compute_pipeline(&container).expect("a pipeline"));
    assert_ne!(stops.handle, stays.handle);
    let memory = Memory::new(1 << 20);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let run = |both: bool, how_long: u64| {
        let begun = std::time::Instant::now();
        while begun.elapsed() < Duration::from_millis(how_long) {
            let mut s = Stream::default();
            for p in [&stays, &stops].into_iter().take(1 + usize::from(both)) {
                s.dispatch(p.handle, p.threads, (0, 0), &w.gpu.to_le_bytes(), [1, 1, 1]);
            }
            let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    run(true, 200);
    let before = counters();
    println!("{name}: allocated, in use, parameter buffer, scenes in tiles: {before:?}");
    assert!(before[0] > 0 && before[1] > 0 && before[2] > 0, "{name}: a counter is 0");
    const BIG: usize = 256 << 20;
    let big = m.new_buffer(BIG).expect("a buffer");
    // SAFETY: the buffer's own bytes; the GPU has not seen it.
    unsafe { std::ptr::write_bytes(big.cpu as *mut u8, 1, BIG) };
    run(true, 500);
    let with = counters();
    println!("{name}: with 256 MiB more: {with:?}");
    assert!(with[0] >= before[0] + (BIG as u64 / 4 * 3), "{name}: the allocated memory does not follow");
    run(false, 2000);
    let stopped = named(2);
    run(true, 100);
    let back = named(1);
    println!("{name}: stopped {stopped:x?}, back {back:x?}");
    let find = |of: &[[u64; 2]], handle: u64| of.iter().find(|p| p[0] == handle).map(|p| p[1]);
    let since = find(&stopped, stops.handle).unwrap_or_else(|| panic!("{name}: the program stopped is not named"));
    let away = find(&back, stops.handle).unwrap_or_else(|| panic!("{name}: the program that is back is not named"));
    assert!((1900..3000).contains(&since) && (1900..3000).contains(&away), "{name}: stopped {since} ms ago, away {away} ms");
    assert_eq!((find(&stopped, stays.handle), find(&back, stays.handle)), (None, None), "{name}: the one that never stopped is named");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    println!("RAN {name}");
    for h in [stops.handle, stays.handle, w.handle, big.handle] {
        m.release(h);
    }
}

/// Broken on purpose, to see that a run which looks for messages to objects already gone finds one: with `NSZombieEnabled=YES`
/// the log has to have "message sent to deallocated instance", and the process ends there as a rule, so the log is what counts and
/// not this test's result. `VICTORY_TEST_GONE=<0, 1, 2>`: a plain object (without it), a Metal buffer, a texture's view let go on another thread.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "broken on purpose: ends the process; alone, with NSZombieEnabled=YES"]
fn a_message_to_an_object_that_is_gone_is_seen() {
    let Some(m) = bridge("a_message_to_an_object_that_is_gone_is_seen") else { return };
    let kind = std::env::var("VICTORY_TEST_GONE").ok().map_or(0, |v| v.trim().parse().expect("VICTORY_TEST_GONE: 0, 1 or 2"));
    let mut a = bridge::OrderTestArgs { op: 12, q: [kind, 0, 0, 0, 0], ..Default::default() };
    // SAFETY: the entry's struct.
    let status = unsafe { m.bridge.call(Call::OrderTest, &mut a) };
    println!("the process goes on: out {}, status {status:?}", a.out);
    assert_ne!(a.out, 0, "NSZombieEnabled is not on in this process");
    assert_ne!(a.out, 1, "an object let go does not become one that is looked for");
}

/// A word of RGB9E5: its light, and one step of its shared exponent.
#[cfg(victory_dxc_metal)]
fn light_of_9995(v: u32) -> ([f64; 3], f64) {
    let step = 2f64.powi((v >> 27) as i32 - 24);
    ([v, v >> 9, v >> 18].map(|m| f64::from(m & 511) * step), step)
}

/// MetalFX's picture, for a comparison of the paths (Metal 3; `VICTORY_METAL4_CMD=1` with `VICTORY_METAL4_FX=0`; and
/// without): 24 frames in the game's sizes and formats (1280x720 half floats up to 40, a reversed depth with stencil,
/// vectors in half floats, no exposure texture, to 1920x1080 in R32Uint, words of RGB9E5), with the title's 18 places of
/// jitter. The background moves by whole pixels under vectors of the same, and four things before it move by fractions of their own.
/// In one command buffer a copy and two passes write what the upscaler reads, and a copy behind it reads what it wrote.
/// The frames until the upscaler is made do not count; then all of them have to go the way the switches ask for, none
/// only enlarged, or the test fails. (One test at a time: another's upscaling between these takes the upscaler away.)
/// `VICTORY_TEST_UPSCALED_TO=<file>`: the last frame's bits, 1920x1080 words. `VICTORY_TEST_UPSCALED_LIKE=<file>`: such a
/// file, to which it is compared: how many texels differ, by how many steps of 9 bits, and how much light. Nothing is
/// asserted of that: two runs on Metal 3 say what is usual.
#[cfg(victory_dxc_metal)]
#[test]
fn metalfx_upscales_moving_frames_on_the_path_asked_for() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "metalfx_upscales_moving_frames_on_the_path_asked_for";
    let Some(m) = bridge(name) else { return };
    let _alone = upscales_alone();
    const IN: (u32, u32) = (1280, 720);
    const OUT: (u32, u32) = (1920, 1080);
    const RGBA16_FLOAT: u64 = 115;
    const RG16_FLOAT: u64 = 65;
    const DEPTH32_FLOAT_STENCIL8: u64 = 260;
    const R32_UINT: u64 = 53;
    const FRAMES: u32 = 24;
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    let mut pipelines = Vec::new();
    for (format, depth) in [(RGBA16_FLOAT, DEPTH32_FLOAT_STENCIL8), (RG16_FLOAT, 0)] {
        let mut targets = RenderTargets { samples: 1, topology: 3, depth, ..Default::default() };
        targets.colors[0] = format;
        targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
        match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
            Ok(p) => pipelines.push(p.handle),
            Err(e) if e.contains("VICTORY_MSC_LIB") => {
                println!("SKIPPED {name}: {e}");
                return;
            }
            Err(e) => panic!("pipeline: {e}"),
        }
    }
    // (7: always.)
    let depth_written = m.depth_state(crate::metal::bridge::DepthArgs { compare: 7, write: 1, ..Default::default() }).expect("depth state");
    let made = |format, (width, height): (u32, u32), usage, storage| {
        m.texture(TextureArgs { kind: 2, format, width: width.into(), height: height.into(), usage, storage, ..Default::default() }).expect("a texture")
    };
    // The usages of the title's textures in the game.
    let color = made(RGBA16_FLOAT, IN, 0x17, 2);
    let depth = made(DEPTH32_FLOAT_STENCIL8, IN, 0x15, 2);
    let motion = made(RG16_FLOAT, IN, 0x17, 2);
    let output = made(R32_UINT, OUT, 0x17, 2);
    let kept = made(R32_UINT, OUT, 1, 0);
    // The background, wider than the picture by what it moves: blocks of 5x3 texels of noise, a texel of 97 a small light.
    const WIDE: (u32, u32) = (IN.0 + 4 * FRAMES, IN.1 + 2 * FRAMES);
    let background = made(RGBA16_FLOAT, WIDE, 1, 0);
    let half = |v: f32| if v < 6.2e-5 { 0u16 } else { ((v.to_bits() >> 13) - (112 << 10)) as u16 };
    let noise = |x: u32, y: u32, k: u32| {
        let mut h = (x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77)).wrapping_add(k.wrapping_mul(0xc2b2_ae3d));
        h = (h ^ h >> 15).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ h >> 12).wrapping_mul(0x297a_2d39);
        ((h ^ h >> 15) >> 8) as f32 / (1u32 << 24) as f32
    };
    let mut texels: Vec<[u16; 4]> = Vec::with_capacity((WIDE.0 * WIDE.1) as usize);
    for y in 0..WIDE.1 {
        for x in 0..WIDE.0 {
            let light = if noise(x, y, 7) < 1.0 / 97.0 { 40.0 } else { 1.0 };
            let one = |k| half((0.02 + 0.6 * noise(x / 5, y / 3, k) + 0.1 * noise(x, y, k)) * light);
            texels.push([one(0), one(1), one(2), half(1.0)]);
        }
    }
    m.texture_region(background.handle, true, WIDE, texels.as_mut_ptr().cast(), WIDE.0 as usize * 8);
    // Four things: place, size, movement a frame, colour, depth (1 is near).
    const THINGS: [([f32; 2], [f32; 2], [f32; 2], [f32; 3], f32); 4] = [
        ([100.0, 90.0], [220.0, 140.0], [5.3, 1.7], [0.9, 0.1, 0.05], 0.30),
        ([700.0, 60.0], [90.0, 400.0], [-3.6, 0.4], [12.0, 11.0, 7.0], 0.12),
        ([300.0, 420.0], [640.0, 12.5], [0.45, -2.2], [0.01, 0.02, 0.05], 0.55),
        ([900.0, 500.0], [160.0, 160.0], [-0.3, -0.7], [0.2, 0.7, 0.3], 0.80),
    ];
    let halton = |mut i: u32, base: u32| {
        let (mut f, mut r) = (1.0f32, 0.0f32);
        while i > 0 {
            f /= base as f32;
            r += f * (i % base) as f32;
            i /= base;
        }
        r
    };
    let words = |v: [f32; 4]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };
    // (All of them stay inside the picture.)
    let around = |x: f32, y: f32, size: [f32; 2]| {
        let (left, top) = (x.floor(), y.floor());
        [left as u32, top as u32, ((x + size[0]).ceil() - left) as u32, ((y + size[1]).ceil() - top) as u32]
    };
    let frame = |n: u32| {
        let jitter = [halton(n % 18 + 1, 2) - 0.5, halton(n % 18 + 1, 3) - 0.5];
        let load = |texture, load| stream::Attachment { texture, load, ..Default::default() };
        let mut s = Stream::default();
        // (The window over the background goes right and down, so what is seen moves left and up by 4 and 2; the vectors
        // name where a pixel was, in pixels.)
        s.copy_texture((background.handle, 0, 0), [4 * n, 2 * n, 0], [IN.0, IN.1, 1], (color.handle, 0, 0), [0; 3]);
        s.barrier();
        s.pass(&[(load(color.handle, 0), [0.0; 4])], Some((load(depth.handle, 1), 0.004)), None, IN, 1, 1);
        s.render_pipeline(pipelines[0], depth_written);
        s.raster(0, 0, 0, [0.0; 3], 0);
        for (at, size, by, colour, near) in THINGS {
            let [x, y] = [0, 1].map(|i| at[i] + by[i] * n as f32 + jitter[i]);
            s.viewports(&[[x, y, size[0], size[1], near, near]]);
            s.scissors(&[around(x, y, size)]);
            s.args(stream::RenderStage::Fragment, (0, 0), &words([colour[0], colour[1], colour[2], 1.0]));
            s.draw(3, 0, 3, 1, 0);
        }
        s.end_pass();
        s.barrier();
        s.pass(&[(load(motion.handle, 1), [4.0, 2.0, 0.0, 0.0])], None, None, IN, 1, 1);
        s.render_pipeline(pipelines[1], 0);
        s.raster(0, 0, 0, [0.0; 3], 0);
        for (at, size, by, ..) in THINGS {
            let [x, y] = [0, 1].map(|i| at[i] + by[i] * n as f32 + jitter[i]);
            s.viewports(&[[x, y, size[0], size[1], 0.0, 1.0]]);
            s.scissors(&[around(x, y, size)]);
            s.args(stream::RenderStage::Fragment, (0, 0), &words([-by[0], -by[1], 0.0, 0.0]));
            s.draw(3, 0, 3, 1, 0);
        }
        s.end_pass();
        s.barrier();
        // As the title's: HDR, a reversed depth, the exposure found by the upscaler; the first frame begins its history.
        let mut c = [0u32; 20];
        c[..4].copy_from_slice(&[IN.0, IN.1, OUT.0, OUT.1]);
        (c[4], c[5]) = (jitter[0].to_bits(), jitter[1].to_bits());
        (c[6], c[7]) = (1f32.to_bits(), 1f32.to_bits());
        c[8] = 1 | 2 | 4 | if n == 0 { 8 } else { 0 };
        (c[9], c[10], c[11]) = (1f32.to_bits(), 0.2f32.to_bits(), 1);
        c[12..16].copy_from_slice(&[IN.0, IN.1, OUT.0, OUT.1]);
        (c[16], c[17], c[18], c[19]) = (10000f32.to_bits(), 0.15f32.to_bits(), 0.865f32.to_bits(), 40f32.to_bits());
        let bytes: Vec<u8> = c.iter().flat_map(|c| c.to_le_bytes()).collect();
        s.upscale([color.handle, depth.handle, motion.handle, 0, output.handle], &bytes);
        s.barrier();
        s.copy_texture((output.handle, 0, 0), [0; 3], [OUT.0, OUT.1, 1], (kept.handle, 0, 0), [0; 3]);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(20)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    };
    const WAYS: [&str; 4] = ["only enlarged", "MetalFX on Metal 3", "MetalFX handed over to the Metal 3 queue from Metal 4", "MetalFX in Metal 4's command buffer"];
    let asked = upscaled_way_asked();
    let begun = Instant::now();
    loop {
        let before = upscaled_ways(m);
        frame(0);
        let after = upscaled_ways(m);
        let went = (0..4).find(|&i| after[i] != before[i]).expect("an upscaling is counted");
        if went != 0 {
            assert_eq!(went, asked, "{name}: {}, not {}", WAYS[went], WAYS[asked]);
            break;
        }
        assert!(begun.elapsed() < Duration::from_secs(90), "{name}: no upscaler was made within 90 s");
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("{name}: the upscaler was there after {:.1} s; its way: {}", begun.elapsed().as_secs_f32(), WAYS[asked]);
    let before = upscaled_ways(m);
    (0..FRAMES).for_each(&frame);
    let after = upscaled_ways(m);
    let went: [u64; 4] = std::array::from_fn(|i| after[i] - before[i]);
    let mut want = [0u64; 4];
    want[asked] = FRAMES.into();
    assert_eq!(went, want, "{name}: {FRAMES} frames by {WAYS:?}");
    let mut picture = vec![0u32; (OUT.0 * OUT.1) as usize];
    m.texture_region(kept.handle, false, OUT, picture.as_mut_ptr().cast(), OUT.0 as usize * 4);
    // (The fourth thing stands in the middle of a lit picture: neither is black, and they are not one colour.)
    let at = |x: u32, y: u32| picture[(y * OUT.0 + x) as usize];
    let thing = at(((900.0 - 0.3 * 23.0 + 80.0) * 1.5) as u32, ((500.0 - 0.7 * 23.0 + 80.0) * 1.5) as u32);
    let ([r, g, b], _) = light_of_9995(thing);
    assert!((0.6..0.8).contains(&g) && g > 2.0 * r && g > 1.5 * b, "{name}: the green thing (0.2, 0.7, 0.3) is {r:.3}, {g:.3}, {b:.3}");
    assert!(picture.iter().filter(|&&v| v == 0).count() * 100 < picture.len(), "{name}: the picture is black in places");
    let bytes: Vec<u8> = picture.iter().flat_map(|v| v.to_le_bytes()).collect();
    if let Ok(path) = std::env::var("VICTORY_TEST_UPSCALED_TO") {
        std::fs::write(&path, &bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        println!("{name}: the last frame is in {path}");
    }
    if let Ok(path) = std::env::var("VICTORY_TEST_UPSCALED_LIKE") {
        let other = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(other.len(), bytes.len(), "{path}: another size");
        let (mut differ, mut over, mut most, mut place, mut sum, mut all) = (0usize, 0usize, 0f64, 0usize, 0f64, 0f64);
        for (i, (&a, b)) in picture.iter().zip(other.chunks_exact(4)).enumerate() {
            let ((a, step_a), (b, step_b)) = (light_of_9995(a), light_of_9995(u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
            // (In steps of the coarser of the two exponents.)
            let steps = (0..3).map(|k| (a[k] - b[k]).abs()).fold(0f64, f64::max) / step_a.max(step_b);
            differ += usize::from(steps > 0.0);
            over += usize::from(steps > 1.0);
            if steps > most {
                (most, place) = (steps, i);
            }
            sum += (0..3).map(|k| (a[k] - b[k]).abs()).sum::<f64>();
            all += b.iter().sum::<f64>();
        }
        println!(
            "{name}: against {path}: {differ} of {} texels differ, {over} by over one step of 9 bits, by {most:.1} at most (at {},{}); the light by {:.4} % on average",
            picture.len(),
            place as u32 % OUT.0,
            place as u32 / OUT.0,
            100.0 * sum / all.max(1e-9)
        );
    }
    for h in [color.handle, depth.handle, motion.handle, output.handle, kept.handle, background.handle, pipelines[0], pipelines[1]] {
        m.release(h);
    }
}

/// What command buffer `serial` counted (`VICTORY_METAL_PASS_JOINTS`,
/// `VICTORY_METAL_COPY_RUNS`); none where neither switch is on.
fn order_counts(m: &crate::metal::Metal, serial: u64) -> Option<[u64; bridge::ORDER_COUNTS]> {
    let mut n = [0u64; bridge::ORDER_COUNTS];
    let mut a = bridge::OrderTestArgs { op: 2, q: [serial, n.as_mut_ptr() as u64, 0, 0, 0], ..Default::default() };
    // SAFETY: the entry's struct; it writes as many words as `n` has.
    unsafe { m.bridge.call(Call::OrderTest, &mut a) };
    assert!(a.out == 0 || a.out == n.len() as u64, "the library has {} counts", a.out);
    (a.out != 0).then_some(n)
}

fn order_counted() -> bool {
    ["VICTORY_METAL_PASS_JOINTS", "VICTORY_METAL_COPY_RUNS"].iter().any(|k| std::env::var(k).is_ok_and(|v| v == "1"))
}

/// `VICTORY_METAL_PASS_JOINTS=1`: a command buffer that begins with a pass,
/// after one that ended with a pass, is a joint; with work of the title's at
/// either side of the edge it is none, and a barrier at either side is
/// noted. Only rounds in which no other test submitted between are looked at.
#[test]
fn passes_that_meet_at_a_buffers_edge_are_counted() {
    let name = "passes_that_meet_at_a_buffers_edge_are_counted";
    let Some(m) = bridge(name) else { return };
    let target = m
        .texture(TextureArgs { kind: 2, format: format::mtl::RGBA16_FLOAT, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("a target");
    let buffer = m.new_buffer(65536).expect("a buffer");
    // P a pass, L one that loads its target (merged with the one before it, VICTORY_METAL_MERGE_PASSES), I one with a
    // barrier inside, B a barrier, C a copy.
    let made = |what: &str| {
        let mut s = Stream::default();
        for c in what.chars() {
            match c {
                'P' | 'L' | 'I' => {
                    let load = u8::from(c != 'L');
                    s.pass(&[(stream::Attachment { texture: target.handle, load, ..Default::default() }, [0.0; 4])], None, None, (64, 64), 1, 1);
                    if c == 'I' {
                        s.barrier();
                    }
                    s.end_pass();
                }
                'B' => s.barrier(),
                _ => s.copy((buffer.handle, 0), (buffer.handle, 4096), 256),
            }
        }
        s
    };
    // The buffer before, the one looked at; whether it begins with a pass, is a joint, has a barrier between.
    for (before, then, expected) in [
        ("P", "P", [1, 1, 0]),
        ("PB", "P", [1, 1, 1]),
        ("CP", "BPC", [1, 1, 1]),
        // A barrier inside the last pass, or before it, does not stand behind it, merged passes or not.
        ("I", "P", [1, 1, 0]),
        ("PBL", "P", [1, 1, 0]),
        ("PBLB", "P", [1, 1, 1]),
        ("PC", "P", [1, 0, 0]),
        ("P", "CP", [0, 0, 0]),
        ("P", "C", [0, 0, 0]),
    ] {
        let mut seen = false;
        for _ in 0..200 {
            let (mut first, mut second) = (made(before), made(then));
            let a = m.submit(&mut first).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            let b = m.submit(&mut second).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            let counts = order_counts(m, b);
            assert!(m.wait(b, Duration::from_secs(5)) >= b, "the GPU did not finish");
            if b != a + 1 {
                continue;
            }
            if !order_counted() {
                assert_eq!(counts, None, "nothing is counted without the switches");
            } else if let Some(n) = counts {
                assert_eq!([n[1], n[2], n[4]], expected, "{before} then {then}");
                assert_eq!((n[0], n[3]), (1, 0), "{before} then {then}: one buffer, no work of ours");
            } else {
                continue; // (64 others since)
            }
            seen = true;
            break;
        }
        assert!(seen, "{before} then {then}: another test submitted between them every time");
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    m.release(target.handle);
    m.release(buffer.handle);
}

/// `VICTORY_METAL_COPY_RUNS=1`: texture copies with only barriers between
/// them are one run, and a barrier in it is needed where a copy touches what
/// one since the last needed barrier wrote, or writes what one read.
#[test]
fn runs_of_texture_copies_and_the_barriers_they_need_are_counted() {
    let name = "runs_of_texture_copies_and_the_barriers_they_need_are_counted";
    let Some(m) = bridge(name) else { return };
    let t: Vec<_> = (0..6)
        .map(|_| {
            m.texture(TextureArgs { kind: 2, format: format::mtl::RGBA16_FLOAT, width: 16, height: 16, usage: 1, storage: 0, ..Default::default() })
                .expect("a texture")
        })
        .collect();
    let buffer = m.new_buffer(65536).expect("a buffer");
    // "ab" copies texture a to b; "|" is a barrier; "-" a copy of a buffer.
    let counts = |what: &str| {
        let mut s = Stream::default();
        for word in what.split(' ') {
            match word.as_bytes() {
                b"|" => s.barrier(),
                b"-" => s.copy((buffer.handle, 0), (buffer.handle, 4096), 256),
                &[from, to] => {
                    let of = |c: u8| (t[usize::from(c - b'a')].handle, 0, 0);
                    s.copy_texture(of(from), [0; 3], [16, 16, 1], of(to), [0; 3]);
                }
                _ => unreachable!("{word}"),
            }
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        let n = order_counts(m, serial);
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        // Copies; runs of 1, 2, 3 to 4, 5 to 8, more; barriers between, needed, before, behind.
        n.map(|n| <[u64; 10]>::try_from(&n[7..]).expect("ten counts"))
    };
    for (what, expected) in [
        ("ab", [1, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ("| ab |", [1, 1, 0, 0, 0, 0, 0, 0, 1, 1]),
        // Beside each other, or both of one source: not needed.
        ("ab | cd | ae", [3, 0, 0, 1, 0, 0, 2, 0, 0, 0]),
        // Reads what was written; writes it again; writes what was read.
        ("ab | bc", [2, 0, 1, 0, 0, 0, 1, 1, 0, 0]),
        ("ab | cb", [2, 0, 1, 0, 0, 0, 1, 1, 0, 0]),
        ("ab | ca", [2, 0, 1, 0, 0, 0, 1, 1, 0, 0]),
        // Past one that is not needed; and what stands behind a needed one is done.
        ("ab | cd | be", [3, 0, 0, 1, 0, 0, 2, 1, 0, 0]),
        ("ab | bc | ad", [3, 0, 0, 1, 0, 0, 2, 1, 0, 0]),
        // Other work ends a run.
        ("ab - cd | ef |", [3, 1, 1, 0, 0, 0, 1, 0, 0, 1]),
        ("ab cd ef ab cd", [5, 0, 0, 0, 1, 0, 0, 0, 0, 0]),
    ] {
        match counts(what) {
            Some(n) => assert_eq!(n, expected, "{what}"),
            None => assert!(!order_counted(), "{what}: nothing was counted"),
        }
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    for t in t {
        m.release(t.handle);
    }
    m.release(buffer.handle);
}

/// The light estimate's cells and points are the bridge's, one set a process:
/// its tests run one at a time.
static LIGHT_ESTIMATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `VICTORY_METAL_LIGHT_EVERY=2`: the light estimate shows each frame's light
/// without the switch; with it every second frame shows the light of the one
/// before, never of an older one, and not where the near plane changed. The
/// radiance is one colour a frame, over a flat depth; the passes mix in no
/// mean and no floor, so that what they write is what was gathered. (Run the
/// suite both ways, and with `VICTORY_METAL_AMBIENT_OPT=depth`.)
#[test]
fn the_light_estimate_is_gathered_every_frame_or_every_second() {
    use crate::ambient_estimate_set::{CX, CY, PX, PY, Pass, constants};
    let name = "the_light_estimate_is_gathered_every_frame_or_every_second";
    let Some(m) = bridge(name) else { return };
    let _one = LIGHT_ESTIMATE.lock().unwrap_or_else(|e| e.into_inner());
    let every_second = std::env::var("VICTORY_METAL_LIGHT_EVERY").is_ok_and(|v| v == "2");
    let texture = |r| crate::metal::texture::texture(r).expect("a texture");
    let radiance = texture(crate::resource::test_target(64, 64, 26));
    let depth = texture(crate::resource::test_texture_depth(64, 64));
    let light = texture(crate::resource::test_texture_written(64, 64, 42));
    let out = m.new_buffer(65536).expect("readback");
    let colour = |k: usize| std::array::from_fn::<f32, 4, _>(|c| if c == k || c == 3 { 1.0 } else { 0.0 });
    // The frames' colours and near planes, the presents before each (two: one
    // without an estimate between; none: a second estimate of one frame), and
    // what each shows: without the switch its own; with it, where it is left
    // out, the frame's before.
    let frames = [
        (0, 0.1f32, 1),
        (1, 0.1, 1),
        (2, 0.1, 1),
        (0, 0.1, 1),
        (1, 0.1, 1),
        (2, 0.2, 1),
        (0, 0.2, 1),
        (1, 0.2, 1),
        (2, 0.2, 2),
        (0, 0.2, 0),
        (1, 0.2, 1),
    ];
    let left_out = [1, 3, 6, 10];
    for (k, &(own, near, presents)) in frames.iter().enumerate() {
        for _ in 0..presents {
            // (No window here: the bridge counts it and returns.)
            let mut shown = PresentArgs::default();
            // SAFETY: the entry's struct.
            unsafe { m.bridge.call(Call::Present, &mut shown) };
        }
        let given = Pass {
            level: 1.0,
            shade: [0.0, 0.6, near, 0.5],
            follow: 1.0,
            most: 0.0,
            size: [64, 64],
            flat: false,
            air: 0.0,
            slices: 0,
            jump: 0.0,
            fresh: 0.0,
            dt: 0.0,
            held: 0.0,
            mix: [0.0, 0.0, 0.0, 10.0],
            sky: [0.0, 0.0, 1.0],
            floor: [0.0; 3],
            sky_size: [0, 0],
            reflect_least: 0.0,
        };
        let bytes: Vec<u8> = constants(&given).into_iter().flat_map(u32::to_le_bytes).collect();
        let cleared = |handle| stream::Attachment { texture: handle, level: 0, slice: 0, load: 1, store: 0 };
        let mut s = Stream::default();
        s.pass(&[(cleared(radiance.handle), colour(own))], Some((cleared(depth.handle), 0.02)), None, (64, 64), 1, 1);
        s.end_pass();
        s.ambient(0, 0, radiance.handle, 0, [CX / 8, CY / 4, 1], &bytes);
        s.ambient(1, 0, 0, 0, [1, 1, 1], &bytes);
        s.ambient(2, 0, depth.handle, 0, [CX / 8, CY / 4, 1], &bytes);
        s.ambient(3, 0, depth.handle, 0, [PX / 8, PY / 2, 1], &bytes);
        s.ambient(4, light.handle, depth.handle, 0, [8, 8, 1], &bytes);
        s.barrier();
        s.download(light.handle, 0, 0, [0; 3], [64, 64, 1], out.handle, 0, 256, 256 * 64);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        // SAFETY: the GPU is done; 64 rows of 64 texels.
        let texels = unsafe { std::slice::from_raw_parts(out.cpu as *const u32, 64 * 64) };
        let shown = if every_second && left_out.contains(&k) { frames[k - 1].0 } else { own };
        for &t in [texels[0], texels[32 * 64 + 32], texels[64 * 64 - 1]].iter() {
            let c = [t & 511, t >> 9 & 511, t >> 18 & 511];
            let most = (0..3).max_by_key(|&i| c[i]).unwrap();
            assert!(c[most] > 100 && (0..3).all(|i| i == most || c[i] < 8), "frame {k}: one colour, {c:?}");
            assert_eq!(most, shown, "frame {k}, every second {every_second}: {c:?}");
        }
    }
    m.release(out.handle);
}

/// The light estimate on the GPU, in the bridge's own kernels, is that of the
/// arithmetic on the CPU (`ambient_estimate_set::reference`), over two
/// frames of a 1290 x 730 picture with lamps a pixel wide, texels that are no
/// light and a wall of three depths. With `VICTORY_AMBIENT_KEEP=cell` the
/// arithmetic is that one's, the second frame's cells a share of the way from
/// the first's. With `VICTORY_AMBIENT_LAYERS` the first frame has no depth of
/// its own (cells of one layer, as without the switch), the second has (two).
/// With `VICTORY_AMBIENT_POINTS=1` the points and the shading are that one's.
/// (Run the suite with each and without.)
#[test]
fn the_light_estimate_is_the_arithmetics() {
    use crate::ambient_estimate_set::{CX, CY, MIX, PX, PY, Pass, constants, keeps_cells, layers, reference};
    let name = "the_light_estimate_is_the_arithmetics";
    let Some(m) = bridge(name) else { return };
    let _one = LIGHT_ESTIMATE.lock().unwrap_or_else(|e| e.into_inner());
    if std::env::var("VICTORY_METAL_LIGHT_EVERY").is_ok_and(|v| v == "2") {
        println!("SKIPPED {name}: every second frame shows the one before");
        return;
    }
    let cell = keeps_cells(std::env::var("VICTORY_AMBIENT_KEEP").ok().as_deref());
    let layered = layers(std::env::var("VICTORY_AMBIENT_LAYERS").ok().as_deref(), cell);
    let grid = layered.unwrap_or([CX, CY]);
    let edges = std::env::var("VICTORY_AMBIENT_POINTS").is_ok_and(|v| v.trim() == "1");
    // (The 25 texels of a cell lie on no edge of a texel.)
    const SIZE: [u32; 2] = [1290, 730];
    const LIGHT: [u32; 2] = [128, 72];
    let radiance_at = |frame: u32, x: u32, y: u32| -> [f32; 3] {
        let gain = [1.0, 1.6][frame as usize];
        // (A lamp every third cell, elsewhere in its cell in each.)
        let (i, j) = (x / 20, y / 20);
        if (i + 2 * j) % 3 == 0 && [x % 20, y % 20] == [(7 * i + 3 * frame) % 20, (11 * j + 5 * frame) % 20] {
            return [[90.0, 70.0, 40.0], [400.0, 0.0, 0.0]][(i % 2) as usize];
        }
        match (x, y) {
            (33, 47) => [f32::NAN, 1.0, 1.0],
            (34, 47) => [f32::INFINITY, 0.0, 0.0],
            (35, 47) => [-1.0, 0.5, 0.5],
            _ if y > 500 => [0.02 * gain, 0.02 * gain, 0.03 * gain],
            _ if x < 600 => [0.5 * gain, 0.2 * gain, 0.05 * gain],
            _ => [0.05 * gain, 0.08 * gain, 0.3 * gain],
        }
    };
    let depth_at = |x: u32, y: u32| if y > 50 { 0.1 } else if x < 50 { 0.03 } else { 0.02 };
    let texture = |size: [u32; 2], format| crate::metal::texture::texture(crate::resource::test_texture_written(size[0].into(), size[1], format)).expect("a texture");
    let (radiance, depth, light) = (texture(SIZE, 2), texture(LIGHT, 41), texture(LIGHT, 42));
    let colours = m.new_buffer((SIZE[0] * SIZE[1] * 16) as usize).expect("a buffer");
    let (depths, out) = (m.new_buffer(1 << 16).expect("a buffer"), m.new_buffer(1 << 16).expect("a buffer"));
    for y in 0..LIGHT[1] {
        for x in 0..LIGHT[0] {
            // SAFETY: the GPU is idle; inside the 64 KiB.
            unsafe { (depths.cpu as *mut f32).add((y * LIGHT[0] + x) as usize).write(depth_at(x, y)) };
        }
    }
    let scene = reference::Scene { depth: &depth_at, size: LIGHT, near: 0.1, tan_y: 0.45 };
    let (mut was, mut slow) = (vec![[0.0f32; 4]; (CX * CY) as usize], [0.0f32; 4]);
    for frame in 0..2u32 {
        let given = Pass {
            level: 0.75,
            shade: [1.0, 0.6, 0.1, 0.45],
            // (The first whole: the cells are another test's.)
            follow: [1.0, 0.1][frame as usize],
            most: 0.0,
            size: SIZE,
            flat: false,
            air: 0.0,
            slices: 0,
            jump: 0.0,
            fresh: 0.0,
            dt: 0.25,
            held: 0.5,
            mix: MIX,
            sky: [0.0, 0.0, 1.0],
            floor: [0.0; 3],
            sky_size: [0, 0],
            reflect_least: 0.0,
        };
        for y in 0..SIZE[1] {
            for x in 0..SIZE[0] {
                let [r, g, b] = radiance_at(frame, x, y);
                // SAFETY: as above.
                unsafe { (colours.cpu as *mut [f32; 4]).add((y * SIZE[0] + x) as usize).write([r, g, b, 1.0]) };
            }
        }
        let bytes = |size| -> Vec<u8> { constants(&Pass { size, ..given }).into_iter().flat_map(u32::to_le_bytes).collect() };
        let mut s = Stream::default();
        let row = 16 * u64::from(SIZE[0]);
        s.upload(colours.handle, 0, row, row * u64::from(SIZE[1]), radiance.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1]);
        s.upload(depths.handle, 0, 512, 512 * 72, depth.handle, 0, 0, [0; 3], [LIGHT[0], LIGHT[1], 1]);
        s.barrier();
        // (With layers: the second frame's own depth, in a frame the present before the keeping's.)
        let two = layered.is_some() && frame == 1;
        let marked = |size, slices| -> Vec<u8> { constants(&Pass { size, slices, ..given }).into_iter().flat_map(u32::to_le_bytes).collect() };
        if two {
            s.ambient(2, 0, depth.handle, 0, [CX / 8, CY / 4, 1], &marked(LIGHT, 4096));
        }
        s.ambient(0, 0, radiance.handle, 0, [CX / 8, CY / 4, 1], &marked(SIZE, u32::from(two)));
        s.ambient(1, 0, radiance.handle, 0, [1, 1, 1], &bytes(SIZE));
        s.ambient(2, 0, depth.handle, 0, [CX / 8, CY / 4, 1], &bytes(LIGHT));
        s.ambient(3, 0, depth.handle, 0, [PX / 8, PY / 2, 1], &bytes(LIGHT));
        // (The second frame with a noise of its own, `VICTORY_AMBIENT_NOISE_MOVES`.)
        let tick = [0, 37][frame as usize];
        s.ambient(4, light.handle, depth.handle, 0, [16, 9, 1], &marked(LIGHT, tick));
        s.barrier();
        s.download(light.handle, 0, 0, [0; 3], [LIGHT[0], LIGHT[1], 1], out.handle, 0, 512, 512 * 72);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let there = |x, y| radiance_at(frame, x, y);
        was = if cell {
            reference::keep_cells(&there, SIZE, &was, given.follow, given.jump)
        } else {
            reference::keep_over(&there, SIZE, grid).into_iter().map(|[r, g, b]| [r, g, b, 1.0]).collect()
        };
        let cells: Vec<reference::V3> = was.iter().map(|c| [c[0], c[1], c[2]]).collect();
        slow = reference::mean(&cells, slow, given.follow, given.jump, given.dt);
        let points = if two {
            let kept = reference::keep_layers(&there, SIZE, &scene.part(grid), grid);
            scene.gather_points(&kept.light, &kept.places, edges)
        } else {
            scene.gather_points(&cells, &scene.place_over(grid), edges)
        };
        // SAFETY: the GPU is done; 72 rows of 128 texels.
        let got = unsafe { std::slice::from_raw_parts(out.cpu as *const u32, (LIGHT[0] * LIGHT[1]) as usize) };
        let mut odd = Vec::new();
        // Texels that the other frame's noise would have written otherwise.
        let mut by_noise = 0;
        for (i, &got) in got.iter().enumerate() {
            let p = [i as i32 % LIGHT[0] as i32, i as i32 / LIGHT[0] as i32];
            let raised = |slices| {
                reference::pack(scene.raise_points(p, &points, slow, &Pass { size: LIGHT, slices, ..given }, [0.0; 3], [0.0; 3], edges))
            };
            by_noise += usize::from(raised(37 - tick) != raised(tick));
            let want = reference::unpack(raised(tick));
            let got = reference::unpack(got);
            let top = got.iter().chain(&want).fold(0.0f32, |m, &v| m.max(v));
            if (0..3).any(|k| (got[k] - want[k]).abs() > top / 50.0 + 1e-5) {
                odd.push((p, got, want));
            }
        }
        // (One at a depth's edge may round the other way.)
        println!(
            "{name}: whole cells {cell}, layers {layered:?}, points at edges {edges}, frame {frame}: {} of {} texels differ, {by_noise} are the noise's; the slow mean {slow:?}",
            odd.len(),
            got.len()
        );
        assert!(by_noise > got.len() / 10, "frame {frame}: the noise is seen in {by_noise} texels");
        assert!(odd.len() <= got.len() / 100, "frame {frame}: {} texels, the first {:?}", odd.len(), &odd[..4.min(odd.len())]);
    }
    for b in [colours, depths, out] {
        m.release(b.handle);
    }
}

/// A thin beam before a sky, dark before the bright and bright before the
/// dark, moved by a texel or three a frame, through the bridge's own kernels
/// at the game's sizes: how far the light on it and beside it jumps from one
/// frame to the next, and how bright the picture's light is on the whole. With
/// `VICTORY_AMBIENT_LAYERS` the light holds still; without it, or with every
/// keeping's depth another frame's (`OTHER_DEPTH=1`), it jumps: then the test
/// only says so, and with `LAYERS_WANTED=1` it fails. Beams thinner than a
/// point's tile are held to a bound of their own, with
/// `VICTORY_AMBIENT_POINTS=1` too.
#[test]
fn a_thin_beams_light_holds_still_with_two_layers() {
    use crate::ambient_estimate_set::{CX, CY, MIX, PX, PY, Pass, constants, layers, mark, reference};
    use reference::Beam;
    let name = "a_thin_beams_light_holds_still_with_two_layers";
    let Some(m) = bridge(name) else { return };
    let _one = LIGHT_ESTIMATE.lock().unwrap_or_else(|e| e.into_inner());
    let var = |name: &str| std::env::var(name).ok();
    let set = |name: &str| var(name).as_deref() == Some("1");
    let layered = layers(var("VICTORY_AMBIENT_LAYERS").as_deref(), var("VICTORY_AMBIENT_KEEP").as_deref() == Some("cell"));
    let (other, wanted) = (set("OTHER_DEPTH"), set("LAYERS_WANTED") || (layered.is_some() && !set("OTHER_DEPTH")));
    const SIZE: [u32; 2] = Beam::SIZE;
    const HALF: [u32; 2] = Beam::HALF;
    const ROW: u64 = 6656;
    let texture = |size: [u32; 2], format| crate::metal::texture::texture(crate::resource::test_texture_written(size[0].into(), size[1], format)).expect("a texture");
    let (radiance, depth, light) = (texture(HALF, 2), texture(SIZE, 41), texture(SIZE, 42));
    let colours = m.new_buffer((HALF[0] * HALF[1] * 16) as usize).expect("a buffer");
    let (depths, out) = (m.new_buffer(ROW as usize * 936).expect("a buffer"), m.new_buffer(ROW as usize * 936).expect("a buffer"));
    let mut serials = 0u64;
    let mut frame = |beam: &Beam| -> (Vec<u32>, f64) {
        let (depth_at, light_at) = (beam.depth(), beam.light());
        for y in 0..SIZE[1] {
            for x in 0..SIZE[0] {
                // SAFETY: the GPU is idle; inside the buffer.
                unsafe { (depths.cpu as *mut f32).add((y * SIZE[0] + x) as usize).write(depth_at(x, y)) };
            }
        }
        for y in 0..HALF[1] {
            for x in 0..HALF[0] {
                let [r, g, b] = light_at(x, y);
                // SAFETY: as above.
                unsafe { (colours.cpu as *mut [f32; 4]).add((y * HALF[0] + x) as usize).write([r, g, b, 1.0]) };
            }
        }
        serials += 1;
        let given = Pass {
            level: 1.0,
            shade: [0.0, 0.6, 0.1, 0.45],
            follow: 1.0,
            most: 0.0,
            size: SIZE,
            flat: false,
            air: 0.0,
            slices: 0,
            jump: 0.0,
            fresh: 0.0,
            dt: 0.03,
            held: 0.5,
            mix: MIX,
            sky: [0.0, 0.0, 1.0],
            floor: [0.0; 3],
            sky_size: [0, 0],
            reflect_least: 0.0,
        };
        let bytes = |size, slices| -> Vec<u8> { constants(&Pass { size, slices, ..given }).into_iter().flat_map(u32::to_le_bytes).collect() };
        // The title's order: the raising with this frame's depth and the
        // light kept in the frame before, then this frame's keeping.
        let mut s = Stream::default();
        s.upload(depths.handle, 0, ROW, ROW * 936, depth.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1]);
        s.upload(colours.handle, 0, 16 * 832, 16 * 832 * 468, radiance.handle, 0, 0, [0; 3], [HALF[0], HALF[1], 1]);
        s.barrier();
        let own = mark(serials);
        s.ambient(2, 0, depth.handle, 0, [CX / 8, CY / 4, 1], &bytes(SIZE, own));
        s.ambient(3, 0, depth.handle, 0, [PX / 8, PY / 2, 1], &bytes(SIZE, 0));
        s.ambient(4, light.handle, depth.handle, 0, [208, 117, 1], &bytes(SIZE, 0));
        s.ambient(0, 0, radiance.handle, 0, [CX / 8, CY / 4, 1], &bytes(HALF, if other { mark(serials + 9) } else { own }));
        s.ambient(1, 0, radiance.handle, 0, [1, 1, 1], &bytes(HALF, 0));
        s.barrier();
        s.download(light.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1], out.handle, 0, ROW, ROW * 936);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        // SAFETY: the GPU is done; 936 rows of 1664 texels.
        let got = unsafe { std::slice::from_raw_parts(out.cpu as *const u32, (SIZE[0] * SIZE[1]) as usize) }.to_vec();
        let all: f64 = got.iter().map(|&t| f64::from(reference::luma(reference::unpack(t)))).sum();
        let mean = all / got.len() as f64;
        (got, mean)
    };
    // (A point of the light's grid is 10.4 texels wide here. A beam thinner than that has a light of its own with
    // `VICTORY_AMBIENT_POINTS` alone: without it these jump by several times, and are only told.)
    let edges = set("VICTORY_AMBIENT_POINTS");
    let mut worst = 0.0f32;
    let mut thin = 0.0f32;
    for (bright, high, step) in [(false, 16, 1), (false, 16, 3), (false, 32, 1), (false, 32, 3), (false, 48, 3), (true, 16, 3), (true, 32, 3), (false, 5, 1), (false, 5, 3), (false, 8, 1), (false, 8, 3)] {
        // (Two frames before the first that counts: its cells are of the beam's.)
        let (mut last, mut most, mut means): (Option<Vec<f32>>, f32, Vec<f64>) = (None, 0.0, Vec::new());
        let mut on_it = Vec::new();
        for i in 0..26u32 {
            let top = 280 + i * step;
            let (got, mean) = frame(&Beam { top, high, bright });
            if i < 2 {
                continue;
            }
            // Along the beam's middle, before the wall and before the sky;
            // above it and below; and on the floor.
            let on = top + high / 2;
            let lit: Vec<f32> = [(200, on), (416, on), (600, on), (800, on), (914, on), (1200, on), (1500, on), (200, top - 14), (200, top + high + 40), (914, top - 14), (400, 800)]
                .iter()
                .map(|&(x, y): &(u32, u32)| reference::unpack(got[(y * SIZE[0] + x) as usize])[0])
                .collect();
            on_it.push(lit[..7].iter().sum::<f32>() / 7.0);
            assert!(lit.iter().all(|v| v.is_finite() && *v > 0.0), "{lit:?}");
            if let Some(last) = &last {
                most = lit.iter().zip(last).fold(most, |m, (a, b)| m.max((a / b - 1.0).abs()));
            }
            last = Some(lit);
            means.push(mean);
        }
        let mean = means.iter().sum::<f64>() / means.len() as f64;
        let (lo, hi) = means.iter().fold((f64::MAX, 0.0f64), |(lo, hi), &b| (lo.min(b), hi.max(b)));
        let on_it = on_it.iter().sum::<f32>() / on_it.len() as f32;
        println!("{name}: layers {layered:?}, another frame's depth {other}: bright {bright}, a beam of {high}, {step} a frame: the light on it and beside it jumps by {:.1} % at most; on it {on_it:.3}; the picture's light {mean:.4} ({lo:.4} to {hi:.4})", most * 100.0);
        if high < 16 { thin = thin.max(most) } else { worst = worst.max(most) }
    }
    println!("{name}: points at edges {edges}: beams thinner than a point's tile jump by {:.1} % at most", thin * 100.0);
    if wanted && edges {
        // (Measured on 27 December 2026 with `VICTORY_AMBIENT_LAYERS`: 1.10, the beam of 5 at 3 a frame; without the
        // points 2.70. The limit was a guess of 1.0 before the first run; it stands between the two.)
        assert!(thin < 1.5, "the light on a thin beam or beside it jumps by {thin}");
    }
    if wanted {
        assert!(worst < 0.27, "the light on the beam or beside it jumps by {worst}");
    }
    for b in [colours, depths, out] {
        m.release(b.handle);
    }
}

/// mac (`VICTORY_AMBIENT_OPEN`): the open sky's light is added to the floor's
/// in the measure the scene's depth looks out into the open, once for each
/// floor the mean's pass wrote; the measure goes up by a share and down by a
/// step; and without its pass the floor is what it was. Read back through
/// the shading pass, which writes the floor alone where the estimate's share
/// is 0 and there is no depth to shade by.
#[test]
fn the_open_skys_light_is_added_to_the_floor() {
    use crate::ambient_estimate_set::{MIX, OPEN_PASS, Pass, constants, open_constants, reference};
    let name = "the_open_skys_light_is_added_to_the_floor";
    let Some(m) = bridge(name) else { return };
    let _one = LIGHT_ESTIMATE.lock().unwrap_or_else(|e| e.into_inner());
    const SIZE: [u32; 2] = [128, 72];
    const DOME: [f32; 3] = [2.0, 3.0, 7.0];
    const OPEN: [f32; 5] = [3.0, 0.02, 0.08, 40.0, 150.0];
    const NEAR: f32 = 0.1;
    let texture = |format| crate::metal::texture::texture(crate::resource::test_texture_written(SIZE[0].into(), SIZE[1], format)).expect("a texture");
    let (dome, depth, light) = (texture(2), texture(41), texture(42));
    let colours = m.new_buffer((SIZE[0] * SIZE[1] * 16) as usize).expect("a buffer");
    let (depths, out) = (m.new_buffer(1 << 16).expect("a buffer"), m.new_buffer(1 << 16).expect("a buffer"));
    for i in 0..(SIZE[0] * SIZE[1]) as usize {
        // SAFETY: the GPU is idle; inside the buffer.
        unsafe { (colours.cpu as *mut [f32; 4]).add(i).write([DOME[0], DOME[1], DOME[2], 1.0]) };
    }
    let given = Pass {
        level: 0.0,
        shade: [0.0, 0.6, NEAR, 0.45],
        follow: 1.0,
        most: 0.0,
        size: SIZE,
        flat: true,
        air: 0.0,
        slices: 0,
        jump: 0.0,
        fresh: 0.0,
        dt: 0.0,
        held: 0.0,
        mix: MIX,
        sky: [0.36 * 0.3, 0.05, 0.4],
        floor: [0.0; 3],
        sky_size: SIZE,
        reflect_least: 0.0,
    };
    let bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
    let floor = reference::floor_light(&given, DOME);
    // The rows of the picture with nothing drawn at them, the depth of the
    // rest, the steps, and how often the pass runs behind one mean.
    let frames: [(u32, f32, [f32; 2], usize); 8] = [
        (36, 0.05, [1.0, 1.0], 1),   // out of doors: all of it
        (0, 0.05, [1.0, 0.25], 1),   // 2 m off everywhere: a step down
        (0, 0.0026, [1.0, 0.25], 1), // 38 m: another
        (0, 0.0024, [0.5, 0.25], 1), // 42 m counts as the open: half of the way up
        (0, 0.05, [1.0, 1.0], 1),    // a room: none
        (4, 0.05, [1.0, 1.0], 1),    // one of twelve rows looked at (row 3): 8.3 %, all of it
        (0, 0.05, [1.0, 0.25], 3),   // three times behind one floor: added once, by the first
        (36, 0.05, [1.0, 1.0], 0),   // the pass left out: the floor as it was
    ];
    let mut measure = 0.0f32;
    for (k, &(sky_rows, drawn, steps, times)) in frames.iter().enumerate() {
        let depth_at = |_: u32, y: u32| if y < sky_rows { 0.0 } else { drawn };
        for i in 0..SIZE[0] * SIZE[1] {
            // SAFETY: as above.
            unsafe { (depths.cpu as *mut f32).add(i as usize).write(depth_at(i % SIZE[0], i / SIZE[0])) };
        }
        let mut s = Stream::default();
        s.upload(colours.handle, 0, 2048, 2048 * 72, dome.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1]);
        s.upload(depths.handle, 0, 512, 512 * 72, depth.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1]);
        s.barrier();
        s.ambient(1, 0, 0, dome.handle, [1, 1, 1], &bytes(&constants(&given)));
        let mut want = floor;
        for time in 0..times {
            // (What an earlier run of the suite in this process left is not known: the first frame goes the whole way.)
            s.ambient(OPEN_PASS, 0, depth.handle, 0, [1, 1, 1], &bytes(&open_constants(SIZE, NEAR, OPEN, steps, [0.0; 2])));
            measure = reference::open_measure(&depth_at, SIZE, NEAR, OPEN, steps, measure);
            if time == 0 {
                let light = reference::open_light(OPEN[0], measure, DOME);
                want = std::array::from_fn(|c| floor[c] + light[c]);
            }
        }
        s.ambient(4, light.handle, 0, 0, [16, 9, 1], &bytes(&constants(&given)));
        s.barrier();
        s.download(light.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1], out.handle, 0, 512, 512 * 72);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        // SAFETY: the GPU is done; 72 rows of 128 texels.
        let got = unsafe { std::slice::from_raw_parts(out.cpu as *const u32, (SIZE[0] * SIZE[1]) as usize) };
        assert!(got.iter().all(|t| *t == got[0]), "frame {k}: one light everywhere");
        let got = reference::unpack(got[0]);
        println!("{name}: frame {k}: measure {measure:.3}, light {got:?}, by the arithmetic {want:?}");
        let top = want.iter().fold(0.0f32, |m, &v| m.max(v));
        assert!((0..3).all(|c| (got[c] - want[c]).abs() <= top / 200.0), "frame {k}: {got:?}, not {want:?}");
    }
    assert!((measure - 0.25).abs() < 1e-6, "three steps down from 1: {measure}");
    for b in [colours, depths, out] {
        m.release(b.handle);
    }
}

/// mac (`VICTORY_AMBIENT_OPEN_CAP`): the open sky's light is at most so many
/// times the mean of the light the surfaces in view send out, followed up at
/// once and down by a share; without the bound it is all of it. Read back as
/// in the test above.
#[test]
fn the_open_skys_light_stays_within_the_scenes() {
    use crate::ambient_estimate_set::{CX, CY, MIX, OPEN_PASS, Pass, constants, open_constants, reference};
    let name = "the_open_skys_light_stays_within_the_scenes";
    let Some(m) = bridge(name) else { return };
    let _one = LIGHT_ESTIMATE.lock().unwrap_or_else(|e| e.into_inner());
    const SIZE: [u32; 2] = [128, 72];
    const DOME: [f32; 3] = [2.0, 3.0, 7.0];
    const DIM: f32 = 0.125;
    const OPEN: [f32; 5] = [3.0, 0.02, 0.08, 40.0, 150.0];
    const NEAR: f32 = 0.1;
    let texture = |format| crate::metal::texture::texture(crate::resource::test_texture_written(SIZE[0].into(), SIZE[1], format)).expect("a texture");
    let (dome, dim, depth, light) = (texture(2), texture(2), texture(41), texture(42));
    let bytes_of = (SIZE[0] * SIZE[1] * 16) as usize;
    let (colours, dark) = (m.new_buffer(bytes_of).expect("a buffer"), m.new_buffer(bytes_of).expect("a buffer"));
    let (depths, out) = (m.new_buffer(1 << 16).expect("a buffer"), m.new_buffer(1 << 16).expect("a buffer"));
    for i in 0..(SIZE[0] * SIZE[1]) as usize {
        // SAFETY: the GPU is idle; inside the buffers. Nothing is drawn anywhere: all of it is the open.
        unsafe {
            (colours.cpu as *mut [f32; 4]).add(i).write([DOME[0], DOME[1], DOME[2], 1.0]);
            (dark.cpu as *mut [f32; 4]).add(i).write([DOME[0] * DIM, DOME[1] * DIM, DOME[2] * DIM, 1.0]);
            (depths.cpu as *mut f32).add(i).write(0.0);
        }
    }
    let given = Pass {
        level: 0.0,
        shade: [0.0, 0.6, NEAR, 0.45],
        follow: 1.0,
        most: 0.0,
        size: SIZE,
        flat: true,
        air: 0.0,
        slices: 0,
        jump: 0.0,
        fresh: 0.0,
        dt: 0.0,
        held: 0.0,
        mix: MIX,
        sky: [0.36 * 0.3, 0.05, 0.4],
        floor: [0.0; 3],
        sky_size: SIZE,
        reflect_least: 0.0,
    };
    let bytes = |words: &[u32]| -> Vec<u8> { words.iter().flat_map(|w| w.to_le_bytes()).collect() };
    let floor = reference::floor_light(&given, DOME);
    // Whether the scene is the dim one, and the bound: its times and the share down.
    let frames: [(bool, [f32; 2]); 7] = [
        (false, [0.0, 0.0]), // no bound: all of it, and nothing kept of the scene
        (false, [2.0, 0.5]), // as bright as the sky: twice that is less than three times
        (false, [9.0, 0.5]), // a bound above what is asked for holds nothing
        (true, [2.0, 0.5]),  // a dim room: half of the way down
        (true, [2.0, 0.5]),  // and half of the rest
        (false, [2.0, 0.5]), // out again: at once
        (true, [2.0, 1.0]),  // no ease: the dim room's own
    ];
    let mut kept = 0.0f32;
    for (k, &(dimmed, bound)) in frames.iter().enumerate() {
        let mut s = Stream::default();
        s.upload(colours.handle, 0, 2048, 2048 * 72, dome.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1]);
        s.upload(dark.handle, 0, 2048, 2048 * 72, dim.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1]);
        s.upload(depths.handle, 0, 512, 512 * 72, depth.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1]);
        s.barrier();
        s.ambient(0, 0, if dimmed { dim.handle } else { dome.handle }, 0, [CX / 8, CY / 4, 1], &bytes(&constants(&given)));
        s.ambient(1, 0, 0, dome.handle, [1, 1, 1], &bytes(&constants(&given)));
        s.ambient(OPEN_PASS, 0, depth.handle, 0, [1, 1, 1], &bytes(&open_constants(SIZE, NEAR, OPEN, [1.0, 1.0], bound)));
        s.ambient(4, light.handle, 0, 0, [16, 9, 1], &bytes(&constants(&given)));
        s.barrier();
        s.download(light.handle, 0, 0, [0; 3], [SIZE[0], SIZE[1], 1], out.handle, 0, 512, 512 * 72);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let scene = reference::luma(DOME) * if dimmed { DIM } else { 1.0 };
        kept = reference::open_kept(scene, bound, 1.0, kept);
        let whole = reference::open_light(OPEN[0], 1.0, DOME);
        let part = if bound[0] > 0.0 { (bound[0] * kept / reference::luma(whole)).min(1.0) } else { 1.0 };
        let want: [f32; 3] = std::array::from_fn(|c| floor[c] + whole[c] * part);
        // SAFETY: the GPU is done; 72 rows of 128 texels.
        let got = unsafe { std::slice::from_raw_parts(out.cpu as *const u32, (SIZE[0] * SIZE[1]) as usize) };
        assert!(got.iter().all(|t| *t == got[0]), "frame {k}: one light everywhere");
        let got = reference::unpack(got[0]);
        println!("{name}: frame {k}: the scene {scene:.3}, kept {kept:.3}, light {got:?}, by the arithmetic {want:?}");
        let top = want.iter().fold(0.0f32, |m, &v| m.max(v));
        assert!((0..3).all(|c| (got[c] - want[c]).abs() <= top / 100.0), "frame {k}: {got:?}, not {want:?}");
    }
    for b in [colours, dark, depths, out] {
        m.release(b.handle);
    }
}

/// Title memory the write watch guards is read-only when it is wrapped;
/// Metal then maps it read-only for the GPU and drops its stores without
/// an error. The backend's wraps open such pages meanwhile
/// (`memory::wrap_writable`): the GPU's fill lands.
#[test]
fn gpu_writes_land_in_memory_read_only_when_wrapped() {
    use windows_sys::Win32::System::Memory::{PAGE_READONLY, VirtualProtect};
    let Some(m) = bridge("gpu_writes_land_in_memory_read_only_when_wrapped") else { return };
    let memory = Memory::new(1 << 16);
    let mut old = 0;
    // SAFETY: ours.
    assert_ne!(unsafe { VirtualProtect(memory.at.cast(), memory.len, PAGE_READONLY, &mut old) }, 0);
    memory::wrap(memory.at as usize, memory.len);
    let place = memory::translate(memory.at as u64, 4096).expect("wrapped");
    let mut s = Stream::default();
    s.fill(place.handle, 0, 4096, 0xab);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0);
    let b = memory.bytes();
    assert!(b[..4096].iter().all(|&x| x == 0xab), "the GPU's fill was dropped: {:x?}", &b[..8]);
    memory::unwrap(memory.at as usize, 0);
    // SAFETY: ours; writable again for its drop.
    unsafe { VirtualProtect(memory.at.cast(), memory.len, old, &mut old) };
}

#[test]
fn the_completion_word_moves_with_no_wait() {
    let Some(m) = bridge("the_completion_word_moves_with_no_wait") else { return };
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let mut s = Stream::default();
    s.fill(w.handle, 0, 4096, 1);
    let serial = m.submit(&mut s).expect("submit");
    let start = Instant::now();
    while m.completed() < serial {
        assert!(start.elapsed() < Duration::from_secs(5), "the completion word stayed at {}", m.completed());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(memory.bytes()[4095], 1);
    m.release(w.handle);
}

/// binding-test.hlsl: VIctory's host binding contract (user data at b0,
/// root views in space 1, the space-2 tables, a static sampler, both heaps
/// directly indexed), compiled by the build script's DXC.
#[cfg(victory_dxc_metal)]
const BINDING: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-binding.dxil"));

/// The converter runtime's heap entry: GPU address, texture view id, metadata.
#[cfg(victory_dxc_metal)]
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    gpu: u64,
    view: u64,
    metadata: u64,
}

#[cfg(victory_dxc_metal)]
#[test]
fn the_binding_contract_runs_on_metal_through_the_converter() {
    let name = "the_binding_contract_runs_on_metal_through_the_converter";
    let Some(m) = bridge(name) else { return };
    run_binding(m, BINDING, name);
}

/// The same shader built with no root signature, given one by
/// `victory_shader::emit::root` (the Metal backend's way): the converter
/// must read it as DXC's.
#[cfg(victory_dxc_metal)]
#[test]
fn a_root_signature_of_ours_binds_as_dxcs_does() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, RootSampler, Visibility, with_root_signature};
    let name = "a_root_signature_of_ours_binds_as_dxcs_does";
    let Some(m) = bridge(name) else { return };
    let view = |kind, register, space| Param { kind, register, space, visibility: Visibility::All };
    let linear = victory_shader::emit::StaticSampler {
        filter: 0x15,
        address: [1, 1, 1],
        mip_lod_bias: 0.0,
        max_anisotropy: 16,
        comparison: 4,
        border: 2,
        min_lod: 0.0,
        max_lod: f32::MAX,
    };
    let layout = RootLayout {
        params: vec![
            view(ParamKind::Constants { dwords: 16 }, 0, 0),
            view(ParamKind::Cbv, 3, 1),
            view(ParamKind::Srv, 5, 1),
            view(ParamKind::Uav, 2, 1),
            view(ParamKind::Srv, 0, 2),
            view(ParamKind::Uav, 0, 2),
            view(ParamKind::Srv, 1, 2),
        ],
        samplers: vec![RootSampler { sampler: linear, filter: 0x15, register: 0, space: 0, visibility: Visibility::All }],
        flags: RootLayout::flags_for(true),
    };
    let container = with_root_signature(BARE, &layout.serialize()).expect("container");
    run_binding(m, &container, name);
}

#[cfg(victory_dxc_metal)]
const BARE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-binding-bare.dxil"));

/// Converts `container` (binding-test.hlsl with a root signature), runs it
/// with every binding filled, and checks every output.
#[cfg(victory_dxc_metal)]
fn run_binding(m: &Metal, container: &[u8], name: &str) {
    let pipeline = match m.compute_pipeline(container) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    assert_eq!(pipeline.threads, [64, 1, 1]);
    // A 4x4 texture of 1.5 everywhere: any filter gives 1.5.
    const RGBA32_FLOAT: u64 = 125;
    let texture = m
        .texture(TextureArgs { kind: 2, format: RGBA32_FLOAT, width: 4, height: 4, usage: 1, storage: 0, ..Default::default() })
        .expect("texture");
    let mut texels = [1.5f32; 64];
    m.texture_region(texture.handle, true, (4, 4), texels.as_mut_ptr().cast(), 64);
    let sampler = m
        .sampler(SamplerArgs { min: 1, mag: 1, lod_max: u64::from(f32::MAX.to_bits()), normalized: 1, ..Default::default() })
        .expect("sampler");
    // Heaps and data, each its own wrap (a heap is bound from its start).
    let (heap, samplers, data) = (Memory::new(1 << 16), Memory::new(1 << 16), Memory::new(1 << 20));
    let (wh, ws, wd) = (
        m.wrap(heap.at, heap.len).unwrap(),
        m.wrap(samplers.at, samplers.len).unwrap(),
        m.wrap(data.at, data.len).unwrap(),
    );
    let at = |offset: u64| wd.gpu + offset;
    // SAFETY: both heaps hold well over 8 entries of 24 bytes.
    unsafe {
        let views = heap.at.cast::<Entry>();
        views.add(5).write(Entry { gpu: 0, view: texture.resource_id, metadata: 0 });
        views.add(7).write(Entry { gpu: at(0x2000), view: 0, metadata: 256 });
        samplers.at.cast::<Entry>().add(3).write(Entry { gpu: sampler.resource_id, view: 0, metadata: 0 });
    }
    let words = data.words();
    words[0x5000 / 4] = 10;
    words[0x6000 / 4] = 100;
    words[0x7000 / 4] = 1000;
    for i in 0..64 {
        words[0x8000 / 4 + i] = 7 * i as u32;
    }
    // The top-level argument buffer, as the converter's reflection lays it
    // out: 16 user-data dwords, then each root view's GPU address.
    let mut arguments = [0u8; 128];
    for (i, v) in [5u32, 3, 7].iter().enumerate() {
        arguments[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (i, offset) in [0x5000u64, 0x6000, 0x3000, 0x8000, 0x4000, 0x7000].iter().enumerate() {
        arguments[64 + i * 8..72 + i * 8].copy_from_slice(&at(*offset).to_le_bytes());
    }
    let mut s = Stream::default();
    s.dispatch(pipeline.handle, pipeline.threads, (wh.handle, ws.handle), &arguments, [1, 1, 1]);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0);
    let base = 3.0f32.to_bits();
    for i in 0..64u32 {
        assert_eq!(words[0x2000 / 4 + i as usize], base + 7 * i + 10 + 100 + 1000, "output {i}");
    }
    assert_eq!(words[0x4000 / 4], 1, "the written-pages bitmap");
    for h in [wh.handle, ws.handle, wd.handle, texture.handle, sampler.handle, pipeline.handle] {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
const DRAW_VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-draw-vs.dxil"));
#[cfg(victory_dxc_metal)]
const DRAW_PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-draw-ps.dxil"));
#[cfg(victory_dxc_metal)]
const DRAW_MS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-draw-ms.dxil"));

/// mac (`VICTORY_WIRE_OVERLAY`, `wire_overlay`): draw-test.hlsl's triangle, kept as a wire's draw is, is
/// drawn again for a view of 32x32 into the wires' two targets of 64x64, with the library's coverage
/// fragment program in place of a pixel program (the overlay pipeline is made, the pass and the resolve run
/// with no error), and put over a white output, which is darkened where the triangle is not behind the
/// scene depth (cleared to the far plane of a reversed depth). Then with the depth cleared to the near
/// plane: the triangle is behind the scene everywhere and the output stays white, which a depth texture
/// that read as zeros would not give (a wire seen through a wall). Then once more with no pass of wires
/// before: nothing is put over it, as the wires were taken by the output before. All over an output of
/// RGB9E5 packed in R32Uint too, as the title's output is in the game: the resolve's other kernel unpacks,
/// darkens and packs it, to the same value within the format's step, and leaves the word as it was where
/// no wire is.
#[cfg(victory_dxc_metal)]
#[test]
fn a_wire_draw_is_drawn_again_over_the_upscaled_output_and_darkens_it() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_wire_draw_is_drawn_again_over_the_upscaled_output_and_darkens_it";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let first = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let overlay = match m.wire_overlay_pipeline(&first, false, 3) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("overlay pipeline: {e}"),
    };
    let output = m
        .texture(TextureArgs { kind: 2, format: format::mtl::RGBA16_FLOAT, width: 64, height: 64, usage: 1 | 2 | 4, storage: 0, ..Default::default() })
        .expect("output");
    let depth = m
        .texture(TextureArgs { kind: 2, format: format::mtl::DEPTH32_FLOAT, width: 32, height: 32, usage: 1 | 4, storage: 2, ..Default::default() })
        .expect("depth");
    // The title's output as the upscaler's packing leaves it: RGB9E5 in R32Uint, read and written by a kernel.
    let packed_output = m
        .texture(TextureArgs { kind: 2, format: format::mtl::R32_UINT, width: 64, height: 64, usage: 1 | 2, storage: 0, ..Default::default() })
        .expect("packed output");
    // White as RGB9E5: three mantissas of 256 under the exponent 16 (256 * 2^(16 - 24) = 1).
    const WHITE_RGB9E5: u32 = 256 | 256 << 9 | 256 << 18 | 16 << 27;
    let unpacked = |v: u32| {
        let scale = 2f32.powi((v >> 27) as i32 - 24);
        [(v & 511) as f32 * scale, (v >> 9 & 511) as f32 * scale, (v >> 18 & 511) as f32 * scale]
    };
    assert_eq!(unpacked(WHITE_RGB9E5), [1.0; 3]);
    let textures = [format::mtl::R16_FLOAT, format::mtl::R32_FLOAT].map(|f| m.texture(wire_overlay::target(f, [64, 64])).expect("the wires' targets").handle);
    let mut float_middle = 0.0;
    // (Whether there is a pass of wires, the scene's depth, whether the output is darkened.)
    let cases = [(true, 0.0, true), (true, 1.0, false), (false, 0.0, false)];
    for (packed, (wires, scene_depth, darkened)) in [false, true].into_iter().flat_map(|p| cases.map(|c| (p, c))) {
        let out = if packed { packed_output.handle } else { output.handle };
        let mut s = Stream::default();
        // The output white; the depth at the far plane (reversed: 0), then at the near one.
        if packed {
            let mut white = vec![WHITE_RGB9E5; 64 * 64];
            m.texture_region(out, true, (64, 64), white.as_mut_ptr().cast(), 256);
        } else {
            s.pass(&[(stream::Attachment { texture: out, load: 1, ..Default::default() }, [1.0; 4])], None, None, (64, 64), 1, 1);
            s.end_pass();
        }
        s.pass(&[], Some((stream::Attachment { texture: depth.handle, load: 1, ..Default::default() }, scene_depth)), None, (32, 32), 1, 1);
        s.end_pass();
        s.barrier();
        let view = wire_overlay::View { input: [32, 32], output: [64, 64], reversed: true, near: 0.1 };
        if wires {
            let mut draw = Stream::default();
            draw.draw(3, 0, 3, 1, 0);
            let viewports = vec![[0.0, 0.0, 32.0, 32.0, 0.0, 1.0]];
            let kept = [wire_overlay::Capture { view, pipeline: overlay, raster: Default::default(), viewports, stream: draw }];
            wire_overlay::record(&mut s, textures, &view, [0.0; 2], &kept, wire_overlay::config());
        }
        let upscale = wire_overlay::Upscale { view, jitter: [0.0; 2], depth_resource_id: depth.resource_id };
        wire_overlay::resolve(&mut s, textures, out, &upscale, wire_overlay::config());
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let middle = if packed {
            let mut words = vec![0u32; 64 * 64];
            m.texture_region(out, false, (64, 64), words.as_mut_ptr().cast(), 256);
            let word = words[32 * 64 + 32];
            let [red, green, blue] = unpacked(word);
            if darkened {
                // The float output's value within RGB9E5's step there (2^-11), the three channels alike.
                assert!((red - float_middle).abs() < 0.002, "packed: red {red}, the float output's {float_middle}");
                assert!(green == red && blue == red, "packed: {red} {green} {blue} from a white output and a grey wire");
            } else {
                assert_eq!(word, WHITE_RGB9E5, "packed: a word no wire covers was written anew");
            }
            red
        } else {
            let mut pixels = vec![0u8; 64 * 64 * 8];
            m.texture_region(out, false, (64, 64), pixels.as_mut_ptr(), 512);
            // A half float's value (normal numbers and zero are enough here).
            let half = |b: &[u8]| {
                let h = u16::from_le_bytes([b[0], b[1]]);
                let (e, f) = (i32::from(h >> 10 & 31), f32::from(h & 1023));
                if e == 0 { f / 1024.0 * 2f32.powi(-14) } else { (1.0 + f / 1024.0) * 2f32.powi(e - 15) }
            };
            let red = half(&pixels[(32 * 64 + 32) * 8..]);
            if darkened {
                float_middle = red;
            }
            red
        };
        // (With the defaults: coverage 1 times 0.85 toward 0.05 in v / (1 + v) space gives about 0.13.)
        if darkened {
            assert!(middle > 0.0 && middle < 0.6, "the output's middle was not darkened by the wire: red {middle}");
        } else {
            assert!(middle > 0.95, "a wire behind the scene's depth, or none, darkened the output: red {middle}");
        }
        println!(
            "{name}: {} output, scene depth {scene_depth}, a pass of wires {wires}: the output's middle red {middle:.3}",
            if packed { "RGB9E5 in R32Uint" } else { "RGBA16Float" }
        );
    }
    for h in [output.handle, packed_output.handle, depth.handle, overlay, textures[0], textures[1]] {
        m.release(h);
    }
}

/// mac (`VICTORY_MODEL_FADE`): two models in one place, each a triangle over the whole target that adds 0.25 to it, under
/// each pair of masks the title sets. Every pixel has 0.25 after both: none was left out by both and none drawn by both.
/// Each alone draws the pixels its mask names. Then the program of a pipeline without one: it writes depth under the
/// mask, and a triangle at the same depth, drawn whole where the depth is equal, lands on the mask's pixels alone.
#[cfg(victory_dxc_metal)]
#[test]
fn two_models_under_a_pair_of_masks_cover_every_pixel_once() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "two_models_under_a_pair_of_masks_cover_every_pixel_once";
    let Some(m) = bridge(name) else { return };
    let options = victory_shader::emit::Options { quad_mask: true, ..Default::default() };
    let colour = victory_shader::emit::test_programs::quarter_pixel(options).expect("the masked program");
    let depth_alone = victory_shader::emit::quad_mask_program();
    let code = victory_shader::native::RootType::Other(victory_shader::emit::USER_QUAD_MASK);
    // A program's user data with `pixels` where it reads the mask, and nothing else that it reads.
    let arguments = |h: &victory_shader::emit::HostShader, pixels: u8| -> Vec<u8> {
        let mut words = vec![0u32; h.user_data_dwords() as usize];
        assert_eq!(h.user_data.len(), 1);
        for u in &h.user_data {
            assert_eq!(u.root, code);
            words[u.index as usize] = u32::from(pixels);
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    };
    let sign = |h: &victory_shader::emit::HostShader| {
        // (User data is `b0` in a space of its own, `victory_shader::emit::USER_DATA_SPACE`, 0 here.)
        let user = Param { kind: ParamKind::Constants { dwords: h.user_data_dwords() }, register: 0, space: 0, visibility: Visibility::Pixel };
        let layout = RootLayout { params: vec![user], samplers: Vec::new(), flags: RootLayout::flags_for(false) };
        (
            with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap(),
            with_root_signature(&h.dxil, &layout.for_stage(Visibility::Pixel).serialize()).unwrap(),
        )
    };
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, depth: format::mtl::DEPTH32_FLOAT, ..Default::default() };
    // (One, one, add: a pixel drawn twice would show 0.5.)
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(true, [1, 1, 0], [1, 1, 0], 15);
    let none = RenderTargets { samples: 1, topology: 3, depth: format::mtl::DEPTH32_FLOAT, ..Default::default() };
    let make = |h: &victory_shader::emit::HostShader, targets: &RenderTargets| {
        let (first, pixel) = sign(h);
        m.render_pipeline(crate::metal::Program::Vertex(&first), Some(&pixel), targets, &[])
    };
    let coloured = match make(&colour, &targets) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let depth_only = make(&depth_alone, &none).expect("the depth-only pipeline");
    let picture = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    let depth = m
        .texture(TextureArgs { kind: 2, format: format::mtl::DEPTH32_FLOAT, width: 64, height: 64, usage: 1 | 4, storage: 2, ..Default::default() })
        .expect("depth");
    // MTLCompareFunction: 7 always, 2 equal.
    let [write, equal] = [(7, 1), (2, 0)].map(|(compare, write)| m.depth_state(crate::metal::bridge::DepthArgs { compare, write, ..Default::default() }).expect("depth state"));
    // How often each pixel of 64x64 was drawn, by rows.
    let run = |s: &mut Stream| -> Vec<u8> {
        let serial = m.submit(s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let mut pixels = vec![0u8; 64 * 64 * 4];
        m.texture_region(picture.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
        pixels.chunks(4).map(|p| ((u32::from(p[0]) + 32) / 64) as u8).collect()
    };
    let ready = |s: &mut Stream| {
        s.raster(0, 0, 0, [0.0; 3], 0);
        s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
        s.scissors(&[[0, 0, 64, 64]]);
    };
    let onto = |load: u8| (stream::Attachment { texture: picture.handle, load, ..Default::default() }, [0.0; 4]);
    // (Cleared to a depth the triangle does not have.)
    let into = |load: u8| Some((stream::Attachment { texture: depth.handle, load, ..Default::default() }, 0.123));
    let named = |pixels: u8, at: usize| u8::from(pixels >> (at % 64 % 2 + at / 64 % 2 * 2) & 1 != 0);
    for pixels in 1..15u8 {
        // A model alone, then its counterpart with it.
        for pair in [&[pixels][..], &[pixels, !pixels & 0xF]] {
            let mut s = Stream::default();
            s.pass(&[onto(1)], into(1), None, (64, 64), 1, 1);
            s.render_pipeline(coloured.handle, write);
            ready(&mut s);
            for &p in pair {
                s.args(stream::RenderStage::Fragment, (0, 0), &arguments(&colour, p));
                s.draw(3, 0, 3, 1, 0);
            }
            s.end_pass();
            for (at, times) in run(&mut s).into_iter().enumerate() {
                let want = if pair.len() == 2 { 1 } else { named(pixels, at) };
                assert_eq!(times, want, "masks {pair:?}: pixel {}, {} drawn {times} times", at % 64, at / 64);
            }
        }
        let mut s = Stream::default();
        s.pass(&[], into(1), None, (64, 64), 1, 1);
        s.render_pipeline(depth_only.handle, write);
        ready(&mut s);
        s.args(stream::RenderStage::Fragment, (0, 0), &arguments(&depth_alone, pixels));
        s.draw(3, 0, 3, 1, 0);
        s.end_pass();
        s.barrier();
        s.pass(&[onto(1)], into(0), None, (64, 64), 1, 1);
        s.render_pipeline(coloured.handle, equal);
        ready(&mut s);
        s.args(stream::RenderStage::Fragment, (0, 0), &arguments(&colour, 0xF));
        s.draw(3, 0, 3, 1, 0);
        s.end_pass();
        for (at, times) in run(&mut s).into_iter().enumerate() {
            assert_eq!(times, named(pixels, at), "depth under mask {pixels:#06b}: pixel {}, {}", at % 64, at / 64);
        }
    }
    for h in [picture.handle, depth.handle, coloured.handle, depth_only.handle] {
        m.release(h);
    }
}

/// mac (`VICTORY_MODEL_FADE`): a masked program that reads an attribute, and whose own signature has no place, reads the
/// attribute as it was given: with the place added in the register the vertex program has it in (the attribute in 0), and
/// in another one (the attribute in 1, the vertex program's place in 0, the added one in 2). The pixels left out stay as
/// they were cleared.
#[test]
fn a_masked_program_reads_its_attribute_with_the_place_added_in_any_register() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_masked_program_reads_its_attribute_with_the_place_added_in_any_register";
    let Some(m) = bridge(name) else { return };
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let picture = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    for row in [0u8, 1] {
        let options = victory_shader::emit::Options { quad_mask: true, ..Default::default() };
        let pixel = victory_shader::emit::test_programs::attribute_pixel(row, options).expect("the masked program");
        let user = Param { kind: ParamKind::Constants { dwords: pixel.user_data_dwords() }, register: 0, space: 0, visibility: Visibility::Pixel };
        let layout = RootLayout { params: vec![user], samplers: Vec::new(), flags: RootLayout::flags_for(false) };
        let vertex = victory_shader::emit::test_programs::attribute_vertex(u32::from(row));
        let first = with_root_signature(&vertex, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
        let second = with_root_signature(&pixel.dxil, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
        let made = match m.render_pipeline(crate::metal::Program::Vertex(&first), Some(&second), &targets, &[]) {
            Ok(p) => p,
            Err(e) if e.contains("VICTORY_MSC_LIB") => {
                println!("SKIPPED {name}: {e}");
                return;
            }
            Err(e) => panic!("attribute in {row}: pipeline: {e}"),
        };
        for mask in [0xFu8, 0b0110, 0b1000] {
            let mut words = vec![0u32; pixel.user_data_dwords() as usize];
            pixel.user_data.iter().for_each(|u| words[u.index as usize] = u32::from(mask));
            let arguments: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let mut s = Stream::default();
            let onto = stream::Attachment { texture: picture.handle, load: 1, ..Default::default() };
            s.pass(&[(onto, [1.0; 4])], None, None, (64, 64), 1, 1);
            s.render_pipeline(made.handle, 0);
            s.raster(0, 0, 0, [0.0; 3], 0);
            s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
            s.scissors(&[[0, 0, 64, 64]]);
            s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
            s.draw(3, 0, 3, 1, 0);
            s.end_pass();
            let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
            assert_eq!(m.errors(), 0, "a command buffer ended in an error");
            let mut pixels = vec![0u8; 64 * 64 * 4];
            m.texture_region(picture.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
            for (at, p) in pixels.chunks(4).enumerate() {
                let (x, y) = (at % 64, at / 64);
                let drawn = mask >> (x % 2 + y % 2 * 2) & 1 != 0;
                let want = if drawn { (x as f32 + 0.5) / 64.0 * 255.0 } else { 255.0 };
                assert!((f32::from(p[0]) - want).abs() <= 1.0, "attribute in {row}, mask {mask:#06b}: pixel {x}, {y} is {}, not {want}", p[0]);
            }
        }
        m.release(made.handle);
    }
    m.release(picture.handle);
}

/// mac (`VICTORY_RAIN_LAYER`, `rain_layer`): draw-test.hlsl's triangle with a second colour of halves stands for raindrops
/// (it adds its colour and lets half of what is behind through). Drawn into a layer of 32x32 by two passes, the first
/// clears it and the second adds to it; put over a white output of 64x64, each drop has added its colour and halved the
/// rest. The layer is put over a picture once: the output stays white after that, and the next drops begin it anew. Near
/// the distance where splashes end nothing is left of them, and well before it they are whole. All of it over an output of
/// half floats and over one of RGB9E5 packed in R32Uint.
#[cfg(victory_dxc_metal)]
#[test]
fn raindrops_go_over_the_upscaled_output_once() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "raindrops_go_over_the_upscaled_output_once";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_DUAL, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    let mut titles = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    titles.colors[0] = format::mtl::RGBA16_FLOAT;
    titles.blend[0] = blend_word(true, [1, 15, 0], [0, 1, 0], 15);
    let into = rain_layer::targets(&titles).expect("the drops' blending");
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &into, &[]) {
        Ok(p) => p.handle,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let texture = |format, side, usage, storage| {
        m.texture(TextureArgs { kind: 2, format, width: side, height: side, usage, storage, ..Default::default() }).expect("a texture")
    };
    let layer = texture(format::mtl::RGBA16_FLOAT, 32, 1 | 4, 2);
    let depth = texture(format::mtl::DEPTH32_FLOAT, 32, 1 | 4, 2);
    let outputs = [texture(format::mtl::RGBA16_FLOAT, 64, 1 | 2 | 4, 0), texture(format::mtl::R32_UINT, 64, 1 | 2, 0)];
    const COLOUR: [f32; 4] = [0.125, 0.25, 0.375, 1.0];
    let drops = |n: usize| -> Vec<rain_layer::Drops> {
        let arguments: Vec<u8> = COLOUR.iter().flat_map(|c| c.to_le_bytes()).collect();
        let one = || {
            let mut stream = Stream::default();
            stream.args(stream::RenderStage::Fragment, (0, 0), &arguments);
            stream.draw(3, 0, 3, 1, 0);
            rain_layer::Drops { pipeline, depth: 0, raster: Default::default(), viewports: vec![[0.0, 0.0, 32.0, 32.0, 0.0, 1.0]], stencil: 0, stream }
        };
        (0..n).map(|_| one()).collect()
    };
    let shape = rain_layer::Shape { size: [32, 32], layers: 1, ..Default::default() };
    const NEAR: f32 = 0.125;
    // The output's middle after passes of so many drops each, over white; `far`: the scene's distance, with splashes that end at 20.
    let run = |out: usize, passes: &[usize], far: Option<f32>| -> [f32; 3] {
        let dst = outputs[out].handle;
        let mut s = Stream::default();
        if out == 1 {
            let mut white = vec![256u32 | 256 << 9 | 256 << 18 | 16 << 27; 64 * 64];
            m.texture_region(dst, true, (64, 64), white.as_mut_ptr().cast(), 256);
        } else {
            s.pass(&[(stream::Attachment { texture: dst, load: 1, ..Default::default() }, [1.0; 4])], None, None, (64, 64), 1, 1);
            s.end_pass();
        }
        if let Some(far) = far {
            s.pass(&[], Some((stream::Attachment { texture: depth.handle, load: 1, ..Default::default() }, NEAR / far)), None, (32, 32), 1, 1);
            s.end_pass();
        }
        for &n in passes {
            rain_layer::record(&mut s, layer.handle, &drops(n), &shape);
        }
        let upscale = rain_layer::Upscale {
            input: [32, 32],
            output: [64, 64],
            jitter: [0.25, -0.25],
            depth_resource_id: far.map_or(0, |_| depth.resource_id),
            near: NEAR,
        };
        s.barrier();
        rain_layer::resolve(&mut s, layer.handle, dst, &upscale, 20.0, [1.0; 2]);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let middle = 32 * 64 + 32;
        if out == 1 {
            let mut words = vec![0u32; 64 * 64];
            m.texture_region(dst, false, (64, 64), words.as_mut_ptr().cast(), 256);
            let v = words[middle];
            let scale = 2f32.powi((v >> 27) as i32 - 24);
            [(v & 511) as f32 * scale, (v >> 9 & 511) as f32 * scale, (v >> 18 & 511) as f32 * scale]
        } else {
            let mut pixels = vec![0u16; 64 * 64 * 4];
            m.texture_region(dst, false, (64, 64), pixels.as_mut_ptr().cast(), 512);
            std::array::from_fn(|c| {
                let h = pixels[middle * 4 + c];
                let (e, f) = (i32::from(h >> 10 & 31), f32::from(h & 1023));
                if e == 0 { f / 1024.0 * 2f32.powi(-14) } else { (1.0 + f / 1024.0) * 2f32.powi(e - 15) }
            })
        }
    };
    // White behind `n` drops.
    let behind = |n: u32| -> [f32; 3] {
        std::array::from_fn(|c| (0..n).fold(1.0, |v, _| v * 0.5 + COLOUR[c]))
    };
    for out in 0..2 {
        // (Whatever an earlier test of the process left undone.)
        run(out, &[], None);
        let steps: [(&[usize], Option<f32>, u32); 6] =
            [(&[2, 1], None, 3), (&[], None, 0), (&[1], None, 1), (&[1, 1], Some(5.0), 2), (&[2], Some(19.9), 0), (&[1], Some(40.0), 1)];
        for (passes, far, seen) in steps {
            let (is, want) = (run(out, passes, far), behind(seen));
            assert!(is.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.004), "output {out}, passes of {passes:?} drops, the scene at {far:?}: {is:?}, not {want:?}");
        }
    }
    for h in [layer.handle, depth.handle, outputs[0].handle, outputs[1].handle, pipeline] {
        m.release(h);
    }
}

/// Draws draw-test.hlsl's triangle over a 64x64 RGBA8 target, from its
/// vertex program or (with `mesh`) its mesh program, with each stage given
/// its root signature as the backend gives it, and checks every pixel took
/// the pixel program's colour from its user data.
#[cfg(victory_dxc_metal)]
fn draw_triangle(name: &str, mesh: bool) {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let Some(m) = bridge(name) else { return };
    // The pipeline's root signature: 4 dwords of user data for the pixel
    // stage; nothing for the first stage.
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let first_stage = if mesh { Visibility::Mesh } else { Visibility::Vertex };
    let first = with_root_signature(if mesh { DRAW_MS } else { DRAW_VS }, &layout.for_stage(first_stage).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let program = if mesh { crate::metal::Program::Mesh(&first) } else { crate::metal::Program::Vertex(&first) };
    let pipeline = match m.render_pipeline(program, Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    if mesh {
        assert_eq!(pipeline.threads, [1, 1, 1]);
    }
    // Shader read, render target; shared, so the CPU reads it back.
    let target = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    let colour = [0.25f32, 0.5, 0.75, 1.0];
    let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
    let mut s = Stream::default();
    let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
    s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
    s.render_pipeline(pipeline.handle, 0);
    s.raster(0, 0, 0, [0.0; 3], 0);
    s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
    s.scissors(&[[0, 0, 64, 64]]);
    s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
    const TRIANGLE: u64 = 3;
    if mesh {
        s.draw_mesh([1, 1, 1], pipeline.threads);
    } else {
        s.draw(TRIANGLE, 0, 3, 1, 0);
    }
    s.end_pass();
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let mut pixels = vec![0u8; 64 * 64 * 4];
    m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
    let want = [64u8, 128, 191, 255];
    let wrong = pixels.chunks(4).filter(|p| p.iter().zip(want).any(|(&a, b)| a.abs_diff(b) > 1)).count();
    assert_eq!(wrong, 0, "{wrong} of 4096 pixels are not {want:?}; the first is {:?}", &pixels[..4]);
    for h in [target.handle, pipeline.handle] {
        m.release(h);
    }
}

/// Two render passes on one target with the title's barrier between them:
/// the first writes a buffer from its pixels, the second reads it from its
/// own (or, with `vertices`, from its vertices). With
/// `VICTORY_METAL_MERGE_PASSES=1` the second would go on in the first's
/// encoder, where Metal orders such writes for a process under Rosetta
/// alone; `VICTORY_METAL_BARRIER_SPLIT=1` (the arm64 bridge without being
/// asked) keeps it apart. Nothing is asserted where the order is known to be
/// lost, and the share is printed: merged, with
/// `VICTORY_METAL_BARRIER_NATIVE=1` or in the arm64 bridge told
/// `VICTORY_METAL_BARRIER_SPLIT=0`; and for the vertices without merging,
/// where `VICTORY_METAL_RR_FRAG_WAIT=2` or `3` holds the pixels alone, unless
/// `VICTORY_METAL_GEOMETRY_WAIT=1` holds the pass: the barrier says that
/// vertices read, as the title's would. `between` puts a pass that reads
/// nothing behind the barrier, before the one that reads: the barrier is for
/// that one too.
#[cfg(victory_dxc_metal)]
fn passes_keep_the_order_of_the_barrier(name: &str, vertices: bool, between: bool) {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    const WRITE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-write.dxil"));
    const READ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-read.dxil"));
    const VS_READ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-vs-read.dxil"));
    const NONE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-none.dxil"));
    let Some(m) = bridge(name) else { return };
    let env = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string());
    let is = |k: &str, v: &str| env(k).as_deref() == Some(v);
    let merges = matches!(env("VICTORY_METAL_MERGE_PASSES").as_deref(), Some("1" | "2"));
    let native = crate::watch::crossarch();
    let split = if native { !is("VICTORY_METAL_BARRIER_SPLIT", "0") } else { is("VICTORY_METAL_BARRIER_SPLIT", "1") };
    println!("{name}: ARM64 bridge {native}, passes merged {merges}, kept apart at a barrier {split}");
    let lost = if merges {
        !split && (native || is("VICTORY_METAL_BARRIER_NATIVE", "1"))
    } else {
        // (Held at level 2, a pass has no fence to pass the order on by.)
        let held = matches!(env("VICTORY_METAL_GEOMETRY_WAIT").as_deref(), Some("1" | "all")) && (!between || is("VICTORY_METAL_RR_FRAG_WAIT", "3"));
        vertices && !held && matches!(env("VICTORY_METAL_RR_FRAG_WAIT").as_deref(), Some("2" | "3"))
    };
    let layout = RootLayout {
        params: vec![
            Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All },
            Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::All },
        ],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let mut pipelines = Vec::new();
    let mut programs = vec![(DRAW_VS, WRITE), if vertices { (VS_READ, NONE) } else { (DRAW_VS, READ) }];
    if between {
        programs.insert(1, (DRAW_VS, NONE));
    }
    let reader = programs.len() - 1;
    for (first, code) in programs {
        let vertex = with_root_signature(first, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
        let pixel = with_root_signature(code, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
        match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
            Ok(p) => pipelines.push(p.handle),
            Err(e) if e.contains("VICTORY_MSC_LIB") => {
                println!("SKIPPED {name}: {e}");
                return;
            }
            Err(e) => panic!("pipeline: {e}"),
        }
    }
    const SIDE: usize = 1024;
    const ALL: usize = SIDE * SIDE;
    let memory = Memory::new(ALL * 8);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let (side, usage) = (SIDE as u64, 1 | 4);
    let target = m.texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: side, height: side, usage, storage: 0, ..Default::default() }).expect("target");
    // (A word a vertex, whole triangles; or one a pixel.)
    let read = if vertices { ALL / 3 * 3 } else { ALL };
    let mut wrong = 0;
    const ROUNDS: u32 = 10;
    for round in 1..=ROUNDS {
        memory.words()[ALL..].fill(0);
        let mut arguments = w.gpu.to_le_bytes().to_vec();
        for k in [SIDE as u32, round * 1000, 400, 0] {
            arguments.extend(k.to_le_bytes());
        }
        let mut s = Stream::default();
        for (i, &pipeline) in pipelines.iter().enumerate() {
            if i == 1 {
                if vertices {
                    s.barrier_geometry(crate::metal::geometry_wait::Says::Named);
                }
                s.barrier();
            }
            let attachment = stream::Attachment { texture: target.handle, load: u8::from(i == 0), ..Default::default() };
            s.pass(&[(attachment, [0.0; 4])], None, None, (SIDE as u32, SIDE as u32), 1, 1);
            s.render_pipeline(pipeline, 0);
            s.raster(0, 0, 0, [0.0; 3], 0);
            s.viewports(&[[0.0, 0.0, SIDE as f32, SIDE as f32, 0.0, 1.0]]);
            s.scissors(&[[0, 0, SIDE as u32, SIDE as u32]]);
            s.args(stream::RenderStage::Vertex, (0, 0), &arguments);
            s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
            s.draw(3, 0, if vertices && i == reader { read as u32 } else { 3 }, 1, 0);
            s.end_pass();
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        wrong += memory.words()[ALL..][..read].iter().filter(|&&v| v != round * 1000).count();
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    println!("{name}: {:.3} % read before they were written (the order known to be lost: {lost})", 100.0 * wrong as f64 / (read * ROUNDS as usize) as f64);
    assert!(lost || wrong == 0, "{wrong} words read before they were written");
    for h in pipelines.into_iter().chain([target.handle, w.handle]) {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
#[test]
fn what_a_pass_wrote_from_its_pixels_the_next_ones_pixels_read_after_the_barrier() {
    passes_keep_the_order_of_the_barrier("what_a_pass_wrote_from_its_pixels_the_next_ones_pixels_read_after_the_barrier", false, false);
}

#[cfg(victory_dxc_metal)]
#[test]
fn what_a_pass_wrote_from_its_pixels_the_vertices_of_the_pass_after_the_next_read() {
    passes_keep_the_order_of_the_barrier("what_a_pass_wrote_from_its_pixels_the_vertices_of_the_pass_after_the_next_read", true, true);
}

#[cfg(victory_dxc_metal)]
#[test]
fn what_a_pass_wrote_from_its_pixels_the_next_ones_vertices_read_after_the_barrier() {
    passes_keep_the_order_of_the_barrier("what_a_pass_wrote_from_its_pixels_the_next_ones_vertices_read_after_the_barrier", true, false);
}

/// mac (`VICTORY_METAL_VERTEX_EARLY=1`): a pass of clears alone behind compute
/// work waits for it with its pixels alone. The clear comes after what the
/// kernels before it wrote to the same texture, and before the kernels behind
/// it. Holds with the switch and without it.
#[test]
fn a_pass_of_clears_alone_keeps_its_place_between_kernels() {
    let name = "a_pass_of_clears_alone_keeps_its_place_between_kernels";
    let Some(m) = bridge(name) else { return };
    println!("{name}: VICTORY_METAL_VERTEX_EARLY {:?}", std::env::var("VICTORY_METAL_VERTEX_EARLY").ok());
    const RGBA8_UNORM: u64 = 70;
    const SIDE: u32 = 2048;
    let side = u64::from(SIDE);
    let bytes = side * side * 4;
    let textures = [(); 2].map(|_| {
        m.texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: side, height: side, usage: 1 | 2 | 4, storage: 2, ..Default::default() })
            .expect("target")
    });
    let out = m.new_buffer(2 * bytes as usize).expect("readback");
    let one = 1.0f32.to_bits();
    let whole = side | side << 32;
    for round in 0..8 {
        let mut s = Stream::default();
        for t in &textures {
            for _ in 0..8 {
                s.clear_uav(1, t.handle, 0, whole, 1, [one, 0, 0, one]);
            }
        }
        s.barrier();
        for t in &textures {
            let attachment = stream::Attachment { texture: t.handle, load: 1, ..Default::default() };
            s.pass(&[(attachment, [0.0, 1.0, 0.0, 1.0])], None, None, (SIDE, SIDE), 1, 1);
            s.end_pass();
        }
        s.barrier();
        s.clear_uav(1, textures[1].handle, 0, whole, 1, [0, 0, one, one]);
        s.barrier();
        for (k, t) in textures.iter().enumerate() {
            s.download(t.handle, 0, 0, [0; 3], [SIDE, SIDE, 1], out.handle, k as u64 * bytes, side * 4, bytes);
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(10)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        // SAFETY: the GPU is done; two pictures.
        let words = unsafe { std::slice::from_raw_parts(out.cpu as *const u32, 2 * (side * side) as usize) };
        let (cleared, written) = words.split_at((side * side) as usize);
        let wrong = |of: &[u32], is: u32| of.iter().filter(|&&w| w != is).count();
        assert_eq!((wrong(cleared, 0xff00_ff00), wrong(written, 0xffff_0000)), (0, 0), "round {round}: texels of another colour");
    }
    for h in [textures[0].handle, textures[1].handle, out.handle] {
        m.release(h);
    }
}

/// mac (`VICTORY_METAL_WAKE=1`, with `VICTORY_METAL4_CMD=1`): submissions begun after pauses of 10 ms send the small
/// kernel before their own work, which draws as it should, with no error; without the two switches none is sent or counted. (Other
/// tests of the process may keep the GPU at work in a pause, so some of the calls may find it so.)
#[test]
fn a_call_after_a_pause_sends_a_small_kernel_before_its_own_work() {
    let Some(m) = bridge("a_call_after_a_pause_sends_a_small_kernel_before_its_own_work") else { return };
    let on = |name: &str| std::env::var(name).is_ok_and(|v| !v.is_empty() && v != "0");
    // Of `VICTORY_METAL_AB=wake` half A, which a run begins with, sends none.
    let asked = on("VICTORY_METAL_WAKE") && on("VICTORY_METAL4_CMD") && std::env::var("VICTORY_METAL_AB").as_deref() != Ok("wake");
    let counts = || {
        let mut a = bridge::OrderTestArgs { op: 10, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::OrderTest, &mut a) };
        a.e
    };
    const SIDE: u32 = 64;
    const ROUNDS: u64 = 40;
    let side = u64::from(SIDE);
    let bytes = side * side * 4;
    let target = m.texture(TextureArgs { kind: 2, format: 70, width: side, height: side, usage: 1 | 4, storage: 2, ..Default::default() }).expect("target");
    let out = m.new_buffer(bytes as usize).expect("readback");
    let before = counts();
    for round in 0..ROUNDS {
        std::thread::sleep(Duration::from_millis(10));
        m.wake_soon();
        let red = round % 2 == 0;
        let mut s = Stream::default();
        let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
        s.pass(&[(attachment, if red { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0, 1.0] })], None, None, (SIDE, SIDE), 1, 1);
        s.end_pass();
        s.barrier();
        s.download(target.handle, 0, 0, [0; 3], [SIDE, SIDE, 1], out.handle, 0, side * 4, bytes);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(10)) >= serial, "serial {serial} did not come");
        // SAFETY: the GPU is done with it.
        let texels = unsafe { std::slice::from_raw_parts(out.cpu as *const u32, (side * side) as usize) };
        assert!(texels.iter().all(|&w| w == if red { 0xff00_00ff } else { 0xff00_ff00 }), "round {round}: the picture");
    }
    std::thread::sleep(Duration::from_millis(10));
    let now = counts();
    let [sent, paused, begun, calls] = std::array::from_fn(|i| now[i] - before[i]);
    if asked {
        assert_eq!(now[4], 1, "it is on, and none of the small ones failed");
        assert!(sent > 0 && sent <= paused, "{sent} sent, {paused} submissions begun after a pause");
        assert!(begun > 0, "the GPU's beginning is told");
        assert!(calls >= ROUNDS, "{calls} calls");
    } else if !on("VICTORY_METAL_WAKE") || !on("VICTORY_METAL4_CMD") {
        assert_eq!(now, [0; 5], "off: nothing is sent or counted");
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    for h in [target.handle, out.handle] {
        m.release(h);
    }
}

/// mac (`VICTORY_METAL4_EARLY=1`): a command buffer whose first part was sent and whose rest cannot be: what was sent has
/// run, its serial comes all the same, and the next one, on Metal 3 by then, draws as it should. Alone, for Metal 4 is left
/// by it, with `VICTORY_METAL4_CMD=1 VICTORY_METAL4_EARLY=1 VICTORY_METAL4_EARLY_US=0`. (That the cuts change nothing else:
/// the whole suite with those three.)
#[test]
#[ignore = "leaves Metal 4 for the rest of the process; alone, with VICTORY_METAL4_CMD=1 VICTORY_METAL4_EARLY=1 VICTORY_METAL4_EARLY_US=0"]
fn the_serial_of_a_command_buffer_sent_in_part_comes_without_its_rest() {
    let name = "the_serial_of_a_command_buffer_sent_in_part_comes_without_its_rest";
    let Some(m) = bridge(name) else { return };
    for (key, value) in [("VICTORY_METAL4_CMD", "1"), ("VICTORY_METAL4_EARLY", "1"), ("VICTORY_METAL4_EARLY_US", "0")] {
        assert_eq!(std::env::var(key).as_deref(), Ok(value), "{key}");
    }
    const RGBA8_UNORM: u64 = 70;
    const SIDE: u32 = 256;
    let side = u64::from(SIDE);
    let bytes = side * side * 4;
    let textures = [(); 2].map(|_| {
        m.texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: side, height: side, usage: 1 | 4, storage: 2, ..Default::default() })
            .expect("target")
    });
    let out = m.new_buffer(2 * bytes as usize).expect("readback");
    let counts = || {
        let mut a = bridge::OrderTestArgs { op: 3, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::OrderTest, &mut a) };
        (a.e[0], a.e[1])
    };
    let clears = |s: &mut Stream, colour: [f32; 4]| {
        for t in &textures {
            let attachment = stream::Attachment { texture: t.handle, load: 1, ..Default::default() };
            s.pass(&[(attachment, colour)], None, None, (SIDE, SIDE), 1, 1);
            s.end_pass();
        }
    };
    let read = |s: &mut Stream| {
        s.barrier();
        for (k, t) in textures.iter().enumerate() {
            s.download(t.handle, 0, 0, [0; 3], [SIDE, SIDE, 1], out.handle, k as u64 * bytes, side * 4, bytes);
        }
    };
    let over = |serial: u64| assert!(m.wait(serial, Duration::from_secs(10)) >= serial, "serial {serial} did not come");
    // SAFETY: the GPU is done when this is called; two pictures.
    let texels = || unsafe { std::slice::from_raw_parts(out.cpu as *const u32, 2 * (side * side) as usize) };
    let all = |of: &[u32], is: u32| of.iter().all(|&w| w == is);

    // Whole: cut before its second pass, and nothing is lost.
    let mut s = Stream::default();
    clears(&mut s, [1.0, 0.0, 0.0, 1.0]);
    read(&mut s);
    over(m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}")));
    assert!(all(texels(), 0xff00_00ff), "red in both");
    assert_eq!(counts(), (1, 0), "one cut, no tail left out");

    // A pipeline set outside of a pass is what `submit` stops at: here behind the second pass, so behind a cut.
    let mut s = Stream::default();
    clears(&mut s, [0.0, 1.0, 0.0, 1.0]);
    s.render_pipeline(1, 0);
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("a part of it was sent, so it has a serial: stopped at word {bad}"));
    over(serial);
    assert_eq!(counts(), (2, 1), "cut once more, and its tail left out");

    // On Metal 3 now. The first part's green is there, the tail's is not: the red from before.
    let mut s = Stream::default();
    read(&mut s);
    over(m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}")));
    let (first, second) = texels().split_at((side * side) as usize);
    assert!(all(first, 0xff00_ff00), "what was sent has run");
    assert!(all(second, 0xff00_00ff), "what was not has not");
    let mut s = Stream::default();
    clears(&mut s, [0.0, 0.0, 1.0, 1.0]);
    read(&mut s);
    over(m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}")));
    assert!(all(texels(), 0xffff_0000), "blue in both");
    assert_eq!(counts(), (2, 1), "no cuts on Metal 3");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    for h in [textures[0].handle, textures[1].handle, out.handle] {
        m.release(h);
    }
}

/// mac (`VICTORY_METAL_VERTEX_EARLY=1`): a pass of clears alone is not let go
/// where the pass after it goes on in its encoder
/// (`VICTORY_METAL_MERGE_PASSES=1`): that one's vertices read what the kernels
/// before both wrote. Without merging they wait for the kernels by
/// themselves, but for `VICTORY_METAL_RR_FRAG_WAIT=1` and `2`, which never
/// kept that order. (The bridge holds such a pass whether it merges or not.)
#[cfg(victory_dxc_metal)]
#[test]
fn vertices_behind_a_pass_of_clears_alone_read_what_the_kernels_before_it_wrote() {
    vertices_behind_clears_read_the_kernels("vertices_behind_a_pass_of_clears_alone_read_what_the_kernels_before_it_wrote", true);
}

/// mac (`VICTORY_METAL_VERTEX_EARLY=1`): the same with a target of its own for
/// the pass that reads. The pass of clears is let go, and at
/// `VICTORY_METAL_RR_FRAG_WAIT=3` nothing but the geometry's own fence holds
/// the vertices behind it. (`1` and `2` never kept that order.) The bridge
/// says "the first pass is let go" once a process: run by itself without that
/// line, this tried nothing new.
#[cfg(victory_dxc_metal)]
#[test]
fn vertices_behind_clears_of_another_target_read_what_the_kernels_before_them_wrote() {
    vertices_behind_clears_read_the_kernels("vertices_behind_clears_of_another_target_read_what_the_kernels_before_them_wrote", false);
}

/// Kernels that write a buffer, a pass of clears alone, and a pass whose
/// vertices read the buffer: on the `same` target or on one of its own.
#[cfg(victory_dxc_metal)]
fn vertices_behind_clears_read_the_kernels(name: &str, same: bool) {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    const VS_READ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-vs-read.dxil"));
    const NONE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-none.dxil"));
    let Some(m) = bridge(name) else { return };
    let env = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string());
    let merges = matches!(env("VICTORY_METAL_MERGE_PASSES").as_deref(), Some("1" | "2"));
    let lost = !(same && merges) && matches!(env("VICTORY_METAL_RR_FRAG_WAIT").as_deref(), Some("1" | "2"));
    println!(
        "{name}: VICTORY_METAL_VERTEX_EARLY {:?}, VICTORY_METAL_RR_FRAG_WAIT {:?}, passes merged {merges}",
        env("VICTORY_METAL_VERTEX_EARLY"),
        env("VICTORY_METAL_RR_FRAG_WAIT")
    );
    let layout = RootLayout {
        params: vec![
            Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All },
            Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::All },
        ],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let vertex = with_root_signature(VS_READ, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(NONE, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    const SIDE: usize = 1024;
    const ALL: usize = SIDE * SIDE;
    let memory = Memory::new(ALL * 8);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let side = SIDE as u64;
    let targets = [(); 2].map(|_| {
        m.texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: side, height: side, usage: 1 | 4, storage: 0, ..Default::default() })
            .expect("target")
    });
    let read = ALL / 3 * 3; // (A word a vertex, whole triangles.)
    let mut wrong = 0;
    const ROUNDS: u32 = 10;
    for round in 1..=ROUNDS {
        memory.words()[ALL..].fill(0);
        let mut arguments = w.gpu.to_le_bytes().to_vec();
        for k in [SIDE as u32, round * 1000, 400, 0] {
            arguments.extend(k.to_le_bytes());
        }
        let mut s = Stream::default();
        for before in (0..16).rev() {
            s.clear_uav(0, w.handle, 0, ALL as u64, 1, [round * 1000 + before; 4]);
        }
        s.barrier();
        for (target, load, draws) in [(&targets[0], 1, false), (&targets[usize::from(!same)], u8::from(!same), true)] {
            let attachment = stream::Attachment { texture: target.handle, load, ..Default::default() };
            s.pass(&[(attachment, [0.0; 4])], None, None, (SIDE as u32, SIDE as u32), 1, 1);
            if draws {
                s.render_pipeline(pipeline.handle, 0);
                s.raster(0, 0, 0, [0.0; 3], 0);
                s.viewports(&[[0.0, 0.0, SIDE as f32, SIDE as f32, 0.0, 1.0]]);
                s.scissors(&[[0, 0, SIDE as u32, SIDE as u32]]);
                s.args(stream::RenderStage::Vertex, (0, 0), &arguments);
                s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
                s.draw(3, 0, read as u32, 1, 0);
            }
            s.end_pass();
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        wrong += memory.words()[ALL..][..read].iter().filter(|&&v| v != round * 1000).count();
    }
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    println!("{name}: {:.3} % read before they were written (the order known to be lost: {lost})", 100.0 * wrong as f64 / (read * ROUNDS as usize) as f64);
    assert!(lost || wrong == 0, "{wrong} words read before they were written");
    for h in [pipeline.handle, targets[0].handle, targets[1].handle, w.handle] {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
#[test]
fn a_vertex_and_pixel_pipeline_draws_with_its_own_root_signatures() {
    draw_triangle("a_vertex_and_pixel_pipeline_draws_with_its_own_root_signatures", false);
}

#[cfg(victory_dxc_metal)]
#[test]
fn a_mesh_and_pixel_pipeline_draws_with_its_own_root_signatures() {
    draw_triangle("a_mesh_and_pixel_pipeline_draws_with_its_own_root_signatures", true);
}

/// mac (`VICTORY_METAL_OCCLUSION_QUERIES`): what the GPU counts of draws in the stretches of a pass, exactly and as
/// "any", and in a second pass on the same target, which has a buffer of its own; and a pass that counts nothing after
/// it. A place no stretch has is said, not asserted: nothing here reads one.
#[cfg(victory_dxc_metal)]
#[test]
fn the_samples_of_a_passs_stretches_are_counted() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "the_samples_of_a_passs_stretches_are_counted";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let target = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    const PLACES: usize = 8;
    let unwritten = crate::occlusion::UNWRITTEN;
    // Behind the places the word that says a draw was left out.
    const PART: u64 = PLACES as u64 * 8;
    let counts = [(); 2].map(|_| m.new_buffer(PLACES * 8 + 8).expect("a buffer"));
    // SAFETY: the buffers' bytes; read once the GPU is done.
    let place = |buffer: usize, i: usize| unsafe { (counts[buffer].cpu as *mut u64).add(i) };
    for i in 0..2 * PLACES {
        // SAFETY: as above, before the GPU has them.
        unsafe { place(i / PLACES, i % PLACES).write_volatile(unwritten) };
    }
    for buffer in 0..2 {
        // SAFETY: as above.
        unsafe { place(buffer, PLACES).write_volatile(0) };
    }
    let arguments: Vec<u8> = [0.25f32, 0.5, 0.75, 1.0].iter().flat_map(|c| c.to_le_bytes()).collect();
    let attachment = |load| stream::Attachment { texture: target.handle, load, ..Default::default() };
    let mut s = Stream::default();
    let begin = |s: &mut Stream, load: u8| {
        s.pass(&[(attachment(load), [0.0; 4])], None, None, (64, 64), 1, 1);
        s.render_pipeline(pipeline.handle, 0);
        s.raster(0, 0, 0, [0.0; 3], 0);
        s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
        s.scissors(&[[0, 0, 64, 64]]);
        s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
    };
    const TRIANGLE: u64 = 3;
    begin(&mut s, 1);
    s.draw(TRIANGLE, 0, 3, 1, 0); // before any stretch
    // A mesh draw said to be pulled whose kernel has no arguments: the bridge leaves it out.
    let left_out = |s: &mut Stream| {
        s.pull_args((0, 0), &[], 0, 0, 0, 0, [1, 1, 1], 0, (0, 0), (0, 0));
        s.draw_mesh([1, 1, 1], [1, 1, 1]);
    };
    s.visibility(2, counts[0].handle, 0, PART);
    s.draw(TRIANGLE, 0, 3, 1, 0);
    s.visibility(2, counts[0].handle, 8, PART);
    s.scissors(&[[0, 0, 16, 8]]);
    s.draw(TRIANGLE, 0, 3, 1, 0);
    s.draw(TRIANGLE, 0, 3, 1, 0);
    s.visibility(0, 0, 0, 0);
    s.draw(TRIANGLE, 0, 3, 1, 0); // between stretches
    left_out(&mut s); // there too: not the counts' matter
    s.visibility(2, counts[0].handle, 16, PART); // nothing drawn
    s.visibility(1, counts[0].handle, 24, PART);
    s.draw(TRIANGLE, 0, 3, 1, 0);
    s.visibility(0, 0, 0, 0);
    s.end_pass();
    begin(&mut s, 0);
    s.visibility(2, counts[1].handle, 0, PART);
    s.draw(TRIANGLE, 0, 3, 1, 0);
    left_out(&mut s);
    s.visibility(0, 0, 0, 0);
    s.end_pass();
    begin(&mut s, 0);
    s.draw(TRIANGLE, 0, 3, 1, 0);
    s.end_pass();
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    // SAFETY: as above; the GPU is done.
    let read = |buffer: usize| -> Vec<u64> { (0..PLACES).map(|i| unsafe { place(buffer, i).read_volatile() }).collect() };
    let (first, second) = (read(0), read(1));
    println!("{name}: the first pass's places {first:x?}, the second's {second:x?}");
    assert_eq!(first[..3], [64 * 64, 2 * 16 * 8, 0], "{name}: exact counts");
    assert!(first[3] != 0 && first[3] != unwritten, "{name}: any at all: {:#x}", first[3]);
    assert_eq!(second[0], 64 * 64, "{name}: the second pass's");
    // SAFETY: as above.
    let part = [0, 1].map(|buffer| unsafe { place(buffer, PLACES).read_volatile() });
    assert_eq!(part, [0, 1], "{name}: whether a draw was left out of the counts");
    for h in [target.handle, pipeline.handle, counts[0].handle, counts[1].handle] {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
const BIAS_PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-bias-ps.dxil"));

/// An instrument, for the eyes (series 5; the question of 18 December
/// about `VICTORY_SAMPLER_SECOND_BIAS`): what the converter's compatibility
/// flags do to a sample through a heap sampler. A sampler's LOD bias is not
/// in its Metal object: it is the metadata of its heap entry
/// (`descriptor::metal::sampler_entry`), which a converted program reads
/// only if it was converted with the LOD bias flag (8). The runs' base
/// (`VICTORY_METAL_MSC_FLAGS=0x487`) is without it.
///
/// bias-test.hlsl samples a texture whose level k holds k in red, at four
/// texels a pixel (level 2 by its derivatives), the four ways a pixel
/// program can, through one sampler entered in the heap with a bias of 0,
/// of -1.585 (three times finer, the console's second bias) and of +1; the
/// red that comes back is the level sampled. And a texture of NaN in red,
/// for the sample-NaN-to-zero flag (32).
///
/// Run by hand under each mask, one process each (the mask is read once):
/// 0x487 (the base), 0x48f (with 8), 0x4a7 (with 32), 0x587 (with 0x100),
/// 0x5af (all three, the default below Apple 10). It prints what it reads
/// and checks only that the plain sample of the plain entry is level 2.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "an instrument: run by hand under each VICTORY_METAL_MSC_FLAGS"]
fn a_heap_samplers_lod_bias_by_the_converters_flags() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_heap_samplers_lod_bias_by_the_converters_flags";
    let Some(m) = bridge(name) else { return };
    // Eight dwords of user data for the pixel stage; the heaps directly indexed.
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 8 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(BIAS_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA16_FLOAT: u64 = 115;
    const RGBA32_FLOAT: u64 = 125;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA32_FLOAT;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    // 64x64 with seven levels, level k holding k in red (half floats: 0 to 6), 1 in alpha.
    const HALF: [u16; 7] = [0, 0x3c00, 0x4000, 0x4200, 0x4400, 0x4500, 0x4600];
    let chain = m
        .texture(TextureArgs { kind: 2, format: RGBA16_FLOAT, width: 64, height: 64, levels: 7, usage: 1, storage: 0, ..Default::default() })
        .expect("texture");
    for (level, &red) in HALF.iter().enumerate() {
        let side = 64usize >> level;
        let mut texels: Vec<u16> = (0..side * side).flat_map(|_| [red, 0, 0, 0x3c00]).collect();
        m.texture_level(chain.handle, level as u32, (side as u32, side as u32), texels.as_mut_ptr().cast(), side * 8);
    }
    // 4x4 of NaN in red, 1 in green and alpha.
    let nan = m
        .texture(TextureArgs { kind: 2, format: RGBA16_FLOAT, width: 4, height: 4, usage: 1, storage: 0, ..Default::default() })
        .expect("texture");
    let mut texels: Vec<u16> = (0..16).flat_map(|_| [0x7e00u16, 0x3c00, 0, 0x3c00]).collect();
    m.texture_region(nan.handle, true, (4, 4), texels.as_mut_ptr().cast(), 32);
    // Linear in every way, repeating; every level allowed.
    let sampler = m
        .sampler(SamplerArgs { min: 1, mag: 1, mip: 2, u: 2, v: 2, w: 2, lod_max: u64::from(f32::MAX.to_bits()), normalized: 1, ..Default::default() })
        .expect("sampler");
    let target = m
        .texture(TextureArgs { kind: 2, format: RGBA32_FLOAT, width: 16, height: 16, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    // The heaps: the two textures at 5 and 6; the sampler at 3, 4 and 5 with each bias as its metadata.
    const BIASES: [f32; 3] = [0.0, -1.585, 1.0];
    let (heap, samplers) = (Memory::new(1 << 16), Memory::new(1 << 16));
    let (wh, ws) = (m.wrap(heap.at, heap.len).unwrap(), m.wrap(samplers.at, samplers.len).unwrap());
    // SAFETY: both heaps hold well over 8 entries of 24 bytes.
    unsafe {
        let views = heap.at.cast::<Entry>();
        views.add(5).write(Entry { gpu: 0, view: chain.resource_id, metadata: 0 });
        views.add(6).write(Entry { gpu: 0, view: nan.resource_id, metadata: 0 });
        for (i, bias) in BIASES.iter().enumerate() {
            samplers.at.cast::<Entry>().add(3 + i).write(Entry { gpu: sampler.resource_id, view: 0, metadata: u64::from(bias.to_bits()) });
        }
    }
    // The target's middle pixel after one draw: texture and sampler by heap index, the way, and the program's floats.
    let shot = |texture: u32, sampler: u32, way: u32, floats: [f32; 3]| -> [f32; 4] {
        let mut arguments = Vec::with_capacity(32);
        for word in [texture, sampler, way, 0] {
            arguments.extend_from_slice(&word.to_le_bytes());
        }
        for float in [floats[0], floats[1], floats[2], 0.0] {
            arguments.extend_from_slice(&float.to_le_bytes());
        }
        let mut s = Stream::default();
        let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
        s.pass(&[(attachment, [0.0; 4])], None, None, (16, 16), 1, 1);
        s.render_pipeline(pipeline.handle, 0);
        s.raster(0, 0, 0, [0.0; 3], 0);
        s.viewports(&[[0.0, 0.0, 16.0, 16.0, 0.0, 1.0]]);
        s.scissors(&[[0, 0, 16, 16]]);
        s.args(stream::RenderStage::Fragment, (wh.handle, ws.handle), &arguments);
        const TRIANGLE: u64 = 3;
        s.draw(TRIANGLE, 0, 3, 1, 0);
        s.end_pass();
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let mut pixels = vec![0f32; 16 * 16 * 4];
        m.texture_region(target.handle, false, (16, 16), pixels.as_mut_ptr().cast(), 16 * 16);
        let at = (8 * 16 + 8) * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
    };
    // Four texels a pixel: level 2 by the derivatives. SampleLevel asks for level 2, SampleBias for a bias of 0.
    const SCALE: f32 = 4.0 / 64.0;
    println!("{name}: VICTORY_METAL_MSC_FLAGS={:?}, VICTORY_METAL_MSC_APPLE10_FLAGS={:?}", std::env::var("VICTORY_METAL_MSC_FLAGS").ok(), std::env::var("VICTORY_METAL_MSC_APPLE10_FLAGS").ok());
    let mut plain = [0f32; 3];
    for (way, what) in ["Sample", "SampleLevel(2)", "SampleBias(0)", "SampleGrad"].iter().enumerate() {
        let levels: Vec<f32> = (0..BIASES.len()).map(|i| shot(5, 3 + i as u32, way as u32, [SCALE, 2.0, 0.0])[0]).collect();
        println!("  {what:<15} the level sampled with the entry's bias 0: {:.3}; -1.585: {:.3}; +1: {:.3}", levels[0], levels[1], levels[2]);
        if way == 0 {
            plain.copy_from_slice(&levels);
        }
    }
    // A bias of the program's own (`crate::road_normals`) reaches the sample whatever the flags are.
    for bias in [1.0f32, 1.585, 2.0] {
        let level = shot(5, 3, 2, [SCALE, 2.0, bias])[0];
        println!("  SampleBias({bias}) the level sampled with the entry's bias 0: {level:.3}");
        // (With 0x100 every sample is of level 0.)
        if plain[0] > 1.0 {
            assert!((level - 2.0 - bias).abs() < 0.05, "SampleBias({bias}) is level {level}");
        }
    }
    let reaches = (plain[1] - plain[0]).abs() > 0.5 && (plain[2] - plain[0]).abs() > 0.5;
    println!("  the heap entry's LOD bias {} a plain Sample", if reaches { "REACHES" } else { "does NOT reach" });
    // The whole texel of a plain sample: red the level, alpha 1 where a texel was read.
    println!("  a plain Sample with the entry's bias 0, the whole texel: {:?}", shot(5, 3, 0, [SCALE, 2.0, 0.0]));
    let of_nan = shot(6, 3, 1, [SCALE, 0.0, 0.0]);
    println!("  a texel of NaN in red, 1 in green, sampled: {of_nan:?}");
    assert!((plain[0] - 2.0).abs() < 0.05, "the plain sample of the plain entry is level {}, not 2", plain[0]);
    for h in [wh.handle, ws.handle, chain.handle, nan.handle, target.handle, sampler.handle, pipeline.handle] {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
const SMALL_VS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-small-vs.dxil"));
#[cfg(victory_dxc_metal)]
const SMALL_PS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-small-ps.dxil"));

/// `VICTORY_METAL_SMALL_PASSES`: the kernel gives the picture of the pass it
/// stands for (small-pass-test.hlsl, written as the title's two programs work),
/// into the formats such targets have, along x and along y.
///
/// Through a nearest sampler, bit for bit: what is stored is rounded as a
/// pass's colour is. Through a linear one a texel may be one step of the format
/// off: the pass's coordinate is interpolated, the kernel's worked out; at the
/// edges of lights far over 1, fewer than one texel of 1000 more. And the
/// static sampler's bias is added to the level, no pair gives black with alpha
/// 1, and a kernel or a pass behind the kernel in the same stream sees its texels.
#[cfg(victory_dxc_metal)]
#[test]
fn a_small_pass_as_a_kernel_gives_the_passs_picture() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_small_pass_as_a_kernel_gives_the_passs_picture";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(SMALL_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(SMALL_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const R16_FLOAT: u64 = 25;
    const RGBA8_UNORM: u64 = 70;
    const RG11B10_FLOAT: u64 = 92;
    const RGBA16_FLOAT: u64 = 115;
    const RGBA32_FLOAT: u64 = 125;
    // (An odd side: no texel's middle falls on the border of two texels of either level, where the nearest sampler
    // takes the one or the other by the last bit of the coordinate.)
    const FROM: usize = 127;
    const SIZE: (u32, u32) = (240, 135);
    const TEXELS: usize = (SIZE.0 * SIZE.1) as usize;
    let arrays = std::env::var("VICTORY_METAL_MSC_FLAGS").ok().and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok()).is_none_or(|f| f & 0x200 != 0);
    if arrays {
        println!("SKIPPED {name}: the converter reads 2D textures as arrays (VICTORY_METAL_MSC_FLAGS=0x487 does not)");
        return;
    }
    // Two levels of noise from a half to one, the second level another noise.
    let mut seed = 0x2545_f491u32;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        0.5 + (seed >> 9) as f32 / (1u32 << 24) as f32
    };
    // And as light that glows is: nearly black, one texel of 32 at 16 to 512, with nothing between the two.
    let [source, bright] = [false, true].map(|bright| {
        let source = m
            .texture(TextureArgs { kind: 2, format: RGBA32_FLOAT, width: FROM as u64, height: FROM as u64, levels: 2, usage: 1, storage: 0, ..Default::default() })
            .expect("source");
        for level in 0..2usize {
            let side = FROM >> level;
            let mut texels: Vec<f32> = (0..side * side * 4).map(|_| noise()).collect();
            if bright {
                for texel in texels.chunks_mut(4) {
                    let light = if texel[3] > 1.0 - 0.5 / 32.0 { 16f32 * 32f32.powf(2.0 * texel[0] - 1.0) } else { 0.02 };
                    texel.iter_mut().for_each(|v| *v *= light);
                }
            }
            m.texture_level(source.handle, level as u32, (side as u32, side as u32), texels.as_mut_ptr().cast(), side * 16);
        }
        source
    });
    // The heap: the weights at slot 1, the texture at 2, the constants at 3; the static samplers' table behind it.
    const WEIGHTS: usize = 0x1000;
    const CONSTANTS: usize = 0x2000;
    const TABLE: usize = 0x3000;
    let (memory, samplers) = (Memory::new(1 << 16), Memory::new(1 << 16));
    let (w, ws) = (m.wrap(memory.at, memory.len).unwrap(), m.wrap(samplers.at, samplers.len).unwrap());
    const PAIRS: usize = 5;
    let float = |at: usize, v: f32| memory.bytes()[at..at + 4].copy_from_slice(&v.to_le_bytes());
    for i in 0..PAIRS {
        float(WEIGHTS + 8 * i, 1.37 * i as f32);
        float(WEIGHTS + 8 * i + 4, 0.17 - 0.03 * i as f32);
    }
    float(CONSTANTS, 1.0 / FROM as f32);
    float(CONSTANTS + 4, 1.0 / FROM as f32);
    let put = |at: *mut u8, slot: usize, entry: Entry| {
        // SAFETY: inside the test's own memory, 24 bytes a slot; the GPU is idle.
        unsafe { at.cast::<Entry>().add(slot).write_unaligned(entry) }
    };
    put(memory.at, 1, Entry { gpu: w.gpu + WEIGHTS as u64, view: 0, metadata: 8 * PAIRS as u64 });
    put(memory.at, 2, Entry { gpu: 0, view: source.resource_id, metadata: 0 });
    put(memory.at, 3, Entry { gpu: w.gpu + CONSTANTS as u64, view: 0, metadata: 128 });
    const USER: u32 = 32;
    let filters = [0u64, 1].map(|linear| {
        m.sampler(SamplerArgs { min: linear, mag: linear, mip: 1, u: 0, v: 0, w: 0, lod_max: u64::from(f32::MAX.to_bits()), normalized: 1, ..Default::default() })
            .expect("sampler")
    });
    // The steps between two texels of a format, by its fields (alpha last).
    let fields = |format: u64, bytes: &[u8]| -> Vec<[u32; 4]> {
        match format {
            RG11B10_FLOAT => bytes.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).map(|v| [v & 0x7ff, v >> 11 & 0x7ff, v >> 22, 0]).collect(),
            RGBA8_UNORM => bytes.chunks(4).map(|b| std::array::from_fn(|i| u32::from(b[i]))).collect(),
            R16_FLOAT => bytes.chunks(2).map(|b| [u32::from(u16::from_le_bytes([b[0], b[1]])), 0, 0, 0]).collect(),
            _ => bytes.chunks(8).map(|b| std::array::from_fn(|i| u32::from(u16::from_le_bytes([b[2 * i], b[2 * i + 1]])))).collect(),
        }
    };
    let mut made = Vec::new();
    // (R16F with the title's own mask, red, green and blue: its two programs' targets are of it.)
    for (format, bytes, mask) in [(RG11B10_FLOAT, 4usize, 15), (RGBA16_FLOAT, 8, 15), (RGBA8_UNORM, 4, 15), (R16_FLOAT, 2, 14)] {
        let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
        targets.colors[0] = format;
        targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], mask);
        let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
            Ok(p) => p,
            Err(e) if e.contains("VICTORY_MSC_LIB") => {
                println!("SKIPPED {name}: {e}");
                return;
            }
            Err(e) => panic!("pipeline: {e}"),
        };
        let target = || {
            let args = TextureArgs { kind: 2, format, width: SIZE.0.into(), height: SIZE.1.into(), usage: 1 | 2 | 4, storage: 0, ..Default::default() };
            m.texture(args).expect("target")
        };
        let (drawn, written, behind) = (target(), target(), target());
        let row = SIZE.0 as usize * bytes;
        let texels = |handle| {
            let mut out = vec![0u8; row * SIZE.1 as usize];
            m.texture_region(handle, false, SIZE, out.as_mut_ptr(), row);
            fields(format, &out)
        };
        let run = |s: &mut Stream| {
            let serial = m.submit(s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
            assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        };
        // (Its three views from slot `first` on; `left`: said to be a small pass left a pass.)
        let pass_of = |s: &mut Stream, target: u64, way: u32, first: u32, left: bool| {
            let arguments: Vec<u8> = [first, first + 1, first + 2, way].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
            let attachment = stream::Attachment { texture: target, load: 1, ..Default::default() };
            s.pass(&[(attachment, [0.0; 4])], None, None, SIZE, 1, 1);
            s.render_pipeline(pipeline.handle, 0);
            s.raster(0, 0, 0, [0.0; 3], 0);
            s.viewports(&[[0.0, 0.0, SIZE.0 as f32, SIZE.1 as f32, 0.0, 1.0]]);
            s.scissors(&[[0, 0, SIZE.0, SIZE.1]]);
            s.args(stream::RenderStage::Fragment, (w.handle, ws.handle), &arguments);
            s.draw(3, 0, 3, 1, 0);
            if left {
                s.small_pass_left();
            }
            s.end_pass();
        };
        let pass = |s: &mut Stream, target: u64, way: u32| pass_of(s, target, way, 1, false);
        let sampler = |linear: usize, bias: f32| {
            put(samplers.at, 0, Entry { gpu: filters[linear].resource_id, view: 0, metadata: 0 });
            put(memory.at.wrapping_add(TABLE), 0, Entry { gpu: filters[linear].resource_id, view: 0, metadata: u64::from(bias.to_bits()) });
        };
        let kernel = |s: &mut Stream, target: u64, way: u32| s.small_pass(way.into(), w.handle, w.gpu + TABLE as u64, USER, target, SIZE);
        // The largest step between two pictures, and the texels that differ.
        let apart = |a: &[[u32; 4]], b: &[[u32; 4]]| {
            let steps = a.iter().zip(b).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0));
            steps.fold((0, 0), |(most, n), d| (most.max(d), n + usize::from(d != 0)))
        };
        for linear in [0, 1] {
            for way in [0, 1] {
                for (level, bias) in [(0.0f32, 0.0f32), (1.0, 0.0), (0.0, 1.0)] {
                    memory.bytes()[CONSTANTS + 8..CONSTANTS + 12].copy_from_slice(&(PAIRS as i32).to_le_bytes());
                    // (The pass's sampler is of the heap, whose bias the converter leaves out: it asks for the level itself.)
                    float(CONSTANTS + 120, level + bias);
                    sampler(linear, 0.0);
                    let mut s = Stream::default();
                    pass(&mut s, drawn.handle, way);
                    run(&mut s);
                    float(CONSTANTS + 120, level);
                    sampler(linear, bias);
                    let mut s = Stream::default();
                    kernel(&mut s, written.handle, way);
                    run(&mut s);
                    let (want, got) = (texels(drawn.handle), texels(written.handle));
                    assert!(want.iter().any(|t| *t != want[0]), "{name}: the pass drew one colour");
                    let (most, n) = apart(&want, &got);
                    println!("{name}: format {format}, linear {linear}, way {way}, level {level}, bias {bias}: {n} of {TEXELS} texels differ, by {most} at most");
                    assert!(most <= linear as u32, "{name}: format {format}, linear {linear}, way {way}: {n} texels, by {most}");
                }
            }
        }
        // The bright source: a step of the coordinate the sampler sees is a larger part of a light's edge.
        put(memory.at, 2, Entry { gpu: 0, view: bright.resource_id, metadata: 0 });
        float(CONSTANTS + 120, 0.0);
        for linear in [0, 1] {
            for way in [0, 1] {
                sampler(linear, 0.0);
                let mut s = Stream::default();
                pass(&mut s, drawn.handle, way);
                kernel(&mut s, written.handle, way);
                run(&mut s);
                let (want, got) = (texels(drawn.handle), texels(written.handle));
                let (most, n) = apart(&want, &got);
                let steps: Vec<u32> = want.iter().zip(&got).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)).collect();
                let over = steps.iter().filter(|s| **s > 1).count();
                let at = steps.iter().position(|s| *s == most).unwrap_or(0);
                println!(
                    "{name}: bright, format {format}, linear {linear}, way {way}: {n} of {TEXELS} texels differ, {over} by over 1, by {most} at most, at {},{}: {:?} {:?}",
                    at % SIZE.0 as usize,
                    at / SIZE.0 as usize,
                    want[at],
                    got[at]
                );
                // (The two coordinates differ by an ulp or two, and the sampler sees them in 256ths of a texel: now and
                // then the next one, 1/256 of the light's edge. 32 steps of a half float are 1.6 to 3.1 %.)
                let far = if matches!(format, RGBA16_FLOAT | R16_FLOAT) { 32 } else { 2 };
                assert!(most <= linear as u32 * far && over * 1000 <= TEXELS, "{name}: bright, format {format}, linear {linear}, way {way}: {over} over 1, by {most}");
            }
        }
        // As the title has it: the source too is an R16F texture of the target's size, here the bright one copied.
        if format == R16_FLOAT {
            let set = |pairs: i32, weight: f32, step: (f32, f32)| {
                memory.bytes()[CONSTANTS + 8..CONSTANTS + 12].copy_from_slice(&pairs.to_le_bytes());
                float(WEIGHTS + 4, weight);
                float(CONSTANTS, step.0);
                float(CONSTANTS + 4, step.1);
            };
            set(1, 0.5, (0.0, 0.0));
            sampler(0, 0.0);
            let mut s = Stream::default();
            kernel(&mut s, behind.handle, 0);
            run(&mut s);
            put(memory.at, 2, Entry { gpu: 0, view: behind.resource_id, metadata: 0 });
            set(PAIRS as i32, 0.17, (1.0 / SIZE.0 as f32, 1.0 / SIZE.1 as f32));
            sampler(1, 0.0);
            for way in [0, 1] {
                let mut s = Stream::default();
                pass(&mut s, drawn.handle, way);
                kernel(&mut s, written.handle, way);
                run(&mut s);
                let (want, got) = (texels(drawn.handle), texels(written.handle));
                assert!(want.iter().any(|t| *t != want[0]), "{name}: the pass drew one colour");
                let (most, n) = apart(&want, &got);
                let over = want.iter().zip(&got).filter(|(a, b)| a[0].abs_diff(b[0]) > 1).count();
                println!("{name}: R16F from R16F of its size, bright, linear, way {way}: {n} of {TEXELS} texels differ, {over} by over 1, by {most} at most");
                assert!(most <= 32 && over * 1000 <= TEXELS, "{name}: R16F from R16F, way {way}: {over} over 1, by {most}");
            }
            set(PAIRS as i32, 0.17, (1.0 / FROM as f32, 1.0 / FROM as f32));
        }
        put(memory.at, 2, Entry { gpu: 0, view: source.resource_id, metadata: 0 });
        // No pair: black, alpha 1, as the program leaves it.
        memory.bytes()[CONSTANTS + 8..CONSTANTS + 12].fill(0);
        let mut s = Stream::default();
        pass(&mut s, drawn.handle, 0);
        kernel(&mut s, written.handle, 0);
        run(&mut s);
        assert_eq!(apart(&texels(drawn.handle), &texels(written.handle)), (0, 0), "{name}: format {format}, no pair");
        // Behind a kernel one that reads its texels, and then a pass that does, with no barrier recorded between.
        memory.bytes()[CONSTANTS + 8..CONSTANTS + 12].copy_from_slice(&1i32.to_le_bytes());
        float(WEIGHTS + 4, 0.5);
        float(CONSTANTS + 120, 0.0);
        sampler(0, 0.0);
        let mut s = Stream::default();
        kernel(&mut s, written.handle, 0);
        run(&mut s);
        let copied = texels(written.handle);
        put(memory.at, 6, Entry { gpu: w.gpu + WEIGHTS as u64, view: 0, metadata: 8 * PAIRS as u64 });
        put(memory.at, 7, Entry { gpu: 0, view: written.resource_id, metadata: 0 });
        put(memory.at, 8, Entry { gpu: w.gpu + CONSTANTS as u64, view: 0, metadata: 128 });
        let clear = stream::Attachment { texture: written.handle, load: 1, ..Default::default() };
        let mut s = Stream::default();
        s.pass(&[(clear, [0.0; 4])], None, None, SIZE, 1, 1);
        s.end_pass();
        kernel(&mut s, written.handle, 0);
        s.small_pass(1, w.handle, w.gpu + TABLE as u64, 6 * 32, behind.handle, SIZE);
        run(&mut s);
        assert_eq!(apart(&copied, &texels(behind.handle)), (0, 0), "{name}: format {format}: a kernel behind a kernel");
        let mut s = Stream::default();
        s.pass(&[(clear, [0.0; 4])], None, None, SIZE, 1, 1);
        s.end_pass();
        kernel(&mut s, written.handle, 0);
        pass_of(&mut s, behind.handle, 1, 6, false);
        run(&mut s);
        assert_eq!(apart(&copied, &texels(behind.handle)), (0, 0), "{name}: format {format}: a pass behind a kernel");
        // With VICTORY_METAL_GPU_TIMES=1, 6 s of both between two other passes, for the "small pass stretches" line (read by eye).
        let begun = std::time::Instant::now();
        while format == RG11B10_FLOAT && std::env::var("VICTORY_METAL_GPU_TIMES").is_ok_and(|v| v == "1") && begun.elapsed() < Duration::from_secs(6) {
            for kernels in [false, true] {
                let mut s = Stream::default();
                pass(&mut s, drawn.handle, 0);
                for way in [0, 1] {
                    if kernels { kernel(&mut s, written.handle, way) } else { pass_of(&mut s, written.handle, way, 1, true) }
                }
                pass(&mut s, drawn.handle, 1);
                run(&mut s);
            }
        }
        made.extend([pipeline.handle, drawn.handle, written.handle, behind.handle]);
        float(WEIGHTS + 4, 0.17);
    }
    made.extend([source.handle, bright.handle, w.handle, ws.handle, filters[0].handle, filters[1].handle]);
    for h in made {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
const SMALL_DOWN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-small-down.dxil"));

/// `VICTORY_METAL_SMALL_PASSES_DOWN`: the kernel gives the picture of the bloom's step down: RG11B10 from RG11B10 of about
/// twice its side, as the title has them, five steps in a row, each from the one before. The source: noise, and as light that glows
/// is, with texels at 0 and at the format's infinity. Told: how many texels differ and by how many steps of the
/// format, at each step (each from what its own way made of the step before).
///
/// Against small-pass-test.hlsl's program, written as the title's works (its sum of the boxes is rounded otherwise): at most one step of the
/// format, but in one texel of 100. `VICTORY_TEST_TITLE_DOWN=<98bd9f9ae5f9c7e3.dxil>`, a dump of our translation of the title's own:
/// against that too, and there no more than one texel of 1000 may differ, by one step.
#[cfg(victory_dxc_metal)]
#[test]
fn a_step_down_as_a_kernel_gives_the_passs_picture() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, RootSampler, Visibility, with_root_signature};
    use victory_shader::emit::StaticSampler;
    let name = "a_step_down_as_a_kernel_gives_the_passs_picture";
    let Some(m) = bridge(name) else { return };
    if std::env::var("VICTORY_METAL_MSC_FLAGS").ok().and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok()).is_none_or(|f| f & 0x200 != 0) {
        println!("SKIPPED {name}: the converter reads 2D textures as arrays (VICTORY_METAL_MSC_FLAGS=0x487 does not)");
        return;
    }
    assert!(m.small_pass_ready(2), "the bridge did not make the kernel");
    const RG11B10_FLOAT: u64 = 92;
    const SIZES: [(u32, u32); 6] = [(240, 135), (120, 67), (60, 33), (30, 16), (15, 8), (7, 4)];
    let plain = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    // (The title's sampler, by the log of a run: linear, clamped, levels up to 12.)
    let clamped = StaticSampler { filter: 0x15, address: [3; 3], mip_lod_bias: 0.0, max_anisotropy: 1, comparison: 1, border: 0, min_lod: 0.0, max_lod: 12.0 };
    let titles = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 12 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: vec![RootSampler { sampler: clamped, filter: 0x15, register: 0, space: 0, visibility: Visibility::Pixel }],
        flags: RootLayout::flags_for(false),
    };
    let dump = std::env::var("VICTORY_TEST_TITLE_DOWN").ok().filter(|v| !v.is_empty()).map(|path| std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}")));
    let mut programs = vec![(false, SMALL_DOWN.to_vec(), &plain)];
    match dump {
        Some(dump) => programs.push((true, dump, &titles)),
        None => println!("{name}: SKIPPED the title's own program: VICTORY_TEST_TITLE_DOWN is not set"),
    }
    // The heap: the texture at slot 2, the constants at 3; the static samplers' table behind it.
    const CONSTANTS: usize = 0x2000;
    const TABLE: usize = 0x3000;
    let (memory, samplers) = (Memory::new(1 << 16), Memory::new(1 << 16));
    let (w, ws) = (m.wrap(memory.at, memory.len).unwrap(), m.wrap(samplers.at, samplers.len).unwrap());
    let float = |at: usize, v: f32| memory.bytes()[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let put = |at: *mut u8, slot: usize, entry: Entry| {
        // SAFETY: inside the test's own memory, 24 bytes a slot; the GPU is idle.
        unsafe { at.cast::<Entry>().add(slot).write_unaligned(entry) }
    };
    let sampler = m
        .sampler(SamplerArgs { min: 1, mag: 1, mip: 2, u: 0, v: 0, w: 0, lod_max: u64::from(12f32.to_bits()), normalized: 1, ..Default::default() })
        .expect("sampler");
    let entry = Entry { gpu: sampler.resource_id, view: 0, metadata: 0 };
    put(samplers.at, 0, entry);
    put(memory.at.wrapping_add(TABLE), 0, entry);
    // (Shared, all of them: the test reads and fills them on the CPU, and a private one has no memory to read there.)
    let texture = |size: (u32, u32)| {
        m.texture(TextureArgs { kind: 2, format: RG11B10_FLOAT, width: size.0.into(), height: size.1.into(), usage: 1 | 2 | 4, storage: 0, ..Default::default() }).expect("a texture")
    };
    let mut seed = 0x9e37_79b9u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let run = |s: &mut Stream| {
        let serial = m.submit(s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    };
    let texels = |handle, (width, height): (u32, u32)| {
        let mut out = vec![0u8; (width * height * 4) as usize];
        m.texture_region(handle, false, (width, height), out.as_mut_ptr(), width as usize * 4);
        out.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect::<Vec<u32>>()
    };
    let mut made = vec![w.handle, ws.handle, sampler.handle];
    let vertex = |layout: &RootLayout| with_root_signature(SMALL_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    for (own, program, layout) in &programs {
        let pixel = with_root_signature(program, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
        let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
        targets.colors[0] = RG11B10_FLOAT;
        targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
        let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex(layout)), Some(&pixel), &targets, &[]) {
            Ok(p) => p,
            Err(e) if e.contains("VICTORY_MSC_LIB") => {
                println!("SKIPPED {name}: {e}");
                return;
            }
            Err(e) => panic!("pipeline: {e}"),
        };
        made.push(pipeline.handle);
        for (picture, weigh, tint) in [("noise", 1.0f32, [1.0f32; 3]), ("light", 1.0, [0.8, 1.1, 0.37]), ("light", 0.0, [1.0; 3]), ("infinities", 1.0, [1.0; 3])] {
            let mut texel = || {
                let r = next();
                let field = |bits: u32, low: u32, high: u32, r: u32| (low + r % (high - low)) << (bits - 5) | r >> 7 & ((1 << (bits - 5)) - 1);
                // (Exponents: noise a quarter to 2; light nearly black, one texel of 32 at 16 to 512.)
                let (low, high) = match picture {
                    "noise" => (13, 16),
                    _ if next() % 32 == 0 => (19, 24),
                    _ => (7, 10),
                };
                match (picture, next() % 64) {
                    ("infinities", 0) => 31 << 6 | 31 << 17 | 31 << 27,
                    (_, 1) => 0,
                    _ => field(11, low, high, r) | field(11, low, high, next()) << 11 | field(10, low, high, next()) << 22,
                }
            };
            let mut first: Vec<u32> = (0..SIZES[0].0 * SIZES[0].1).map(|_| texel()).collect();
            let source = texture(SIZES[0]);
            m.texture_level(source.handle, 0, SIZES[0], first.as_mut_ptr().cast(), SIZES[0].0 as usize * 4);
            let (mut drawn_from, mut written_from) = (source, source);
            made.push(source.handle);
            for (step, size) in SIZES.into_iter().enumerate().skip(1) {
                let from = SIZES[step - 1];
                for (i, v) in [tint[0], tint[1], tint[2], 1.0, 1.0 / from.0 as f32, 1.0 / from.1 as f32, 0.0, weigh].into_iter().enumerate() {
                    float(CONSTANTS + 4 * i, v);
                }
                put(memory.at, 3, Entry { gpu: w.gpu + CONSTANTS as u64, view: 0, metadata: 32 });
                let (drawn, written) = (texture(size), texture(size));
                made.extend([drawn.handle, written.handle]);
                put(memory.at, 2, Entry { gpu: 0, view: drawn_from.resource_id, metadata: 0 });
                let mut arguments: Vec<u8> = Vec::new();
                if *own {
                    let words: [u32; 12] = std::array::from_fn(|i| if i == 9 { 32 } else { 0 });
                    arguments.extend(words.iter().flat_map(|v| v.to_le_bytes()));
                    arguments.extend((w.gpu + TABLE as u64).to_le_bytes());
                } else {
                    arguments.extend([0u32, 2, 3, 0].iter().flat_map(|v| v.to_le_bytes()));
                }
                let mut s = Stream::default();
                s.pass(&[(stream::Attachment { texture: drawn.handle, load: 1, ..Default::default() }, [0.0; 4])], None, None, size, 1, 1);
                s.render_pipeline(pipeline.handle, 0);
                s.raster(0, 0, 0, [0.0; 3], 0);
                s.viewports(&[[0.0, 0.0, size.0 as f32, size.1 as f32, 0.0, 1.0]]);
                s.scissors(&[[0, 0, size.0, size.1]]);
                s.args(stream::RenderStage::Fragment, (w.handle, ws.handle), &arguments);
                s.draw(3, 0, 3, 1, 0);
                s.end_pass();
                run(&mut s);
                put(memory.at, 2, Entry { gpu: 0, view: written_from.resource_id, metadata: 0 });
                let mut s = Stream::default();
                s.small_pass(2, w.handle, w.gpu + TABLE as u64, 32, written.handle, size);
                run(&mut s);
                let (want, got) = (texels(drawn.handle, size), texels(written.handle, size));
                let fields = |v: u32| [v & 0x7ff, v >> 11 & 0x7ff, v >> 22];
                let steps: Vec<u32> = want.iter().zip(&got).map(|(a, b)| fields(*a).iter().zip(fields(*b)).map(|(a, b)| a.abs_diff(b)).max().unwrap()).collect();
                let (n, over, most) = (steps.iter().filter(|&&d| d > 0).count(), steps.iter().filter(|&&d| d > 1).count(), steps.iter().max().unwrap());
                let who = if *own { "the title's program" } else { "the test's program" };
                println!("{name}: {who}, {picture}, weight {weigh}, step {step} to {}x{}: {n} of {} texels differ, {over} by over 1, by {most} at most", size.0, size.1, steps.len());
                assert!(want.iter().any(|t| *t != 0), "{name}: the pass drew nothing");
                assert!(over == 0 && (!*own || n * 1000 <= steps.len()), "{name}: {who}, {picture}, step {step}: {n} texels, {over} over 1, by {most}");
                (drawn_from, written_from) = (drawn, written);
            }
        }
    }
    for h in made {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
const DRAW_DUAL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-draw-dual.dxil"));

/// Dual-source blending (D3D12's SRC1 factors): the target takes the first
/// source times the second, (0.25, 0.5, 0.75, 1) x 0.5. Metal refuses such
/// a pipeline unless the pixel program writes the second source as target
/// 0's index 1, which the converter does when told to.
#[cfg(victory_dxc_metal)]
#[test]
fn a_dual_source_blend_reads_the_pixel_programs_second_target() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_dual_source_blend_reads_the_pixel_programs_second_target";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_DUAL, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    // MTLBlendFactorSource1Color and Source1Alpha, zero, add.
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(true, [15, 0, 0], [17, 0, 0], 15);
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let target = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    let colour = [0.25f32, 0.5, 0.75, 1.0];
    let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
    let mut s = Stream::default();
    let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
    s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
    s.render_pipeline(pipeline.handle, 0);
    s.raster(0, 0, 0, [0.0; 3], 0);
    s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
    s.scissors(&[[0, 0, 64, 64]]);
    s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
    s.draw(3, 0, 3, 1, 0);
    s.end_pass();
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let mut pixels = vec![0u8; 64 * 64 * 4];
    m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
    let want = [32u8, 64, 96, 128];
    let wrong = pixels.chunks(4).filter(|p| p.iter().zip(want).any(|(&a, b)| a.abs_diff(b) > 1)).count();
    assert_eq!(wrong, 0, "{wrong} of 4096 pixels are not {want:?}; the first is {:?}", &pixels[..4]);
    for h in [target.handle, pipeline.handle] {
        m.release(h);
    }
}

#[cfg(victory_dxc_metal)]
const DRAW_INPUT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-draw-input.dxil"));

/// An input layout through Metal's vertex fetch: vs_input reads POSITION
/// (two floats) from the title's slot 0, a vertex buffer in title memory
/// with a stride of 12 (the stride comes with the draw's buffers); two
/// triangles cover the target's left half, every pixel checked.
#[cfg(victory_dxc_metal)]
#[test]
fn an_input_layout_reads_vertex_buffers_through_metals_vertex_fetch() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "an_input_layout_reads_vertex_buffers_through_metals_vertex_fetch";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_INPUT, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let mut position = VertexInput { format: 29, ..Default::default() };
    position.name[..9].copy_from_slice(b"position0");
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[position]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    // The left half, x in [-1, 0]: two triangles, 12 bytes a vertex.
    let corners = [[-1.0f32, 1.0], [0.0, 1.0], [-1.0, -1.0], [0.0, 1.0], [0.0, -1.0], [-1.0, -1.0]];
    for (i, c) in corners.iter().enumerate() {
        memory.bytes()[i * 12..i * 12 + 4].copy_from_slice(&c[0].to_le_bytes());
        memory.bytes()[i * 12 + 4..i * 12 + 8].copy_from_slice(&c[1].to_le_bytes());
    }
    let target = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    let colour = [0.25f32, 0.5, 0.75, 1.0];
    let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
    let mut s = Stream::default();
    let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
    s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
    s.render_pipeline(pipeline.handle, 0);
    s.raster(0, 0, 0, [0.0; 3], 0);
    s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
    s.scissors(&[[0, 0, 64, 64]]);
    s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
    s.vertex_buffers(&[(0, w.handle, 0, 12)]);
    s.draw(3, 0, 6, 1, 0);
    s.end_pass();
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let mut pixels = vec![0u8; 64 * 64 * 4];
    m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
    let want = [64u8, 128, 191, 255];
    let wrong = pixels
        .chunks(4)
        .enumerate()
        .filter(|(i, p)| {
            let expected = if i % 64 < 32 { want } else { [0; 4] };
            p.iter().zip(expected).any(|(&a, b)| a.abs_diff(b) > 1)
        })
        .count();
    assert_eq!(wrong, 0, "{wrong} of 4096 pixels wrong");
    m.release(target.handle);
    m.release(w.handle);
    m.release(pipeline.handle);
}

#[cfg(victory_dxc_metal)]
const DRAW_RECT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-draw-rect.dxil"));

/// Rectangle lists as the backend draws them: draw-test.hlsl's vs_rect with
/// the geometry shader the D3D12 path makes for it (`rectangle_gs`), through
/// the converter's geometry emulation. 16 rectangles with their right angle
/// at each corner in turn, drawn as 2 instances of 8; then 8 of them picked
/// by 16-bit indices from the second half of a 16-rectangle draw. Every
/// pixel is checked: the rectangles' in the pixel program's colour, the
/// rest clear.
#[cfg(victory_dxc_metal)]
#[test]
fn rectangle_lists_draw_through_the_geometry_emulation() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "rectangle_lists_draw_through_the_geometry_emulation";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_RECT, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let geometry = victory_shader::emit::rectangle_gs(&vertex).expect("the rectangle geometry shader");
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let program = crate::metal::Program::Geometry { vertex: &vertex, geometry: &geometry };
    let pipeline = match m.render_pipeline(program, Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let [vertices, prims, instances] = pipeline.threads;
    assert!(vertices >= 3 && vertices % 3 == 0 && prims > 0 && instances == 1, "sizes {:?}", pipeline.threads);
    // The indices: rectangles 8 to 15, as a 16-bit index buffer in title
    // memory (wrapped, as the recorder finds it).
    let memory = Memory::new(64 << 10);
    for (i, v) in memory.bytes().chunks_mut(2).take(24).enumerate() {
        v.copy_from_slice(&(24 + i as u16).to_le_bytes());
    }
    let wrapped = m.wrap(memory.at, memory.len).expect("wrap the indices");
    let colour = [0.25f32, 0.5, 0.75, 1.0];
    let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
    for indexed in [false, true] {
        let target = m
            .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
            .expect("target");
        let mut s = Stream::default();
        let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
        s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
        s.render_pipeline(pipeline.handle, 0);
        s.raster(0, 0, 0, [0.0; 3], 0);
        s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
        s.scissors(&[[0, 0, 64, 64]]);
        s.args(stream::RenderStage::Object, (0, 0), &[]);
        s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
        if indexed {
            let at = stream::GeometryIndices { wide: false, address: wrapped.gpu };
            s.draw_geometry(pipeline.threads, Some(at), 24, 1, 0, 0, 0);
        } else {
            s.draw_geometry(pipeline.threads, None, 24, 2, 0, 0, 0);
        }
        s.end_pass();
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let mut pixels = vec![0u8; 64 * 64 * 4];
        m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
        let want = [64u8, 128, 191, 255];
        let first = if indexed { 8 } else { 0 };
        let mut wrong = Vec::new();
        for (i, p) in pixels.chunks(4).enumerate() {
            // Row 0 is clip space's top (y = 1).
            let (x, y) = (i % 64, 63 - i / 64);
            let r = y / 16 * 4 + x / 16;
            let inside = (first..16).contains(&r) && (4..12).contains(&(x % 16)) && (4..12).contains(&(y % 16));
            let expected = if inside { want } else { [0; 4] };
            if p.iter().zip(expected).any(|(&a, b)| a.abs_diff(b) > 1) {
                wrong.push((x, y));
            }
        }
        assert!(wrong.is_empty(), "indexed {indexed}: {} pixels wrong, the first at {:?}", wrong.len(), wrong.first());
        m.release(target.handle);
    }
    for h in [wrapped.handle, pipeline.handle] {
        m.release(h);
    }
}

/// The pictures of rectangle lists drawn through the geometry emulation and
/// by a vertex program that completes them (`VICTORY_METAL_RECT_VERTEX`), as
/// bytes: two colour targets of four floats a pixel (later over earlier), one
/// after the other. `arguments` are the vertex stage's; the draw is `count`
/// vertices from `first`, `instances` from `base`; `indirect` from a buffer.
#[derive(Clone, Copy)]
struct RectangleDraw<'a> {
    pipelines: [(Handle, [u64; 3]); 2],
    heap: Handle,
    arguments: &'a [u8],
    size: u32,
    count: u32,
    first: u32,
    instances: u32,
    base: u32,
    indirect: bool,
}

impl RectangleDraw<'_> {
    fn pictures(&self, m: &Metal) -> [Vec<u32>; 2] {
        const RGBA32_FLOAT: u64 = 125;
        let size = u64::from(self.size);
        let bytes = 16 * size * size;
        let out = m.new_buffer((2 * bytes as usize).next_multiple_of(65536)).expect("readback");
        let records = m.new_buffer(65536).expect("records");
        // SAFETY: the GPU has not seen the buffer yet.
        unsafe { (records.cpu as *mut [u32; 4]).write([self.count, self.instances, self.first, self.base]) };
        let targets = [(); 2].map(|_| {
            m.texture(TextureArgs { kind: 2, format: RGBA32_FLOAT, width: size, height: size, usage: 1 | 4, storage: 2, ..Default::default() }).expect("target")
        });
        let pictures = [false, true].map(|by_vertices| {
            let (pipeline, sizes) = self.pipelines[usize::from(by_vertices)];
            let mut s = Stream::default();
            let cleared = |texture: Handle| (stream::Attachment { texture, load: 1, ..Default::default() }, [-7.0; 4]);
            s.pass(&[cleared(targets[0].handle), cleared(targets[1].handle)], None, None, (self.size, self.size), 1, 1);
            s.render_pipeline(pipeline, 0);
            s.raster(0, 0, 0, [0.0; 3], 0);
            s.viewports(&[[0.0, 0.0, self.size as f32, self.size as f32, 0.0, 1.0]]);
            s.scissors(&[[0, 0, self.size, self.size]]);
            let stage = if by_vertices { stream::RenderStage::Vertex } else { stream::RenderStage::Object };
            s.args(stage, (self.heap, 0), self.arguments);
            s.args(stream::RenderStage::Fragment, (self.heap, 0), &[]);
            match (by_vertices, self.indirect) {
                (false, false) => s.draw_geometry(sizes, None, self.count, self.instances, self.first, 0, self.base),
                (true, false) => s.draw(3, 0, self.count / 3 * 6, self.instances, self.base),
                (false, true) => s.indirect(stream::Indirect::Geometry { sizes: sizes, indices: None }, (records.handle, 0), 16, 1, None, 65535),
                (true, true) => s.indirect(stream::Indirect::Rectangles, (records.handle, 0), 16, 1, None, 65535),
            }
            s.end_pass();
            s.barrier();
            for (k, t) in targets.iter().enumerate() {
                s.download(t.handle, 0, 0, [0; 3], [self.size, self.size, 1], out.handle, k as u64 * bytes, 16 * size, bytes);
            }
            let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            assert!(m.wait(serial, Duration::from_secs(10)) >= serial, "the GPU did not finish");
            assert_eq!(m.errors(), 0, "a command buffer ended in an error");
            // SAFETY: the GPU is done; two pictures.
            unsafe { std::slice::from_raw_parts(out.cpu as *const u32, (2 * bytes / 4) as usize) }.to_vec()
        });
        for h in [targets[0].handle, targets[1].handle, out.handle, records.handle] {
            m.release(h);
        }
        pictures
    }
}

/// Targets of two pictures of four floats a pixel.
fn two_pictures() -> RenderTargets {
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    for k in 0..2 {
        targets.colors[k] = 125;
        targets.blend[k] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    }
    targets
}

/// `VICTORY_METAL_RECT_VERTEX`: rectangles a vertex program completes are
/// those of the geometry program, to the bit, in the same order: every pixel
/// has the same attribute (of all three corners of its triangle), the same
/// number (of the triangle's first) and is of the same rectangle where they
/// lie over each other.
#[test]
fn rectangles_by_the_vertex_program_are_those_of_the_geometry_program() {
    use victory_shader::emit::root::{RootLayout, Visibility, with_root_signature};
    use victory_shader::emit::test_programs;
    let name = "rectangles_by_the_vertex_program_are_those_of_the_geometry_program";
    let Some(m) = bridge(name).filter(|_| std::env::var_os("VICTORY_MSC_LIB").is_some()) else { return };
    let layout = RootLayout { params: Vec::new(), samplers: Vec::new(), flags: RootLayout::flags_for(false) };
    let signed = |p: &[u8], v| with_root_signature(p, &layout.for_stage(v).serialize()).expect("root signature");
    let [first, second] = [false, true].map(|by_itself| signed(&test_programs::rectangles(by_itself), Visibility::Vertex));
    assert!(first != second, "the program is as it was");
    let geometry = victory_shader::emit::rectangle_gs(&first).expect("the rectangle geometry shader");
    let pixel = signed(&test_programs::rectangles_pixel(true), Visibility::Pixel);
    let made = [crate::metal::Program::Geometry { vertex: &first, geometry: &geometry }, crate::metal::Program::Vertex(&second)]
        .map(|p| m.render_pipeline(p, Some(&pixel), &two_pictures(), &[]).expect("pipeline"));
    let draw = RectangleDraw { pipelines: [0, 1].map(|k: usize| (made[k].handle, made[k].threads)), heap: 0, arguments: &[], size: 512, count: 36, first: 0, instances: 1, base: 0, indirect: false };
    for indirect in [false, true] {
        for (count, first, instances, base) in [(36, 0, 1, 0), (36, 0, 3, 0), (35, 0, 1, 0), (2, 0, 1, 0), (0, 0, 1, 0), (24, 0, 2, 2), (24, 3, 1, 0), (24, 4, 1, 0)] {
            let what = format!("indirect {indirect}, {count} from {first}, {instances} from {base}");
            let [old, new] = RectangleDraw { count, first, instances, base, indirect, ..draw }.pictures(m);
            let drawn = old[..old.len() / 2].chunks(4).filter(|p| p[0] != (-7.0f32).to_bits()).count();
            assert!(if count < 3 { drawn == 0 } else { drawn > 5000 }, "{what}: {drawn} pixels");
            let wrong = old.iter().zip(&new).filter(|(a, b)| a != b).count();
            assert_eq!(wrong, 0, "{what}: values that differ, of {drawn} pixels drawn");
        }
    }
    for p in made {
        m.release(p.handle);
    }
}

/// The title's rectangle program `name`, translated without and with
/// `Options::rect_vertices`, drawn both ways over made-up tiles; panics where
/// the pictures differ. The pixels each drew. (The tiled programs read: from
/// table `user[8]` at 5696 a screen's constants; from table `user[9]` a list
/// of tiles and more constants, or three textures of the tiles' depths.)
#[cfg(windows)]
pub(crate) fn rectangles_drawn_both_ways(name: &str, plain: &victory_shader::emit::HostShader, whole: &victory_shader::emit::HostShader) -> Vec<usize> {
    use victory_shader::emit::root::{ParamKind, Visibility, with_root_signature};
    let m = super::metal().expect("the bridge");
    let layout = crate::pipeline::layout::layout(&[(plain, Visibility::Vertex)], true, true);
    assert!(layout == crate::pipeline::layout::layout(&[(whole, Visibility::Vertex)], true, true), "{name}: they bind alike");
    let sign = |p: &[u8], v| with_root_signature(p, &layout.root.for_stage(v).serialize()).expect("root signature");
    let vertex = [plain, whole].map(|h| sign(&h.dxil, Visibility::Vertex));
    let geometry = victory_shader::emit::rectangle_gs(&plain.dxil).expect("the rectangle geometry shader");
    let pixel = sign(&victory_shader::emit::test_programs::rectangles_pixel(false), Visibility::Pixel);
    let mut targets = two_pictures();
    targets.colors[1] = 125;
    let made = [crate::metal::Program::Geometry { vertex: &vertex[0], geometry: &geometry }, crate::metal::Program::Vertex(&vertex[1])]
        .map(|p| m.render_pipeline(p, Some(&pixel), &targets, &[]).expect("pipeline"));
    // The heap (three words a descriptor: a buffer's address, a texture's
    // view, a buffer's bytes) and the buffers it shows.
    let (heap, data) = (m.new_buffer(1 << 16).expect("heap"), m.new_buffer(3 << 16).expect("data"));
    // SAFETY: both are ours, and the GPU is idle whenever they are written.
    let (slots, words) = unsafe { (std::slice::from_raw_parts_mut(heap.cpu as *mut [u64; 3], 2048), std::slice::from_raw_parts_mut(data.cpu as *mut u32, 3 << 14)) };
    let textured = ["72c739b61097456d", "25ebc92075b62822", "1d7b30217b395cd8", "1d2c970773ce2183"].contains(&name);
    let flags = std::env::var("VICTORY_METAL_MSC_FLAGS").ok().and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok());
    let kind = if flags.is_none_or(|f| f & 0x200 != 0) { crate::metal::texture::kind::TWO_ARRAY } else { crate::metal::texture::kind::TWO };
    let depths = crate::metal::texture::texture(crate::resource::test_texture_written(64, 64, 2)).expect("a texture");
    let view = depths.view((depths.format, kind, 0, 1, 0, 1, 0)).expect("a view");
    let raw = |at: u64| [data.gpu + (at << 16), 0, 1 << 16];
    let mut drawn = Vec::new();
    let mut random = 0x2468_1357u32;
    for (round, (wide, count, instances)) in [(20u32, 720, 1), (3, 6, 240), (4, 12, 60), (3, 432, 1), (3, 720, 2)].into_iter().enumerate() {
        let mut next = || {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            random >> 12
        };
        // The textures, by the upload of random texels: masks of lights, as
        // the tiled lighting takes the first two, and depths, all finite.
        for w in words.iter_mut() {
            *w = (next() << 12 ^ next()) & 0xbfff_ffff;
        }
        let mut s = Stream::default();
        s.upload(data.handle, 0, 64 * 16, 64 * 64 * 16, depths.handle, 0, 0, [0; 3], [64, 64, 1]);
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        // The screen's constants; the tiles; the other constants.
        let high = 240u32.div_ceil(wide).min(12);
        let [one, two] = [0x4000, 0x8000];
        let (per, up) = ((1.0 / wide as f32).to_bits(), (1.0 / high as f32).to_bits());
        words[..8].copy_from_slice(&[per, up, wide, high, high, wide, per, up]);
        for w in &mut words[one..two] {
            *w = next() % 20 | (next() % 12) << 16;
        }
        words[two + 17..two + 21].copy_from_slice(&[640f32, 384.0, 0.05, 0.083_333].map(f32::to_bits));
        slots.fill(raw(2));
        slots[178] = raw(0);
        slots[256] = raw(1);
        if textured {
            slots[256..268].fill([0, view.resource_id, 0]);
        }
        let mut user = [0u32; 16];
        user[8..12].copy_from_slice(&[0, 256 * 32, 240 + 7 * round as u32, round as u32 % 3]);
        let mut arguments = Vec::new();
        for p in &layout.root.params {
            match p.kind {
                ParamKind::Constants { dwords } => user[..dwords as usize].iter().for_each(|w| arguments.extend(w.to_le_bytes())),
                _ => {
                    arguments.resize(arguments.len().next_multiple_of(8), 0);
                    arguments.extend(data.gpu.to_le_bytes());
                }
            }
        }
        let pipelines = [0, 1].map(|k: usize| (made[k].handle, made[k].threads));
        for indirect in [false, true] {
            let draw = RectangleDraw { pipelines, heap: heap.handle, arguments: &arguments, size: 1024, count, first: 0, instances, base: 0, indirect };
            let [old, new] = draw.pictures(m);
            let wrong = old.iter().zip(&new).filter(|(a, b)| a != b).count();
            assert_eq!(wrong, 0, "{name}, round {round}, indirect {indirect}: values that differ");
            if !indirect {
                drawn.push(old.chunks(4).filter(|p| p[0] != (-7.0f32).to_bits()).count());
            }
        }
    }
    for h in [made[0].handle, made[1].handle, heap.handle, data.handle] {
        m.release(h);
    }
    drawn
}

#[cfg(victory_dxc_metal)]
const PAGES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-pages.dxil"));

/// Title memory at computed addresses, through the page table and pairs a
/// view heap's twin keeps (`super::pages`) for wraps made as the backend
/// makes them (`super::memory`), named where title buffers cover them:
/// pages-test.hlsl reads 64 dwords across a page boundary of a wrap the
/// table named when it was made, and writes each plus one into a wrap made
/// after it; reads of memory never wrapped, of a wrap no buffer covers, and
/// of a wrap gone, miss (and read the null view, which must not fault),
/// and writes there are dropped.
#[cfg(victory_dxc_metal)]
#[test]
fn title_memory_is_read_and_written_through_the_page_table() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "title_memory_is_read_and_written_through_the_page_table";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![
            Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::All },
            Param { kind: ParamKind::Srv, register: 0, space: 2, visibility: Visibility::All },
        ],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(true),
    };
    let container = with_root_signature(PAGES, &layout.serialize()).expect("container");
    let pipeline = match m.compute_pipeline(&container) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    // (Where no other test left a name: one over `uncovered`, and the reads there find its own words. Nor a wrap: one of the
    // same place and length stays as it is, and is of the memory that was there before.)
    let (read, written, never) = (Memory::apart(1 << 20), Memory::apart(1 << 16), Memory::apart(1 << 16));
    let uncovered = Memory::apart(1 << 16);
    for (k, w) in read.words().iter_mut().enumerate() {
        *w = 1000 + k as u32;
    }
    uncovered.words().fill(77);
    // Title buffers over `read` and `written`; none over `uncovered`.
    for m in [&read, &written] {
        pages::name_buffer(m.at as u64, m.len as u64);
    }
    memory::wrap(read.at as usize, read.len);
    memory::wrap(uncovered.at as usize, uncovered.len);
    let heap = crate::descriptor::metal::MetalHeap::new(false, 8).expect("a view heap twin");
    let (table, _) = heap.memory().expect("the twin's page table");
    memory::wrap(written.at as usize, written.len);
    let run = |from: u64, to: u64| {
        let mut arguments = Vec::new();
        for v in [from as u32, (from >> 32) as u32, to as u32, (to >> 32) as u32] {
            arguments.extend(v.to_le_bytes());
        }
        arguments.extend(table.to_le_bytes());
        let mut s = Stream::default();
        s.dispatch(pipeline.handle, pipeline.threads, (heap.handle(), 0), &arguments, [1, 1, 1]);
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    };
    // Across the first page boundary of `read`.
    let from = read.at as u64 + 0x1_0000 - 0x80;
    run(from, written.at as u64);
    for (i, &w) in written.words()[..64].iter().enumerate() {
        assert_eq!(
            w,
            1000 + (0x1_0000 - 0x80) / 4 + i as u32 + 1,
            "dword {i} read through the table; read: {}; written: {}",
            pages::tests_page_says(from),
            pages::tests_page_says(written.at as u64)
        );
    }
    run(never.at as u64, written.at as u64 + 0x100);
    let out = &written.words()[0x40..0x80];
    assert!(out.iter().all(|&w| w == 0xdead), "memory never wrapped misses: {:x?}", &out[..8]);
    // Wrapped, but no buffer covers it: reads miss, writes are dropped.
    run(uncovered.at as u64, written.at as u64 + 0x300);
    let out = &written.words()[0xc0..0x100];
    assert!(out.iter().all(|&w| w == 0xdead), "memory no buffer covers misses: {:x?}", &out[..8]);
    run(from, uncovered.at as u64);
    assert!(uncovered.words()[..64].iter().all(|&w| w == 77), "no write lands where no buffer covers");
    memory::unwrap(read.at as usize, 0);
    run(from, written.at as u64 + 0x200);
    let out = &written.words()[0x80..0xc0];
    assert!(out.iter().all(|&w| w == 0xdead), "a wrap gone misses: {:x?}", &out[..8]);
    memory::unwrap(written.at as usize, 0);
    memory::unwrap(uncovered.at as usize, 0);
    for m in [&read, &written] {
        pages::buffer_released(m.at as u64, m.len as u64);
    }
    drop(heap);
    m.release(pipeline.handle);
}

#[cfg(victory_dxc_metal)]
pub(super) const COUNT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-count.dxil"));

/// `VICTORY_METAL_SHARED_PSO=1`: two who ask for the pipeline of one
/// container run one, which still runs once the first of them is gone; one
/// without bounds checks, and one of another container, is another.
#[cfg(victory_dxc_metal)]
#[test]
fn a_shared_compute_pipeline_outlives_its_first_owner() {
    use crate::pipeline::shared_pso;
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let Some(m) = bridge("a_shared_compute_pipeline_outlives_its_first_owner") else { return };
    let param = |kind, register| Param { kind, register, space: 0, visibility: Visibility::All };
    let container = |params| {
        let layout = RootLayout { params, samplers: Vec::new(), flags: RootLayout::flags_for(false) };
        with_root_signature(COUNT, &layout.serialize()).expect("container")
    };
    let plain = container(vec![param(ParamKind::Uav, 0)]);
    let other = container(vec![param(ParamKind::Uav, 0), param(ParamKind::Constants { dwords: 1 }, 0)]);
    let ask = |c: &[u8], unchecked: bool| {
        shared_pso::shared(c, unchecked, || if unchecked { m.compute_pipeline_unchecked(c) } else { m.compute_pipeline(c) }).expect("a pipeline")
    };
    let (first, second) = (ask(&plain, false), ask(&plain, false));
    assert_eq!((first.0.handle, first.0.threads), (second.0.handle, second.0.threads));
    assert_eq!(first.0.threads, [64, 1, 1]);
    assert_ne!(first.0.handle, ask(&plain, true).0.handle, "without bounds checks");
    assert_ne!(first.0.handle, ask(&other, false).0.handle, "another container");
    drop(first);
    // (The last owner alone buries the handle.)
    assert_eq!(second.1.as_ref().map(std::sync::Arc::strong_count), Some(1), "one owner is left");
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let mut s = Stream::default();
    s.dispatch(second.0.handle, second.0.threads, (0, 0), &w.gpu.to_le_bytes(), [5, 1, 1]);
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    assert_eq!(memory.words()[0], 5, "a count a group");
    m.release(w.handle);
}

#[cfg(victory_dxc_metal)]
const KIND: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-kind.dxil"));

/// `VICTORY_METAL_GROUP_SIZE=1`: Metal is told a compute pipeline's thread
/// group size, the one the title's dispatches of it carry; a second
/// pipeline, which those run too, is told its own only where it is the
/// first's. Its dispatches, direct and by a record, run every group. Without
/// the switch Metal is told nothing.
#[cfg(victory_dxc_metal)]
#[test]
fn a_compute_pipeline_is_told_its_programs_group_size() {
    use crate::mac_switches::Second;
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_compute_pipeline_is_told_its_programs_group_size";
    let Some(m) = bridge(name) else { return };
    let container = |program: &[u8], kind, heap| {
        let layout = RootLayout { params: vec![Param { kind, register: 0, space: 0, visibility: Visibility::All }], samplers: Vec::new(), flags: RootLayout::flags_for(heap) };
        with_root_signature(program, &layout.serialize()).expect("container")
    };
    // Of 64 threads, and of 16.
    let (count, kind) = (container(COUNT, ParamKind::Uav, false), container(KIND, ParamKind::Constants { dwords: 4 }, true));
    let p = match m.compute_pipeline(&count) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let small = m.compute_pipeline(&kind).expect("a pipeline");
    let on = std::env::var("VICTORY_METAL_GROUP_SIZE").is_ok_and(|v| v == "1");
    let told = |size: [u64; 3]| Some(if on { size } else { [0; 3] });
    assert_eq!((p.threads, small.threads), ([64, 1, 1], [16, 1, 1]));
    assert_eq!((m.told_group(p.handle, None), m.told_group(small.handle, None)), (told([64, 1, 1]), told([16, 1, 1])));
    // Second pipelines of `p`: one of 16 threads, which p's dispatches run with 64, and one of p's own size.
    assert_eq!(m.told_group(p.handle, Some(Second::Rcp)), None);
    m.second_pipeline(&kind, p.handle, Second::Rcp, 0xA, false).expect("a second pipeline");
    m.second_pipeline(&container(COUNT, ParamKind::Uav, true), p.handle, Second::Loops, 0xA, false).expect("a second pipeline");
    assert_eq!(m.told_group(p.handle, Some(Second::Rcp)), Some([0; 3]));
    assert_eq!(m.told_group(p.handle, Some(Second::Loops)), told([64, 1, 1]));
    let memory = Memory::new(1 << 17);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    memory.words().fill(0);
    memory.words()[0x1_0000 / 4..][..3].copy_from_slice(&[5, 1, 1]);
    let mut s = Stream::default();
    let arguments = w.gpu.to_le_bytes();
    s.dispatch(p.handle, p.threads, (0, 0), &arguments, [3, 2, 1]);
    s.barrier();
    let what = stream::Indirect::Dispatch { pipeline: p.handle, threads: p.threads, heaps: (0, 0), arguments: &arguments };
    s.indirect(what, (w.handle, 0x1_0000), 16, 1, None, 1 << 20);
    let errors = m.errors();
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!((m.errors(), memory.words()[0]), (errors, 11));
    for handle in [p.handle, small.handle, w.handle] {
        m.release(handle);
    }
}

/// Indirect dispatches clamped on the GPU as the D3D12 path clamps them:
/// records 16 bytes apart in title memory, {3, 1, 1}, {70000, 70000, 1}
/// (past 2^20 groups: runs empty), {2, 2, 1}, {5, 1, 1}; with a count of 3
/// the last never runs. count-test.hlsl counts the groups that ran.
#[cfg(victory_dxc_metal)]
#[test]
fn indirect_dispatches_run_their_clamped_records_up_to_the_count() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "indirect_dispatches_run_their_clamped_records_up_to_the_count";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let pipeline = match m.compute_pipeline(&container) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let words = memory.words();
    for (i, r) in [[3u32, 1, 1], [70000, 70000, 1], [2, 2, 1], [5, 1, 1]].iter().enumerate() {
        words[i * 4..i * 4 + 3].copy_from_slice(r);
    }
    let run = |count: Option<u32>| -> u32 {
        let words = memory.words();
        words[0x100 / 4] = count.unwrap_or(0);
        words[0x200 / 4] = 0;
        let counter = (w.gpu + 0x200).to_le_bytes();
        let mut s = Stream::default();
        let what = stream::Indirect::Dispatch { pipeline: pipeline.handle, threads: pipeline.threads, heaps: (0, 0), arguments: &counter };
        s.indirect(what, (w.handle, 0), 16, 4, count.map(|_| (w.handle, 0x100)), 1 << 20);
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        memory.words()[0x200 / 4]
    };
    assert_eq!(run(Some(3)), 3 + 4, "the first three records, the second run empty");
    assert_eq!(run(None), 3 + 4 + 5, "all four");
    assert_eq!(run(Some(0)), 0, "a count of 0 runs none");
    m.release(w.handle);
    m.release(pipeline.handle);
}

/// Indirect dispatches of one record and of several in one clamp, in turns,
/// with a count and without, records too wide among them: every one runs what
/// its own records ask for. With `VICTORY_METAL_LEAN_CLAMP=1` the bridge puts
/// the clamp's jobs in another order, those of one record together, for a
/// kernel of their own; without the switch the stock kernel gives the same
/// counts, so a run of each compares the two in the bridge itself. With
/// `VICTORY_METAL_BARRIER_FREE_CHECK=1` as well the stock kernel clamps the
/// same jobs again in the same command buffer, and every record is compared
/// byte for byte (the dispatches are of one group, for the check to look;
/// its counts are the process's, so with it `--test-threads=1`).
#[cfg(victory_dxc_metal)]
#[test]
fn a_clamp_of_single_and_several_records_keeps_each_dispatchs_own() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_clamp_of_single_and_several_records_keeps_each_dispatchs_own";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let pipeline = match m.compute_pipeline(&container) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    const DISPATCHES: usize = 40;
    const RECORDS: usize = 4;
    m.barrier_free(pipeline.handle, 1);
    let check = std::env::var("VICTORY_METAL_BARRIER_FREE_CHECK").is_ok_and(|v| v == "1") && !std::env::var("VICTORY_METAL_AB").is_ok_and(|v| v == "barrier_free");
    // Counters 256 bytes apart, then the counts, then the records, 16 bytes each.
    const COUNTS: usize = 0x4000;
    const ASKED: usize = 0x8000;
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    for round in 0..3usize {
        let words = memory.words();
        words.fill(0);
        let mut want = [0u32; DISPATCHES];
        let mut looked = 0;
        let mut s = Stream::default();
        for (i, want) in want.iter_mut().enumerate() {
            let records = [1, 3, 1, 1, 4, 2, 1][(i + round) % 7];
            looked += records as u64;
            let count = match (i + round) % 5 {
                0 => Some(records as u32),
                1 => Some(0),
                2 => Some(records as u32 - 1),
                _ => None,
            };
            for r in 0..RECORDS {
                let groups = (1 + (i * 7 + r * 3 + round) % 11) as u32;
                // (70000 by 70000 groups are past what a record may ask: it runs none.)
                let wide = (i + r + round) % 9 == 4;
                let at = (ASKED + 16 * (RECORDS * i + r)) / 4;
                words[at..at + 3].copy_from_slice(&if wide { [70000, 70000, 1] } else { [groups, 1, 1] });
                if r < count.map_or(records, |c| c as usize) && !wide {
                    *want += groups;
                }
            }
            words[COUNTS / 4 + i] = count.unwrap_or(0);
            let arguments = (w.gpu + 256 * i as u64).to_le_bytes();
            let what = stream::Indirect::Dispatch { pipeline: pipeline.handle, threads: pipeline.threads, heaps: (0, 0), arguments: &arguments };
            let from = (w.handle, (ASKED + 16 * RECORDS * i) as u64);
            s.indirect(what, from, 16, records as u32, count.map(|_| (w.handle, (COUNTS + 4 * i) as u64)), 1 << 20);
            if i % 13 == 12 {
                s.barrier();
            }
        }
        let before = m.bridge.barrier_free_count();
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let counted: [u32; DISPATCHES] = std::array::from_fn(|i| memory.words()[64 * i]);
        assert_eq!(counted, want, "{name}: groups counted by dispatch, round {round}");
        if check {
            // (The check's count comes from the buffer's completed handler.)
            let mut looks = [0; 2];
            for _ in 0..200 {
                std::thread::sleep(Duration::from_millis(10));
                let after = m.bridge.barrier_free_count();
                looks = [after.checked - before.checked, after.changed - before.changed];
                if looks[0] >= looked {
                    break;
                }
            }
            assert_eq!(looks, [looked, 0], "{name}: records looked at again and those that differ, round {round}");
        }
    }
    m.release(w.handle);
    m.release(pipeline.handle);
}

/// `VICTORY_METAL_ARGS_REUSE`: arguments bound already are not bound again,
/// and every dispatch still has its own. Direct and indirect dispatches count
/// their groups in the page their arguments name: the same page again, another
/// and back, the clamp of ours (which takes the arguments' slot) between, and
/// a second submission. Meant for a run with the switch; without it the same
/// holds.
#[cfg(victory_dxc_metal)]
#[test]
fn a_dispatch_after_one_with_the_same_arguments_has_its_own() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_dispatch_after_one_with_the_same_arguments_has_its_own";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let (first, second) = match (m.compute_pipeline(&container), m.compute_pipeline(&container)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        (a, b) => panic!("pipelines: {:?} {:?}", a.err(), b.err()),
    };
    const PAGE: usize = 0x1_0000;
    const PAGES: usize = 3;
    let memory = Memory::new(PAGE * (PAGES + 1));
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let words = memory.words();
    words.fill(0);
    // Records of the indirect dispatches: `i + 1` groups.
    for i in 0..64 {
        words[PAGES * PAGE / 4 + 4 * i..][..4].copy_from_slice(&[i as u32 + 1, 1, 1, 0]);
    }
    let mut want = [0u32; PAGES];
    for round in 0..2u32 {
        let mut s = Stream::default();
        // (page, indirect, a barrier before it)
        let steps = [
            (0, false, false),
            (0, false, false),
            (1, false, false),
            (1, false, true),
            (0, false, false),
            (0, true, true),
            (0, true, false),
            (2, true, true),
            (2, false, false),
            (0, true, true),
            (0, false, true),
            (1, true, false),
            (1, true, true),
            (1, false, false),
            (2, false, true),
            (2, false, false),
        ];
        for (i, (page, indirect, barrier)) in steps.into_iter().enumerate() {
            if barrier {
                s.barrier();
            }
            let p = if i % 3 == 2 { &second } else { &first };
            let arguments = (w.gpu + (page * PAGE) as u64).to_le_bytes();
            let groups = i as u32 + 1;
            if indirect {
                let what = stream::Indirect::Dispatch { pipeline: p.handle, threads: p.threads, heaps: (0, 0), arguments: &arguments };
                s.indirect(what, (w.handle, (PAGES * PAGE + 16 * i) as u64), 16, 1, None, 1 << 20);
            } else {
                s.dispatch(p.handle, p.threads, (0, 0), &arguments, [groups, 1, 1]);
            }
            want[page] += groups;
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let counted: [u32; PAGES] = std::array::from_fn(|page| memory.words()[page * PAGE / 4]);
        assert_eq!(counted, want, "{name}: groups counted by page after submission {round}");
    }
    for p in [first, second] {
        m.release(p.handle);
    }
    m.release(w.handle);
}

/// As [`a_dispatch_after_one_with_the_same_arguments_has_its_own`], of draws:
/// eight columns, each drawn with the colour its arguments hold, the same as
/// the column before, another, or the one before that; the pass ends in the
/// middle, and the next one's first column has the colour of the last.
#[cfg(victory_dxc_metal)]
#[test]
fn a_draw_after_one_with_the_same_arguments_has_its_own() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "a_draw_after_one_with_the_same_arguments_has_its_own";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let target = m
        .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
        .expect("target");
    let (red, green): ([f32; 4], [f32; 4]) = ([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]);
    let columns = [red, red, green, green, green, red, green, red];
    const PASS_ENDS_AFTER: usize = 4;
    let mut s = Stream::default();
    for (i, colour) in columns.iter().enumerate() {
        if i == 0 || i == PASS_ENDS_AFTER {
            if i != 0 {
                s.end_pass();
            }
            // (1 clears, 0 keeps what is there.)
            let attachment = stream::Attachment { texture: target.handle, load: u8::from(i == 0), ..Default::default() };
            s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
            s.render_pipeline(pipeline.handle, 0);
            s.raster(0, 0, 0, [0.0; 3], 0);
            s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
        }
        s.scissors(&[[8 * i as u32, 0, 8, 64]]);
        let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
        s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
        s.draw(3, 0, 3, 1, 0);
    }
    s.end_pass();
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    let mut pixels = vec![0u8; 64 * 64 * 4];
    m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
    let got: [[u8; 4]; 8] = std::array::from_fn(|i| pixels[4 * (8 * i + 4)..][..4].try_into().unwrap());
    assert_eq!(got, columns.map(|c| c.map(|v| (v * 255.0) as u8)), "{name}: the columns' colours");
    for h in [target.handle, pipeline.handle] {
        m.release(h);
    }
}

/// Each indirect dispatch's records are clamped into the command buffer's
/// scratch just before it runs; it must run what the clamp wrote, not what
/// the scratch held. 64 indirect dispatches a submit, a barrier apart (one
/// clamp each), of 1..=64 groups, then of twice that: the second submit
/// reuses the first's scratch, so a dispatch that read its arguments ahead
/// of its clamp runs the first submit's (or none) and the count is off. The
/// bridge's split (or, with VICTORY_METAL_CLAMP_NO_SPLIT=1, its barrier)
/// orders them; run the suite under both, and VICTORY_METAL_SERIAL_COMPUTE=0.
#[cfg(victory_dxc_metal)]
#[test]
fn clamped_indirect_dispatches_read_this_submits_records() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "clamped_indirect_dispatches_read_this_submits_records";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let container = with_root_signature(COUNT, &layout.serialize()).expect("container");
    let pipeline = match m.compute_pipeline(&container) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    const DISPATCHES: u32 = 64;
    const RECORDS: usize = 0x1000;
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let counter = (w.gpu + 0x200).to_le_bytes();
    for round in 0..8u32 {
        let scale = 1 + round % 2;
        let words = memory.words();
        for i in 0..DISPATCHES as usize {
            words[RECORDS / 4 + i * 4..RECORDS / 4 + i * 4 + 3].copy_from_slice(&[scale * (i as u32 + 1), 1, 1]);
        }
        words[0x200 / 4] = 0;
        let mut s = Stream::default();
        for i in 0..u64::from(DISPATCHES) {
            let what = stream::Indirect::Dispatch { pipeline: pipeline.handle, threads: pipeline.threads, heaps: (0, 0), arguments: &counter };
            s.indirect(what, (w.handle, RECORDS as u64 + 16 * i), 16, 1, None, 1 << 20);
            s.barrier();
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let want = scale * DISPATCHES * (DISPATCHES + 1) / 2;
        assert_eq!(memory.words()[0x200 / 4], want, "round {round}: groups that ran");
    }
    m.release(w.handle);
    m.release(pipeline.handle);
}

#[cfg(victory_dxc_metal)]
const DRAW_FOUR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-draw-four.dxil"));

/// mac: what a render target's `MTLTextureUsage` costs a pass that loads and
/// stores it, on this GPU: Apple GPUs compress a texture losslessly only
/// when its usage has neither shader write nor pixel format views, and the
/// backend gives render targets both (`metal::texture::make`). Passes of
/// 1280x720 into four private RGBA16Float targets, each loaded, drawn over
/// whole (draw-test.hlsl's ps_four) and stored, 200 to a command buffer,
/// timed from commit to completion; usage render target and shader read
/// alone, with pixel format views, with shader write, with both. Flat
/// colour is the best case for compression, noise the worst. A measurement,
/// so ignored: `tools/macos/test-wine.sh -p victory-gpu render_target_usage_costs
/// -- --ignored --nocapture`.
#[cfg(victory_dxc_metal)]
#[test]
#[ignore = "a measurement of this GPU, not a check"]
fn render_target_usage_costs() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "render_target_usage_costs";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_FOUR, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA16_FLOAT: u64 = 115;
    const PRIVATE: u64 = 2;
    const TRIANGLE: u64 = 3;
    const PASSES: usize = 200;
    const ROUNDS: usize = 3;
    let (width, height) = (1280u32, 720u32);
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    for i in 0..4 {
        targets.colors[i] = RGBA16_FLOAT;
        targets.blend[i] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    }
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    // MTLTextureUsage: shader read 1, shader write 2, render target 4, pixel format view 0x10.
    let usages: [(&str, u64); 4] = [("RT|SR", 1 | 4), ("+PFV", 1 | 4 | 0x10), ("+SW", 1 | 2 | 4), ("both", 1 | 2 | 4 | 0x10)];
    let sets: Vec<[Handle; 4]> = usages
        .iter()
        .map(|&(_, usage)| {
            [0; 4].map(|_| {
                m.texture(TextureArgs {
                    kind: 2,
                    format: RGBA16_FLOAT,
                    width: u64::from(width),
                    height: u64::from(height),
                    usage,
                    storage: PRIVATE,
                    ..Default::default()
                })
                .expect("target")
                .handle
            })
        })
        .collect();
    // One command buffer of `passes` passes over `set`; `load` 0 loads, 1 clears.
    let run = |set: &[Handle; 4], colour: [f32; 4], load: u8, passes: usize| -> Duration {
        let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
        let mut s = Stream::default();
        for _ in 0..passes {
            let colors = set.map(|texture| (stream::Attachment { texture, load, ..Default::default() }, [0.0; 4]));
            s.pass(&colors, None, None, (width, height), 1, 1);
            s.render_pipeline(pipeline.handle, 0);
            s.raster(0, 0, 0, [0.0; 3], 0);
            s.viewports(&[[0.0, 0.0, width as f32, height as f32, 0.0, 1.0]]);
            s.scissors(&[[0, 0, width, height]]);
            s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
            s.draw(TRIANGLE, 0, 3, 1, 0);
            s.end_pass();
        }
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        let start = Instant::now();
        assert!(m.wait(serial, Duration::from_secs(30)) >= serial, "the GPU did not finish");
        let took = start.elapsed();
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        took
    };
    for (content, colour) in [("flat", [0.25f32, 0.5, 0.125, 0.0]), ("noise", [1.0f32, 0.0, 0.0, 1.0])] {
        let mut best = [Duration::MAX; 4];
        for set in &sets {
            run(set, colour, 1, 1);
            run(set, colour, 0, 20);
        }
        for round in 0..ROUNDS {
            for i in 0..sets.len() {
                // Each round in another order, so a drift of the clock or the heat falls on all.
                let v = (i + round) % sets.len();
                best[v] = best[v].min(run(&sets[v], colour, 0, PASSES));
            }
        }
        let line: Vec<String> = usages
            .iter()
            .zip(best)
            .map(|(&(label, _), d)| format!("{label} {:.1} us/pass", d.as_secs_f64() * 1e6 / PASSES as f64))
            .collect();
        println!("render target usage, {width}x{height} x4 RGBA16Float load+draw+store, {content}: {}", line.join(", "));
    }
    for set in &sets {
        for &t in set {
            m.release(t);
        }
    }
    m.release(pipeline.handle);
}

/// `Metal::promote` (`promote_texture`): every level and slice of the old
/// texture lands in the new one (a 2D array, a cube's six faces, a 3D
/// texture's depth at each level), and a stream recorded before the
/// promotion and submitted after it writes the new texture where it names
/// the old one or a view of it. Textures of different shapes are refused.
#[test]
fn a_promoted_texture_keeps_its_texels_and_takes_over_its_handles() {
    let Some(m) = bridge("a_promoted_texture_keeps_its_texels_and_takes_over_its_handles") else { return };
    const RGBA8: u64 = 70;
    const PRIVATE: u64 = 2;
    const STRIDE: u64 = 0x8000;
    let up = Memory::new(1 << 20);
    let down = Memory::new(1 << 20);
    let up_w = m.wrap(up.at, up.len).expect("wrap");
    let down_w = m.wrap(down.at, down.len).expect("wrap");
    // (MTLTextureType, width, height, depth, array length, levels, slices to copy)
    for (kind, width, height, depth, layers, levels, slices) in
        [(3u64, 64u32, 32u32, 1u32, 3u32, 3u32, 3u32), (5, 32, 32, 1, 1, 2, 6), (7, 32, 16, 8, 1, 3, 1)]
    {
        let make = |usage: u64| {
            m.texture(TextureArgs {
                kind,
                format: RGBA8,
                width: u64::from(width),
                height: u64::from(height),
                depth: u64::from(depth),
                layers: u64::from(layers),
                levels: u64::from(levels),
                usage,
                storage: PRIVATE,
                ..Default::default()
            })
            .expect("texture")
        };
        let (old, new) = (make(1 | 4), make(1 | 2 | 4 | 0x10));
        let size = |level: u32| {
            let d = if kind == 7 { (depth >> level).max(1) } else { 1 };
            [(width >> level).max(1), (height >> level).max(1), d]
        };
        let mut subresources = Vec::new();
        for level in 0..levels {
            for slice in 0..slices {
                subresources.push((level, slice));
            }
        }
        let mut s = Stream::default();
        for (i, &(level, slice)) in subresources.iter().enumerate() {
            let [w, h, d] = size(level);
            let bytes = (w * h * d * 4) as usize;
            let at = i * STRIDE as usize;
            up.bytes()[at..at + bytes].fill(1 + (level * 16 + slice) as u8);
            s.upload(up_w.handle, i as u64 * STRIDE, u64::from(w) * 4, u64::from(w * h) * 4, old.handle, level, slice, [0; 3], [w, h, d]);
        }
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        // A view of level 1, slice 1 of the 2D array, and the same of the new texture.
        let views = (kind == 3).then(|| {
            let view = |texture: Handle| {
                m.texture_view(ViewArgs { texture, format: RGBA8, kind: 2, level: 1, levels: 1, slice: 1, slices: 1, ..Default::default() })
                    .expect("view")
            };
            (view(old.handle), view(new.handle))
        });
        // Recorded before the promotion, submitted after it: writes through the old handles.
        let late = 0x7_0000u64;
        up.bytes()[late as usize..late as usize + 0x2000].fill(0xee);
        let mut before = Stream::default();
        match views {
            Some((ov, _)) => before.upload(up_w.handle, late, 32 * 4, 32 * 16 * 4, ov.handle, 0, 0, [0; 3], [32, 16, 1]),
            None => before.upload(up_w.handle, late, 4, 4, old.handle, 0, 0, [0; 3], [1, 1, 1]),
        }
        let mut pairs = vec![[old.handle, new.handle]];
        if let Some((ov, nv)) = views {
            pairs.push([ov.handle, nv.handle]);
        }
        let promoted = m.promote(old.handle, new.handle, &pairs).expect("promote");
        assert!(m.wait(promoted, Duration::from_secs(5)) >= promoted, "the GPU did not finish the copy");
        let serial = m.submit(&mut before).expect("submit");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        let mut s = Stream::default();
        for (i, &(level, slice)) in subresources.iter().enumerate() {
            let [w, h, d] = size(level);
            s.download(new.handle, level, slice, [0; 3], [w, h, d], down_w.handle, i as u64 * STRIDE, u64::from(w) * 4, u64::from(w * h) * 4);
        }
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        for (i, &(level, slice)) in subresources.iter().enumerate() {
            let [w, h, d] = size(level);
            let at = i * STRIDE as usize;
            let got = &down.bytes()[at..at + (w * h * d * 4) as usize];
            let want = 1 + (level * 16 + slice) as u8;
            let late_here = match views {
                Some(_) => (level, slice) == (1, 1),
                None => (level, slice) == (0, 0),
            };
            if late_here {
                assert_eq!(got[0], 0xee, "kind {kind}: the late write through the old handle missed the new texture");
                if views.is_some() {
                    assert!(got.iter().all(|&b| b == 0xee), "kind {kind}: the late write is partial");
                }
                assert!(got[4..].iter().all(|&b| b == want) || views.is_some(), "kind {kind}: level {level} slice {slice}");
            } else {
                assert!(got.iter().all(|&b| b == want), "kind {kind}: level {level} slice {slice} was not copied: {:x?}", &got[..8]);
            }
        }
        if let Some((ov, nv)) = views {
            m.release(ov.handle);
            m.release(nv.handle);
        }
        m.release(old.handle);
        m.release(new.handle);
    }
    // Shapes that differ are refused, and nothing is remapped.
    let a = m.texture(TextureArgs { kind: 2, format: RGBA8, width: 16, height: 16, usage: 1 | 4, storage: PRIVATE, ..Default::default() }).expect("texture");
    let b = m.texture(TextureArgs { kind: 2, format: RGBA8, width: 32, height: 16, usage: 1 | 2 | 4, storage: PRIVATE, ..Default::default() }).expect("texture");
    assert!(m.promote(a.handle, b.handle, &[[a.handle, b.handle]]).is_err(), "textures of two shapes were promoted");
    m.release(a.handle);
    m.release(b.handle);
    m.release(up_w.handle);
    m.release(down_w.handle);
}

/// Indirect draws, clamped before their render pass: records of
/// draw-test.hlsl's triangle blended additively, so the target shows how
/// many ran: 2 of 4 by their count, then 3 indexed ones of 4.
#[cfg(victory_dxc_metal)]
#[test]
fn indirect_draws_run_their_records_up_to_the_count() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "indirect_draws_run_their_records_up_to_the_count";
    let Some(m) = bridge(name) else { return };
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    // One, one, add: each draw adds the colour.
    targets.blend[0] = blend_word(true, [1, 1, 0], [1, 1, 0], 15);
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let words = memory.words();
    for i in 0..4 {
        // Draws 16 bytes apart; indexed draws 20 bytes apart from 0x100.
        words[i * 4..i * 4 + 4].copy_from_slice(&[3, 1, 0, 0]);
        words[0x100 / 4 + i * 5..0x100 / 4 + i * 5 + 5].copy_from_slice(&[3, 1, 0, 0, 0]);
    }
    words[0x300 / 4] = 2;
    words[0x304 / 4] = 3;
    // The indices, 16-bit, at 0x400.
    memory.bytes()[0x400..0x406].copy_from_slice(&[0, 0, 1, 0, 2, 0]);
    let colour = [0.125f32, 0.25, 0.0625, 0.25];
    let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
    for (indexed, want) in [(false, [64u8, 128, 32, 128]), (true, [96, 191, 48, 191])] {
        let target = m
            .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
            .expect("target");
        let mut s = Stream::default();
        let attachment = stream::Attachment { texture: target.handle, load: 1, ..Default::default() };
        s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
        s.render_pipeline(pipeline.handle, 0);
        s.raster(0, 0, 0, [0.0; 3], 0);
        s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
        s.scissors(&[[0, 0, 64, 64]]);
        s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
        const TRIANGLE: u64 = 3;
        if indexed {
            let what = stream::Indirect::Indexed { primitive: TRIANGLE, wide: false, index: (w.handle, 0x400) };
            s.indirect(what, (w.handle, 0x100), 20, 4, Some((w.handle, 0x304)), 1 << 20);
        } else {
            s.indirect(stream::Indirect::Draw { primitive: TRIANGLE }, (w.handle, 0), 16, 4, Some((w.handle, 0x300)), 1 << 20);
        }
        s.end_pass();
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let mut pixels = vec![0u8; 64 * 64 * 4];
        m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
        let wrong = pixels.chunks(4).filter(|p| p.iter().zip(want).any(|(&a, b)| a.abs_diff(b) > 1)).count();
        assert_eq!(wrong, 0, "indexed {indexed}: {wrong} of 4096 pixels are not {want:?}; the first is {:?}", &pixels[..4]);
        m.release(target.handle);
    }
    m.release(w.handle);
    m.release(pipeline.handle);
}

/// The title's GPU heaps are physical pages the runtime maps one 64 KiB
/// view of a section at a time into a placeholder (`xmem::map`). Whether
/// Metal takes one wrap over two such views side by side, and the GPU reads
/// both through it: if so, a run of mapped pages can be one GPU range.
#[test]
fn two_adjacent_mapped_views_are_one_wrap() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MEM_PRESERVE_PLACEHOLDER, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE_PLACEHOLDER, MEMORY_MAPPED_VIEW_ADDRESS,
        MapViewOfFile3, PAGE_NOACCESS, SEC_COMMIT, UnmapViewOfFile2, VirtualAlloc2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let Some(m) = bridge("two_adjacent_mapped_views_are_one_wrap") else { return };
    const PAGE: usize = 64 << 10;
    // SAFETY: a section, a placeholder split in two, a view in each half;
    // all ours.
    let (section, base) = unsafe {
        let section = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE | SEC_COMMIT, 0, (2 * PAGE) as u32, std::ptr::null());
        assert!(!section.is_null());
        let base = VirtualAlloc2(GetCurrentProcess(), std::ptr::null(), 2 * PAGE, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, std::ptr::null_mut(), 0);
        assert!(!base.is_null());
        VirtualFree(base, PAGE, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER);
        for k in 0..2 {
            let view = MapViewOfFile3(section, GetCurrentProcess(), base.cast::<u8>().add(k * PAGE).cast(), (k * PAGE) as u64, PAGE, MEM_REPLACE_PLACEHOLDER, PAGE_READWRITE, std::ptr::null_mut(), 0);
            assert_eq!(view.Value, base.cast::<u8>().add(k * PAGE).cast(), "view {k}");
        }
        (section, base.cast::<u8>())
    };
    // SAFETY: both views, mapped read-write.
    let words = unsafe { std::slice::from_raw_parts_mut(base.cast::<u32>(), 2 * PAGE / 4) };
    for (i, w) in words.iter_mut().enumerate() {
        *w = i as u32 ^ 0x5a5a_0000;
    }
    let one = m.wrap(base, 2 * PAGE);
    println!("one wrap over two mapped views: {}", if one.is_some() { "taken" } else { "refused" });
    if let Some(w) = one {
        // The GPU copies the last 4 KiB of each view into memory of ours.
        let out = Memory::new(PAGE);
        let o = m.wrap(out.at, out.len).expect("wrap the output");
        let mut s = Stream::default();
        s.copy((w.handle, (PAGE - 4096) as u64), (o.handle, 0), 4096);
        s.copy((w.handle, (2 * PAGE - 4096) as u64), (o.handle, 4096), 4096);
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial);
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let got = out.words();
        let first = (PAGE - 4096) / 4;
        let second = (2 * PAGE - 4096) / 4;
        assert!((0..1024).all(|i| got[i] == words[first + i]), "the first view through the wrap");
        assert!((0..1024).all(|i| got[1024 + i] == words[second + i]), "the second view through the wrap");
        m.release(o.handle);
        m.release(w.handle);
    }
    // As the backend wraps them, a wrap per view; a range across both
    // takes a span over the two.
    for k in 0..2 {
        // SAFETY: inside our two views.
        memory::wrap(unsafe { base.add(k * PAGE) } as usize, PAGE);
    }
    let across = memory::translate(base as u64 + PAGE as u64 - 64, 128).expect("a span");
    assert!(across.left >= PAGE + 64, "the span holds both views: {} bytes left", across.left);
    memory::unwrap(base as usize, 2 * PAGE);
    // SAFETY: our views and placeholder, no longer used.
    unsafe {
        for k in 0..2 {
            UnmapViewOfFile2(GetCurrentProcess(), MEMORY_MAPPED_VIEW_ADDRESS { Value: base.add(k * PAGE).cast() }, MEM_PRESERVE_PLACEHOLDER);
        }
        VirtualFree(base.cast(), 0, MEM_RELEASE);
        windows_sys::Win32::Foundation::CloseHandle(section);
    }
    assert!(one.is_some(), "Metal refused one wrap over two adjacent mapped views");
}

/// As [`two_adjacent_mapped_views_are_one_wrap`], with the views mapping
/// the section's pages out of order (page 1, then page 0), as the title
/// maps physical pages: one wrap over both must read each view's own page.
#[test]
fn a_wrap_over_views_of_pages_out_of_order_reads_each_page() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MEM_PRESERVE_PLACEHOLDER, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE_PLACEHOLDER, MEMORY_MAPPED_VIEW_ADDRESS,
        MapViewOfFile3, PAGE_NOACCESS, SEC_COMMIT, UnmapViewOfFile2, VirtualAlloc2,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let Some(m) = bridge("a_wrap_over_views_of_pages_out_of_order_reads_each_page") else { return };
    const PAGE: usize = 64 << 10;
    // SAFETY: a section of two pages; a placeholder split in two; view k
    // shows section page 1 - k.
    let (section, base) = unsafe {
        let section = CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE | SEC_COMMIT, 0, (2 * PAGE) as u32, std::ptr::null());
        assert!(!section.is_null());
        let base = VirtualAlloc2(GetCurrentProcess(), std::ptr::null(), 2 * PAGE, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, std::ptr::null_mut(), 0);
        assert!(!base.is_null());
        VirtualFree(base, PAGE, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER);
        for k in 0..2 {
            let view = MapViewOfFile3(section, GetCurrentProcess(), base.cast::<u8>().add(k * PAGE).cast(), ((1 - k) * PAGE) as u64, PAGE, MEM_REPLACE_PLACEHOLDER, PAGE_READWRITE, std::ptr::null_mut(), 0);
            assert_eq!(view.Value, base.cast::<u8>().add(k * PAGE).cast(), "view {k}");
        }
        (section, base.cast::<u8>())
    };
    // SAFETY: both views, mapped read-write: view 0 holds 0xa..., view 1 0xb....
    let words = unsafe { std::slice::from_raw_parts_mut(base.cast::<u32>(), 2 * PAGE / 4) };
    for (i, w) in words.iter_mut().enumerate() {
        *w = if i < PAGE / 4 { 0xa000_0000 } else { 0xb000_0000 } | i as u32;
    }
    let w = m.wrap(base, 2 * PAGE).expect("one wrap over both views");
    let out = Memory::new(PAGE);
    let o = m.wrap(out.at, out.len).expect("wrap the output");
    let mut s = Stream::default();
    s.copy((w.handle, 0), (o.handle, 0), 4096);
    s.copy((w.handle, PAGE as u64), (o.handle, 4096), 4096);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial);
    assert_eq!(m.errors(), 0);
    let got = out.words();
    let (first, second) = (got[0], got[1024]);
    m.release(o.handle);
    m.release(w.handle);
    // SAFETY: our views and placeholder, no longer used.
    unsafe {
        for k in 0..2 {
            UnmapViewOfFile2(GetCurrentProcess(), MEMORY_MAPPED_VIEW_ADDRESS { Value: base.add(k * PAGE).cast() }, MEM_PRESERVE_PLACEHOLDER);
        }
        VirtualFree(base.cast(), 0, MEM_RELEASE);
        windows_sys::Win32::Foundation::CloseHandle(section);
    }
    println!("first view read {first:#x}, second view read {second:#x}");
    assert_eq!(first, 0xa000_0000, "the first view's page through the wrap");
    assert_eq!(second, 0xb000_0000 | (PAGE / 4) as u32, "the second view's page through the wrap");
}

/// Title memory is reserved in large blocks and committed in parts. Metal
/// refuses a no-copy wrap over a reservation only partly committed (Wine
/// maps the rest with no access), which is why `memory` wraps each commit
/// on its own. If this starts to pass a wrap, whole reservations could be
/// wrapped instead. With `VICTORY_METAL_WRITABLE_ALIAS=1` in the shell's
/// environment (the bridge reads that one) Metal is handed another address
/// of the range, and may take it: only the committed part is asked for then.
#[test]
fn a_partly_committed_reservation_cannot_be_wrapped() {
    let Some(m) = bridge("a_partly_committed_reservation_cannot_be_wrapped") else { return };
    const LEN: usize = 4 << 20;
    // SAFETY: a fresh reservation of our own; its first MiB committed.
    let base = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE, PAGE_READWRITE) }.cast::<u8>();
    assert!(!base.is_null());
    // SAFETY: inside our reservation.
    assert!(!unsafe { VirtualAlloc(base.cast(), 1 << 20, MEM_COMMIT, PAGE_READWRITE) }.is_null());
    let wrapped = m.wrap(base, LEN);
    if let Some(w) = wrapped {
        m.release(w.handle);
    }
    // The committed part alone can be wrapped.
    let part = m.wrap(base, 1 << 20).expect("the committed MiB");
    m.release(part.handle);
    // SAFETY: our reservation, no longer used.
    unsafe { VirtualFree(base.cast(), 0, MEM_RELEASE) };
    let alias = std::env::var("VICTORY_METAL_WRITABLE_ALIAS").is_ok_and(|v| v == "1");
    println!("a partly committed reservation: wrapped {}, through an alias {alias}", wrapped.is_some());
    assert!(alias || wrapped.is_none(), "Metal now wraps a partly committed reservation: whole reservations can be wrapped");
}

/// A title texture the title wrote itself is detiled into staging memory
/// and copied into its Metal texture; it is uploaded again only after its
/// memory changes, and at most once a frame.
#[test]
fn a_title_written_texture_is_uploaded_once_and_again_when_it_changes() {
    let Some(m) = bridge("a_title_written_texture_is_uploaded_once_and_again_when_it_changes") else { return };
    const RGBA8_UNORM: u32 = 28;
    let resource = crate::resource::test_texture(64, 64, RGBA8_UNORM, 1);
    let (memory, _) = crate::resource::texture_memory(resource).expect("title memory");
    // SAFETY: the texture's 64 x 64 x 4 bytes, linear.
    let texels = unsafe { std::slice::from_raw_parts_mut(memory.cast_mut(), 64 * 64 * 4) };
    for (i, b) in texels.iter_mut().enumerate() {
        *b = (i * 7 % 251) as u8;
    }
    let t = texture::texture(resource).expect("Metal texture");
    assert!(!t.target);
    let read_back = |t: &texture::MetalTexture, frame: u64| -> (bool, Vec<u8>) {
        let out = Memory::new(1 << 16);
        let w = m.wrap(out.at, out.len).unwrap();
        let mut s = Stream::default();
        let staging = t.refresh(frame, &mut s);
        s.download(t.handle, 0, 0, [0; 3], [64, 64, 1], w.handle, 0, 256, 256 * 64);
        let serial = m.submit(&mut s).expect("submit");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial);
        drop(staging);
        let bytes = out.bytes()[..64 * 64 * 4].to_vec();
        m.release(w.handle);
        (s.commands() > 1, bytes)
    };
    let (uploaded, bytes) = read_back(&t, 1);
    assert!(uploaded, "the first use uploads");
    assert_eq!(bytes, texels.to_vec(), "the Metal texture holds the title's texels");
    assert_eq!(m.errors(), 0);
    let (again, _) = read_back(&t, 1);
    assert!(!again, "once a frame");
    let (unchanged, _) = read_back(&t, 2);
    assert!(!unchanged, "not again while the memory is the same");
    texels[256] ^= 0xff;
    let (changed, bytes) = read_back(&t, 3);
    assert!(changed, "again once the memory changed");
    assert_eq!(bytes, texels.to_vec());
}

/// Wine implements `MEM_WRITE_WATCH` by mapping untouched pages Mach
/// `VM_PROT_READ` even though `VirtualQuery` reports `PAGE_READWRITE`.
/// Wrapping them without lifting Mach `VM_PROT_WRITE` faults on GPU stores;
/// `m.wrap` must open them so untouched write-watch pages accept GPU writes.
#[test]
fn wrap_opens_write_watch_pages_for_gpu_writes() {
    let Some(m) = bridge("wrap_opens_write_watch_pages_for_gpu_writes") else { return };
    const MEM_WRITE_WATCH: u32 = 0x0020_0000;
    const LEN: usize = 4 << 16;
    // SAFETY: fresh untouched write-watch allocation we own and release below.
    let base = unsafe { VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) }.cast::<u8>();
    assert!(!base.is_null());
    // Do NOT touch `base` from the CPU before wrapping!
    let w = m.wrap(base, LEN).expect("wrap write-watch allocation");
    let errors_before = m.errors();
    let mut s = Stream::default();
    s.fill(w.handle, 2 << 16, 1 << 16, 0x5a);
    let serial = m.submit(&mut s).expect("submit fill");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), errors_before, "GPU write to untouched write-watch page must not error");
    // SAFETY: GPU finished writing page 2.
    let written = unsafe { std::slice::from_raw_parts(base.add(2 << 16), 1 << 16) };
    assert!(written.iter().all(|&b| b == 0x5a), "expected 0x5a across filled page, got {:?}", &written[..8]);
    m.release(w.handle);
    // SAFETY: ours, no longer used.
    unsafe { VirtualFree(base.cast(), 0, MEM_RELEASE) };
}

/// `VICTORY_METAL_PASS_HOIST`'s group (`ph_group`, not yet used by the
/// encoding), over streams made up for it: a group takes the passes after
/// its first that continue the one before (the same targets, no clear),
/// prep of ours (indirect draws) allowed, up to the last with prep; a pass
/// that does not continue, a barrier of the title's with `barriers` 1, the
/// ring's limit and a pass of rectangle expansions end it. Needs the bridge
/// alone (no GPU work).
#[test]
fn a_pass_hoist_group_takes_the_passes_its_rules_allow() {
    use crate::metal::bridge::PhTest;
    use stream::{Attachment, Indirect};
    let name = "a_pass_hoist_group_takes_the_passes_its_rules_allow";
    let Some(m) = bridge(name) else { return };
    // A pass on target `texture` (`clear`: it clears it), with `draw`'s commands in it.
    #[derive(Clone, Copy, PartialEq)]
    enum In {
        Direct,
        Indirect,
        Rects,
    }
    let pass = |s: &mut Stream, texture: Handle, clear: bool, what: In| {
        let target = Attachment { texture, load: u8::from(clear), ..Default::default() };
        s.pass(&[(target, [0.0; 4])], None, None, (64, 64), 1, 1);
        match what {
            In::Direct => s.draw(3, 0, 3, 1, 0),
            In::Indirect => s.indirect(Indirect::Draw { primitive: 3 }, (0x2000, 0), 16, 1, None, 1),
            In::Rects => s.expand_rects_indirect(0, 0x2000, 0, 16, 3, 1, None, &[]),
        }
        s.end_pass();
    };
    // The words of the stream, the K_PASS words in order, and the group from the first.
    let group = |s: &mut Stream, first_prep: bool, barriers: u64, pass_max: u64| -> (Vec<u64>, PhTest) {
        let words = s.sealed().to_vec();
        let mut passes = Vec::new();
        let mut at = 0;
        while at < words.len() {
            let (kind, len) = (words[at] & 0xffff, (words[at] >> 16) & 0xffff);
            if kind == 5 {
                passes.push(at as u64);
            }
            at += len.max(1) as usize;
        }
        let a = PhTest { pass: passes[0], level: 1, first_prep: u64::from(first_prep), barriers, pass_max, ring: 1000, ..Default::default() };
        (passes, m.bridge.ph_test(&words, a))
    };
    const T: Handle = 0x1000;
    const U: Handle = 0x1100;
    let (stream, not_continued, barrier, limit, rects) = (0, 1, 2, 3, 4);
    let made = |passes: &[(Handle, bool, In)], barrier_before: Option<usize>| {
        let mut s = Stream::default();
        for (i, &(texture, clear, what)) in passes.iter().enumerate() {
            if barrier_before == Some(i) {
                s.barrier();
            }
            pass(&mut s, texture, clear, what);
        }
        s
    };
    // One pass alone: no group.
    let (_, g) = group(&mut made(&[(T, true, In::Indirect)], None), true, 1, 100);
    assert_eq!((g.end, g.passes, g.hoisted, g.why), (0, 0, 0, stream), "one pass");
    // Three passes with prep, then one on another target: the two after the first.
    let three = [(T, true, In::Indirect), (T, false, In::Indirect), (T, false, In::Indirect), (U, false, In::Direct)];
    let (p, g) = group(&mut made(&three, None), true, 1, 50);
    assert_eq!((g.end, g.passes, g.hoisted, g.why), (p[2], 2, 2, not_continued), "a group of three");
    // A pass without prep in between is taken, and one after the last with prep is not of the group.
    let between = [(T, true, In::Indirect), (T, false, In::Direct), (T, false, In::Indirect), (T, false, In::Direct)];
    let (p, g) = group(&mut made(&between, None), true, 1, 100);
    assert_eq!((g.end, g.passes, g.hoisted, g.why), (p[2], 2, 1, stream), "a pass without prep between");
    // A pass that clears its target does not continue.
    let clears = [(T, true, In::Indirect), (T, true, In::Indirect)];
    let (_, g) = group(&mut made(&clears, None), true, 1, 100);
    assert_eq!((g.end, g.why), (0, not_continued), "a clear");
    // The title's barrier before the second pass: the group ends there with `barriers` 1, goes on with 2.
    let two = [(T, true, In::Indirect), (T, false, In::Indirect)];
    let (p, g1) = group(&mut made(&two, Some(1)), true, 1, 100);
    let (_, g2) = group(&mut made(&two, Some(1)), true, 2, 100);
    assert_eq!((g1.end, g1.why, g2.end, g2.why), (0, barrier, p[1], stream), "a barrier between");
    // The ring's limit, a quarter of 1000: passes with prep (the first's own too) times the largest pass; nothing
    // while the largest pass is not known.
    let (p, g) = group(&mut made(&three, None), true, 1, 100);
    assert_eq!((g.end, g.hoisted, g.why), (p[1], 1, limit), "three of 100 with the first's own are 300: over 250");
    let (p, g) = group(&mut made(&three, None), false, 1, 120);
    assert_eq!((g.end, g.hoisted, g.why), (p[2], 2, not_continued), "two of 120 after a first without prep: 240");
    let (p, g) = group(&mut made(&three, None), true, 1, 120);
    assert_eq!((g.end, g.hoisted, g.why), (p[1], 1, limit), "with the first's own: 360 over 250 at the third");
    let (_, g) = group(&mut made(&three, None), true, 1, 0);
    assert_eq!((g.end, g.why), (0, limit), "the largest pass not known yet");
    // A pass of rectangle expansions ends it.
    let with_rects = [(T, true, In::Indirect), (T, false, In::Indirect), (T, false, In::Rects)];
    let (p, g) = group(&mut made(&with_rects, None), true, 1, 100);
    assert_eq!((g.end, g.hoisted, g.why), (p[1], 1, rects), "rectangle expansions");
}

/// `VICTORY_METAL_PASS_HOIST` on the GPU (series 6, C3): three render passes
/// on one target, the first clearing it, an indirect draw each (clamped
/// before its pass) of draw-test.hlsl's triangle adding its colour, with the
/// title's barrier before the third or without. The target is the three
/// colours' sum whatever the switches: no draw lost its clamped record. With
/// the switch acting (`VICTORY_METAL_PASS_HOIST=1` or `=2`,
/// `VICTORY_METAL_MERGE_PASSES`, `VICTORY_METAL_RR_FRAG_WAIT=3`, no
/// `VICTORY_MERGE_DRAWS`, `VICTORY_METAL_AB` not `hoist`), the counts since
/// the start say the group the first pass made and the passes the encoding
/// took into its encoder: the two after it; with the barrier, at `=1` the
/// second alone (the third begins an encoder of its own and no group), at
/// `=2` both.
#[cfg(victory_dxc_metal)]
#[test]
fn passes_whose_prep_their_groups_first_pass_made_draw_as_without_it() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let name = "passes_whose_prep_their_groups_first_pass_made_draw_as_without_it";
    let Some(m) = bridge(name) else { return };
    let env = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string());
    let level = match env("VICTORY_METAL_PASS_HOIST").as_deref() {
        Some("1") => 1,
        Some("2") => 2,
        _ => 0,
    };
    let acts = level > 0
        && matches!(env("VICTORY_METAL_MERGE_PASSES").as_deref(), Some("1" | "2"))
        && env("VICTORY_METAL_RR_FRAG_WAIT").is_some_and(|v| v.parse::<i32>().is_ok_and(|n| n >= 3))
        && env("VICTORY_MERGE_DRAWS").as_deref() != Some("1")
        && env("VICTORY_METAL_AB").as_deref() != Some("hoist");
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::Pixel }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    let vertex = with_root_signature(DRAW_VS, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
    let pixel = with_root_signature(DRAW_PS, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    // One, one, add: each draw adds its colour.
    targets.blend[0] = blend_word(true, [1, 1, 0], [1, 1, 0], 15);
    let pipeline = match m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]) {
        Ok(p) => p,
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            return;
        }
        Err(e) => panic!("pipeline: {e}"),
    };
    let memory = Memory::new(1 << 16);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    // A record a pass, 16 bytes apart: three vertices, one instance.
    for i in 0..3 {
        memory.words()[i * 4..i * 4 + 4].copy_from_slice(&[3, 1, 0, 0]);
    }
    const COLOURS: [[f32; 4]; 3] = [[0.125, 0.0, 0.0, 0.25], [0.0, 0.25, 0.0, 0.25], [0.0, 0.0, 0.5, 0.25]];
    let want = [32u8, 64, 128, 191];
    println!("{name}: VICTORY_METAL_PASS_HOIST {level}, acting {acts}");
    // A barrier before the third pass; or (`closed`) a clear of a buffer at the second pass's end, which opens a
    // compute encoder and so closes the render encoder inside the group (the review): the third pass makes its
    // prep again, counted, and draws the same.
    for (barrier, closed) in [(false, false), (true, false), (false, true)] {
        let target = m
            .texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: 64, height: 64, usage: 1 | 4, storage: 0, ..Default::default() })
            .expect("target");
        let mut s = Stream::default();
        for (i, colour) in COLOURS.iter().enumerate() {
            if barrier && i == 2 {
                s.barrier();
            }
            let attachment = stream::Attachment { texture: target.handle, load: u8::from(i == 0), ..Default::default() };
            s.pass(&[(attachment, [0.0; 4])], None, None, (64, 64), 1, 1);
            s.render_pipeline(pipeline.handle, 0);
            s.raster(0, 0, 0, [0.0; 3], 0);
            s.viewports(&[[0.0, 0.0, 64.0, 64.0, 0.0, 1.0]]);
            s.scissors(&[[0, 0, 64, 64]]);
            let arguments: Vec<u8> = colour.iter().flat_map(|c| c.to_le_bytes()).collect();
            s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
            const TRIANGLE: u64 = 3;
            s.indirect(stream::Indirect::Draw { primitive: TRIANGLE }, (w.handle, 16 * i as u64), 16, 1, None, 1 << 20);
            if closed && i == 1 {
                // 16 words at 32 KiB, away from the records.
                s.clear_uav(0, w.handle, 0x8000, 16, 1, [0; 4]);
            }
            s.end_pass();
        }
        let before = m.bridge.ph_counts();
        let broken = m.bridge.ph_broken();
        let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
        assert_eq!(m.errors(), 0, "a command buffer ended in an error");
        let after = m.bridge.ph_counts();
        let counts: Vec<u64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
        let broken = m.bridge.ph_broken() - broken;
        let mut pixels = vec![0u8; 64 * 64 * 4];
        m.texture_region(target.handle, false, (64, 64), pixels.as_mut_ptr(), 256);
        let wrong = pixels.chunks(4).filter(|p| p.iter().zip(want).any(|(&a, b)| a.abs_diff(b) > 1)).count();
        println!(
            "{name}: barrier {barrier}, closed {closed}: groups, passes after the first, with prep, taken into the encoder {counts:?}, \
             found closed {broken}; first pixel {:?}",
            &pixels[..4]
        );
        assert_eq!(wrong, 0, "barrier {barrier}, closed {closed}: {wrong} of 4096 pixels are not {want:?}; the first is {:?}", &pixels[..4]);
        let expect: [u64; 4] = match (acts, barrier, closed, level) {
            (false, ..) => [0; 4],
            (true, true, _, 1) => [1, 1, 1, 1],
            (true, _, true, _) => [1, 2, 2, 1],
            (true, ..) => [1, 2, 2, 2],
        };
        assert_eq!(counts, expect, "barrier {barrier}, closed {closed}: the group's counts");
        assert_eq!(broken, u64::from(acts && closed), "barrier {barrier}, closed {closed}: passes found with the encoder closed");
        m.release(target.handle);
    }
    m.release(w.handle);
    m.release(pipeline.handle);
}

/// `VICTORY_MEMORY_LEDGER`'s half in the bridge (`ledger`, entry 26): the
/// device's size as its moment read it, the pools' sums, a texture's Metal
/// size handed back, and the walk of the address space finding the memory
/// of a wrap of ours resident.
#[test]
fn the_ledger_call_reads_the_device_and_the_process() {
    use bridge::ledger_words as lw;
    let Some(m) = bridge("the_ledger_call_reads_the_device_and_the_process") else { return };
    let light = m.ledger(lw::LIGHT);
    assert!(light.w[lw::DEVICE] > 0 && light.w[lw::WORKING_SET] == 0, "the light call: the device alone");
    let (used, system, none) = m.device_memory(false);
    let alone = m.ledger(lw::DEVICE_ALONE);
    assert!(used > 0 && system > 0 && none == 0 && alone.w[lw::NOW..].iter().all(|&w| w == 0), "the governor's call: two words, no figures of the task");
    let a = m.ledger(lw::FULL);
    assert_eq!(a.w[lw::WORKING_SET], system);
    assert!(a.w[lw::DEVICE] > 0, "no device size");
    assert_eq!(a.w[lw::DEVICE], a.w[lw::NOW + lw::S_DEVICE]);
    assert!(a.w[lw::WORKING_SET] > 0);
    assert!(a.w[lw::NOW + lw::S_FOOTPRINT] > 0 && a.w[lw::NOW + lw::S_RESIDENT] > 0, "no task figures: {:?}", &a.w[lw::NOW..lw::NOW + lw::SNAP]);
    assert!(a.w[lw::TEX_USED] <= a.w[lw::TEX_HEAPS] && a.w[lw::RT_USED] <= a.w[lw::RT_HEAPS] && a.w[lw::BUF_USED] <= a.w[lw::BUF_HEAPS]);
    assert_eq!(a.w[lw::REGION_N], 0, "a walk not asked for");
    // A private 256x256 RGBA8 texture: its size out, at least its texels.
    const RGBA8_UNORM: u64 = 70;
    let mut t = TextureArgs { kind: 2, format: RGBA8_UNORM, width: 256, height: 256, usage: 1, storage: 2, ..Default::default() };
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::Texture, &mut t) };
    assert_ne!(t.ok, 0, "no texture");
    assert!(t.size >= 256 * 256 * 4, "size {}", t.size);
    m.release(t.handle);
    // 32 MiB of ours, every page written, wrapped: resident in the walk.
    let memory = Memory::new(32 << 20);
    memory.bytes().fill(1);
    let wrapped = m.wrap(memory.at, memory.len).expect("wrap");
    // The residency set's size, where the full call has one (a set may say 0 until it is committed).
    let full = m.ledger(lw::FULL).w[lw::RESIDENT_SET];
    assert!(full == 0 || m.device_memory(true).2 > 0, "the residency set's size, {full} by the full call");
    let c = m.ledger(lw::WALK);
    assert!(c.w[lw::REGION_N] > 10, "regions {}", c.w[lw::REGION_N]);
    let (mut resident, mut size) = (0u64, 0u64);
    for k in 0..lw::REGION_KINDS {
        let r = lw::REGIONS + 4 * k;
        assert!(c.w[r] <= c.w[r + 3] && c.w[r + 1] <= c.w[r + 3], "kind {k}: more resident or dirtied than its size");
        resident += c.w[r];
        size += c.w[r + 3];
    }
    assert!(resident >= 32 << 20 && size >= resident, "resident {resident} of {size}");
    m.release(wrapped.handle);
}

/// `VICTORY_MEMORY_LEDGER`'s lines from the bridge as it stands (printed for
/// a look with --nocapture): a device line, and with the walk the regions.
#[test]
fn the_ledger_lines_come_from_the_bridge() {
    let Some(m) = bridge("the_ledger_lines_come_from_the_bridge") else { return };
    let w = m.ledger(bridge::ledger_words::WALK).w;
    let lines = ledger::tests_lines(&w);
    for l in &lines {
        println!("{l}");
    }
    assert!(lines[0].starts_with("memory ledger (a test, 0 s), device: allocated"), "{}", lines[0]);
    assert!(lines.iter().any(|l| l.starts_with("memory ledger, regions (")));
}

/// `VICTORY_METAL_PHYS_LAZY`'s half in the bridge: a buffer made without
/// residency is its own (in no heap, even at 32 MiB, which a resident one
/// would be) and out of the set until `resident` (entry 27), in it after;
/// one made resident is in it already. A lazy section's buffer goes in once
/// however many threads ask, and its pages read as zero.
#[test]
fn a_buffer_made_without_residency_joins_the_set_when_asked() {
    let Some(m) = bridge("a_buffer_made_without_residency_joins_the_set_when_asked") else { return };
    let lazy = m.new_buffer_deferred(32 << 20, buffer_sources::Source::Other).expect("deferred buffer");
    let first = m.resident_args(lazy.handle);
    assert_eq!((first.was, first.in_heap), (0, 0), "out of the set and of the heaps until asked");
    assert_eq!(m.resident_args(lazy.handle).was, 1, "in the set once asked");
    let resident = m.new_buffer(64 << 20).expect("buffer");
    assert_eq!(m.resident_args(resident.handle).was, 1, "a buffer made resident is in the set");
    m.release(lazy.handle);
    m.release(resident.handle);
    // A section: four threads ask, one call.
    let heap = crate::alias::MetalPhysicalHeap::new_lazy(8 << 20).expect("lazy section");
    assert!(heap.waits());
    // SAFETY: the section's 8 MiB, live while `heap` is.
    let bytes = unsafe { std::slice::from_raw_parts(heap.cpu_address() as *const u8, 8 << 20) };
    assert!(bytes.iter().step_by(4096).all(|&b| b == 0), "zero as Metal makes it");
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| heap.resident_now());
        }
    });
    assert!(!heap.waits());
    assert_eq!(heap.lazy_calls(), Some(1), "one call for four threads");
    heap.resident_now();
    assert_eq!(heap.lazy_calls(), Some(1));
}

/// `VICTORY_METAL_BUF_HEAP_MB` (from WinMac's test of its own switch,
/// GPL-3.0): every buffer heap is 256 MiB without the switch, and of its size
/// with it; the streaming arena's 32 MiB steps fill the heaps to the last
/// byte; a buffer too large for them has memory of its own, resident. In a
/// process of its own, so that no other test's buffers are in the heaps. The
/// bridge reads the switch from the Mac's environment, which a program under
/// Wine cannot set for another: run this once without it and once with
/// `VICTORY_METAL_BUF_HEAP_MB=64` set outside.
#[test]
fn buffer_heaps_are_of_the_size_asked_and_hold_whole_steps() {
    use bridge::ledger_words as lw;
    const NAME: &str = "buffer_heaps_are_of_the_size_asked_and_hold_whole_steps";
    const CHILD: &str = "VICTORY_TEST_BUF_HEAPS_CHILD";
    const STEP: usize = 32 << 20;
    const STEPS: usize = 16;
    let Some(m) = bridge(NAME) else { return };
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("metal::tests::{NAME}"), "--nocapture"])
            .env(CHILD, "1")
            .output()
            .expect("this test run again");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}{}", String::from_utf8_lossy(&out.stderr));
        text.lines().filter(|l| l.starts_with("buffer heaps:")).for_each(|l| println!("{l}"));
        return;
    }
    let size = match std::env::var("VICTORY_METAL_BUF_HEAP_MB").ok().and_then(|v| v.trim().parse::<usize>().ok()) {
        None | Some(0) => 256 << 20,
        Some(mb) => (mb.clamp(32, 256) / 32 * 32) << 20,
    };
    let heaps = || {
        let w = m.ledger(lw::FULL).w;
        (w[lw::BUF_N] as usize, w[lw::BUF_HEAPS] as usize, w[lw::BUF_USED] as usize)
    };
    let before = heaps();
    let steps: Vec<_> = (0..STEPS).map(|_| m.new_buffer(STEP).expect("a step")).collect();
    let full = heaps();
    println!("buffer heaps: {} MiB each; before {before:?}, with {STEPS} steps of 32 MiB {full:?} (heaps, bytes, used)", size >> 20);
    assert_eq!(full.1, full.0 * size, "heaps of another size");
    assert_eq!(full.2 - before.2, STEPS * STEP, "the steps take more than their bytes, or are not in the heaps");
    assert!(full.0 - before.0 <= (STEPS * STEP).div_ceil(size), "a heap left with room for a step");
    for (k, s) in steps.iter().enumerate() {
        assert_eq!(m.resident_args(s.handle).in_heap, 1, "step {k}");
        // SAFETY: the step's 32 MiB, ours until released.
        let bytes = unsafe { std::slice::from_raw_parts_mut(s.cpu as *mut u8, STEP) };
        assert!(bytes.iter().step_by(4096).all(|&b| b == 0), "step {k} is not zero");
        (bytes[0], bytes[STEP - 1]) = (k as u8 + 1, k as u8 + 1);
    }
    for (k, s) in steps.iter().enumerate() {
        // SAFETY: as above.
        let bytes = unsafe { std::slice::from_raw_parts(s.cpu as *const u8, STEP) };
        assert_eq!((bytes[0], bytes[STEP - 1]), (k as u8 + 1, k as u8 + 1), "step {k} lies over another");
    }
    // Past the heaps' largest section, and past a whole heap of 64 MiB and of 256.
    for len in [STEP + (64 << 10), 65 << 20, 96 << 20, 257 << 20] {
        let b = m.new_buffer(len).unwrap_or_else(|| panic!("no memory for {} MiB", len >> 20));
        let r = m.resident_args(b.handle);
        assert_eq!((r.in_heap, r.was), (0, 1), "{len} bytes: memory of its own, resident");
        // SAFETY: the buffer's own bytes.
        let bytes = unsafe { std::slice::from_raw_parts_mut(b.cpu as *mut u8, len) };
        (bytes[0], bytes[len - 1]) = (1, 1);
        m.release(b.handle);
    }
    assert_eq!(heaps(), full, "a large buffer touched the heaps");
    steps.iter().for_each(|s| m.release(s.handle));
}

/// `VICTORY_METAL_LAZY_WRAPS` (`lazy_sections`, lever A): a commit wrapped
/// without residency is out of the set until something hands it to GPU
/// work: a lookup of an address in it (one call of the bridge however many
/// threads look, each back only when it is resident) or a page of it named
/// in the page tables, before or after it was wrapped. One never reached
/// is let go without harm.
#[test]
fn a_lazy_wrap_is_resident_once_looked_up_or_named() {
    let Some(m) = bridge("a_lazy_wrap_is_resident_once_looked_up_or_named") else { return };
    const STEP: usize = super::lazy_sections::LARGE_STEP;
    let lazily = |memory: &Memory| memory::wrap_committed_as(memory.at as usize, memory.len, true, (true, false), STEP);
    let state = |memory: &Memory| memory::tests_wrap(memory.at as usize).expect("wrapped").2;
    // Not CPU-only, or the switch off: as ever.
    let plain = Memory::apart(1 << 16);
    memory::wrap_committed_as(plain.at as usize, plain.len, false, (true, false), STEP);
    assert_eq!(state(&plain), None);
    memory::unwrap(plain.at as usize, 0);
    memory::wrap_committed_as(plain.at as usize, plain.len, true, (false, false), STEP);
    assert_eq!(state(&plain), None);
    memory::unwrap(plain.at as usize, 0);
    // The bridge left it out of the set.
    let out = Memory::apart(1 << 16);
    lazily(&out);
    assert_eq!(state(&out), Some((true, 0)));
    let handle = memory::tests_wrap(out.at as usize).expect("wrapped").1;
    assert_eq!(m.resident_args(handle).was, 0, "out of the residency set until asked");
    memory::unwrap(out.at as usize, 0);
    // A lookup: resident when it returns, once.
    let looked = Memory::apart(1 << 16);
    lazily(&looked);
    assert_eq!(state(&looked), Some((true, 0)));
    let place = memory::translate(looked.at as u64 + 256, 16).expect("wrapped");
    assert_eq!(state(&looked), Some((false, 1)));
    assert_eq!(m.resident_args(place.handle).was, 1, "in the set after the lookup");
    memory::translate(looked.at as u64, 16).expect("wrapped");
    assert_eq!(state(&looked), Some((false, 1)), "asked once");
    // Four threads look at once: one call, and each is back with it resident.
    let raced = Memory::apart(1 << 16);
    lazily(&raced);
    let at = raced.at as u64;
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(move || {
                memory::translate(at + 64, 16).expect("wrapped");
                assert_eq!(memory::tests_wrap(at as usize).expect("wrapped").2.map(|l| l.0), Some(false));
            });
        }
    });
    assert_eq!(state(&raced), Some((false, 1)), "one call for four threads");
    // A page of it named in the page tables: after it was wrapped, and before.
    // (A failure says what the tables know of the page: it failed once in a
    // whole suite, with no call to the bridge, and nothing told why.)
    let says = |memory: &Memory| {
        let bridge = if crate::metal::metal().is_some() { "on" } else { "off" };
        format!("{}; the bridge is {bridge}", pages::tests_page_says(memory.at as u64))
    };
    let named = Memory::apart(1 << 16);
    lazily(&named);
    pages::name_buffer(named.at as u64, named.len as u64);
    assert_eq!(state(&named), Some((false, 1)), "resident when its page was named: {}", says(&named));
    let covered = Memory::apart(1 << 16);
    pages::name_buffer(covered.at as u64, covered.len as u64);
    lazily(&covered);
    assert_eq!(state(&covered), Some((false, 1)), "resident as it entered named pages: {}", says(&covered));
    // And where the pages were named as a window around an address no buffer
    // holds (`pages::name_holding`, 4 MiB kept for the run): a wrap made in
    // the window afterwards is resident as it enters. (What made this test
    // fail in the whole suite before `Memory::apart`, here on purpose; the
    // address named is in this test's own reservation, two pages on.)
    let windowed = Memory::apart(1 << 16);
    pages::name_holding(windowed.at as u64 + (2 << 16), 1);
    lazily(&windowed);
    assert_eq!(state(&windowed), Some((false, 1)), "resident as it entered a window named before: {}", says(&windowed));
    memory::unwrap(windowed.at as usize, 0);
    // The GPU writes one that a lookup made resident.
    let mut s = Stream::default();
    s.fill(place.handle, place.offset, 4096, 0x5a);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0);
    assert!(looked.bytes()[256..256 + 4096].iter().all(|&x| x == 0x5a));
    // One never reached goes without harm.
    let never = Memory::apart(1 << 16);
    lazily(&never);
    memory::unwrap(never.at as usize, 0);
    assert!(memory::tests_wrap(never.at as usize).is_none());
    for memory in [&looked, &raced, &named, &covered] {
        memory::unwrap(memory.at as usize, 0);
    }
    pages::buffer_released(named.at as u64, named.len as u64);
    pages::buffer_released(covered.at as u64, covered.len as u64);
    assert_eq!(m.errors(), 0);
}

/// `VICTORY_METAL_LAZY_WRAPS=large`: a commit of 64 MiB or more is wrapped
/// as steps of 32 MiB (`VICTORY_METAL_LAZY_STEP_MB`: or shorter ones), each
/// lazy; asked again it is left as it is; a range
/// across two steps is one span whose bytes are the commit's; released
/// with no length, all its steps go.
#[test]
fn a_large_commit_is_wrapped_as_lazy_steps() {
    let Some(m) = bridge("a_large_commit_is_wrapped_as_lazy_steps") else { return };
    // (The whole 32 MiB there always were, and steps of 4 MiB over the same commit.)
    for step in [32 << 20, 4 << 20] {
        a_large_commit_in_steps(m, step);
    }
}

fn a_large_commit_in_steps(m: &crate::metal::Metal, step: usize) {
    let memory = Memory::new((96 << 20) - (1 << 16));
    let at = memory.at as usize;
    let n = memory.len.div_ceil(step);
    let wrap = || memory::wrap_committed_as(at, memory.len, false, (false, true), step);
    wrap();
    let steps: Vec<_> = (0..n).map(|k| memory::tests_wrap(at + k * step).expect("a step")).collect();
    assert!(steps.iter().all(|s| s.2 == Some((true, 0))), "each step waits: {steps:?}");
    assert!(steps.windows(2).all(|w| w[0].1 != w[1].1), "a buffer of its own each");
    wrap();
    let again: Vec<_> = (0..n).map(|k| memory::tests_wrap(at + k * step).expect("a step")).collect();
    assert_eq!(steps, again, "asked again: the same wraps");
    // A lookup in the last step alone makes that one resident.
    memory::translate((at + (n - 1) * step + 4096) as u64, 16).expect("wrapped");
    let now: Vec<_> = (0..n).map(|k| memory::tests_wrap(at + k * step).expect("a step").2).collect();
    assert!(now[..n - 1].iter().all(|s| *s == Some((true, 0))), "{now:?}");
    assert_eq!(now[n - 1], Some((false, 1)));
    // Across the first two steps: a span, written by the GPU, read by us.
    let across = (at + step - 4096) as u64;
    let place = memory::translate(across, 8192).expect("a span over two steps");
    assert!(place.left >= 8192, "{place:?}");
    let mut s = Stream::default();
    s.fill(place.handle, place.offset, 8192, 0xc3);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0);
    let bytes = memory.bytes();
    assert!(bytes[step - 4096..step + 4096].iter().all(|&x| x == 0xc3), "the span's bytes are the commit's");
    assert_eq!((bytes[step - 4097], bytes[step + 4096]), (0, 0));
    // Released as the title releases it, with no length: every step.
    memory::unwrap(at, 0);
    assert!((0..n).all(|k| memory::tests_wrap(at + k * step).is_none()));
    assert!(memory::translate((at + (n - 1) * step) as u64, 16).is_none());
    assert_eq!(m.errors(), 0);
}

/// `VICTORY_METAL_ALIAS_LAZY` (`lazy_sections`, lever B): a section of the
/// render targets' pool is not made resident by a view of it entering the
/// wraps, as another lazy section is, but by a lookup that hands a view to
/// GPU work, or by a page of a view named in the page tables; once, for
/// all its views.
#[test]
fn a_pool_section_waits_for_the_gpu_not_for_a_view() {
    let Some(m) = bridge("a_pool_section_waits_for_the_gpu_not_for_a_view") else { return };
    const PAGE: usize = 1 << 16;
    let enter = |heap: &crate::alias::MetalPhysicalHeap, at: &Memory, page: usize| {
        let (handle, offset, gpu) = heap.slice(page * PAGE);
        memory::wrap_slice(at.at as usize, PAGE, handle, offset, gpu);
    };
    // Another lazy section: resident as its view enters (counted late here: XMem did not ask first).
    let other = crate::alias::MetalPhysicalHeap::new_lazy(4 * PAGE).expect("lazy section");
    let at_other = Memory::apart(PAGE);
    enter(&other, &at_other, 0);
    assert!(!other.waits(), "resident with its first view");
    memory::unwrap_deferred(at_other.at as usize, PAGE);
    // The pool's: two views enter, and it still waits.
    let pool = crate::alias::MetalPhysicalHeap::new_lazy_pool(4 * PAGE).expect("pool section");
    let (a, b) = (Memory::apart(PAGE), Memory::apart(PAGE));
    enter(&pool, &a, 0);
    enter(&pool, &b, 2);
    assert!(pool.waits() && !pool.waits_for_a_view());
    assert_eq!(pool.lazy_calls(), Some(0));
    pool.resident_now();
    assert_eq!(pool.lazy_calls(), Some(0), "mapping a view is not what it waits for");
    // A lookup through one view: resident, once, for both.
    let place = memory::translate(b.at as u64 + 16, 16).expect("a view");
    assert_eq!(place.handle, pool.slice(0).0);
    assert!(!pool.waits());
    assert_eq!(pool.lazy_calls(), Some(1));
    assert_eq!(m.resident_args(place.handle).was, 1);
    memory::translate(a.at as u64, 16).expect("a view");
    assert_eq!(pool.lazy_calls(), Some(1));
    // By a page named: another section of the pool.
    let named = crate::alias::MetalPhysicalHeap::new_lazy_pool(2 * PAGE).expect("pool section");
    let c = Memory::apart(PAGE);
    enter(&named, &c, 1);
    assert!(named.waits());
    pages::name_buffer(c.at as u64, PAGE as u64);
    assert!(!named.waits(), "resident when its view's page was named");
    assert_eq!(named.lazy_calls(), Some(1));
    pages::buffer_released(c.at as u64, PAGE as u64);
    for at in [&a, &b, &c] {
        memory::unwrap_deferred(at.at as usize, PAGE);
    }
    assert_eq!(m.errors(), 0);
}

/// The bridge's entry 30 (`VICTORY_METAL_ALIAS_SHARE`, `poolheap`): a
/// placement heap, the size and alignment a texture takes in one, and
/// textures placed in it. Two at one offset share memory (the copy into the
/// second runs with the first still alive, and what the first holds after
/// is not asked); one placed apart keeps what it held. (winmac's test of
/// its entry 21.)
#[cfg(victory_dxc_metal)]
#[test]
fn textures_placed_in_a_heap_overlap_where_asked_and_nowhere_else() {
    let Some(m) = bridge("textures_placed_in_a_heap_overlap_where_asked_and_nowhere_else") else { return };
    const N: u32 = 256;
    // A render target as the title's are made: read, views, render target, shader write.
    let target = TextureArgs {
        kind: texture::kind::TWO,
        format: format::mtl::RGBA8_UNORM,
        width: u64::from(N),
        height: u64::from(N),
        usage: 1 | 2 | 4 | 0x10,
        storage: 2,
        ..Default::default()
    };
    let (size, align) = m.heap_texture_size(&target).expect("a size for a render target");
    assert!(size >= u64::from(N * N * 4) && align.is_power_of_two(), "size {size}, alignment {align}");
    // Kinds the pool has: depth, multisampled, 16-bit float with mips, a 3D texture.
    for other in [
        TextureArgs { format: format::mtl::DEPTH32_FLOAT, usage: 1 | 4, ..target },
        TextureArgs { kind: texture::kind::TWO_MULTISAMPLE, samples: 4, usage: 1 | 4, ..target },
        TextureArgs { format: format::mtl::RGBA16_FLOAT, levels: 9, ..target },
        TextureArgs { kind: texture::kind::THREE, depth: 32, usage: 1 | 2 | 0x10, ..target },
    ] {
        let (s, a) = m.heap_texture_size(&other).unwrap_or_else(|| panic!("a size for {other:?}"));
        assert!(s > 0 && a.is_power_of_two(), "{other:?}: size {s}, alignment {a}");
    }
    let apart = size.next_multiple_of(align);
    let (heap, heap_size) = m.placement_heap(apart + size).expect("a placement heap");
    assert!(heap_size >= apart + size);
    assert_eq!(m.resident_args(heap).was, 1, "the heap is resident as it is made");
    let (a, a_size) = m.placed_texture(heap, 0, &target).expect("a texture at 0");
    let (b, _) = m.placed_texture(heap, 0, &target).expect("a second texture at 0, over the first");
    let (c, _) = m.placed_texture(heap, apart, &target).expect("a texture behind them");
    assert_eq!(a_size, size);
    assert!(a.resource_id != b.resource_id && b.resource_id != c.resource_id);
    // Refused: off its alignment, and past the heap's end.
    assert!(m.placed_texture(heap, 1, &target).is_none(), "placed off its alignment");
    assert!(m.placed_texture(heap, heap_size.next_multiple_of(align), &target).is_none(), "placed past the end");
    let shared = |fill: u8| {
        let t = m.texture(TextureArgs { usage: 1, storage: 0, ..target }).expect("a shared RGBA8 texture");
        let mut pixels = vec![fill; (N * N * 4) as usize];
        m.texture_region(t.handle, true, (N, N), pixels.as_mut_ptr(), (N * 4) as usize);
        t
    };
    let (ones, twos, out) = (shared(0x11), shared(0x22), shared(0));
    let run = |from: Handle, to: Handle| {
        let mut s = Stream::default();
        s.copy_texture((from, 0, 0), [0; 3], [N, N, 1], (to, 0, 0), [0; 3]);
        let serial = m.submit(&mut s).expect("submit a copy");
        assert!(m.wait(serial, Duration::from_secs(5)) >= serial);
    };
    let read = |from: Handle| {
        run(from, out.handle);
        let mut pixels = vec![0u8; (N * N * 4) as usize];
        m.texture_region(out.handle, false, (N, N), pixels.as_mut_ptr(), (N * 4) as usize);
        pixels
    };
    run(ones.handle, a.handle);
    run(ones.handle, c.handle);
    assert!(read(a.handle).iter().all(|&p| p == 0x11), "the first holds what was copied into it");
    // Written over through the second: the second holds it, the one apart is as it was, and reading the first again
    // is no error (what it holds is undefined).
    run(twos.handle, b.handle);
    assert!(read(b.handle).iter().all(|&p| p == 0x22), "the second holds what was copied into it");
    assert!(read(c.handle).iter().all(|&p| p == 0x11), "the one placed apart was written through another");
    let first = read(a.handle);
    println!(
        "the first of two textures at one offset, after the second was written: {} of {} bytes are the second's",
        first.iter().filter(|&&p| p == 0x22).count(),
        first.len()
    );
    assert_eq!(m.errors(), 0);
    for h in [a.handle, b.handle, c.handle, ones.handle, twos.handle, out.handle, heap] {
        m.release(h);
    }
}

/// The present gaps' count (`pg_shown`, the bridge's): a gap counts for the
/// picture that ends it, for all and for its kind (own; generated and mixed
/// as made); one never shown counts no gap; p95/p99 from 0.5 ms bins.
#[test]
fn present_gaps_count_for_the_picture_that_ends_them() {
    let Some(m) = bridge("present_gaps_count_for_the_picture_that_ends_them") else { return };
    // Own at 0, 16 and 33 ms; generated at 41; mixed at 49; never shown; own
    // at 169 (a gap of 120 ms); generated at 229 (60 ms).
    let shown = [(0, 1.000), (0, 1.016), (0, 1.033), (1, 1.041), (2, 1.049), (1, 0.0), (0, 1.169), (1, 1.229)];
    let mut a = bridge::PgTestArgs { n: shown.len() as u64, ..Default::default() };
    for (i, (kind, at)) in shown.into_iter().enumerate() {
        a.kind[i] = kind;
        a.at[i] = at;
    }
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::PgTest, &mut a) };
    let [own, made, all] = a.out;
    assert_eq!(all[..3], [6, 2, 1], "6 gaps, 2 over 50 ms, 1 over 100");
    assert_eq!(own[..3], [3, 1, 1], "16, 17 and 120 ms end with the title's own");
    assert_eq!(made[..3], [3, 1, 0], "8, 8 and 60 ms with made ones");
    assert_eq!(all[5], 120_000, "the longest");
    assert_eq!(made[5], 60_000);
    // Of 6 gaps p95 and p99 are the longest; of the own 3, p95 too.
    assert_eq!((all[3], all[4]), (120_000, 120_000));
    assert_eq!(own[3], 120_000);
}

/// `VICTORY_METAL_PRESENT_ONE_PASS=1`: the picture with the overlay drawn
/// in its own pass is within 1 of 255 a channel of the overlay drawn in a
/// second pass over it (the picture is blended before it is rounded to the
/// surface's 8 bits, not after), scaled up and at the picture's own size;
/// at that size the five taps read give the bits the five samples give.
/// `VICTORY_METAL_UPSCALER_PACK=bits`: the packed word made from the
/// number's bits is the logarithm's, but for colours whose largest channel
/// is at a power of two, where the two words are of neighbouring exponents
/// and unpack to the same colour within a step of the 9-bit mantissa.
#[test]
fn the_overlay_in_the_pictures_pass_and_the_packing_by_bits_give_the_same_picture() {
    let Some(m) = bridge("the_overlay_in_the_pictures_pass_and_the_packing_by_bits_give_the_same_picture") else { return };
    let ask = |[w, h]: [u64; 2], [tw, th]: [u64; 2], [ow, oh]: [u64; 2]| {
        let mut a = bridge::PresentTestArgs { w, h, tw, th, ow, oh, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::PresentTest, &mut a) };
        a
    };
    let scaled = ask([320, 180], [416, 234], [0, 0]);
    if scaled.ok == 0 {
        println!("SKIPPED the_overlay_in_the_pictures_pass_and_the_packing_by_bits_give_the_same_picture: VICTORY_METAL_PRESENT_SHARP=0, or the passes did not build");
        return;
    }
    println!("scaled {scaled:?}");
    assert!(scaled.one <= 1, "one pass against two, scaled: {} of 255", scaled.one);
    // An overlay of another size than the surface (the title's interface layer is of its own size): it is
    // sampled by its own size in the one pass as in the second of two.
    for (picture, target, overlay) in [([320, 180], [416, 234], [1280, 720]), ([416, 234], [416, 234], [320, 180]), ([416, 234], [416, 234], [1920, 1080])] {
        let other = ask(picture, target, overlay);
        println!("overlay {overlay:?} on {target:?}: {other:?}");
        assert!(other.ok == 1 && other.one <= 1, "an overlay of {overlay:?} on {target:?}: {} of 255", other.one);
        if picture == target {
            assert_eq!((other.exact, other.one_exact), (0, 0), "an overlay of {overlay:?} on {target:?}");
        }
    }
    // At the picture's own size, the sizes of the title's outputs and of the window fitted to the screen among them.
    let mut same = scaled;
    for size in [[416, 234], [1664, 936], [1720, 938], [1920, 1080]] {
        same = ask(size, size, [0, 0]);
        println!("same size {size:?}: {same:?}");
        assert!(same.ok == 1 && same.one <= 1, "one pass against two at {size:?}: {} of 255", same.one);
        assert_eq!(same.exact, 0, "{size:?}: the picture read is not the picture sampled");
        assert_eq!(same.one_exact, 0, "{size:?}: one pass read is not one pass sampled");
    }
    // The packing: over 60,000 colours; a word may differ only as far as a step of the mantissa (1/256 of the top channel).
    assert!(same.pack_n >= 60_000, "{same:?}");
    assert!(same.pack_ppm <= 4_000, "the two packings unpack {} millionths apart", same.pack_ppm);
}

/// mac (`VICTORY_METAL_UPSCALER_CLAMP=1`): of the 65,536 half floats, those
/// below zero, the infinities and what is no number come out of the pass
/// before the upscaler as 0, in each of the three colours; every other one,
/// the smallest and the brightest among them, keeps its bits, and the fourth
/// channel is left alone. The counting pass gives the same picture and the
/// counts made here. Its texture is made once for a size, however many
/// passes run (WinMac's first version kept one a frame).
#[test]
fn what_is_below_zero_is_made_zero_before_the_upscaler_and_the_rest_keeps_its_bits() {
    let Some(m) = bridge("what_is_below_zero_is_made_zero_before_the_upscaler_and_the_rest_keeps_its_bits") else { return };
    let kept = |b: u16| if b < 0x7c00 { b } else { 0 };
    let odd = |b: u16| b & 0x7fff >= 0x7c00;
    let below = |b: u16| b > 0x8000 && !odd(b);
    // The first size holds every half float once in each colour; the second is the title's render size, the third
    // is no multiple of the groups of 8.
    for [w, h] in [[256usize, 256usize], [1280, 720], [333, 77]] {
        let picture: Vec<[u16; 4]> = (0..w * h)
            .map(|i| {
                let v = i as u16;
                // (The fourth: any number, no NaN: a texture may give one back with other bits.)
                [v, v.wrapping_mul(40_503), v.wrapping_add(21_845), v.wrapping_mul(25_173) & 0xbfff]
            })
            .collect();
        let mut out = vec![[0xffffu16; 4]; w * h];
        let mut a = bridge::UpClampTestArgs {
            w: w as u64,
            h: h as u64,
            input: picture.as_ptr() as u64,
            out: out.as_mut_ptr() as u64,
            turns: 40,
            ..Default::default()
        };
        // SAFETY: the entry's struct; both pictures are of the size it names and outlive the call.
        unsafe { m.bridge.call(Call::UpClampTest, &mut a) };
        println!("{w}x{h}: {a:?}");
        assert_eq!(a.ok, 1, "{w}x{h}: the passes did not build or did not run");
        let wrong = picture.iter().zip(&out).position(|(p, o)| *o != [kept(p[0]), kept(p[1]), kept(p[2]), p[3]]);
        assert_eq!(wrong.map(|i| (i, picture[i], out[i])), None, "{w}x{h}: the first point that is not as it should be");
        assert_eq!(a.differ, 0, "{w}x{h}: the counting pass's picture is another");
        let points = |f: &dyn Fn(u16) -> bool| picture.iter().filter(|p| p[..3].iter().any(|&b| f(b))).count() as u64;
        assert_eq!((a.below, a.odd), (points(&below), points(&odd)), "{w}x{h}: the counts");
        let lowest = picture.iter().flat_map(|p| &p[..3]).filter(|&&b| below(b)).map(|b| b & 0x7fff).max();
        assert_eq!(Some(a.lowest), lowest.map(u64::from), "{w}x{h}: the lowest value's bits");
        assert_eq!(a.made, 1, "{w}x{h}: one texture for {} passes", a.turns + 2);
    }
}

/// mac (`VICTORY_FRAMEGEN_PACE`, the bridge's `fg_hold`): a generated
/// picture is held for whole refreshes of the display, the number nearest to
/// the switch's share of half the title's frame time (not the most that fit
/// in it: the owner's session 6), and the display is
/// asked for half a refresh less (it rounds up; asking for the share of
/// half the frame as it is made 27.5 ms into 33.3 at 120 Hz, and a pair
/// longer than the frame, as seen in play). The frame time taken is
/// the middle one of three, which one long frame does not move.
#[test]
fn a_generated_picture_is_held_for_the_whole_refreshes_nearest_to_half_the_frame() {
    let Some(m) = bridge("a_generated_picture_is_held_for_the_whole_refreshes_nearest_to_half_the_frame") else { return };
    let ask = |dt: f64, hz: f64, share: f64| {
        let mut a = bridge::FgPaceTestArgs { dt, step: if hz > 0.0 { 1.0 / hz } else { 0.0 }, share, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
        (a.steps, (a.hold * 1e6).round() as u64)
    };
    // 55 ms a frame at 120 Hz: 27.5 ms is nearest to 3 refreshes (25 ms), asked as 2.5 (20.833 ms).
    assert_eq!(ask(0.055, 120.0, 1.0), (3, 20_833));
    // The frames of the owner's session 6, 48 to 54 ms: three throughout (rounded down, two below 50 ms).
    assert_eq!(ask(0.048, 120.0, 1.0), (3, 20_833));
    assert_eq!(ask(0.050, 120.0, 1.0), (3, 20_833));
    assert_eq!(ask(0.054, 120.0, 1.0), (3, 20_833));
    assert_eq!(ask(0.0588, 120.0, 1.0), (4, 29_167), "29.4 ms is nearer to 33.3 than to 25");
    assert_eq!(ask(0.058, 120.0, 1.0), (3, 20_833), "29 ms is not");
    assert_eq!(ask(0.041, 120.0, 1.0), (2, 12_500), "20.5 ms is nearer to 16.7");
    assert_eq!(ask(0.067, 120.0, 1.0), (4, 29_167));
    assert_eq!(ask(0.055, 120.0, 0.5), (2, 12_500), "half the share: 13.75 ms");
    assert_eq!(ask(0.055, 60.0, 1.0), (2, 25_000), "at 60 Hz 27.5 ms is nearer to two refreshes");
    assert_eq!(ask(0.045, 60.0, 1.0), (1, 8_333));
    assert_eq!(ask(0.030, 60.0, 1.0), (1, 8_333), "15 ms is nearer to one than to none");
    assert_eq!(ask(0.016, 60.0, 1.0), (0, 0), "less than half a refresh: no hold");
    assert_eq!(ask(0.055, 120.0, 0.0), (0, 0), "off");
    assert_eq!(ask(0.055, 0.0, 1.0), (0, 0), "no refresh known");
    assert_eq!(ask(0.0, 120.0, 1.0), (0, 0));
    let mid = |d: [f64; 3]| {
        let mut a = bridge::FgPaceTestArgs { d, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
        a.mid
    };
    assert_eq!(mid([0.055, 0.056, 0.180]), 0.056, "one long frame");
    assert_eq!(mid([0.055, 0.180, 0.056]), 0.056, "the one after it");
    assert_eq!(mid([0.180, 0.056, 0.055]), 0.056);
    assert_eq!(mid([0.055, 0.070, 0.071]), 0.070, "a change that stays is taken with its second frame");
    assert_eq!(mid([0.05, 0.05, 0.05]), 0.05);
}

/// mac (`VICTORY_FRAMEGEN_HITCH=1`): a frame is late by its share of the
/// usual time and by its own length, both.
#[test]
fn a_late_frame_is_told_from_a_usual_one() {
    let Some(m) = bridge("a_late_frame_is_told_from_a_usual_one") else { return };
    let ask = |dt: f64, usual: f64| {
        let mut a = bridge::FgPaceTestArgs { dt, usual, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
        a.hitch
    };
    assert_eq!([0.045, 0.060, 0.067, 0.069, 0.080, 0.094].map(|dt| ask(dt, 0.040)), [0, 0, 0, 1, 1, 1]);
    assert_eq!([0.096, 0.180, 0.500].map(|dt| ask(dt, 0.040)), [2; 3]);
    // Longer frames as a rule: 90 ms are no hitch for 55, 100 are a small one.
    assert_eq!([0.090, 0.100, 0.120, 0.122].map(|dt| ask(dt, 0.055)), [0, 1, 1, 2]);
    // Short frames as a rule: twice their time is not late yet.
    assert_eq!([0.050, 0.067, 0.070, 0.096].map(|dt| ask(dt, 0.020)), [0, 0, 1, 2]);
    assert_eq!(ask(0.2, 0.0), 0, "nothing known yet");
}

/// mac (`VICTORY_FRAMEGEN_EVEN=1`): a generated picture waits until three
/// quarters of a step after the picture before it, and the pictures of a
/// title whose frames come early and late by turns have no two close together
/// and no gap of a whole frame; at an even frame rate nothing waits. (The
/// times of `fg_thread` played here with the bridge's own `fg_even`: the
/// thread itself is not run.)
#[test]
fn a_generated_picture_is_not_shown_right_behind_a_late_frame() {
    let Some(m) = bridge("a_generated_picture_is_not_shown_right_behind_a_late_frame") else { return };
    let ask = |since: f64, usual: f64| {
        let mut a = bridge::FgPaceTestArgs { since, usual, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
        a.even
    };
    let ms = |since: f64, usual: f64| (ask(since * 1e-3, usual * 1e-3) * 1e6).round() as u64;
    assert_eq!([0.0, 5.0, 17.0].map(|since| ms(since, 50.0)), [18_750, 13_750, 1_750]);
    assert_eq!([18.0, 18.75, 25.0, 9e6].map(|since| ms(since, 50.0)), [0; 4], "under a millisecond, or long ago");
    assert_eq!((ms(0.0, 0.0), ms(-1.0, 50.0)), (0, 0), "nothing known yet");

    // The steps between the pictures shown (ms) of frames that come `every` ms by turns.
    let steps = |every: &[f64], even: bool| {
        let usual = every.iter().sum::<f64>() / every.len() as f64;
        let mut arrivals = vec![0.0];
        for frame in every.iter().cycle().take(200) {
            arrivals.push(arrivals[arrivals.len() - 1] + frame);
        }
        let (mut shown, mut free, mut behind) = (vec![-1e3], 0.0f64, false);
        for pair in arrivals.windows(2) {
            let (now, next) = (pair[0].max(free), pair[1]);
            if behind && !even {
                // The generated picture is left out, the frame shown at once.
                behind = false;
                shown.push(now);
                free = now;
                continue;
            }
            let wait = if even { ask((now - shown[shown.len() - 1]) * 1e-3, usual * 1e-3) * 1e3 } else { 0.0 };
            if now + wait > next {
                shown.push(next);
                free = next;
                continue;
            }
            shown.push(now + wait);
            behind = now + wait + usual * 0.5 > next;
            free = (now + wait + usual * 0.5).min(next);
            shown.push(free);
        }
        let steps: Vec<f64> = shown.windows(2).skip(20).map(|s| s[1] - s[0]).collect();
        (steps.iter().copied().fold(f64::MAX, f64::min), steps.iter().copied().fold(0.0, f64::max))
    };
    for every in [&[50.0, 50.0, 50.0, 24.0, 76.0][..], &[30.0, 70.0]] {
        assert!(steps(every, false).0 < 6.0, "{every:?}: the control has two close together");
        let (least, most) = steps(every, true);
        assert!(least > 17.0 && most < 40.0, "{every:?}: {least} to {most} ms");
    }
    assert!(steps(&[50.0, 50.0, 50.0, 24.0, 76.0], false).1 > 70.0, "the control has a gap");
    for even in [false, true] {
        let (least, most) = steps(&[50.0], even);
        assert!((least - 25.0).abs() < 1e-6 && (most - 25.0).abs() < 1e-6, "{least} to {most} ms");
    }
}

/// mac (`VICTORY_FRAMEGEN_GLASS=1`): on a display that shows the title's
/// frame two refreshes sooner than asked the hold grows until the frame comes
/// where it was meant to, and stays there; on one that shows it as asked, or a
/// little off by turns, the hold is left as it was. (The display is played
/// here at 120 Hz, with the bridge's own `fg_hold`, `fg_glass_next` and
/// `fg_glass_hold`.)
#[test]
fn a_hold_the_display_cuts_short_is_made_longer_by_as_much() {
    let Some(m) = bridge("a_hold_the_display_cuts_short_is_made_longer_by_as_much") else { return };
    let ask = |mut a: bridge::FgPaceTestArgs| {
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
        a
    };
    let args = bridge::FgPaceTestArgs::default;
    let step = 1.0 / 120.0;
    // Frames of 52 ms: three refreshes. `cut`: the refreshes each pair is shown sooner by, over and over.
    let play = |frame: f64, cut: &[f64], set: bool| {
        let base = ask(bridge::FgPaceTestArgs { dt: frame, step, share: 1.0, ..args() }).hold;
        let mut sooner = 0.0;
        let mut came = Vec::new();
        for cut in cut.iter().cycle().take(200) {
            let hold = if set { ask(bridge::FgPaceTestArgs { base, glass_was: sooner, usual: frame, ..args() }).longer } else { base };
            let shown = ((hold / step - cut).ceil().max(1.0) * step).min(0.2);
            came.push((shown / step).round() as u64);
            sooner = ask(bridge::FgPaceTestArgs { asked: hold + step * 0.5, came: shown, glass_was: sooner, ..args() }).glass;
        }
        came.split_off(100)
    };
    assert_eq!(play(0.052, &[0.0], true), [3; 100], "shown as asked");
    assert_eq!(play(0.052, &[2.0], false), [1; 100], "the control: 8.3 ms and 43.7");
    assert_eq!(play(0.052, &[2.0], true), [3; 100], "shown two refreshes sooner");
    assert_eq!(play(0.052, &[0.0, 1.0, 0.0, -1.0], true), play(0.052, &[0.0, 1.0, 0.0, -1.0], false), "off by turns: no shift");
    // Never into the title's next frame, and nothing where nothing is held.
    let longer = |base: f64, glass_was: f64, usual: f64| (ask(bridge::FgPaceTestArgs { base, glass_was, usual, ..args() }).longer * 1e6).round() as u64;
    assert_eq!(longer(0.0208, 0.0167, 0.052), 37_500);
    assert_eq!(longer(0.0208, 0.034, 0.040), 32_000, "8 ms before the next");
    assert_eq!(longer(0.0208, 0.034, 0.025), 20_800, "no room: as it was");
    assert_eq!([longer(0.0208, -0.005, 0.052), longer(0.0, 0.0167, 0.052)], [20_800, 0]);
    // Pairs that say nothing: no hold to speak of, two shown together, a stop.
    let next = |asked: f64, came: f64| ask(bridge::FgPaceTestArgs { asked, came, glass_was: 0.004, ..args() }).glass;
    assert_eq!([next(0.008, 0.008), next(0.025, 0.001), next(0.025, 0.2)], [0.004; 3]);
    assert!((next(0.120, 0.003) - (0.8 * 0.004 + 0.2 * 0.035)).abs() < 1e-9, "35 ms at most");
}

/// mac (`VICTORY_FRAMEGEN_GRID=1`): on a display that shows pictures at half
/// refreshes the hold is counted in them once that is seen, and the title's
/// frame stands at no frame time farther off the middle of its pair than
/// before; on one that shows them at whole refreshes alone (120 and 60 Hz)
/// every hold stays as it was. (The displays are played here, with the
/// bridge's own `fg_hold`, `fg_grid_next` and `fg_grid_fine`.)
#[test]
fn a_hold_is_counted_in_half_refreshes_where_the_display_shows_them() {
    let Some(m) = bridge("a_hold_is_counted_in_half_refreshes_where_the_display_shows_them") else { return };
    let ask = |mut a: bridge::FgPaceTestArgs| {
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
        a
    };
    let args = bridge::FgPaceTestArgs::default;
    // How long the generated picture of each pair stands (s), and whether half refreshes are counted in at the end.
    // `shows`: the times the display changes pictures at, `late`: every so many-th pair is one of them later.
    let play = |frame: f64, refresh: f64, shows: f64, late: usize, set: bool| {
        let (mut share, mut fine, mut stood) = (0.0, 0, Vec::new());
        for i in 1..=300 {
            let step = if fine != 0 { refresh * 0.5 } else { refresh };
            let hold = ask(bridge::FgPaceTestArgs { dt: frame, step, share: 1.0, ..args() }).hold;
            let came = ((hold / shows - 1e-6).ceil() + f64::from(u8::from(i % late == 0))) * shows;
            stood.push(came);
            if set {
                let a = ask(bridge::FgPaceTestArgs { step: refresh, base: hold, came, grid_was: share, fine_was: fine, ..args() });
                (share, fine) = (a.grid, a.fine);
            }
        }
        (stood.split_off(200), fine != 0)
    };
    const NEVER: usize = usize::MAX;
    let refresh = 1.0 / 120.0;
    let off = |stood: &[f64], frame: f64| stood.iter().map(|s| (s - frame * 0.5).abs()).sum::<f64>() / stood.len() as f64;
    let mut better = 0;
    for tenths in 210..=600 {
        let frame = f64::from(tenths) * 1e-4;
        for late in [NEVER, 5] {
            let (before, _) = play(frame, refresh, refresh * 0.5, late, false);
            let (now, fine) = play(frame, refresh, refresh * 0.5, late, true);
            assert!(fine, "{frame}: half refreshes are not seen");
            if late == NEVER {
                let (before, now) = (off(&before, frame), off(&now, frame));
                assert!(now <= before + 1e-9, "{frame}: {now} s off the middle, {before} before");
                assert!(now <= refresh * 0.25 + 1e-9, "{frame}: {now} s off the middle");
                better += u32::from(now + 1e-3 < before);
            }
        }
        // Whole refreshes alone: nothing changes, late pairs or none.
        for refresh in [1.0 / 120.0, 1.0 / 60.0] {
            for late in [NEVER, 5] {
                let (now, fine) = play(frame, refresh, refresh, late, true);
                assert!(!fine, "{frame} at {refresh}: half refreshes are seen");
                assert_eq!(now, play(frame, refresh, refresh, late, false).0, "{frame} at {refresh}");
            }
        }
    }
    assert!(better > 100, "{better} of 391 frame times are nearer the middle by a millisecond or more");
    let us = |stood: &[f64]| (stood[0] * 1e6).round() as u64;
    // The two of the owner's drives: frames of 39 ms, and of 45.
    assert_eq!(us(&play(0.039, refresh, refresh * 0.5, NEVER, false).0), 12_500, "the control");
    assert_eq!(us(&play(0.039, refresh, refresh * 0.5, NEVER, true).0), 20_833);
    assert_eq!([false, true].map(|set| us(&play(0.045, refresh, refresh * 0.5, NEVER, set).0)), [20_833; 2]);
    // Pairs that say nothing: a hold that ends within an even half, a time between two halves, one much later, none.
    let next = |base: f64, came: f64| ask(bridge::FgPaceTestArgs { step: refresh, base, came, grid_was: 0.4, ..args() }).grid;
    assert_eq!([next(0.0146, 0.0167), next(0.0125, 0.0146), next(0.0125, 0.0250), next(0.0, 0.0125)], [0.4; 4]);
    // Once seen it is let go only when it is seen seldom; the other way about it takes the half.
    let fine = |grid_was: f64, fine_was: u64| ask(bridge::FgPaceTestArgs { grid_was, fine_was, ..args() }).fine;
    assert_eq!([fine(0.4, 0), fine(0.6, 0), fine(0.4, 1), fine(0.2, 1)], [0, 1, 1, 0]);
}

/// mac (`VICTORY_FRAMEGEN_JAM=1`): one long wait for a drawable changes
/// nothing; waits that go on cut the hold and then stop the generator, which
/// does not come back until half of the hold has.
#[test]
fn a_hold_is_cut_while_no_drawable_is_free_and_comes_back_after() {
    let Some(m) = bridge("a_hold_is_cut_while_no_drawable_is_free_and_comes_back_after") else { return };
    const HOLD: f64 = 0.0208;
    // The hold left (us) and whether nothing is generated, after each frame's waits (s).
    let play = |waits: &[f64]| {
        let (mut a, mut out) = (bridge::FgPaceTestArgs { base: HOLD, ..Default::default() }, Vec::new());
        for &waited in waits {
            a.waited = waited;
            // SAFETY: the entry's struct.
            unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
            out.push(((a.shorter * 1e6).round() as u64, a.rest != 0));
            (a.waited_before, a.jam_was, a.rest_was) = (waited, a.jam, a.rest);
        }
        out
    };
    let whole = (20_800, false);
    assert_eq!(play(&[0.0001; 8]), [whole; 8], "nothing waits");
    assert_eq!(play(&[0.0, 0.030, 0.0, 0.030, 0.0]), [whole; 5], "never two in a row");
    assert_eq!(play(&[0.009; 8]), [whole; 8], "10 ms are let pass");
    // 30 ms at each frame: 7 ms off for each from the second on.
    assert_eq!(play(&[0.030; 5]), [whole, (13_800, false), (6_800, false), (0, true), (0, true)]);
    // Then none: by a twelfth less at each frame, and nothing is generated below half the hold.
    let after = play(&[&[0.030; 4][..], &[0.0; 80]].concat()).split_off(4);
    let back = after.iter().position(|f| !f.1).expect("the generator comes back");
    assert!(after[back].0 >= 10_400 && after[back - 1].0 < 10_400, "{after:?}");
    assert!(after[back..].iter().all(|f| !f.1) && after[back..].windows(2).all(|f| f[0].0 <= f[1].0), "{after:?}");
    assert_eq!(after[79], whole);
}

/// mac (`VICTORY_FRAMEGEN=mvfg`, `VICTORY_FRAMEGEN_MAX`): nothing is
/// generated to frames of 1.9 refreshes of the display or shorter, so 30
/// frames a second of the title's are doubled at 120 Hz (the one limit of 40
/// ms for every display left them alone: whole windows of the owner's drive
/// of 24 December) and at 60 Hz (2.4 refreshes left them alone there), and
/// once they were too short they must be of 1.98 before it begins again.
#[test]
fn frames_are_generated_as_far_as_the_display_can_show_them() {
    let Some(m) = bridge("frames_are_generated_as_far_as_the_display_can_show_them") else { return };
    let ask = |fps: f64, hz: f64, most: f64, was: bool| {
        let mut a = bridge::FgPaceTestArgs { dt: 1.0 / fps, step: 1.0 / hz, most, was: u64::from(was), ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
        ((a.least * 1e6).round() as u64, a.brief != 0)
    };
    for fps in [15.0, 24.0, 27.0, 30.0, 33.0, 40.0, 45.0] {
        assert_eq!(ask(fps, 120.0, 0.0, false), (15_833, false), "{fps} at 120 Hz");
        assert_eq!(ask(fps, 120.0, 0.0, true), (15_833, false), "{fps} at 120 Hz, after shorter ones");
    }
    assert_eq!(ask(64.0, 120.0, 0.0, false), (15_833, true));
    // At 60 Hz and with 60 pictures a second asked for: up to 30 a second, after shorter ones too.
    for (hz, most) in [(60.0, 0.0), (120.0, 60.0), (60.0, 240.0)] {
        for fps in [24.0, 27.0, 30.0] {
            assert_eq!([false, true].map(|was| ask(fps, hz, most, was)), [(31_667, false); 2], "{fps} at {hz} Hz, {most} asked for");
        }
        assert_eq!(ask(32.0, hz, most, false), (31_667, true), "{hz} Hz, {most} asked for: no more than the display shows");
    }
    // Between the limit and 1.98 refreshes (60.6 and 63.2 frames a second) what was stays.
    assert_eq!(ask(62.0, 120.0, 0.0, false), (15_833, false));
    assert_eq!(ask(62.0, 120.0, 0.0, true), (15_833, true));
    // No refresh known: as 60 Hz.
    let mut a = bridge::FgPaceTestArgs { dt: 0.05, ..Default::default() };
    // SAFETY: the entry's struct.
    unsafe { m.bridge.call(Call::FgPaceTest, &mut a) };
    assert_eq!(((a.least * 1e6).round() as u64, a.brief), (31_667, 0));
}

/// The frame the generator makes, and that and the newer one as shown.
struct FgFrame {
    made: Vec<u32>,
    shown: Vec<u32>,
    shown_own: Vec<u32>,
}

const FG_W: usize = 256;
const FG_H: usize = 144;

fn fg_frame(m: &Metal, pq: bool, flags: u64, a: &[u32], b: &[u32], ui: Option<&[u32]>, motion: [f32; 2]) -> FgFrame {
    fg_frame_of(m, [FG_W, FG_H, 1], pq, flags, a, b, ui, motion)
}

/// The same of `w` x `h`, shown in a window of `scale` times that each way.
#[allow(clippy::too_many_arguments)]
fn fg_frame_of(m: &Metal, [w, h, scale]: [usize; 3], pq: bool, flags: u64, a: &[u32], b: &[u32], ui: Option<&[u32]>, motion: [f32; 2]) -> FgFrame {
    let asked = bridge::FgFrameTestArgs { scale: scale as u64, flags, mx: motion[0], my: motion[1], ..Default::default() };
    fg_frame_asked(m, [w, h], w * h * scale * scale, pq, a, b, ui, asked)
}

/// A still scene of `w` x `h` in a window of `tw` x `th`, as with
/// `VICTORY_PRESENT_FIT=1`, with the counter if `hud`.
fn fg_frame_fitted(m: &Metal, size: [usize; 2], [tw, th]: [usize; 2], pq: bool, scene: &[u32], ui: Option<&[u32]>, hud: bool) -> FgFrame {
    let asked = bridge::FgFrameTestArgs { tw: tw as u64, th: th as u64, hud: u64::from(hud), ..Default::default() };
    fg_frame_asked(m, size, tw * th, pq, scene, scene, ui, asked)
}

/// `window`: how many pixels the window has by what is asked.
#[allow(clippy::too_many_arguments)]
fn fg_frame_asked(m: &Metal, [w, h]: [usize; 2], window: usize, pq: bool, a: &[u32], b: &[u32], ui: Option<&[u32]>, asked: bridge::FgFrameTestArgs) -> FgFrame {
    let n = w * h;
    assert!(a.len() == n && b.len() == n && ui.is_none_or(|u| u.len() == n));
    let mut f = FgFrame { made: vec![0; n], shown: vec![0; window], shown_own: vec![0; window] };
    let mut args = bridge::FgFrameTestArgs {
        w: w as u64,
        h: h as u64,
        pq: u64::from(pq),
        a: a.as_ptr() as u64,
        b: b.as_ptr() as u64,
        ui: ui.map_or(0, |u| u.as_ptr() as u64),
        out: f.made.as_mut_ptr() as u64,
        shown: f.shown.as_mut_ptr() as u64,
        shown_own: f.shown_own.as_mut_ptr() as u64,
        ..asked
    };
    // SAFETY: the entry's struct; the pictures and the window are of the sizes it names and outlive the call.
    unsafe { m.bridge.call(Call::FgFrameTest, &mut args) };
    assert_eq!(args.ok, 2, "0: the passes did not build; 1: nothing was generated");
    f
}

/// 12 frames in a row through the frame generator in the game's sizes and formats, for a comparison of the paths (Metal 3;
/// `VICTORY_METAL4_CMD=1` with `VICTORY_METAL4_FG=0`; and without): an HDR10 picture of 1920x1080, a reversed depth and
/// vectors in half floats of 1280x720, jitter; the background moves by 6 pixels a frame each way and a thing before it by
/// 12 the other way. The last frame made has to lie half-way: nearer to the background moved by 3 than to either frame's.
/// Every copy, frame made and picture shown has to go the way the switches ask for, or the test fails.
/// `VICTORY_TEST_GENERATED_TO=<prefix>`: the last frame made, and as the window shows it with the interface over it, into
/// `<prefix>-mvfg-made`, `-mvfg-shown`, `-metalfx-made`, `-metalfx-shown`, words of ten bits a channel.
/// `VICTORY_TEST_GENERATED_LIKE=<prefix>`: such files, to which they are compared; nothing is asserted of that.
fn generated_in_a_row(name: &str, mfx: bool) {
    let Some(m) = bridge(name) else { return };
    const FRAMES: usize = 12;
    const OUT: (usize, usize) = (1920, 1080);
    const IN: (usize, usize) = (1280, 720);
    // Blocks of 7x5 pixels of noise, and a little on each pixel; between a third and two thirds of the codes.
    let noise = |x: usize, y: usize, k: u32| {
        let mut h = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77) ^ k.wrapping_mul(0xc2b2_ae3d);
        h = (h ^ h >> 15).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ h >> 12).wrapping_mul(0x297a_2d39);
        h ^ h >> 15
    };
    let ground = |x: usize, y: usize| {
        let one = |k: u32| 340 + noise(x / 7, y / 5, k) % 340 + noise(x, y, k + 3) % 8;
        one(0) | one(1) << 10 | one(2) << 20 | 3 << 30
    };
    // The thing, in the render's pixels: from x to x + 200 and y 200 to 420, 8 to the right a frame.
    let thing = |n: usize, x: usize, y: usize| (300 + 8 * n..500 + 8 * n).contains(&x) && (200..420).contains(&y);
    let mut pictures = Vec::with_capacity(FRAMES * OUT.0 * OUT.1);
    let mut depth: Vec<f32> = Vec::with_capacity(FRAMES * IN.0 * IN.1);
    let mut motion: Vec<u32> = Vec::with_capacity(FRAMES * IN.0 * IN.1);
    for n in 0..FRAMES {
        for y in 0..OUT.1 {
            // (What is seen goes left and up; the thing's own light goes with it.)
            pictures.extend((0..OUT.0).map(|x| match thing(n, x * 2 / 3, y * 2 / 3) {
                true => 700 | (200 + ((x - 12 * n) / 16 % 2 * 80) as u32) << 10 | 150 << 20 | 3 << 30,
                false => ground(x + 6 * n, y + 6 * n),
            }));
        }
        for y in 0..IN.1 {
            for x in 0..IN.0 {
                let on = thing(n, x, y);
                depth.push(if on { 0.3 } else { 0.004 });
                // Where the pixel was, in the render's pixels, half floats: 4 and 4; of the thing -8 and 0.
                motion.push(if on { 0x0000_c800 } else { 0x4400_4400 });
            }
        }
    }
    let radical = |mut i: usize, base: usize| {
        let (mut f, mut r) = (1.0f32, 0.0f32);
        while i > 0 {
            f /= base as f32;
            r += f * (i % base) as f32;
            i /= base;
        }
        r
    };
    let jitter: Vec<f32> = (0..FRAMES).flat_map(|n| [radical(n % 18 + 1, 2) - 0.5, radical(n % 18 + 1, 3) - 0.5]).collect();
    // The interface: a half-clear band and white squares.
    let ui: Vec<u32> = (0..OUT.0 * OUT.1)
        .map(|i| match (i % OUT.0, i / OUT.0) {
            (x, y) if y > 900 && x < 600 => if (x / 20 + y / 20) % 2 == 0 { 0xffff_ffff } else { 0x8000_0000 },
            _ => 0,
        })
        .collect();
    let mut made = vec![0u32; OUT.0 * OUT.1];
    let (mut shown, mut own) = (made.clone(), made.clone());
    let mut args = bridge::FgFrameTestArgs {
        w: OUT.0 as u64,
        h: OUT.1 as u64,
        pq: 1,
        a: pictures.as_ptr() as u64,
        ui: ui.as_ptr() as u64,
        out: made.as_mut_ptr() as u64,
        shown: shown.as_mut_ptr() as u64,
        shown_own: own.as_mut_ptr() as u64,
        frames: FRAMES as u64,
        rw: IN.0 as u64,
        rh: IN.1 as u64,
        depth: depth.as_ptr() as u64,
        motion: motion.as_ptr() as u64,
        jitter: jitter.as_ptr() as u64,
        mfx: u64::from(mfx),
        ..Default::default()
    };
    // SAFETY: the entry's struct; the pictures and what goes with them are of the sizes it names and outlive the call.
    unsafe { m.bridge.call(Call::FgFrameTest, &mut args) };
    assert_eq!(args.ok, 2, "{name}: 0: the passes did not build; 1: a frame was not made (no generator within 90 s?); ways {:?}", args.ways);
    let on = |name: &str, otherwise: bool| std::env::var(name).ok().filter(|v| !v.is_empty()).map_or(otherwise, |v| v != "0");
    let four = on("VICTORY_METAL4_CMD", false);
    let (makes, shows) = (four && on("VICTORY_METAL4_FG", true), four && on("VICTORY_METAL4_PRESENT", true));
    let by = |four: bool, n: u64| if four { [0, n] } else { [n, 0] };
    let frames = FRAMES as u64;
    let want = [by(makes, frames), by(makes, frames - u64::from(!mfx)), by(shows, 2)].concat();
    println!("{name}: by the Metal 3 queue and by Metal 4's: copies {:?}, frames made {:?}, pictures {:?}", &args.ways[..2], &args.ways[2..4], &args.ways[4..]);
    assert_eq!(args.ways[..], want[..], "{name}: copies, frames made, pictures, each by the Metal 3 queue and by Metal 4's");
    // Right of the thing and below it, clear of the edges: the background alone.
    let codes = |v: u32| [v & 0x3ff, v >> 10 & 0x3ff, v >> 20 & 0x3ff];
    let off = |moved: usize| -> u64 {
        let mut sum = 0;
        for y in 700..1000 {
            for x in 100..1800 {
                let (a, b) = (codes(made[y * OUT.0 + x]), codes(ground(x + moved, y + moved)));
                sum += (0..3).map(|k| u64::from(a[k].abs_diff(b[k]))).sum::<u64>();
            }
        }
        sum
    };
    let last = 6 * (FRAMES - 1);
    let (before, middle, after) = (off(last - 6), off(last - 3), off(last));
    let mean = |sum: u64| sum as f64 / (300.0 * 1700.0 * 3.0);
    println!("{name}: codes off the background: half-way {:.2}, of the frame before {:.2}, of the frame {:.2}", mean(middle), mean(before), mean(after));
    assert!(middle < before && middle < after, "{name}: the frame made does not lie half-way");
    let kind = if mfx { "metalfx" } else { "mvfg" };
    for (what, picture) in [("made", &made), ("shown", &shown)] {
        let bytes: Vec<u8> = picture.iter().flat_map(|v| v.to_le_bytes()).collect();
        if let Ok(to) = std::env::var("VICTORY_TEST_GENERATED_TO") {
            let path = format!("{to}-{kind}-{what}");
            std::fs::write(&path, &bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
            println!("{name}: {path} is written");
        }
        if let Ok(like) = std::env::var("VICTORY_TEST_GENERATED_LIKE") {
            let path = format!("{like}-{kind}-{what}");
            let other = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert_eq!(other.len(), bytes.len(), "{path}: another size");
            let (mut differ, mut over, mut most, mut place, mut sum) = (0usize, 0usize, 0u32, 0usize, 0u64);
            for (i, (&a, b)) in picture.iter().zip(other.chunks_exact(4)).enumerate() {
                let (a, b) = (codes(a), codes(u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
                let each = [0, 1, 2].map(|k| a[k].abs_diff(b[k]));
                let worst = each[0].max(each[1]).max(each[2]);
                differ += usize::from(worst > 0);
                over += usize::from(worst > 1);
                if worst > most {
                    (most, place) = (worst, i);
                }
                sum += each.iter().map(|&d| u64::from(d)).sum::<u64>();
            }
            println!(
                "{name}: against {path}: {differ} of {} points differ, {over} by over one code of 1,023, by {most} at most (at {},{}), by {:.5} on average",
                picture.len(),
                place % OUT.0,
                place / OUT.0,
                sum as f64 / (3 * picture.len()) as f64
            );
        }
    }
}

/// See [`generated_in_a_row`]: `VICTORY_FRAMEGEN=mvfg`'s passes.
#[test]
fn frames_in_a_row_are_generated_on_the_path_asked_for() {
    generated_in_a_row("frames_in_a_row_are_generated_on_the_path_asked_for", false);
}

/// See [`generated_in_a_row`]: MetalFX's frame interpolator (`VICTORY_FRAMEGEN=metalfx`).
#[test]
fn metalfx_interpolates_frames_in_a_row_on_the_path_asked_for() {
    generated_in_a_row("metalfx_interpolates_frames_in_a_row_on_the_path_asked_for", true);
}

/// Red and blue changed about: a picture's ten bits a channel (red low) as the layer has them (blue low).
fn fg_as_shown(word: u32) -> u32 {
    (word & 0x3ff) << 20 | word & 0xffc00 | word >> 20 & 0x3ff
}

fn fg_noise(seed: u32) -> impl FnMut() -> u32 {
    let mut x = seed;
    move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    }
}

/// mac (`VICTORY_FRAMEGEN=mvfg` with `VICTORY_HDR`): a scene in PQ that
/// stands still comes out of the generator as it went in, every code of the
/// 1,024 (1,000 nits is 769, 10,000 is 1,023), and both the made picture and
/// the title's own are shown by the pass of the HDR10 plane, though the
/// title's thread took the SDR one in between; the interface is over both
/// alike, its white at 203 nits (code 594). An SDR scene comes out as it
/// went in too.
#[test]
fn a_still_picture_in_pq_is_generated_and_shown_as_it_is() {
    let Some(m) = bridge("a_still_picture_in_pq_is_generated_and_shown_as_it_is") else { return };
    let n = FG_W * FG_H;
    let mut noise = fg_noise(0x9e37_79b9);
    let scene: Vec<u32> = (0..n)
        .map(|i| match i {
            0..1024 => (i as u32) * 0x0010_0401 | 0xc000_0000,
            _ => noise() | 0xc000_0000,
        })
        .collect();
    let f = fg_frame(&m, true, 0, &scene, &scene, None, [0.0, 0.0]);
    let off = |got: &[u32], want: &dyn Fn(usize) -> u32| (0..n).filter(|&i| (got[i] ^ want(i)) & 0x3fff_ffff != 0).count();
    assert_eq!(off(&f.made, &|i| scene[i]), 0, "points of the made picture that are not the title's");
    // The present pass sharpens (VICTORY_METAL_PRESENT_SHARP, on unless 0), so noise is not shown as it is: by the
    // pass's formula in whole numbers 33,945 to 33,956 of these 36,864 points change (halves of a code rounded one
    // way and the other), by it in 32-bit floats 33,949, and 33,949 did on the GPU. Each point shown is therefore held
    // to the formula's own value, in tenths of a code; the nearest code is asked for, no more (5 tenths: either
    // code for a half).
    let sharp = std::env::var("VICTORY_METAL_PRESENT_SHARP").map_or(true, |v| v != "0");
    let not_shown = |got: &[u32], i: usize| {
        let (x, y) = (i % FG_W, i / FG_W);
        let shown_as = |x: usize, y: usize, k: u32| i64::from(fg_as_shown(scene[y * FG_W + x]) >> k & 1023);
        [0, 10, 20].into_iter().any(|k| {
            let c = shown_as(x, y, k);
            let around = [
                shown_as(x, y.saturating_sub(1), k),
                shown_as(x, (y + 1).min(FG_H - 1), k),
                shown_as(x.saturating_sub(1), y, k),
                shown_as((x + 1).min(FG_W - 1), y, k),
            ];
            let (lo, hi) = around.iter().fold((c, c), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            let tenths = if sharp { (14 * c - around.iter().sum::<i64>()).clamp(10 * lo, 10 * hi) } else { 10 * c };
            (10 * i64::from(got[i] >> k & 1023) - tenths).abs() > 5
        })
    };
    let off_shown = |got: &[u32]| (0..n).filter(|&i| not_shown(got, i)).count();
    assert_eq!(off_shown(&f.shown), 0, "points of the made picture changed on the way to the window");
    assert_eq!(off_shown(&f.shown_own), 0, "points of the title's own picture changed on the way");
    // The interface: white all there on the left half, not there on the right.
    let ui: Vec<u32> = (0..n).map(|i| if i % FG_W < FG_W / 2 { 0xffff_ffff } else { 0 }).collect();
    let f = fg_frame(&m, true, 0, &scene, &scene, Some(&ui), [0.0, 0.0]);
    assert_eq!(f.shown, f.shown_own, "the interface over the made picture and over the title's own");
    if std::env::var_os("VICTORY_HDR_PAPER_WHITE").is_none() {
        let white = f.shown[FG_W * 70 + 20];
        for k in [0, 10, 20] {
            assert!((593..=595).contains(&(white >> k & 1023)), "the interface's white is {:#x}", white);
        }
    }
    let right = |i: usize| i % FG_W >= FG_W / 2;
    assert_eq!((0..n).filter(|&i| right(i) && not_shown(&f.shown, i)).count(), 0, "beside the interface");
    // SDR, by the program of its own (inverted depth alone among the flags).
    let sdr: Vec<u32> = (0..n).map(|_| noise() | 0xff00_0000).collect();
    let f = fg_frame(&m, false, 0, &sdr, &sdr, None, [0.0, 0.0]);
    assert_eq!(f.made, sdr);
    assert_eq!(f.shown, f.shown_own);
}

/// mac (`VICTORY_FRAMEGEN_EDGE=1` and `2`, by their flags): a road goes by
/// under a shadow that stays where it is, as the car's own does. About the
/// shadow's edge the made picture is nearer to the true one with either value
/// than without; where the road's vector describes the picture, and in a
/// scene that stands still, not a point is changed.
#[test]
fn a_shadow_that_stays_over_a_moving_road_keeps_its_edge_in_the_made_picture() {
    // (The bridge adds the switch's flag to every picture it makes, those that are to be without it too.)
    if let Ok(edge @ ("1" | "2")) = std::env::var("VICTORY_FRAMEGEN_EDGE").as_deref() {
        println!("SKIPPED a_shadow_that_stays_over_a_moving_road_keeps_its_edge_in_the_made_picture: VICTORY_FRAMEGEN_EDGE={edge}");
        return;
    }
    if std::env::var("VICTORY_FRAMEGEN_GRAIN").as_deref() == Ok("1") {
        println!("SKIPPED a_shadow_that_stays_over_a_moving_road_keeps_its_edge_in_the_made_picture: VICTORY_FRAMEGEN_GRAIN=1");
        return;
    }
    let Some(m) = bridge("a_shadow_that_stays_over_a_moving_road_keeps_its_edge_in_the_made_picture") else { return };
    const W: usize = 1024;
    const H: usize = 576;
    const WENT: usize = 24;
    let mut noise = fg_noise(0x2545_f491);
    let grain: Vec<i64> = (0..W * (H + WENT) / 4).map(|_| i64::from(noise() % 61) - 30).collect();
    // The road `down` pixels before where it is in the newer frame; a level of 255, grey.
    let scene = |down: usize, shadow: bool, pq: bool| -> Vec<u32> {
        (0..W * H)
            .map(|i| {
                let (x, y) = (i % W, i / W);
                let lit = 150 + grain[(y + down) / 2 * (W / 2) + x / 2];
                let v = if shadow && y >= H / 2 { lit * 2 / 5 } else { lit } as u32;
                if pq { (v * 4) * 0x0010_0401 | 0xc000_0000 } else { v * 0x0001_0101 | 0xff00_0000 }
            })
            .collect()
    };
    // (Said of all four at the end: one alone does not say whether the rule or the bound is wrong.)
    let mut worse = Vec::new();
    for pq in [false, true] {
        let level = |word: u32| if pq { f64::from(word & 1023) / 4.0 } else { f64::from(word & 255) };
        let made = |flags: u64, shadow: bool| {
            let (a, b) = (scene(WENT, shadow, pq), scene(0, shadow, pq));
            fg_frame_of(&m, [W, H, 1], pq, flags, &a, &b, None, [0.0, -(WENT as f32)]).made
        };
        // What is between the two frames' places of the edge, away from the picture's sides.
        let off = |got: &[u32]| {
            let truth = scene(WENT / 2, true, pq);
            let band = (H / 2 - WENT / 2 + 1..H / 2 + WENT / 2 - 1).flat_map(|y| (220..W - 220).map(move |x| y * W + x));
            let (sum, points) = band.fold((0.0, 0.0), |(s, n), i| (s + (level(got[i]) - level(truth[i])).abs(), n + 1.0));
            sum / points
        };
        let (plain, bare) = (off(&made(0, true)), made(0, false));
        // What the rule goes to about the edge: the same place of both frames, half and half. (The road's grain is
        // another in each, so it is not nothing; nor is it the least there can be.)
        let (a, b) = (scene(WENT, true, pq), scene(0, true, pq));
        let half = |a: u32, b: u32| if pq { (((a & 1023) + (b & 1023)) / 2) * 0x0010_0401 } else { ((a & 255) + (b & 255)) / 2 };
        let same = off(&a.iter().zip(&b).map(|(&a, &b)| half(a, b)).collect::<Vec<u32>>());
        for flags in [2048, 4096] {
            let with = off(&made(flags, true));
            eprintln!("pq {pq}, flags {flags}: off by {with:.2} of 255 about the edge, {plain:.2} without, {same:.2} the same place");
            // (1 goes from the one to the other by degrees, so not all the way.)
            assert!(plain > same && with < same + 0.25 * (plain - same), "pq {pq}, flags {flags}: {with:.2}, without {plain:.2}, the same place {same:.2}");
            let inside = |i: usize| (220..W - 220).contains(&(i % W)) && (220..H - 220).contains(&(i / W));
            let road = made(flags, false);
            assert_eq!((0..W * H).filter(|&i| inside(i) && road[i] != bare[i]).count(), 0, "the road alone, pq {pq}, flags {flags}");
            let still = scene(0, true, pq);
            assert_eq!(fg_frame_of(&m, [W, H, 1], pq, flags, &still, &still, None, [0.0, 0.0]).made, still, "a still scene, pq {pq}, flags {flags}");
            // VICTORY_FRAMEGEN_GRAIN=1's flag beside it: the grain there is of one frame, not half of each.
            let flags = flags | 16384;
            let grained = made(flags, true);
            assert_ne!(grained, made(flags & !16384, true), "the grain's flag changes nothing, pq {pq}, flags {flags}");
            let one = off(&grained);
            eprintln!("pq {pq}, flags {flags}: off by {one:.2} of 255 about the edge, {with:.2} without the grain's flag");
            // (No worse, not better by so much: how much is enough is for the eye to say.)
            if one > with {
                worse.push(format!("pq {pq}, flags {flags}: {one:.2}, without the grain's {with:.2}"));
            }
            let road = made(flags, false);
            assert_eq!((0..W * H).filter(|&i| inside(i) && road[i] != bare[i]).count(), 0, "the road alone, pq {pq}, flags {flags}");
            assert_eq!(fg_frame_of(&m, [W, H, 1], pq, flags, &still, &still, None, [0.0, 0.0]).made, still, "a still scene, pq {pq}, flags {flags}");
        }
    }
    assert!(worse.is_empty(), "farther from the true picture with VICTORY_FRAMEGEN_GRAIN=1 than without: {worse:#?}");
}

/// mac (`VICTORY_FRAMEGEN_RIM=1`, by its flag): a road goes by towards the
/// lower side of a picture that darkens to it. In the made picture a few rows
/// half the way before that side were the older frame's alone, lighter than
/// those above and below them, a line; with the switch they are the same
/// place of both frames as those are. Away from the sides, and in a scene that
/// stands still, not a point is changed.
#[test]
fn a_road_that_leaves_the_picture_has_no_line_before_its_side() {
    // (The bridge adds the switch's flag to every picture it makes, those that are to be without it too.)
    if std::env::var("VICTORY_FRAMEGEN_RIM").as_deref() == Ok("1") {
        println!("SKIPPED a_road_that_leaves_the_picture_has_no_line_before_its_side: VICTORY_FRAMEGEN_RIM=1");
        return;
    }
    let Some(m) = bridge("a_road_that_leaves_the_picture_has_no_line_before_its_side") else { return };
    const W: usize = 1024;
    const H: usize = 576;
    const WENT: usize = 48;
    let mut noise = fg_noise(0x6c07_8965);
    let grain: Vec<i64> = (0..W * (H + WENT) / 4).map(|_| i64::from(noise() % 21) - 10).collect();
    // The road `down` pixels before where it is in the newer frame, half a level of 255 darker with each of the last
    // 160 rows; grey. (In PQ the grain is a third: the rules count in sRGB's codes, and one of PQ's is about three of
    // them here. So the road is as grainy to them in both.)
    let scene = |down: usize, pq: bool| -> Vec<u32> {
        (0..W * H)
            .map(|i| {
                let (x, y) = (i % W, i / W);
                let grain = 4 * grain[(y + down) / 2 * (W / 2) + x / 2] / if pq { 3 } else { 1 };
                let quarters = (600 + grain - 2 * (y.max(H - 160) - (H - 160)) as i64) as u32;
                if pq { quarters * 0x0010_0401 | 0xc000_0000 } else { quarters / 4 * 0x0001_0101 | 0xff00_0000 }
            })
            .collect()
    };
    for pq in [false, true] {
        let level = |word: u32| if pq { f64::from(word & 1023) / 4.0 } else { f64::from(word & 255) };
        let (a, b) = (scene(WENT, pq), scene(0, pq));
        let made = |flags: u64| fg_frame_of(&m, [W, H, 1], pq, flags, &a, &b, None, [0.0, -(WENT as f32)]).made;
        // The most that a row of the last 60 is lighter than the two frames there, on average over it.
        let line = |got: &[u32]| {
            let row = |of: &[u32], y: usize| (220..W - 220).map(|x| level(of[y * W + x])).sum::<f64>() / (W - 440) as f64;
            (H - 60..H).map(|y| row(got, y) - (row(&a, y) + row(&b, y)) / 2.0).fold(f64::MIN, f64::max)
        };
        // Alone and with VICTORY_FRAMEGEN_EDGE=1's.
        for others in [0, 2048] {
            let (plain, with) = (made(others), made(others | 8192));
            let (before, after) = (line(&plain), line(&with));
            eprintln!("pq {pq}, flags {others}: the lightest row by {before:.2} of 255 without, {after:.2} with");
            assert!(before > 6.0 && after < 2.0, "pq {pq}, flags {others}: {before:.2} without, {after:.2} with");
            let inside = |i: usize| (220..W - 220).contains(&(i % W)) && (220..H - 220).contains(&(i / W));
            assert_eq!((0..W * H).filter(|&i| inside(i) && with[i] != plain[i]).count(), 0, "away from the sides, pq {pq}, flags {others}");
            assert_eq!(fg_frame_of(&m, [W, H, 1], pq, others | 8192, &b, &b, None, [0.0, 0.0]).made, b, "a still scene, pq {pq}, flags {others}");
        }
    }
}

/// mac (`VICTORY_PRESENT_SCALE=screen` with both): an output of 1664x936 in
/// PQ shown in a window of 3328x1872, two by two pixels each of its own.
/// Fields of one colour, 16 pixels a side, keep their code in the middle (the
/// present's filter and its sharpening have nothing to change there), all
/// 1,024 of them; and the made picture and the title's own come out the same
/// everywhere, under an interface of every alpha too, its white at 203 nits.
#[test]
fn a_picture_in_pq_is_shown_in_the_screens_pixels_the_made_one_as_the_titles() {
    let Some(m) = bridge("a_picture_in_pq_is_shown_in_the_screens_pixels_the_made_one_as_the_titles") else { return };
    const W: usize = 1664;
    const H: usize = 936;
    let mut noise = fg_noise(0x1234_5677);
    let fields: Vec<u32> = (0..(W / 16) * H.div_ceil(16))
        .map(|i| if i < 1024 { i as u32 * 0x0010_0401 } else { noise() } | 0xc000_0000)
        .collect();
    let field = |x: usize, y: usize| y / 16 * (W / 16) + x / 16;
    let scene: Vec<u32> = (0..W * H).map(|i| fields[field(i % W, i / W)]).collect();
    let f = fg_frame_of(&m, [W, H, 2], true, 0, &scene, &scene, None, [0.0, 0.0]);
    assert!(f.made.iter().zip(&scene).all(|(&g, &w)| (g ^ w) & 0x3fff_ffff == 0), "the made picture");
    assert_eq!(f.shown.len(), 3328 * 1872);
    assert_eq!(f.shown, f.shown_own, "the made picture and the title's own");
    let mut points = 0;
    for y in (0..2 * H).filter(|y| (8..24).contains(&(y % 32))) {
        for x in (0..2 * W).filter(|x| (8..24).contains(&(x % 32))) {
            let want = fg_as_shown(scene[y / 2 * W + x / 2]);
            assert_eq!((f.shown[y * 2 * W + x] ^ want) & 0x3fff_ffff, 0, "at {x}, {y}");
            points += 1;
        }
    }
    assert!(points >= 1024 * 256, "{points}");
    // White at every alpha, a column each of a thirteenth of the width; the whole white one at 203 nits.
    let ui: Vec<u32> = (0..W * H).map(|i| ((i % W / 128) as u32 * 255 / 12) << 24 | 0x00ff_ffff).collect();
    let f = fg_frame_of(&m, [W, H, 2], true, 0, &scene, &scene, Some(&ui), [0.0, 0.0]);
    assert_eq!(f.shown, f.shown_own, "the interface over the made picture and over the title's own");
    if std::env::var_os("VICTORY_HDR_PAPER_WHITE").is_none() {
        let white = f.shown[2 * W * 900 + 2 * (12 * 128 + 64)];
        assert!([0, 10, 20].iter().all(|k| (593..=595).contains(&(white >> k & 1023))), "the interface's white is {white:#x}");
    }
}

/// mac (`VICTORY_PRESENT_FIT=1`): an output of 1664x936 in windows of other
/// shapes keeps its own, in the middle, and everything beside it is black, on
/// a PQ layer and an SDR one; the generator's picture, the title's own, the
/// interface and the counter all go to the same place. A window of its shape,
/// or cut to whole points of it, has no bars and is drawn as without the
/// switch.
#[test]
fn a_picture_keeps_its_shape_in_a_window_of_another() {
    let Some(m) = bridge("a_picture_keeps_its_shape_in_a_window_of_another") else { return };
    const W: usize = 1664;
    const H: usize = 936;
    // Fields of one colour, 16 pixels a side; none is black.
    let mut noise = fg_noise(0x2545_f491);
    let fields: Vec<u32> = (0..(W / 16) * H.div_ceil(16)).map(|_| noise() | 0xc010_0401).collect();
    let scene: Vec<u32> = (0..W * H).map(|i| fields[i / W / 16 * (W / 16) + i % W / 16]).collect();
    let white = vec![0xffff_ffff_u32; W * H];
    // The window, and the picture's place in it: left, top, width, height.
    let windows = [
        ([3456, 2234], [0, 145, 3456, 1944]), // the owner's screen, all of it
        ([3456, 2168], [0, 112, 3456, 1944]), // full screen there, below the camera
        ([3456, 2160], [0, 108, 3456, 1944]),
        ([1728, 1117], [0, 72, 1728, 972]),
        ([2560, 1080], [320, 0, 1920, 1080]),
        ([1664, 1040], [0, 52, 1664, 936]), // a pixel for a pixel, with bars
        ([3328, 1872], [0, 0, 3328, 1872]),
        ([1720, 967], [0, 0, 1720, 967]), // the window fitted to the screen, cut to whole points
        ([W, H], [0, 0, W, H]),
    ];
    for (window @ [tw, th], [left, top, w, h]) in windows {
        for pq in [true, false] {
            let colour = if pq { 0x3fff_ffff } else { 0x00ff_ffff };
            let inside = |i: usize| (left..left + w).contains(&(i % tw)) && (top..top + h).contains(&(i / tw));
            // A white interface over all of the picture: its place to the pixel.
            let f = fg_frame_fitted(&m, [W, H], window, pq, &scene, Some(&white), false);
            let lit = f.shown[(top + h / 2) * tw + left + w / 2] & colour;
            assert_ne!(lit, 0, "{window:?}");
            let wrong = |got: &[u32]| (0..tw * th).filter(|&i| got[i] & colour != if inside(i) { lit } else { 0 }).count();
            assert_eq!((wrong(&f.shown), wrong(&f.shown_own)), (0, 0), "{window:?}, pq {pq}: pixels not of the place, or not black beside it");
            // The scene: each field where it belongs, by its middle (the filter has nothing to change there).
            let f = fg_frame_fitted(&m, [W, H], window, pq, &scene, None, false);
            assert_eq!(f.shown, f.shown_own, "{window:?}, pq {pq}: the made picture and the title's own");
            let mut points = 0;
            for i in (0..tw * th).filter(|&i| inside(i)) {
                let (x, y) = (((i % tw - left) * 2 + 1) * W / (2 * w), ((i / tw - top) * 2 + 1) * H / (2 * h));
                if !(4..12).contains(&(x % 16)) || !(4..12).contains(&(y % 16)) {
                    continue;
                }
                let own = scene[y * W + x];
                let want = if pq { fg_as_shown(own) } else { (own & 0xff) << 16 | own & 0xff00 | own >> 16 & 0xff };
                assert_eq!((f.shown[i] ^ want) & colour, 0, "{window:?}, pq {pq}: at {}, {}", i % tw, i / tw);
                points += 1;
            }
            assert!(points > w * h / 8, "{points}");
            if [tw, th] == [2 * W, 2 * H] {
                // No bars: the same bits as without the switch.
                let plain = fg_frame_of(&m, [W, H, 2], pq, 0, &scene, &scene, None, [0.0, 0.0]);
                assert!(plain.shown == f.shown && plain.shown_own == f.shown_own, "pq {pq}");
            }
            // The counter: on the picture's corner, over both alike, and not in the bars.
            let hud = fg_frame_fitted(&m, [W, H], window, pq, &scene, None, true);
            assert_eq!(hud.shown, hud.shown_own, "{window:?}, pq {pq}: the counter");
            let changed: Vec<usize> = (0..tw * th).filter(|&i| hud.shown[i] != f.shown[i]).collect();
            assert!(changed.len() > 500, "{window:?}: the counter is not there ({} pixels)", changed.len());
            let corner = |i: usize| (left..left + w / 3).contains(&(i % tw)) && (top..top + h / 10).contains(&(i / tw));
            assert!(changed.iter().all(|&i| corner(i)), "{window:?}, pq {pq}: the counter is out of its corner");
        }
    }
}

/// A colour of sRGB's (0 to 255) as its code in PQ, white at 203 nits.
fn fg_pq_code(srgb: f64) -> u32 {
    let e = srgb / 255.0;
    let light = if e <= 0.04045 { e / 12.92 } else { ((e + 0.055) / 1.055).powf(2.4) };
    let p = (light * 203.0 / 10_000.0).powf(0.159_301_757_812_5);
    (((0.835_937_5 + 18.851_562_5 * p) / (1.0 + 18.6875 * p)).powf(78.843_75) * 1023.0).round() as u32
}

/// mac (`VICTORY_FRAMEGEN=mvfg` with `VICTORY_HDR`): what moves is half way
/// in the made picture, its colours of up to 10,000 nits kept; and a weak
/// detail on a light ground, moving, is taken for what it is in PQ as in
/// sRGB (`apart`: the rules' thresholds are sRGB's), where without that
/// (`nopq`) it is taken for standing still and shown twice at half strength.
#[test]
fn a_picture_in_pq_moves_half_way_and_a_weak_detail_is_not_doubled() {
    let Some(m) = bridge("a_picture_in_pq_moves_half_way_and_a_weak_detail_is_not_doubled") else { return };
    // Bars a detail wide, `shift` further in the older frame: a point of the newer one at x was at x + shift there.
    let bars = |shift: usize, ground: u32, detail: u32, top: u32| -> Vec<u32> {
        (0..FG_W * FG_H)
            .map(|i| if (i % FG_W + FG_W - shift) % 32 < 8 { detail } else { ground })
            .map(|c| c * if top == 0xc000_0000 { 0x0010_0401 } else { 0x0001_0101 } | top)
            .collect()
    };
    // The middle of the picture, away from the edges, whose rules are others.
    let differ = |got: &[u32], want: &[u32], by: u32, bits: u32| {
        let mut points = 0;
        for y in 40..FG_H - 40 {
            for x in 64..FG_W - 64 {
                let (g, w) = (got[y * FG_W + x], want[y * FG_W + x]);
                let mask = (1 << bits) - 1;
                points += usize::from((0..3).any(|k| (g >> (k * bits) & mask).abs_diff(w >> (k * bits) & mask) > by));
            }
        }
        points
    };
    const PQ: u32 = 0xc000_0000;
    let strong = |shift| bars(shift, 300, 1023, PQ);
    let f = fg_frame(&m, true, 0, &strong(8), &strong(0), None, [8.0, 0.0]);
    assert_eq!(differ(&f.made, &strong(4), 1, 10), 0, "10,000 nits over code 300, 8 points further: half way");
    // sRGB 248 on 240: eight codes of 255 apart, three times the threshold of 2.5; as PQ under it.
    let (ground, detail) = (fg_pq_code(240.0), fg_pq_code(248.0));
    assert!(f64::from(detail - ground) * 255.0 / 1023.0 < 2.4, "{ground} {detail}");
    let sdr = |shift| bars(shift, 240, 248, 0xff00_0000);
    let f = fg_frame(&m, false, 0, &sdr(8), &sdr(0), None, [8.0, 0.0]);
    assert_eq!(differ(&f.made, &sdr(4), 1, 8), 0, "in sRGB it moves");
    let weak = |shift| bars(shift, ground, detail, PQ);
    let f = fg_frame(&m, true, 0, &weak(8), &weak(0), None, [8.0, 0.0]);
    assert_eq!(differ(&f.made, &weak(4), 1, 10), 0, "in PQ as well");
    const NOPQ: u64 = 1024;
    let f = fg_frame(&m, true, NOPQ, &weak(8), &weak(0), None, [8.0, 0.0]);
    assert!(differ(&f.made, &weak(4), 1, 10) > 0, "without the measure it is taken for standing still");
}

/// mac (`VICTORY_METAL_SKIP_DISPATCH`, the bridge's `skip_has`): whether a
/// pipeline's dispatches are left out is read from a table without the lock,
/// and says what the list walked under the lock says (the way it was found
/// until 20 December), after every listing and letting go: of handles that
/// share a slot, of one listed twice and let go once, of ones that went and
/// came back, and of 0 and 1, which the table keeps for its own marks.
#[test]
fn a_pipeline_whose_dispatches_are_left_out_is_found_without_the_lock_as_under_it() {
    let Some(m) = bridge("a_pipeline_whose_dispatches_are_left_out_is_found_without_the_lock_as_under_it") else { return };
    let ask = |op: u64, handle: u64| {
        let mut a = bridge::SkipTestArgs { op, handle, ..Default::default() };
        // SAFETY: the entry's struct.
        unsafe { m.bridge.call(Call::SkipTest, &mut a) };
        assert_eq!(a.fast, a.listed, "op {op} of {handle:#x}: the table and the list differ");
        a.fast == 1
    };
    // Odd numbers: no object's address, so no pipeline of another test's is one of them.
    let handle = |i: u64| (i << 16 | 0x8001).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut model = std::collections::HashMap::<u64, u32>::new();
    let mut seed = 0x1234_5678_9abc_def1u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for round in 0..6000u64 {
        let h = handle(next() % 300);
        match next() % 5 {
            // (Listed at most twice at once: 300 handles stay well inside the list's 1,024.)
            0 | 1 if model.get(&h).copied().unwrap_or(0) < 2 => {
                assert!(ask(0, h), "round {round}: listed and not found");
                *model.entry(h).or_default() += 1;
            }
            2 | 3 => {
                let left = model.get(&h).copied().unwrap_or(0).saturating_sub(1);
                assert_eq!(ask(1, h), left > 0, "round {round}: let go, {left} of it left in the list");
                if left == 0 {
                    model.remove(&h);
                } else {
                    model.insert(h, left);
                }
            }
            _ => assert_eq!(ask(2, h), model.contains_key(&h), "round {round}"),
        }
        // Another handle each round, listed or not.
        let other = handle(round % 300);
        assert_eq!(ask(2, other), model.contains_key(&other), "round {round}: {other:#x}");
    }
    // The marks' own values, and a handle never listed.
    for h in [0u64, 1] {
        assert!(!ask(2, h));
        assert!(ask(0, h));
        assert!(!ask(1, h));
    }
    assert!(!ask(2, handle(100_000)));
    // Nothing of this test's is left for the dispatches of another's.
    for (h, n) in model {
        for left in (0..n).rev() {
            assert_eq!(ask(1, h), left > 0);
        }
    }
}

/// mac (WinMac's #414, item 1, as it is with us): the bridge's scratch
/// buffer for a twin's copy into a depth texture grows when a larger copy
/// comes, and the one before was let go at once, though the command buffer
/// being encoded, which keeps no references, still named it for the smaller
/// copies before. Three copies of growing sizes in one submission (the
/// scratch grows at each the process has not yet seen) land whole, each read
/// back through the depth texture, and the GPU reports no error.
#[test]
fn a_depth_copys_scratch_that_grows_in_a_submission_keeps_the_copies_before() {
    use crate::metal::format::mtl::{DEPTH32_FLOAT, R32_UINT};
    let name = "a_depth_copys_scratch_that_grows_in_a_submission_keeps_the_copies_before";
    let Some(m) = bridge(name) else { return };
    let texture = |format: u64, side: u32, usage: u64| {
        m.texture(TextureArgs { kind: 2, format, width: u64::from(side), height: u64::from(side), usage, storage: 2, ..Default::default() })
            .expect("a texture")
    };
    // The bits of floats in [0.25, 1): a depth texture keeps them as they are.
    let texel = |side: u32, i: usize| (0.25 + ((i * 7 + side as usize) % 9973) as f32 / 13298.0).to_bits();
    let sides = [64u32, 1024, 1280];
    let mut s = Stream::default();
    let mut backs = Vec::new();
    for side in sides {
        let texels = (side * side) as usize;
        let (row, image) = (u64::from(side) * 4, u64::from(side * side) * 4);
        let (from, to) = (m.new_buffer(texels * 4).expect("a buffer"), m.new_buffer(texels * 4).expect("a buffer"));
        // SAFETY: the buffers are ours, `texels` words each, and the GPU has no work with them yet.
        unsafe {
            let words = std::slice::from_raw_parts_mut(from.cpu as *mut u32, texels);
            for (i, word) in words.iter_mut().enumerate() {
                *word = texel(side, i);
            }
            std::ptr::write_bytes(to.cpu as *mut u8, 0, texels * 4);
        }
        // The twin (words), the depth texture, and a twin to read the depth texture back through.
        let (twin, depth, back) = (texture(R32_UINT, side, 1 | 2), texture(DEPTH32_FLOAT, side, 1 | 4), texture(R32_UINT, side, 1 | 2));
        s.upload(from.handle, 0, row, image, twin.handle, 0, 0, [0; 3], [side, side, 1]);
        backs.push((side, twin, depth, back, to));
    }
    // All the copies into depth first, the smallest first: each larger one takes a larger scratch.
    for (side, twin, depth, ..) in &backs {
        s.sync_depth(2, twin.handle, depth.handle, *side, *side);
    }
    for (side, _, depth, back, to) in &backs {
        s.sync_depth(3, depth.handle, back.handle, *side, *side);
        s.download(back.handle, 0, 0, [0; 3], [*side, *side, 1], to.handle, 0, u64::from(*side) * 4, u64::from(side * side) * 4);
    }
    let serial = m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
    assert!(m.wait(serial, Duration::from_secs(20)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    for (side, .., to) in &backs {
        let texels = (side * side) as usize;
        // SAFETY: the GPU finished; the buffer holds `texels` words.
        let words = unsafe { std::slice::from_raw_parts(to.cpu as *const u32, texels) };
        let wrong = words.iter().enumerate().find(|&(i, &w)| w != texel(*side, i));
        assert_eq!(wrong, None, "{side}x{side}: the first texel that is not what was copied (its index, what was read)");
    }
}

/// A segment that waits for `waits` and then writes `value` at `done`.
fn held_segment(waits: Vec<crate::hold::ValueWait>, done: u64, value: u64) -> std::sync::Arc<crate::list::metal::Segment> {
    let mut segment = crate::list::metal::Segment::default();
    segment.waits = waits;
    segment.after = vec![(done, crate::queue::Written::Value(value), 8)];
    std::sync::Arc::new(segment)
}

fn wait_for_word(at: u64, value: u64) {
    let start = Instant::now();
    // SAFETY: a word of the test's own memory, written by the completion thread.
    while unsafe { (at as *const u64).read_volatile() } != value {
        assert!(start.elapsed() < Duration::from_secs(5), "the held work's write never landed");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// `VICTORY_METAL_HELD_POLL=1` (with its next one, from WinMac,
/// GPL-3.0-or-later): a fence's CPU Signal runs what is held behind it.
#[test]
fn a_cpu_signal_runs_work_held_behind_its_fence_at_once() {
    use crate::object::{HRESULT, S_OK, This, slot};
    let Some(_m) = bridge("a_cpu_signal_runs_work_held_behind_its_fence_at_once") else { return };
    if !queue::held_poll() {
        println!("SKIPPED a_cpu_signal_runs_work_held_behind_its_fence_at_once: VICTORY_METAL_HELD_POLL is off");
        return;
    }
    let memory = Memory::new(1 << 16);
    let done = memory.at as u64;
    let mut fence = std::ptr::null();
    assert_eq!(crate::fence::create(std::ptr::null(), 0, 0, &crate::fence::FENCE_IIDS[0], &mut fence), S_OK);
    let queue = memory.at as usize + 0x100;
    queue::wait(queue as This, fence, 1);
    queue::hold(queue, held_segment(Vec::new(), done, 7));
    assert!(queue::holds(queue), "nothing held behind the fence's wait");
    assert_eq!(slot::<extern "system" fn(This, u64) -> HRESULT>(fence, 0x50)(fence, 1), S_OK);
    assert!(!queue::holds(queue), "the CPU Signal left the work held");
    wait_for_word(done, 7);
    assert_eq!(slot::<extern "system" fn(This) -> u32>(fence, 0x10)(fence), 0);
}

/// And what a title's store lets go runs with no call of the title's.
#[test]
fn work_held_behind_a_title_store_runs_soon_with_no_call() {
    let Some(_m) = bridge("work_held_behind_a_title_store_runs_soon_with_no_call") else { return };
    if !queue::held_poll() {
        println!("SKIPPED work_held_behind_a_title_store_runs_soon_with_no_call: VICTORY_METAL_HELD_POLL is off");
        return;
    }
    let memory = Memory::new(1 << 16);
    let flag = memory.at as u64;
    let done = flag + 64;
    let queue = memory.at as usize + 0x200;
    for round in 1..=3u64 {
        // D3D12_COMPARISON_FUNC_GREATER_EQUAL.
        let wait = crate::hold::ValueWait { address: flag, bytes: 8, comparison: 7, reference: round, mask: u64::MAX };
        queue::hold(queue, held_segment(vec![wait], done, round));
        assert!(queue::holds(queue), "round {round}: nothing held behind the memory wait");
        // SAFETY: a word of the test's own memory, as a title's CPU store.
        unsafe { (flag as *mut u64).write_volatile(round) };
        let start = Instant::now();
        while queue::holds(queue) {
            assert!(start.elapsed() < Duration::from_millis(40), "round {round}: held {:?} after the store", start.elapsed());
            std::thread::sleep(Duration::from_micros(200));
        }
        wait_for_word(done, round);
    }
}

/// One test of two chains at a time: whether there are two is the bridge's alone, for all that is submitted.
#[cfg(victory_dxc_metal)]
static CHAINS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `VICTORY_METAL_AB=apart` in the shell's environment: the first half, where all is one chain.
#[cfg(victory_dxc_metal)]
fn one_chain_by_the_halves() -> bool {
    std::env::var("VICTORY_METAL_AB").is_ok_and(|v| v == "apart") && !std::env::var("VICTORY_METAL_AB_FIRST").is_ok_and(|v| v == "b")
}

/// count-test.hlsl with a root view; `None` where it cannot be made.
#[cfg(victory_dxc_metal)]
fn count_pipeline(name: &str, m: &'static Metal) -> Option<ComputePipeline> {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    let layout = RootLayout {
        params: vec![Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All }],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    match m.compute_pipeline(&with_root_signature(COUNT, &layout.serialize()).expect("container")) {
        Ok(p) => Some(p),
        Err(e) if e.contains("VICTORY_MSC_LIB") => {
            println!("SKIPPED {name}: {e}");
            None
        }
        Err(e) => panic!("pipeline: {e}"),
    }
}

/// `VICTORY_METAL_COMPUTE_APART` (`metal::apart`): a long piece of compute in one command buffer, a short one of graphics
/// in the next, a long one of graphics in the third. No serial is called finished before what it covers is, though nothing
/// in the second waits for the first by the title; and the third's piece runs beside the first's: each is a row of small
/// dispatches one behind another, which leave the GPU's cores idle, so the third ends one piece after it was handed over,
/// and two pieces after the first was in one chain. (If the second buffer's closing wait held up the third, the time would
/// be that of one chain.) Writing a piece's commands takes the processor more than half as long as running them: the third
/// is handed over late, and the two times are nearer than one to two. The line drawn lies halfway between them.
///
/// The order of the serials is asserted; the times are not since 29 December 2026: what ran in the process before decides
/// them, it is not known how (alone the pieces ran one behind the other in 6 runs of 6, right behind
/// `behind_a_join_a_chain_reads_what_the_other_wrote` beside each other in 6 of 6). A run whose pieces did not run beside
/// each other says CHAINS NOT BESIDE. Before the switch is taken up again the times are to be asserted again.
#[cfg(victory_dxc_metal)]
#[test]
fn two_chains_run_beside_each_other_and_serials_finish_in_order() {
    let name = "two_chains_run_beside_each_other_and_serials_finish_in_order";
    let Some(m) = bridge(name) else { return };
    let Some(count) = count_pipeline(name, m) else { return };
    let _alone = CHAINS.lock().unwrap_or_else(|e| e.into_inner());
    const PAGE: usize = 0x1_0000;
    const LONG: u32 = 12_000;
    let memory = Memory::new(4 * PAGE);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let row = |s: &mut Stream, page: usize, times: u32| {
        for _ in 0..times {
            s.dispatch(count.handle, count.threads, (0, 0), &(w.gpu + (page * PAGE) as u64).to_le_bytes(), [1, 1, 1]);
            s.barrier();
        }
    };
    let at = |page: usize| {
        // SAFETY: the test's own memory; the GPU may be writing it.
        unsafe { memory.at.add(page * PAGE).cast::<u32>().read_volatile() }
    };
    // The time of all three pieces, and when the first and the third were handed over; those two of chains `chains`.
    let run = |chains: [u64; 2]| {
        memory.words().fill(0);
        let pieces = [(chains[0], 0, LONG), (1, 1, 1), (chains[1], 2, LONG)];
        let (mut serials, mut handed) = (Vec::new(), Vec::new());
        let started = Instant::now();
        for (chain, page, times) in pieces {
            let mut s = Stream::default();
            s.chain(chain, false);
            row(&mut s, page, times);
            serials.push((m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}")), page, times));
            handed.push(started.elapsed().as_secs_f64() * 1e3);
        }
        for &(serial, ..) in &serials {
            while m.completed() < serial {
                assert!(started.elapsed() < Duration::from_secs(20), "serial {serial} did not finish; {} did", m.completed());
                std::hint::spin_loop();
            }
            // (Everything up to it, not its own alone.)
            for &(_, page, times) in serials.iter().filter(|s| s.0 <= serial) {
                assert_eq!(at(page), times, "serial {serial} was called finished before the piece of page {page} was");
            }
        }
        [started.elapsed().as_secs_f64() * 1e3, handed[0], handed[2]]
    };
    let best = |chains: [u64; 2]| (0..4).map(|_| run(chains)).min_by(|a, b| a[0].total_cmp(&b[0])).unwrap();
    let ([apart, first, third], [in_order, alone, _]) = (best([2, 1]), best([1, 1]));
    let mut s = Stream::default();
    s.chain(0, false);
    s.fill(w.handle, 3 * PAGE as u64, 16, 1);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    // A piece's own time, from one chain: two of them behind the first's handing over.
    let piece = (in_order - alone) / 2.0;
    let (beside, behind) = (third.max(first) + piece, (first + piece).max(third) + piece);
    println!(
        "{name}: two chains {apart:.1} ms (the first handed over at {first:.1}, the third at {third:.1}), one {in_order:.1} (the first at \
         {alone:.1}): a piece takes {piece:.1}; to be expected {beside:.1} beside each other, {behind:.1} one behind the other"
    );
    if one_chain_by_the_halves() {
        println!("{name}: the half with one chain: the times are not compared");
    } else if behind < 1.1 * beside {
        println!("{name}: NOT JUDGED: the third was handed over when the first had all but run: the times cannot tell");
    } else {
        let most = (beside + behind) / 2.0;
        if apart >= most {
            println!(
                "CHAINS NOT BESIDE {name}: the third buffer's piece did not run beside the first's: {apart:.1} ms, {most:.1} at most, \
                 {beside:.1} beside each other, {behind:.1} one behind the other; so the order was hardly put to the test"
            );
        }
    }
    m.release(count.handle);
    m.release(w.handle);
}

/// `VICTORY_METAL_COMPUTE_APART`: behind a join each kind of reader finds what the other chain wrote in the command buffer
/// before: a pass's vertices right behind a pass that waits for nothing of it, those of the pass after the one that
/// joined (`VICTORY_METAL_RR_FRAG_WAIT=3` lets both begin before the pixels in front), a dispatch and a copy; and work of
/// ours with no join, both ways. What is read without a join is printed, not asserted: that it is wrong now and then says
/// that the chains are apart.
#[cfg(victory_dxc_metal)]
#[test]
fn behind_a_join_a_chain_reads_what_the_other_wrote() {
    use victory_shader::emit::root::{Param, ParamKind, RootLayout, Visibility, with_root_signature};
    const VS_READ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-vs-read.dxil"));
    const NONE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/metal-barrier-none.dxil"));
    let name = "behind_a_join_a_chain_reads_what_the_other_wrote";
    let Some(m) = bridge(name) else { return };
    let Some(count) = count_pipeline(name, m) else { return };
    let _alone = CHAINS.lock().unwrap_or_else(|e| e.into_inner());
    let layout = RootLayout {
        params: vec![
            Param { kind: ParamKind::Uav, register: 0, space: 0, visibility: Visibility::All },
            Param { kind: ParamKind::Constants { dwords: 4 }, register: 0, space: 0, visibility: Visibility::All },
        ],
        samplers: Vec::new(),
        flags: RootLayout::flags_for(false),
    };
    const RGBA8_UNORM: u64 = 70;
    let mut targets = RenderTargets { samples: 1, topology: 3, ..Default::default() };
    targets.colors[0] = RGBA8_UNORM;
    targets.blend[0] = blend_word(false, [1, 0, 0], [1, 0, 0], 15);
    let pipeline = |first: &[u8]| {
        let vertex = with_root_signature(first, &layout.for_stage(Visibility::Vertex).serialize()).unwrap();
        let pixel = with_root_signature(NONE, &layout.for_stage(Visibility::Pixel).serialize()).unwrap();
        m.render_pipeline(crate::metal::Program::Vertex(&vertex), Some(&pixel), &targets, &[]).unwrap_or_else(|e| panic!("pipeline: {e}")).handle
    };
    let (plain, reads) = (pipeline(DRAW_VS), pipeline(VS_READ));
    // Three parts of ALL words: what one chain writes, what is made of it, and what the other chain makes of that; then
    // a page of counters.
    const SIDE: usize = 256;
    const ALL: usize = SIDE * SIDE;
    const PART: u64 = ALL as u64 * 4;
    let memory = Memory::new(ALL * 4 * 4);
    let w = m.wrap(memory.at, memory.len).expect("wrap");
    let side = SIDE as u64;
    let target = m.texture(TextureArgs { kind: 2, format: RGBA8_UNORM, width: side, height: side, usage: 1 | 4, storage: 0, ..Default::default() }).expect("target");
    let delay = |s: &mut Stream| {
        for _ in 0..3000 {
            s.dispatch(count.handle, count.threads, (0, 0), &(w.gpu + 3 * PART).to_le_bytes(), [1, 1, 1]);
            s.barrier();
        }
    };
    let pass = |s: &mut Stream, pipeline: Handle, vertices: u32| {
        let mut arguments = w.gpu.to_le_bytes().to_vec();
        [SIDE as u32, 0, 0, 0].iter().for_each(|k: &u32| arguments.extend(k.to_le_bytes()));
        let attachment = stream::Attachment { texture: target.handle, load: 0, ..Default::default() };
        s.pass(&[(attachment, [0.0; 4])], None, None, (SIDE as u32, SIDE as u32), 1, 1);
        s.render_pipeline(pipeline, 0);
        s.raster(0, 0, 0, [0.0; 3], 0);
        s.viewports(&[[0.0, 0.0, SIDE as f32, SIDE as f32, 0.0, 1.0]]);
        s.scissors(&[[0, 0, SIDE as u32, SIDE as u32]]);
        s.args(stream::RenderStage::Vertex, (0, 0), &arguments);
        s.args(stream::RenderStage::Fragment, (0, 0), &arguments);
        s.draw(3, 0, vertices, 1, 0);
        s.end_pass();
    };
    let read = ALL / 3 * 3;
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum How {
        Pass,
        PassAfter,
        Copy,
        Ours,
        NoJoin,
    }
    // (The passes' geometry goes ahead of the pixels before it with level 3 alone, and only while the passes are not merged.)
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| "unset".into());
    let (level, merged) = (env("VICTORY_METAL_RR_FRAG_WAIT"), env("VICTORY_METAL_MERGE_PASSES"));
    println!("{name}: VICTORY_METAL_RR_FRAG_WAIT {level}, VICTORY_METAL_MERGE_PASSES {merged}");
    if level != "3" || !matches!(merged.as_str(), "unset" | "0") {
        println!("{name}: PassAfter proves nothing so: it wants VICTORY_METAL_RR_FRAG_WAIT=3 and no VICTORY_METAL_MERGE_PASSES");
    }
    let mut value = 0u8;
    for how in [How::Pass, How::PassAfter, How::Copy, How::Ours, How::NoJoin] {
        let mut wrong = [0; 2];
        for _ in 0..5 {
            value += 1;
            let join = !matches!(how, How::Ours | How::NoJoin);
            let submit = |mut s: Stream| m.submit(&mut s).unwrap_or_else(|bad| panic!("the stream stopped at word {bad}"));
            // The compute queues' chain writes, late.
            let mut s = Stream::default();
            s.chain(2, false);
            delay(&mut s);
            s.fill(w.handle, 0, PART, value);
            submit(s);
            // Graphics reads it.
            let mut s = Stream::default();
            s.chain(1, false);
            pass(&mut s, plain, 3);
            s.chain(1, join);
            match how {
                How::Pass | How::NoJoin => pass(&mut s, reads, read as u32),
                How::PassAfter => {
                    pass(&mut s, plain, 3);
                    s.barrier();
                    pass(&mut s, reads, read as u32);
                }
                How::Copy => s.copy((w.handle, 0), (w.handle, PART), PART),
                How::Ours => {
                    s.chain(4, false);
                    s.copy((w.handle, 0), (w.handle, PART), PART);
                    s.chain(5, false);
                }
            }
            submit(s);
            // And the compute queues' chain what graphics made.
            let mut s = Stream::default();
            s.chain(2, join);
            if how == How::Ours {
                s.chain(4, false);
            }
            s.copy((w.handle, PART), (w.handle, 2 * PART), PART);
            if how == How::Ours {
                s.chain(5, false);
            }
            let serial = submit(s);
            assert!(m.wait(serial, Duration::from_secs(10)) >= serial, "the GPU did not finish");
            let want = u32::from_ne_bytes([value; 4]);
            for (k, wrong) in wrong.iter_mut().enumerate() {
                *wrong += memory.words()[(k + 1) * ALL..][..read].iter().filter(|&&v| v != want).count();
            }
        }
        println!("{name}: {how:?}: words read before they were written: {} by graphics, {} by compute", wrong[0], wrong[1]);
        assert!(how == How::NoJoin || wrong == [0; 2], "{how:?}: {wrong:?} words read before they were written");
    }
    let mut s = Stream::default();
    s.chain(0, false);
    s.fill(w.handle, 3 * PART, 16, 1);
    let serial = m.submit(&mut s).expect("submit");
    assert!(m.wait(serial, Duration::from_secs(5)) >= serial, "the GPU did not finish");
    assert_eq!(m.errors(), 0, "a command buffer ended in an error");
    for h in [plain, reads, count.handle, target.handle, w.handle] {
        m.release(h);
    }
}
