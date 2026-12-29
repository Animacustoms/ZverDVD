//! mac (`VICTORY_METAL_FENCE_DEPS=causes`, off by default; log only): what
//! the title's *picking* of draws waits for, and which of those waits its
//! own barriers show to be for nothing.
//!
//! Picking (the programs with [`NAME`] in theirs) chooses the draws of the next
//! pass. Today it waits for all the shading of the pass before it. HybridMac
//! (bobaknabe, 17f0c32, GPL-3.0-or-later, `WINMAC_M4_SHADOW_OVERLAP`) lets it
//! wait for that pass's geometry alone, by a list of programs made from the
//! translations and looked at once by hand. `VICTORY_METAL_SHADOW_OVERLAP=check`
//! counts by such a list, and the list is of no use once a switch changes the
//! translations. This count needs none:
//!
//! - **the programs** are known by the names in the title's own containers
//!   ([`NAME`]), which neither our translator nor a switch changes;
//! - **the witness** is the title's barriers. If the pixels of a pass read a
//!   buffer that the picking behind it writes, the title has to put a barrier
//!   between the two whose sync before has the pixels in it. Such a record
//!   holds the picking here ([`why_held`]), as does all that is not told.
//!
//! What the reading of the programs gives (36 programs with that name in our
//! translations of 21 December, all of them): they write buffers and no
//! texture, and what textures they read they read as a pyramid, at a level
//! worked out from the size of the first. So a pass whose targets have one
//! level each draws nothing they read, and one with a target of several
//! levels or samples, or that counts visible pixels, holds ([`Event::Apart`]).
//!
//! A wait may also be handed on: pixels to vertices, both reading, and then
//! vertices to the picking's write. The first record holds nothing, and the
//! buffer is remembered, so the second does ([`Series::passed`]).
//!
//! What a picking let go still waits for: all compute and copies before it,
//! and the *geometry* of the passes before it, which reads what the picking
//! writes. So a record whose work before is the input assembly's, the
//! vertices' or the indirect arguments' holds nothing here, unlike in
//! [`super::barrier_journal`], whose rules do not wait for geometry.
//!
//! The probe of 23 December (any compute behind any pass, and a spoiled
//! picture) had none of these conditions.
//!
//! **Nothing is let go**: the bridge works out the milliseconds ("picking"
//! there) by its model of the schedule. That a title names every such wait is
//! D3D12's rule, not something this count proves.

use std::sync::Mutex;

use super::Stream;
use super::barrier_journal::Event;
use super::fence_deps::{Place, is_target, sign};
use crate::barrier_classes::{Raw, no_pixels_before};

/// What the names of the picking programs have in common; around it stand
/// what is picked and how.
const NAME: &[u8] = b"BatchCull";

static PROGRAMS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether a compute container is of a picking program: a name `CS_...` with
/// [`NAME`] in it.
fn picks(container: &[u8]) -> bool {
    let of_name = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_';
    container.split(|c| !of_name(c)).any(|word| {
        word.windows(3).position(|w| w == b"CS_").is_some_and(|at| word[at..].windows(NAME.len()).any(|w| w == NAME))
    })
}

/// The title passed shader container `container` for the first time, `hash`
/// as logged. Nothing without the switch.
#[cfg(windows)]
pub(crate) fn note_program(stage: &str, hash: &str, container: &[u8]) {
    if stage == "compute" && super::fence_causes::on() && picks(container) {
        PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).push(hash.to_owned());
    }
}

/// Whether the program with this hash picks draws (asked with the switch
/// alone).
pub(crate) fn is_picking(hash: &str) -> bool {
    PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|h| h == hash)
}

