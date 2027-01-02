//! mac: `VICTORY_METAL_BARRIER_REACH=1|count` (`crate::barrier_reach`): what title memory a dispatch reaches, read from its
//! root arguments and its tables' records as it is recorded, and the barrier before it moved behind it.

use std::cell::RefCell;
use std::collections::HashMap;

use victory_shader::ResourceType;
use victory_shader::native::RootType;

use super::{Recording, Root};
use crate::barrier_reach::{Access, Mode, Span, Verdict, Why, counted, mode, told};
use crate::descriptor::View;
use crate::object::This;

/// The memory a record's view names.
#[derive(Clone, Copy, Default)]
struct Viewed {
    /// Of the view, and of an unordered one's counter.
    spans: [Option<Span>; 2],
    unordered: bool,
}

/// `None`: it is not told. A null view names nothing.
fn viewed(view: &View) -> Option<Viewed> {
    let buffer = |at: u64, len: u64, desc: Option<&[u32; 10]>, unordered: bool| {
        let (offset, size) = desc.map_or((0, len), |d| crate::descriptor::metal::buffer_range(d, unordered, len));
        (at != 0).then(|| Span::buffer(at + offset, size))
    };
    let texture = |resource: This| crate::resource::texture_span(resource).map(|(from, to)| Span { from: from as u64, to: to as u64, texture: true });
    let of = |span, unordered| Viewed { spans: [span, None], unordered };
    let resource = |resource: usize, desc: Option<&[u32; 10]>, unordered: bool| {
        if resource == 0 {
            return Some(None);
        }
        match crate::resource::buffer_bytes(resource as This) {
            Some((at, len)) => Some(buffer(at as u64, len, desc, unordered)),
            None => texture(resource as This).map(Some),
        }
    };
    Some(match view {
        View::Constant(address, size) => of(buffer(*address, u64::from(*size), None, false), false),
        View::Shader(r, desc) => of(resource(*r, desc.as_ref(), false)?, false),
        View::Unordered(r, counter, desc) => Viewed { spans: [resource(*r, desc.as_ref(), true)?, resource(*counter, None, true)?], unordered: true },
        View::Placed(unordered, described, desc) => {
            let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
            // A buffer (dimension 1), by its length.
            if described[0] == 1 {
                let len = u64::from(described[4]) | u64::from(described[5]) << 32;
                return Some(of(buffer(address, len, desc[..10].try_into().ok(), *unordered), *unordered));
            }
            if address == 0 {
                return Some(Viewed::default());
            }
            // (A mip handle is no address, `crate::mips`.)
            if crate::mips::is_handle(address) {
                return None;
            }
            match crate::resource::texture_found_at(address, described)? {
                None => Viewed::default(),
                Some(resource) => of(Some(texture(resource)?), *unordered),
            }
        }
        View::Sampler(..) | View::ConsoleSampler(..) => Viewed::default(),
    })
}

/// [`viewed`] of the record at `at`. Kept by the record's words, which name one view while it is current; what was a view
/// that is gone since is taken for that view still, as our slot may be.
///
/// A record that names no current view is not one that reaches nothing: our slot may hold the view it was made last. A heap
/// sync leaves a slot alone whose record stands as it was, though its view is gone, and what the title writes over a record
/// that is no view's is not told of ([`crate::descriptor::reports`]) until the pages are looked at.
///
/// # Safety
/// `at` is a descriptor slot of a heap of the title's.
unsafe fn recorded(at: u64) -> Result<Viewed, Why> {
    const KEPT: usize = 1 << 16;
    thread_local! {
        static VIEWS: RefCell<HashMap<[u32; 3], Viewed>> = RefCell::new(HashMap::new());
    }
    // SAFETY: the caller's promise.
    let record = unsafe { (at as *const [u32; 3]).read_unaligned() };
    if let Some(kept) = VIEWS.with_borrow(|v| v.get(&record).copied()) {
        return Ok(kept);
    }
    if !crate::descriptor::is_views(&record) {
        return Err(Why::Blank);
    }
    let pin = crate::descriptor::view(at).ok_or(Why::Gone)?;
    let found = viewed(&pin).ok_or(Why::Place)?;
    // (Constants are at another address each frame.)
    if !matches!(*pin, View::Constant(..)) {
        VIEWS.with_borrow_mut(|v| {
            if v.len() >= KEPT {
                v.clear();
            }
            v.insert(record, found);
        });
    }
    Ok(found)
}

