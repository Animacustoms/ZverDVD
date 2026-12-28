//! Tests of the pieces of guarded blocks ([`super`]), each by writing: what is open and what is closed is what a write finds.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::SeqCst;

use super::super::parts::Over;
use super::super::tests::{free as give_back, pool, twin_views};
use super::super::{Tracked, guards, install, page_state, read_only, title_memory_aliased, track, track_copy, track_heap, writing};
use super::*;

/// The switch, on for this thread while this lives.
struct Here;

impl Here {
    /// None, said, where no part of a block can be guarded apart.
    fn new(name: &str) -> Option<(Self, usize)> {
        HERE.with(|h| h.set(true));
        let here = Self;
        install();
        let size = try_sizes(None);
        if size.is_none() {
            println!("SKIPPED {name}: no part of a 64 KiB block can be guarded apart here");
        }
        size.map(|size| (here, size))
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        HERE.with(|h| h.set(false));
    }
}

fn store(at: usize, value: u64) {
    // SAFETY: committed title memory of the test; a guarded block faults and is opened by the handler.
    unsafe { (at as *mut u64).write_volatile(value) };
}

fn load(at: usize) -> u64 {
    // SAFETY: as above.
    unsafe { (at as *const u64).read_volatile() }
}

/// Whether a piece of block `page` is open.
fn has_open(page: usize) -> bool {
    guards(Over::pages(&[page]).alone()).at(page).exempt.contains_key(&page)
}

/// A texture on the first quarter of the block at `at` and 100 bytes more, taken; with the last of its block written after
/// that, which marks nobody.
fn texture_with_a_write_beside(at: usize) -> Tracked {
    let (page, len) = (at / PAGE, PAGE / 4 + 100);
    let t = track(at, len, true).expect("runtime memory is tracked");
    assert_eq!(t.take(at, at + len), [(at, at + len)]);
    assert!(read_only(at) && read_only(at + PAGE - 8));
    store(at + PAGE - 8, 7);
    assert_eq!(load(at + PAGE - 8), 7);
    assert!(!t.changed(page) && t.clean(), "a write beside the texture marked it");
    assert!(page_state(page).0 && has_open(page) && read_only(at), "the block is still guarded");
    t
}

#[test]
fn what_can_be_guarded_apart_is_found_by_writing() {
    if let Some((_here, size)) = Here::new("what_can_be_guarded_apart_is_found_by_writing") {
        println!("pieces of {} KiB", size >> 10);
        assert!([4 << 10, 16 << 10].contains(&size) && tried(size), "the same again");
    }
}

/// All that no texture has a byte of is open after one write, and what one has is guarded: its last piece whole, of which it
/// has 100 bytes.
#[test]
fn a_write_beside_a_texture_leaves_it_clean() {
    let Some((_here, size)) = Here::new("a_write_beside_a_texture_leaves_it_clean") else { return };
    let p = pool(1);
    let page = p / PAGE;
    let t = texture_with_a_write_beside(p);
    let last = p + PAGE / 4;
    for k in (0..PAGE / size).map(|k| p + k * size) {
        assert_eq!(read_only(k), k <= last, "the piece at {:#x}", k - p);
    }
    // In the texture's last piece, past its end: not told apart, so it is marked, and the block is open whole.
    store(last + 200, 8);
    assert!(t.changed(page) && writable(p) && !has_open(page) && !page_state(page).0);
    assert!(!t.take(p, p + PAGE).is_empty());
    assert!(read_only(p) && read_only(p + PAGE - 8), "guarded whole again");
    store(p + 8, 9);
    assert!(t.changed(page), "a write into the texture");
    drop(t);
    give_back(p);
}

/// Two textures in one block, and a write between them.
#[test]
fn a_write_between_two_textures_marks_neither() {
    let Some((_here, size)) = Here::new("a_write_between_two_textures_marks_neither") else { return };
    let p = pool(1);
    let page = p / PAGE;
    let (low, high) = (track(p, 512, true).expect("tracked"), track(p + PAGE - 512, 512, true).expect("tracked"));
    let take = || (low.take(p, p + 512).len(), high.take(p + PAGE - 512, p + PAGE).len());
    assert_eq!(take(), (1, 1));
    store(p + PAGE / 2, 7);
    assert!(low.clean() && high.clean());
    assert!(read_only(p) && read_only(p + PAGE - 8) && writable(p + size) && writable(p + PAGE - size - 8));
    // (By blocks, as before: a write into one of them marks both.)
    store(p + PAGE - 8, 8);
    assert!(low.changed(page) && high.changed(page));
    drop((low, high));
    give_back(p);
}