/// Why a picking waits as it does today, in the line's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Why {
    /// A record with a call of the older kind, a split one, or a side not told.
    Untold = 0,
    /// It names no resource, and pixels may be before it.
    General = 1,
    /// A buffer the pixels before may have read or written.
    Buffer = 2,
    /// A texture the pixels before wrote through an unordered view.
    Texture = 3,
    /// A pass with a target of several levels or samples, or counted pixels.
    Apart = 4,
    /// Another command of the title's that orders work.
    Command = 5,
    /// The boundary of two `ExecuteCommandLists`, a wait, another queue.
    Boundary = 6,
    /// A program of the passes takes an unordered view (the third rule alone).
    Signs = 7,
}
const WHYS: usize = 8;
const WHY_NAMES: [&str; WHYS] = [
    "a record not told",
    "one that names nothing",
    "a buffer of the pixels'",
    "a texture the pixels wrote",
    "a target of several levels or samples, or counted pixels",
    "another command",
    "a boundary of calls or a wait",
    "an unordered view in the passes' programs",
];
const fn bit(why: Why) -> u32 {
    1 << why as u32
}

/// The rules, in the order of the word's bits and of the bridge's
/// `FD_PICK`: whether a rule asks the barriers, and the programs' signs.
/// The first is HybridMac's idea without its list of pixel programs, a
/// size; the second is the one to decide by; the third besides trusts no
/// pass whose programs may write.
const RULES: [(bool, bool); Stream::RUN_PICKS] = [(false, false), (true, false), (true, true)];

/// `D3D12_BARRIER_SYNC_SPLIT`.
const SPLIT: u32 = 0x8000_0000;

/// `D3D12_BARRIER_ACCESS_NO_ACCESS`.
const NO_ACCESS: u32 = 0x8000_0000;

/// `D3D12_BARRIER_ACCESS`: reads alone, or no access where `none`.
fn reads(access: u32, none: bool) -> bool {
    const READS: u32 = 0x1 | 0x2 | 0x4 | 0x40 | 0x80 | 0x200 | 0x800 | 0x2000;
    access != 0 && access & !(READS | if none { NO_ACCESS } else { 0 }) == 0
}

/// `D3D12_BARRIER_SYNC`: drawing alone (draw, index input, vertices, pixels,
/// depth and stencil, render target).
fn draws_alone(sync: u32) -> bool {
    const DRAWS: u32 = 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x40;
    sync != 0 && sync & !DRAWS == 0
}

fn among(all: &[(usize, Place)], res: usize, at: Place) -> bool {
    all.iter().any(|&(other, place)| is_target(res, at, other, place))
}

/// Whether the title says that pixels wrote the resource, or are to, but as
/// a target of a pass (that is known from the pass).
fn pixels_write(r: &Raw) -> bool {
    let side = |sync, access| !reads(access, true) && !no_pixels_before(sync);
    r.resource != 0 && (!r.told || side(r.syncs.0, r.accesses.0) || side(r.syncs.1, r.accesses.1))
}

/// Whether the record takes a buffer from reads to reads, both sides told.
/// (No sync may mean that its memory was, or will be, another's: N-956 of the
/// notes.)
fn read_to_read(r: &Raw) -> bool {
    r.syncs.0 != 0 && r.syncs.1 != 0 && reads(r.accesses.0, false) && reads(r.accesses.1, false)
}