impl Recording {
    fn reaches(&self, p: &crate::pipeline::metal::MetalPipeline, next: &mut Access) {
        let Some((shader, translated)) = p.stages.first().and_then(|(s, _)| Some((s, s.translated()?))) else { return next.untold(Why::Untranslated) };
        let host = &translated.host;
        if host.memory || host.memory_writes || host.heap || host.heap_writes || host.view_marks || host.view_addresses {
            return next.untold(Why::Memory);
        }
        let root_uav = translated.used.iter().any(|u| u.root == RootType::Descriptor && u.kind == ResourceType::Uav);
        if translated.used.is_empty() || !host.root_uavs.is_empty() && !root_uav {
            return next.untold(Why::Untranslated);
        }
        if !told(&shader.hash) {
            return next.untold(Why::Tables);
        }
        for u in &translated.used {
            let written = match u.kind {
                ResourceType::Sampler => continue,
                ResourceType::Srv | ResourceType::Cbv => false,
                ResourceType::Uav | ResourceType::Other(_) => true,
            };
            match u.root {
                RootType::Constants | RootType::ImmediateSampler | RootType::SamplerHeap => {}
                RootType::Descriptor => {
                    let Some(&Root::View(address)) = self.roots[1].get(usize::from(u.slot)) else { return next.untold(Why::Place) };
                    // A root view has no end of its own: to the end of the buffer it is in (a constant one's 64 KiB at most).
                    let Some((start, len)) = crate::shadow::buffer_holding(address, 1).filter(|_| address != 0) else { return next.untold(Why::Place) };
                    let left = start + len - address;
                    next.touch(Span::buffer(address, if u.kind == ResourceType::Cbv { left.min(1 << 16) } else { left }), written);
                }
                RootType::Table => {
                    let Some(&Root::Table(table)) = self.roots[1].get(usize::from(u.slot)) else { return next.untold(Why::Place) };
                    let at = table + u64::from(u.table_offset_dwords) * 4;
                    if !self.heap_spans.iter().flatten().any(|span| at >= span.0 && at + 12 <= span.1) {
                        return next.untold(Why::Place);
                    }
                    // SAFETY: inside a bound heap of the title's.
                    let viewed = match unsafe { recorded(at) } {
                        Ok(viewed) => viewed,
                        Err(why) => return next.untold(why),
                    };
                    for span in viewed.spans.into_iter().flatten() {
                        next.touch(span, written || viewed.unordered);
                    }
                }
                _ => return next.untold(Why::Memory),
            }
        }
    }

    /// Right before a dispatch of `p` is recorded, with nothing recorded between the two. `indirect`: an indirect one's
    /// records and its count (address, bytes), which it reads. The barrier the stream ended with, where it is taken out: for
    /// [`Self::reach_after`].
    pub(super) fn reach_before(&mut self, p: &crate::pipeline::metal::MetalPipeline, indirect: Option<&[(u64, u64)]>) -> Option<u64> {
        let mode = mode();
        if mode == Mode::Off {
            return None;
        }
        let began = std::time::Instant::now();
        let mut next = std::mem::take(&mut self.reach.next);
        next.clear();
        self.reaches(p, &mut next);
        for &(va, len) in indirect.unwrap_or_default() {
            next.touch(Span::buffer(va, len), false);
        }
        let stream = &mut self.current.stream;
        let goes_on = stream.reach_goes_on();
        let (verdict, mut joined) = self.reach.run.dispatch(mode, goes_on, stream.whole_barrier(), &next, indirect.is_none());
        // (With `1` the stream itself makes one of the barrier put back and the title's next.)
        joined |= self.reach.joined.take().is_some_and(|before| goes_on && stream.joined() != before);
        let held = (mode == Mode::On && verdict == Verdict::Ahead).then(|| stream.take_barrier()).flatten();
        counted(verdict, joined, &next, self.reach.run.stretches(), began.elapsed());
        self.reach.next = next;
        held
    }