/// The block shown at two addresses: written through the one the texture is not at, and with a texture at each.
#[test]
fn a_write_beside_a_texture_through_another_mapping() {
    let Some((_here, _)) = Here::new("a_write_beside_a_texture_through_another_mapping") else { return };
    let (a, b) = twin_views(1);
    let len = PAGE / 4 + 100;
    let t = track(a, len, true).expect("views are tracked");
    assert_eq!(t.take(a, a + len).len(), 1);
    assert!(read_only(b));
    store(b + PAGE - 8, 7);
    assert_eq!(load(a + PAGE - 8), 7);
    assert!(t.clean() && has_open(b / PAGE) && !has_open(a / PAGE));
    // In the texture's last piece, past its end: were guarding by 4 KiB rounded to 16, it would go unseen.
    store(b + PAGE / 4 + 200, 8);
    assert!(t.changed(a / PAGE), "the texture's last piece, written through the other mapping");
    assert_eq!(t.take(a, a + len).len(), 1);
    store(b + 8, 8);
    assert!(t.changed(a / PAGE), "the texture's bytes, written through the other mapping");
    // One at the other address over the block's end: what is beside the first is not free any more.
    let u = track(b + PAGE - 512, 512, true).expect("views are tracked");
    assert_eq!((t.take(a, a + len).len(), u.take(b, b + PAGE).len()), (1, 1));
    store(a + PAGE - 8, 9);
    assert!(u.changed(b / PAGE), "a write into the texture at the other address");
}

/// A view of Metal's own memory, put under the address past Wine as the title's physical pages are: what can be guarded apart
/// there, and a write beside a texture and one into its last piece. The trial leaves the bytes as they were.
#[test]
fn a_view_of_metals_memory_is_guarded_by_pieces_too() {
    let name = "a_view_of_metals_memory_is_guarded_by_pieces_too";
    let Some((_here, size)) = Here::new(name) else { return };
    if crate::metal::metal().is_none() || !super::super::rosetta() {
        println!("SKIPPED {name}: no Metal bridge, or not under Rosetta");
        return;
    }
    let heap = crate::alias::MetalPhysicalHeap::new(PAGE).expect("a section");
    let p = pool(1);
    // SAFETY: our block; the section outlives it.
    assert!(unsafe { heap.alias_view(p, 0, PAGE) });
    let bytes = || (0..PAGE).step_by(8).map(|k| load(p + k)).collect::<Vec<_>>();
    (0..PAGE).step_by(8).for_each(|k| store(p + k, 0x5a00_0000 | k as u64));
    let before = bytes();
    let hold = [4 << 10, 16 << 10].map(|size| holds(p, size));
    println!("in a view of Metal's memory pieces of 4 KiB hold: {}, of 16 KiB: {}; in our own memory {} KiB do", hold[0], hold[1], size >> 10);
    assert!(bytes() == before && writable(p) && writable(p + PAGE - 8), "the trial changed the view");
    if holds(p, size) {
        let t = texture_with_a_write_beside(p);
        assert_eq!(load(heap.cpu_address() + PAGE - 8), 7);
        store(p + PAGE / 4 + 200, 8);
        assert!(t.changed(p / PAGE), "the texture's last piece");
        drop(t);
    } else {
        println!("(in the game another size is taken, or none: {size} bytes do not hold here)");
    }
    give_back(p);
    drop(heap);
}