/// Why record `r`, whose resource is at `at`, holds a picking behind the
/// passes of `series`.
fn why_held(r: &Raw, at: Place, series: &Series) -> Option<Why> {
    let Series { targets, wrote, passed, .. } = series;
    if !r.told || (r.syncs.0 | r.syncs.1) & SPLIT != 0 {
        return Some(Why::Untold);
    }
    // The work before is compute's, a copy's, or the geometry's, and those are waited for. But that work may itself
    // have been told to wait for the pixels, by a record before this one: then this one hands their end on.
    if no_pixels_before(r.syncs.0) {
        // (Of a texture they wrote a read is enough, of a buffer they read it takes more.)
        let (texture, buffer) = (!draws_alone(r.syncs.1), !read_to_read(r));
        if r.resource == 0 {
            // Of every resource, so of those handed on too.
            return passed.iter().any(|(_, at)| if at.texture != 0 { texture } else { buffer }).then_some(Why::General);
        }
        // A buffer with no access before: its memory was another's, and the pixels may have used that.
        if at.texture == 0 && r.accesses.0 & NO_ACCESS != 0 {
            return Some(Why::Buffer);
        }
        let (held, why) = if at.texture != 0 { (texture, Why::Texture) } else { (buffer, Why::Buffer) };
        return (held && among(passed, r.resource, at)).then_some(why);
    }
    if r.resource == 0 {
        return Some(Why::General);
    }
    // A target: the picking reads none (one of several levels holds by its pass) and writes no texture.
    if among(targets, r.resource, at) {
        return None;
    }
    let read_before = reads(r.accesses.0, true) && !among(wrote, r.resource, at);
    if at.texture != 0 {
        // A texture the pixels read: the picking writes none. One they wrote: only if work besides drawing may read it now.
        return (!read_before && !draws_alone(r.syncs.1)).then_some(Why::Texture);
    }
    // A buffer (or a texture that ours does not know): a read to a read and nothing else.
    (!(read_before && read_to_read(r))).then_some(Why::Buffer)
}

/// One rule's series: the passes since the last dispatch that waited for
/// their pixels.
#[derive(Clone, Debug, Default)]
struct Series {
    standing: bool,
    /// [`Why`]'s bits.
    held: u32,
    targets: Vec<(usize, Place)>,
    wrote: Vec<(usize, Place)>,
    /// What a record handed on that holds nothing itself: a buffer from the
    /// pixels' reads to other reads, a texture they wrote to drawing. What
    /// waits for those waits for the pixels.
    passed: Vec<(usize, Place)>,
}

impl Series {
    fn hold(&mut self, why: Why) {
        if self.standing {
            self.held |= bit(why);
        }
    }

    fn barrier(&mut self, records: &[(Raw, Place)]) {
        if !self.standing {
            return;
        }
        for (r, at) in records.iter().filter(|(r, _)| pixels_write(r)) {
            if !self.wrote.contains(&(r.resource, *at)) {
                self.wrote.push((r.resource, *at));
            }
        }
        for (r, at) in records {
            let why = why_held(r, *at, self);
            self.held |= why.map_or(0, bit);
            // (No sync before: nothing is waited for, so nothing is handed on.)
            let of_pixels = r.syncs.0 != 0
                && !no_pixels_before(r.syncs.0)
                && !among(&self.targets, r.resource, *at)
                && (at.texture == 0 || among(&self.wrote, r.resource, *at));
            if why.is_none() && of_pixels && !self.passed.contains(&(r.resource, *at)) {
                self.passed.push((r.resource, *at));
            }
        }
    }

    fn end(&mut self) {
        (self.standing, self.held) = (false, 0);
        self.targets.clear();
        self.wrote.clear();
        self.passed.clear();
    }
}

/// The rules over the submissions, and the counts since the last line.
#[derive(Debug, Default)]
pub(super) struct Walk {
    rules: [Series; Stream::RUN_PICKS],
    /// The dispatch that comes next picks.
    next_picks: bool,
    /// The picking dispatches; those with a pass before them since the last
    /// dispatch that waited by the second rule; those let go by each rule;
    /// and those of the second number that a reason holds: at all, alone.
    dispatches: u64,
    behind: u64,
    goes: [u64; Stream::RUN_PICKS],
    why: [[u64; 2]; WHYS],
}

impl Walk {
    fn hold(&mut self, why: Why) {
        for series in &mut self.rules {
            series.hold(why);
        }
    }

    /// Another call, another queue, or a wait stands before what comes.
    pub(super) fn boundary(&mut self) {
        self.hold(Why::Boundary);
    }