    /// Right after that dispatch: the barrier taken out before it stands behind it.
    pub(super) fn reach_after(&mut self, held: Option<u64>) {
        if mode() == Mode::Off {
            return;
        }
        self.current.stream.reach_mark();
        if let Some(word) = held {
            self.current.stream.put_barrier(word);
            self.reach.joined = Some(self.current.stream.joined());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metal::stream::{Kind, Stream};

    fn dispatch(s: &mut Stream, pipeline: u64) {
        s.dispatch(pipeline, [1; 3], (0, 0), &[], [1; 3]);
    }

    /// The stream's side: a barrier taken out and put back behind the dispatch is the barrier it was, hints and all, and the
    /// title's next one joins it.
    #[test]
    fn a_barrier_moves_behind_the_dispatch_and_meets_the_next() {
        let mut s = Stream::default();
        assert!(!s.reach_goes_on() && s.whole_barrier().is_none() && s.take_barrier().is_none());
        dispatch(&mut s, 1);
        s.reach_mark();
        assert!(s.reach_goes_on());
        s.barrier_scoped(Stream::BARRIER_NO_COMPUTE_BIT);
        assert_eq!((s.reach_goes_on(), s.whole_barrier()), (true, Some(false)));
        let word = s.take_barrier().expect("the barrier");
        assert_eq!(word, Stream::BARRIER_WORD | Stream::BARRIER_NO_COMPUTE_BIT);
        dispatch(&mut s, 2);
        s.reach_mark();
        s.put_barrier(word);
        assert_eq!(s.kinds(), [Kind::Dispatch as u64, Kind::Dispatch as u64, Kind::Barrier as u64]);
        assert_eq!((s.commands(), s.whole_barrier()), (3, Some(false)));
        let before = s.joined();
        s.barrier();
        assert_eq!((s.kinds().len(), s.joined(), s.whole_barrier()), (3, before + 1, Some(true)));
        assert!(s.reach_goes_on());
        // Anything else ends the run, whatever comes after it.
        s.copy((1, 0), (2, 0), 16);
        assert!(!s.reach_goes_on());
        s.barrier();
        assert!(!s.reach_goes_on());
        // So does a dispatch nobody told of.
        dispatch(&mut s, 3);
        s.reach_mark();
        s.barrier();
        dispatch(&mut s, 4);
        s.barrier();
        assert!(!s.reach_goes_on());
    }

    /// Records in a title heap as the title's calls write them: two dispatches of one program that share nothing have the
    /// barrier behind both, one that reads what the first wrote has it before it, a program that is not told keeps it.
    #[test]
    fn dispatches_that_share_nothing_have_one_barrier_behind_them() {
        use std::sync::Arc;
        use victory_shader::emit::HostShader;
        use victory_shader::emit::root::Visibility;
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        let name = "dispatches_that_share_nothing_have_one_barrier_behind_them";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge (VICTORY_METAL_DLL, WINEDLLPATH)");
            return;
        }
        const STEP: u64 = 32;
        // SAFETY: a fresh allocation of ours, zeros; kept for the run, as the twin that reads it.
        let records = unsafe { VirtualAlloc(std::ptr::null(), 1 << 16, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
        assert_ne!(records, 0);
        let twin: &'static crate::descriptor::metal::MetalHeap = Box::leak(Box::new(crate::descriptor::metal::MetalHeap::new(false, 16).expect("a view heap")));
        let host = HostShader {
            stage: victory_shader::HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_srv_bytes: Vec::new(),
            memory: false,
            memory_writes: false,
            view_addresses: false,
            heap: false,
            heap_writes: false,
            uav_writes: true,
            view_marks: false,
            host_reads: Default::default(),
            heap_uses: Arc::new(Vec::new()),
        };
        let used = |kind, slots: u32| victory_shader::UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords: slots * 8,
            lower_bound: 0,
            stride: 0,
            dwords: 4,
            user_data: 0,
            slot: 0,
        };
        let layout = crate::pipeline::layout::layout(&[(&host, Visibility::All)], true, true);
        let translated = crate::pipeline::Translated { host, used: vec![used(ResourceType::Srv, 0), used(ResourceType::Uav, 1)], format: false, tables: Default::default() };
        let shader = crate::pipeline::Shader::for_test("compute", translated);
        let hash = shader.hash.clone();
        let p = crate::pipeline::metal::MetalPipeline {
            compute: true,
            mesh: false,
            handle: 0,
            shared: None,
            threads: [1; 3],
            depth: 0,
            wire: None,
            drops: None,
            variant_src: None,
            variants: Default::default(),
            raster: Default::default(),
            layout,
            stages: vec![(shader, Visibility::All)],
            plans: super::super::plan::unplanned(1),
            geometry: None,
            rect_vertex: None,
            barrier_after: false,
            light_tiles: false,
            vertex_slots: 0,
            rect_inputs: Vec::new(),
            static_samplers: vec![0],
        };
        let buffers = [(); 4].map(|_| crate::resource::test_buffer(1 << 16));
        let title = std::ptr::null();
        // Table `k` is at slot 2k: it reads one buffer and writes another.
        for (k, (read, written)) in [(0, 1), (0, 2), (1, 3)].into_iter().enumerate() {
            let place = records + 2 * k as u64 * STEP;
            crate::descriptor::create_srv(title, buffers[read], std::ptr::null(), place);
            crate::descriptor::create_uav(title, buffers[written], std::ptr::null(), std::ptr::null(), place + STEP);
        }
        struct Off;
        impl Drop for Off {
            fn drop(&mut self) {
                crate::barrier_reach::TEST_MODE.set(None);
            }
        }
        let _off = Off;
        let recorded = |mode, fixed| {
            crate::barrier_reach::TEST_MODE.set(Some(mode));
            crate::barrier_reach::tell(&hash, fixed);
            let mut r = Recording::default();
            r.heap_spans[0] = Some((records, records + 16 * STEP, STEP, twin));
            for table in 0..3u64 {
                r.roots[1] = vec![Root::Table(records + 2 * table * STEP)];
                // (The title's barrier before each: the first is a point of order.)
                r.current.stream.barrier();
                let held = r.reach_before(&p, None);
                r.current.stream.dispatch(table + 1, [1; 3], (0, 0), &[], [1; 3]);
                r.reach_after(held);
            }
            r.current.stream.kinds()
        };
        const B: u64 = Kind::Barrier as u64;
        const D: u64 = Kind::Dispatch as u64;
        assert_eq!(recorded(Mode::On, true), [B, D, D, B, D], "{name}");
        for (mode, fixed) in [(Mode::Off, true), (Mode::Count, true), (Mode::On, false)] {
            assert_eq!(recorded(mode, fixed), [B, D, B, D, B, D], "{name}: {mode:?}, told {fixed}");
        }
        // The second table's target is a record whose view is gone, then no view's: our slot may show what it showed.
        let target = (records + 3 * STEP) as *mut [u32; 3];
        // SAFETY: a slot of the allocation above, which this thread alone uses.
        let [tag, ..] = unsafe { target.read() };
        for (record, why) in [([tag, u32::MAX, 1], Why::Gone), ([0; 3], Why::Blank), ([1, 2, 3], Why::Blank)] {
            // SAFETY: as above.
            unsafe { target.write(record) };
            // SAFETY: as above.
            assert_eq!(unsafe { super::recorded(target as u64) }.err(), Some(why), "{name}: {record:x?}");
            assert_eq!(recorded(Mode::On, true), [B, D, B, D, B, D], "{name}: {record:x?}");
        }
    }
}