/// Metal wraps the memory of a block with open pieces: the pieces stay as they were, and the GPU writes to an open one and to
/// a guarded one alike.
#[test]
fn a_block_with_pieces_wrapped_for_the_gpu() {
    use crate::metal::memory::{translate, unwrap, wrap};
    let name = "a_block_with_pieces_wrapped_for_the_gpu";
    let Some((_here, _)) = Here::new(name) else { return };
    let Some(m) = crate::metal::metal() else {
        println!("SKIPPED {name}: no Metal bridge");
        return;
    };
    let (p, from) = (pool(1), pool(1));
    let page = p / PAGE;
    let t = texture_with_a_write_beside(p);
    (0..PAGE).step_by(8).for_each(|k| store(from + k, 0xa500_0000 | k as u64));
    wrap(from, PAGE);
    wrap(p, PAGE);
    // With both switches the bridge joins the block, cut before its first wrap, and opens it for that: then it is open and
    // changed for the guards too, never open and taken for guarded.
    let joins = switch() && std::env::var("VICTORY_METAL_WRITABLE_ALIAS").is_ok_and(|v| v == "1");
    let kept = page_state(page).0;
    assert!(kept || joins, "wrapping opened the block");
    let as_told = || if kept { read_only(p) && writable(p + PAGE - 8) } else { writable(p) && writable(p + PAGE - 8) && t.changed(page) };
    assert!(has_open(page) == kept && as_told(), "wrapping changed what is guarded");
    let place = |at: usize| translate(at as u64, 256).map(|w| (w.handle, w.offset)).expect("wrapped");
    let mut s = crate::metal::Stream::default();
    for k in [0, PAGE - 256] {
        s.copy(place(from + k), place(p + k), 256);
    }
    let serial = m.submit(&mut s).expect("submitted");
    assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial);
    for k in [0, 248, PAGE - 256, PAGE - 8] {
        assert_eq!(load(p + k), 0xa500_0000 | k as u64, "the GPU's bytes at {k:#x}");
    }
    assert!(as_told(), "the GPU's writes changed what is guarded");
    // (Wrapping marked the texture: a write in that moment would have been missed.)
    t.take(p, p + PAGE);
    assert!(page_state(page).0 && read_only(p), "taken, the block is guarded");
    store(p + PAGE - 8, 9);
    assert!(t.clean(), "a write beside the texture marked it");
    // Wrapped once, the block is taken as it is however it is cut.
    unwrap(p, PAGE);
    wrap(p, PAGE);
    assert!(translate(p as u64, 256).is_some() && page_state(page).0 && has_open(page) && read_only(p), "wrapped again");
    t.take(p, p + PAGE);
    store(p + 8, 9);
    assert!(t.changed(page), "a write into the texture");
    drop(t);
    unwrap(p, PAGE);
    unwrap(from, PAGE);
    give_back(from);
    give_back(p);
}

/// What the bridge opened past the guards ([`super::super::opened_past`]) counts as written and is open in truth, its pieces
/// forgotten; the next take guards it as ever. A block beside it stays as it is.
#[test]
fn a_block_opened_past_the_guards_is_changed_and_open() {
    let Some((_here, _)) = Here::new("a_block_opened_past_the_guards_is_changed_and_open") else { return };
    let (p, q) = (pool(1), pool(1));
    let (page, beside) = (p / PAGE, q / PAGE);
    let (t, u) = (texture_with_a_write_beside(p), texture_with_a_write_beside(q));
    super::super::opened_past(p, 0);
    assert!(page_state(page).0 && t.clean(), "nothing was opened");
    super::super::opened_past(p, PAGE);
    assert!(!page_state(page).0 && !has_open(page) && writable(p) && writable(p + PAGE - 8), "still taken for guarded");
    assert!(t.changed(page), "not looked at again");
    assert!(page_state(beside).0 && has_open(beside) && read_only(q) && !u.changed(beside), "the block beside");
    t.take(p, p + PAGE);
    assert!(page_state(page).0 && read_only(p) && !t.changed(page), "taken, it is guarded");
    store(p + 8, 9);
    assert!(t.changed(page), "a write into the texture");
    drop((t, u));
    give_back(p);
    give_back(q);
}

/// The same write that finds its piece open again and again is let through three times, then the whole block is opened.
#[test]
fn a_write_that_keeps_faulting_in_an_open_piece_opens_the_block() {
    let Some((_here, _)) = Here::new("a_write_that_keeps_faulting_in_an_open_piece_opens_the_block") else { return };
    let p = pool(1);
    let page = p / PAGE;
    let t = texture_with_a_write_beside(p);
    let again = |at: usize| open_beside(&mut guards(Over::pages(&[page])), at);
    assert_eq!([again(p + PAGE - 8), again(p + PAGE - 8), again(p + PAGE - 8), again(p + PAGE - 8)], [true, true, true, false]);
    assert_eq!([again(p + PAGE - 8), again(p + PAGE - 8), again(p + PAGE - 8), again(p + PAGE - 8)], [true, true, true, false], "the count began anew");
    assert!(again(p + PAGE - 16), "another write");
    drop(t);
    give_back(p);
}