    /// An event; for a dispatch, the bits of the rules that let it go.
    pub(super) fn event(&mut self, event: &Event) -> u64 {
        match event {
            Event::Drawn(targets) => {
                for series in &mut self.rules {
                    series.standing = true;
                    for target in targets {
                        if !series.targets.contains(target) {
                            series.targets.push(*target);
                        }
                    }
                }
            }
            Event::Apart => self.hold(Why::Apart),
            Event::Command => self.hold(Why::Command),
            Event::Signs(signs) if signs & sign::UNORDERED != 0 => {
                for (series, _) in self.rules.iter_mut().zip(RULES).filter(|(_, (_, signs))| *signs) {
                    series.hold(Why::Signs);
                }
            }
            Event::Signs(_) => {}
            Event::Barrier(records) => {
                for (series, _) in self.rules.iter_mut().zip(RULES).filter(|(_, (barriers, _))| *barriers) {
                    series.barrier(records);
                }
            }
            Event::Picks => self.next_picks = true,
            Event::Dispatch { .. } => return self.dispatch(),
        }
        0
    }

    fn dispatch(&mut self) -> u64 {
        if !std::mem::take(&mut self.next_picks) {
            self.rules.iter_mut().for_each(Series::end);
            return 0;
        }
        self.dispatches += 1;
        let told = &self.rules[1];
        self.behind += u64::from(told.standing);
        for (k, [any, alone]) in self.why.iter_mut().enumerate() {
            *any += u64::from(told.held >> k & 1);
            *alone += u64::from(told.held == 1 << k);
        }
        let mut bits = 0;
        for (k, series) in self.rules.iter_mut().enumerate() {
            if series.standing && series.held == 0 {
                bits |= 1 << k;
                self.goes[k] += 1;
            } else {
                series.end();
            }
        }
        bits
    }

    /// The line's words since the last one, for `frames` frames.
    pub(super) fn line(&mut self, frames: f64) -> String {
        let a = |n: u64| format!("{:.1}", n as f64 / frames);
        let why: Vec<String> = WHY_NAMES.iter().zip(self.why).filter(|(_, n)| n[0] != 0).map(|(name, [any, alone])| format!("{name} {} ({})", a(any), a(alone))).collect();
        let s = format!(
            "picking (VICTORY_METAL_FENCE_DEPS=causes; a frame; log only): programs known by name {}, their dispatches {}, let go by each rule, in the order of \
             the bridge's \"picking\" line: {}; first ones behind a pass, by the second rule, {}, of them held by (in brackets: by that alone): {}",
            PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).len(),
            a(self.dispatches),
            self.goes.map(a).join(", "),
            a(self.behind),
            if why.is_empty() { "nothing".to_owned() } else { why.join("; ") }
        );
        (self.dispatches, self.behind) = (0, 0);
        (self.goes, self.why) = Default::default();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPUTE: u32 = 0x80;
    const PIXEL: u32 = 0x10;
    const VERTEX: u32 = 0x8;
    const INDIRECT: u32 = 0x800;
    const TARGET_SYNC: u32 = 0x40;
    const TARGET: u32 = 0x8;
    const UNORDERED: u32 = 0x10;
    const RESOURCE: u32 = 0x80;
    const ARGUMENT: u32 = 0x200;
    /// The bits of all three rules, of the first alone, of the first two.
    const ALL: u64 = 0b111;
    const FIRST: u64 = 0b001;
    const NOT_THIRD: u64 = 0b011;

    fn buffer(resource: usize, syncs: (u32, u32), accesses: (u32, u32)) -> (Raw, Place) {
        (Raw { resource, syncs, accesses, told: true }, Place::default())
    }
    fn texture(resource: usize, syncs: (u32, u32), accesses: (u32, u32)) -> (Raw, Place) {
        (buffer(resource, syncs, accesses).0, at(resource))
    }
    fn at(res: usize) -> Place {
        Place { texture: res as u64, ..Place::default() }
    }
    fn drawn(res: usize) -> Event {
        Event::Drawn(vec![(res, at(res))])
    }
    const DISPATCH: Event = Event::Dispatch { writes: true };

    fn run(w: &mut Walk, events: &[Event]) -> u64 {
        events.iter().map(|e| w.event(e)).last().unwrap()
    }
    /// A pass into target 1, `between`, and a picking behind it.
    fn picking(between: &[Event]) -> u64 {
        let mut w = Walk::default();
        w.event(&drawn(1));
        between.iter().for_each(|e| {
            w.event(e);
        });
        run(&mut w, &[Event::Picks, DISPATCH])
    }
    fn behind(record: (Raw, Place)) -> u64 {
        picking(&[Event::Barrier(vec![record])])
    }

    #[test]
    fn a_picking_program_is_known_by_its_name() {
        for name in ["CS_BatchCullThings_0011aabb_Wrapped", "CS_MakeBatchCullThings_0011aabb_Wrapped", "CS_Some_BatchCull_Things"] {
            assert!(picks(&[&b"DXBC\0\x01\xffzz\0"[..], name.as_bytes(), &b"\0PSV0"[..]].concat()), "{name}");
        }
        // (The name's letters beside others that may stand before it.)
        assert!(picks(b"\0xCS_BatchCullThings\0"));
        for other in ["CS_Things_0011aabb_Wrapped", "PS_BatchCull", "CS_Other\0BatchCull", "BatchCull_CS_Other", ""] {
            assert!(!picks(other.as_bytes()), "{other}");
        }
    }

    #[test]
    fn only_a_picking_behind_a_pass_goes() {
        assert_eq!(picking(&[]), ALL);
        let mut w = Walk::default();
        assert_eq!(run(&mut w, &[Event::Picks, DISPATCH]), 0, "no pass");
        assert_eq!(run(&mut w, &[drawn(1), DISPATCH]), 0, "another program");
        assert_eq!(run(&mut w, &[Event::Picks, DISPATCH]), 0, "that one waited for the pass");
        // One let go leaves the pass standing: the next is let go too, and is held by what comes between.
        assert_eq!(run(&mut w, &[drawn(1), Event::Picks, DISPATCH, Event::Picks, DISPATCH]), ALL);
        let pixels = Event::Barrier(vec![buffer(9, (PIXEL, COMPUTE), (RESOURCE, UNORDERED))]);
        assert_eq!(run(&mut w, &[drawn(2), pixels, Event::Picks, DISPATCH]), FIRST);
    }

    /// The case the whole count is for: the pixels read a buffer the picking
    /// writes.
    #[test]
    fn a_buffer_of_the_pixels_holds_and_one_of_the_geometry_does_not() {
        assert_eq!(behind(buffer(9, (PIXEL, COMPUTE), (RESOURCE, UNORDERED))), FIRST);
        assert_eq!(behind(buffer(9, (PIXEL | VERTEX, COMPUTE), (RESOURCE, UNORDERED))), FIRST);
        for all in [0x1, 0x2, 0x1000] {
            assert_eq!(behind(buffer(9, (all, COMPUTE), (RESOURCE, UNORDERED))), FIRST, "{all:#x}: the pixels are in it");
        }
        for geometry in [VERTEX, INDIRECT, VERTEX | INDIRECT | 0x4, 0x2000, COMPUTE, COMPUTE | VERTEX] {
            assert_eq!(behind(buffer(9, (geometry, COMPUTE), (RESOURCE | ARGUMENT, UNORDERED))), ALL, "{geometry:#x}");
        }
        // The pixels wrote it, whatever reads it now.
        assert_eq!(behind(buffer(9, (PIXEL, COMPUTE), (UNORDERED, RESOURCE))), FIRST);
        // A read to a read; and the same of what the pixels wrote before.
        let to_read = buffer(9, (PIXEL, COMPUTE | PIXEL), (RESOURCE, RESOURCE));
        assert_eq!(behind(to_read), ALL);
        let wrote = buffer(9, (PIXEL, PIXEL), (UNORDERED, RESOURCE));
        assert_eq!(picking(&[Event::Barrier(vec![wrote]), Event::Barrier(vec![to_read])]), FIRST);
        // No sync before: its memory may have been another's.
        assert_eq!(behind(buffer(9, (0, COMPUTE), (NO_ACCESS, UNORDERED))), FIRST);
    }