/// A tracker that comes to a block with an open piece, at its address or at another showing the same memory, sees the writes
/// there.
#[test]
fn a_new_tracker_closes_the_pieces() {
    let Some((_here, _)) = Here::new("a_new_tracker_closes_the_pieces") else { return };
    let (a, b) = twin_views(1);
    for at in [a, b] {
        let t = texture_with_a_write_beside(a);
        let u = track(at, PAGE, true).expect("views are tracked");
        assert!(!has_open(a / PAGE) && read_only(a + PAGE - 8), "open under a new tracker");
        assert_eq!(u.take(at, at + PAGE), [(at, at + PAGE)]);
        assert!(u.clean());
        store(a + PAGE - 8, 8);
        assert!(u.changed(at / PAGE), "a write was missed");
        drop((t, u));
    }
}

/// Bytes shaders may write keep the whole block guarded, as before.
#[test]
fn armed_bytes_close_the_pieces() {
    let Some((_here, _)) = Here::new("armed_bytes_close_the_pieces") else { return };
    let p = pool(1);
    let page = p / PAGE;
    let t = texture_with_a_write_beside(p);
    t.arm(p, p + PAGE / 4);
    assert!(!has_open(page) && read_only(p + PAGE - 8));
    store(p + PAGE - 8, 8);
    assert!(t.changed(page) && t.has_saved(page));
    t.disarm();
    drop(t);
    give_back(p);
}

/// The block comes to be shown at another address, where a tracker holds all of it.
#[test]
fn a_link_closes_the_pieces() {
    let Some((_here, _)) = Here::new("a_link_closes_the_pieces") else { return };
    // (Views of two sections: only the guards take them for the same memory.)
    let ((a, _), (c, _)) = (twin_views(1), twin_views(1));
    let u = track(c, PAGE, true).expect("views are tracked");
    assert_eq!(u.take(c, c + PAGE).len(), 1);
    let t = texture_with_a_write_beside(a);
    title_memory_aliased(c, &[a]);
    assert!(!has_open(a / PAGE) && read_only(a + PAGE - 8));
    assert!(u.clean());
    store(a + PAGE - 8, 8);
    assert!(u.changed(c / PAGE), "a write was missed");
    drop((t, u));
}

/// Beside a buffer's copy or a view heap, and beside a texture that shares its block with one, a write marks as before.
#[test]
fn only_blocks_of_textures_alone_are_opened_in_part() {
    let Some((_here, _)) = Here::new("only_blocks_of_textures_alone_are_opened_in_part") else { return };
    let others: [(&str, fn(usize, usize, bool) -> Option<Tracked>); 2] = [("a copy", track_copy), ("a heap", track_heap)];
    for (of, track_other) in others {
        for with_texture in [false, true] {
            let p = pool(1);
            let page = p / PAGE;
            let other = track_other(p, 512, true).expect("tracked");
            let texture = with_texture.then(|| track(p + 1024, 512, true).expect("tracked"));
            assert_eq!(other.take(p, p + 512).len(), 1);
            if let Some(t) = &texture {
                assert_eq!(t.take(p, p + PAGE).len(), 1);
            }
            store(p + PAGE - 8, 7);
            assert!(other.changed(page) && writable(p) && !has_open(page), "{of}, a texture beside it: {with_texture}");
            assert!(texture.as_ref().is_none_or(|t| t.changed(page)));
            drop((other, texture));
            give_back(p);
        }
    }
}

/// A write the guards are told of, and the last tracker going, open the whole block: no piece is remembered.
#[test]
fn an_opened_block_has_no_pieces() {
    let Some((_here, _)) = Here::new("an_opened_block_has_no_pieces") else { return };
    let p = pool(1);
    let page = p / PAGE;
    let t = texture_with_a_write_beside(p);
    drop(writing(p + PAGE - 8, 8));
    assert!(t.changed(page) && !has_open(page) && writable(p));
    assert!(!t.take(p, p + PAGE).is_empty());
    assert!(read_only(p) && read_only(p + PAGE - 8));
    store(p + PAGE - 8, 8);
    assert!(t.clean() && has_open(page));
    drop(t);
    assert!(!has_open(page) && !page_state(page).0 && writable(p), "nobody's any more");
    give_back(p);
}