    #[test]
    fn a_target_and_a_texture_the_pixels_read_hold_nothing() {
        for (sync, access) in [(COMPUTE, RESOURCE), (COMPUTE, UNORDERED), (PIXEL, RESOURCE), (0, NO_ACCESS)] {
            assert_eq!(behind(texture(1, (TARGET_SYNC, sync), (TARGET, access))), ALL, "{sync:#x}");
        }
        assert_eq!(behind(texture(2, (PIXEL, COMPUTE), (RESOURCE, UNORDERED))), ALL, "the picking writes no texture");
        assert_eq!(behind(texture(2, (0, TARGET_SYNC), (NO_ACCESS, TARGET))), ALL, "the next pass's target");
        // One the pixels wrote through a view: held where compute may read it, at once or by a later record.
        assert_eq!(behind(texture(2, (PIXEL, COMPUTE), (UNORDERED, RESOURCE))), FIRST);
        let to_pixels = texture(2, (PIXEL, PIXEL), (UNORDERED, RESOURCE));
        assert_eq!(behind(to_pixels), ALL);
        let then = texture(2, (PIXEL, COMPUTE), (RESOURCE, RESOURCE));
        assert_eq!(picking(&[Event::Barrier(vec![to_pixels]), Event::Barrier(vec![then])]), FIRST);
    }

    /// Two records, the second of which waits for the pixels through the
    /// first (found by Злата).
    #[test]
    fn a_wait_handed_on_holds() {
        let then = |first, second| picking(&[Event::Barrier(vec![first]), Event::Barrier(vec![second])]);
        for (between, access) in [(VERTEX, RESOURCE), (INDIRECT, ARGUMENT), (0x200, 0x800)] {
            let first = buffer(9, (PIXEL, between), (RESOURCE, access));
            assert_eq!(behind(first), ALL, "{between:#x}");
            assert_eq!(then(first, buffer(9, (between, COMPUTE), (access, UNORDERED))), FIRST, "{between:#x}");
            assert_eq!(then(first, buffer(9, (between, 0), (access, NO_ACCESS))), FIRST, "{between:#x}: its memory is given up");
            assert_eq!(then(first, buffer(9, (between, COMPUTE), (access, RESOURCE))), ALL, "{between:#x}: reads alone");
            assert_eq!(then(first, buffer(8, (between, COMPUTE), (access, UNORDERED))), ALL, "{between:#x}: another buffer");
            // Through a third, and by one that names no resource.
            let third = [first, buffer(9, (between, COMPUTE), (access, RESOURCE)), buffer(9, (COMPUTE, COMPUTE), (RESOURCE, UNORDERED))];
            assert_eq!(picking(&third.map(|r| Event::Barrier(vec![r]))), FIRST, "{between:#x}");
            assert_eq!(then(first, buffer(0, (between, COMPUTE), (access, UNORDERED))), FIRST, "{between:#x}");
        }
        // A texture's memory given to a buffer, with the syncs named.
        for (t, sync, access) in [(2, PIXEL, RESOURCE), (1, TARGET_SYNC, TARGET)] {
            let given = texture(t, (sync, COMPUTE), (access, NO_ACCESS));
            assert_eq!(behind(given), ALL, "{t}");
            assert_eq!(then(given, buffer(9, (COMPUTE, COMPUTE), (NO_ACCESS, UNORDERED))), FIRST, "{t}");
        }
        // The same memory under another name.
        let place = Place { memory: Some((0x1000, 0x2000)), ..Place::default() };
        let first = (buffer(9, (PIXEL, VERTEX), (RESOURCE, RESOURCE)).0, place);
        assert_eq!(then(first, (buffer(8, (VERTEX, COMPUTE), (RESOURCE, UNORDERED)).0, place)), FIRST);
        // A texture the pixels wrote; and one of the pass's targets, which the picking does not read.
        let wrote = texture(2, (PIXEL, VERTEX), (UNORDERED, RESOURCE));
        assert_eq!(then(wrote, texture(2, (VERTEX, COMPUTE), (RESOURCE, RESOURCE))), FIRST);
        assert_eq!(then(wrote, texture(2, (VERTEX, PIXEL), (RESOURCE, RESOURCE))), ALL);
        assert_eq!(then(wrote, buffer(0, (VERTEX, COMPUTE), (RESOURCE, RESOURCE))), FIRST);
        // One they are yet to draw into hands nothing on.
        let next = texture(2, (0, TARGET_SYNC), (NO_ACCESS, TARGET));
        assert_eq!(then(next, buffer(0, (COMPUTE, COMPUTE), (UNORDERED, UNORDERED))), ALL);
        let target = texture(1, (TARGET_SYNC, VERTEX), (TARGET, RESOURCE));
        assert_eq!(then(target, texture(1, (VERTEX, COMPUTE), (RESOURCE, RESOURCE))), ALL);
        // And the series that ended keeps nothing of it.
        let mut w = Walk::default();
        run(&mut w, &[drawn(1), Event::Barrier(vec![first]), DISPATCH, drawn(1)]);
        let second = Event::Barrier(vec![buffer(9, (VERTEX, COMPUTE), (RESOURCE, UNORDERED))]);
        assert_eq!(run(&mut w, &[second, Event::Picks, DISPATCH]), ALL);
    }

    #[test]
    fn what_is_not_told_holds() {
        assert_eq!(behind((Raw { resource: 9, ..Raw::default() }, Place::default())), FIRST, "a call of the older kind");
        assert_eq!(behind((Raw { resource: 1, ..Raw::default() }, at(1))), FIRST, "one of a target too");
        assert_eq!(behind(buffer(9, (VERTEX, COMPUTE | SPLIT), (RESOURCE, UNORDERED))), FIRST);
        assert_eq!(behind(buffer(9, (VERTEX | 0x1_0000, COMPUTE), (RESOURCE, UNORDERED))), FIRST, "a bit not known");
        assert_eq!(behind(buffer(0, (PIXEL, COMPUTE), (0, 0))), FIRST, "names nothing");
        assert_eq!(behind(buffer(0, (COMPUTE, COMPUTE), (UNORDERED, UNORDERED))), ALL, "nor has it pixels before");
    }

    #[test]
    fn what_holds_every_rule_and_what_the_third_alone() {
        for event in [Event::Apart, Event::Command] {
            assert_eq!(picking(&[event]), 0);
        }
        assert_eq!(picking(&[Event::Signs(sign::UNORDERED)]), NOT_THIRD);
        assert_eq!(picking(&[Event::Signs(sign::READS_ANYWHERE)]), ALL);
        let mut w = Walk::default();
        w.event(&drawn(1));
        w.boundary();
        assert_eq!(run(&mut w, &[Event::Picks, DISPATCH]), 0);
        // With no pass standing a boundary holds nothing that comes later.
        w.boundary();
        assert_eq!(run(&mut w, &[drawn(1), Event::Picks, DISPATCH]), ALL);
    }

    #[test]
    fn the_line_says_what_holds() {
        let mut w = Walk::default();
        let pixels = Event::Barrier(vec![buffer(9, (PIXEL, COMPUTE), (RESOURCE, UNORDERED))]);
        run(&mut w, &[drawn(1), pixels.clone(), Event::Picks, DISPATCH, Event::Picks, DISPATCH]);
        run(&mut w, &[drawn(1), pixels, Event::Command, Event::Picks, DISPATCH, drawn(1), Event::Picks, DISPATCH]);
        let s = w.line(1.0);
        assert!(s.contains("dispatches 4.0, let go by each rule") && s.contains("line: 3.0, 1.0, 1.0;"), "{s}");
        assert!(s.contains("by the second rule, 3.0, of them held by") && s.contains("a buffer of the pixels' 2.0 (1.0); another command 1.0 (0.0)"), "{s}");
        assert!(w.line(1.0).ends_with("nothing"));
    }
}