/// Under the guard lock a block opened by its holder is told from one with open pieces.
#[test]
fn a_block_with_pieces_is_not_taken_for_one_opened_whole() {
    let Some((_here, size)) = Here::new("a_block_with_pieces_is_not_taken_for_one_opened_whole") else { return };
    let p = pool(1);
    let page = p / PAGE;
    // (The texture at the block's end: the first piece is an open one.)
    let t = track(p + PAGE - 512, 512, true).expect("tracked");
    assert_eq!(t.take(p, p + PAGE).len(), 1);
    store(p, 7);
    assert!(t.clean() && writable(p));
    let open = |g: &Sole| super::super::open_though_guarded(g.at(page)).contains(&page);
    {
        let g = guards(Over::pages(&[page]));
        assert_eq!(g.at(page).closed_at(page), p + PAGE - size);
        assert!(!open(&g));
        assert!(protect(p, PAGE, true));
        assert!(open(&g), "open whole and called guarded");
        assert!(protect(p, PAGE, false) && protect(p, PAGE - size, true));
    }
    drop(t);
    give_back(p);
}

/// While one thread writes into a texture and beside it, others come to watch the whole block and go: whoever has taken the
/// block and then sees a value change was told of it.
#[test]
fn no_write_is_missed_by_trackers_that_come_and_go() {
    let Some((_here, _)) = Here::new("no_write_is_missed_by_trackers_that_come_and_go") else { return };
    let (a, b) = twin_views(1);
    let t = track(a, PAGE / 4, true).expect("views are tracked");
    let (beside, done) = (a + PAGE - 8, AtomicBool::new(false));
    let mut seen = 0;
    std::thread::scope(|s| {
        s.spawn(|| {
            let _here = Here::new("the writer");
            for n in 1.. {
                if done.load(SeqCst) {
                    break;
                }
                store(beside, n);
                if n % 1000 == 0 {
                    store(a + 8, n);
                }
            }
        });
        for turn in 0..3000 {
            t.take(a, a + PAGE / 4);
            let at = if turn % 2 == 0 { a } else { b };
            let u = track(at, PAGE, true).expect("views are tracked");
            u.take(at, at + PAGE);
            let (texel, first) = (load(a + 8), load(beside));
            // (A write that faults takes its time.)
            let since = std::time::Instant::now();
            while load(beside) == first && since.elapsed().as_micros() < 200 {
                std::hint::spin_loop();
            }
            let (texel_now, now) = (load(a + 8), load(beside));
            if now != first {
                seen += 1;
                assert!(u.changed(at / PAGE), "turn {turn}: {first} became {now} and nobody was told");
            }
            assert!(texel_now == texel || t.changed(a / PAGE), "turn {turn}: a write into the texture");
        }
        done.store(true, SeqCst);
    });
    println!("writes seen after a take: {seen} of 3000 turns");
    assert!(seen > 0, "the writer never came in between: nothing was tested");
}

#[test]
fn the_pieces_of_a_range() {
    let of = |start: usize, end: usize| pieces_of(2, (2 * PAGE + start, 2 * PAGE + end), 4 << 10);
    assert_eq!((of(0, 1), of(0, 4096), of(4095, 4097), of(PAGE - 1, PAGE)), (1, 1, 3, 1 << 15));
    assert_eq!((of(0, PAGE), of(5, 5), of(PAGE, 2 * PAGE)), (u16::MAX, 0, 0));
    assert_eq!(pieces_of(2, (0, 2 * PAGE), 4 << 10), 0);
    assert_eq!(pieces_of(2, (0, 9 * PAGE), 16 << 10), 0b1111);
    assert_eq!(run_around(0b1111_0000_1111_0000, 5), (4, 8));
    assert_eq!((run_around(1, 0), run_around(1 << 15, 15), run_around(u16::MAX, 7)), ((0, 1), (15, 16), (0, 16)));
}

#[test]
fn the_line_says_what_was_opened() {
    let line = text(4096, 10.0, [50, 400, 5, 20], 7);
    assert!(line.starts_with("; writes beside textures (VICTORY_WATCH_SUBPAGES, pieces of 4 KiB): 5.0 faults a frame marked nobody and opened 40.0 pieces"), "{line}");
    assert!(line.ends_with("0.5 found theirs open, 2.0 blocks guarded whole again, 7 blocks with open pieces now"), "{line}");
}
