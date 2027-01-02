//! mac (`VICTORY_RECORD_PASS`): a compute dispatch recorded whole
//! (`crate::pass_record`, which has what the files are). Around the dispatch
//! the list copies what its descriptors name into buffers of ours; when the GPU
//! has run the list, a thread writes them out.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use victory_shader::ResourceType;
use victory_shader::emit::HostShader;
use victory_shader::emit::root::{ParamKind, RootLayout, RootSampler, Visibility, with_root_signature};

use super::{Recording, Root};
use crate::descriptor::metal::{Entry, MetalHeap, named};
use crate::metal::{Handle, SharedBuffer};
use crate::metal::texture::MetalTexture;
use crate::pass_record::{self as record, Line, Texture};
use crate::pipeline::layout::Layout;

/// What a translation takes as its arguments: what a dispatch of it is made of
/// besides its heap.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Shape {
    /// Its user data: (dword, the title's root parameter, its kind, the dword of it).
    pub(crate) user: Vec<(u32, u8, String, u32)>,
    pub(crate) params: Vec<Param>,
    pub(crate) samplers: Vec<RootSampler>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Param {
    Constants(u32),
    Strides,
    Marks,
    Writes,
}

impl Shape {
    pub(crate) fn of(host: &HostShader, layout: &Layout) -> Result<Shape, String> {
        let root = layout.root.for_stage(Visibility::All);
        let stage = layout.stages.first().ok_or("no stage")?;
        let params = root.params.iter().enumerate().map(|(i, p)| {
            let i = i as u32;
            match p.kind {
                ParamKind::Constants { dwords } => Ok(Param::Constants(dwords)),
                ParamKind::Srv if stage.root_srvs.contains(&(victory_shader::emit::VIEW_STRIDES, i)) => Ok(Param::Strides),
                ParamKind::Srv if layout.marks.is_some_and(|(m, _)| m == i) => Ok(Param::Marks),
                ParamKind::Uav if layout.marks.is_some_and(|(_, w)| w == i) => Ok(Param::Writes),
                kind => Err(format!("root parameter {i}, {kind:?}")),
            }
        });
        Ok(Shape {
            user: host.user_data.iter().map(|u| (u.index, u.slot, format!("{:?}", u.root), u.dword)).collect(),
            params: params.collect::<Result<_, _>>()?,
            samplers: root.samplers,
        })
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        let user = self.user.iter().map(|(at, slot, root, dword)| Line::new("user").with("at", at).with("slot", slot).with("root", root).with("dword", dword));
        let params = self.params.iter().map(|p| match p {
            Param::Constants(n) => Line::new("param").with("kind", "constants").with("dwords", n),
            Param::Strides => Line::new("param").with("kind", "strides"),
            Param::Marks => Line::new("param").with("kind", "marks"),
            Param::Writes => Line::new("param").with("kind", "writes"),
        });
        let samplers = self.samplers.iter().map(|r| {
            let s = &r.sampler;
            let words = [
                s.filter,
                s.address[0],
                s.address[1],
                s.address[2],
                s.mip_lod_bias.to_bits(),
                s.max_anisotropy,
                s.comparison,
                s.border,
                s.min_lod.to_bits(),
                s.max_lod.to_bits(),
                r.filter,
                r.register,
                r.space,
            ];
            Line::new("sampler").with_all("words", words.map(u64::from))
        });
        user.chain(params).chain(samplers).collect()
    }

    pub(crate) fn read(lines: &[Line]) -> Option<Shape> {
        let small = |l: &Line, name: &str| l.number(name).and_then(|n| u32::try_from(n).ok());
        let of = |what: &'static str| lines.iter().filter(move |l| l.what == what);
        Some(Shape {
            user: of("user")
                .map(|l| Some((small(l, "at")?, u8::try_from(l.number("slot")?).ok()?, l.get("root")?.to_owned(), small(l, "dword")?)))
                .collect::<Option<_>>()?,
            params: of("param")
                .map(|l| match l.get("kind")? {
                    "constants" => Some(Param::Constants(small(l, "dwords")?)),
                    "strides" => Some(Param::Strides),
                    "marks" => Some(Param::Marks),
                    "writes" => Some(Param::Writes),
                    _ => None,
                })
                .collect::<Option<_>>()?,
            samplers: of("sampler")
                .map(|l| {
                    let words = l.numbers("words")?.into_iter().map(|w| u32::try_from(w).ok()).collect::<Option<Vec<u32>>>()?;
                    let &[filter, u, v, w, bias, max_anisotropy, comparison, border, min, max, host, register, space] = words.as_slice() else { return None };
                    let sampler = victory_shader::emit::StaticSampler {
                        filter,
                        address: [u, v, w],
                        mip_lod_bias: f32::from_bits(bias),
                        max_anisotropy,
                        comparison,
                        border,
                        min_lod: f32::from_bits(min),
                        max_lod: f32::from_bits(max),
                    };
                    Some(RootSampler { sampler, filter: host, register, space, visibility: Visibility::All })
                })
                .collect::<Option<_>>()?,
        })
    }
}

/// A copy the GPU makes for a record: its line, its buffer, its bytes.
struct Copy {
    line: Line,
    buffer: SharedBuffer,
    bytes: usize,
}

/// A resource the dispatch's descriptors name.
enum Resource {
    Texture(Arc<MetalTexture>, Texture),
    /// The title's memory: its address, its GPU address and the bytes.
    Memory { va: u64, gpu: u64, bytes: u64 },
    /// A typed view's own copy of it.
    Shadow { buffer: Handle, bytes: u64 },
}

/// One recorded dispatch.
pub(crate) struct Record {
    hash: String,
    dir: PathBuf,
    /// `index.txt` up to the copies.
    lines: Vec<Line>,
    files: Vec<(&'static str, Vec<u8>)>,
    copies: Vec<Copy>,
    /// The slots it read, and their entries then. (The heaps are the title's to
    /// let go, whatever the type says: [`Record::rewritten`].)
    slots: Vec<(&'static MetalHeap, u32, Entry)>,
    /// What it may write, by name: copied again after it.
    written: Vec<(String, Resource)>,
    /// Not all of it was copied: it is not written out.
    broken: bool,
    landed: AtomicBool,
}

impl Recording {
    /// Before a dispatch of `p` with the arguments `args`: if it is one asked
    /// for, its description and the copies of all it reads and may write.
    pub(super) fn record_before(&mut self, p: &crate::pipeline::metal::MetalPipeline, args: &[u8], groups: [u32; 3]) -> Option<Record> {
        let (shader, _) = p.stages.first()?;
        if !record::asked(&shader.hash) {
            return None;
        }
        match self.record_of(p, args, groups, record::room()?) {
            Ok(r) => Some(r),
            Err((why, true)) => {
                record::asked_again(&shader.hash, &why);
                None
            }
            Err((why, false)) => {
                record::given_up(&shader.hash, &why);
                None
            }
        }
    }

    /// Its record, in a new folder inside the one given, of no more than so many
    /// bytes. The error says whether another dispatch of the program may do.
    fn record_of(
        &mut self,
        p: &crate::pipeline::metal::MetalPipeline,
        args: &[u8],
        groups: [u32; 3],
        (into, most): (&std::path::Path, u64),
    ) -> Result<Record, (String, bool)> {
        let never = |why: String| (why, false);
        let (shader, _) = &p.stages[0];
        let translated = shader.translated().ok_or_else(|| never("no translation".into()))?;
        if let Some(why) = record::refused(&translated.host, &translated.used) {
            return Err(never(why.into()));
        }
        if groups.contains(&0) {
            return Err(("a dispatch of no groups".into(), true));
        }
        let shape = Shape::of(&translated.host, &p.layout).map_err(never)?;
        let form = with_root_signature(&translated.host.dxil, &RootLayout::serialize(&p.layout.root.for_stage(Visibility::All))).map_err(never)?;
        let mut lines = vec![
            Line::new("pass")
                .with("program", &shader.hash)
                .with_all("groups", groups.map(u64::from))
                .with("frame", crate::frame::current())
                .with("args", record::hex(args)),
            // (What every record says of itself.)
            record::caution(),
        ];
        lines.extend(shape.lines());

        let mut slots = Vec::new();
        let mut resources: Vec<(String, Resource, bool)> = Vec::new();
        for u in translated.tables() {
            let place = format!("table {} dword {}", u.slot, u.table_offset_dwords);
            let Some(&Root::Table(handle)) = self.roots[1].get(usize::from(u.slot)) else {
                return Err((format!("{place}: no table is set"), true));
            };
            let at = handle + u64::from(u.table_offset_dwords) * 4;
            let Some((start, _, step, twin)) = self.heap_spans[0].filter(|s| at >= s.0 && at < s.1 && s.2 != 0) else {
                return Err((format!("{place}: outside the view heap"), true));
            };
            let index = ((at - start) / step) as u32;
            if twin.needs_mirror(index, at) {
                return Err((format!("{place}: slot {index} is not made from its record yet"), true));
            }
            let named = twin.named(index).map_err(|why| (format!("{place}: {why}"), true))?;
            slots.push((twin, index, named.entry));
            let writes = u.kind == ResourceType::Uav;
            let mut add = |name: &str, r: Resource| match resources.iter_mut().find(|(n, ..)| n == name) {
                Some((_, _, w)) => *w |= writes,
                None => resources.push((name.to_owned(), r, writes)),
            };
            let kind = match u.kind {
                ResourceType::Uav => "uav",
                ResourceType::Cbv => "cbv",
                _ => "srv",
            };
            let mut line = Line::new("bind")
                .with("kind", kind)
                .with_all("table", [u.slot.into(), u.table_offset_dwords.into()])
                .with("index", index)
                .with_all("entry", [named.entry.gpu, named.entry.view, named.entry.metadata])
                .with("stride", named.stride);
            // The bytes of the title's memory it reads: a buffer view's, by its address.
            let bytes = named.entry.metadata & 0xffff_ffff;
            let mut memory = None;
            match named.nowhere {
                Some(n) => line = line.with("nowhere", n.number()),
                None if bytes == 0 => return Err((format!("{place}: a buffer of no bytes at an address"), true)),
                None => {
                    let gpu = named.entry.gpu;
                    let va = crate::metal::memory::title_address(gpu, bytes)
                        .ok_or_else(|| (format!("{place}: {bytes} bytes at an address no memory of the title's has"), true))?;
                    let name = format!("m{gpu:x}-{bytes:x}");
                    line = line.with("memory", &name).with("gpu", gpu).with("bytes", bytes);
                    add(&name, Resource::Memory { va, gpu, bytes });
                    memory = Some((name, gpu, va));
                }
            }
            match named.view {
                named::View::StandIn(s) => line = line.with_all("instead", s.numbers()),
                // (Which of a depth texture and its planes has the newer values is not
                // a thing a record has: never, not "another dispatch may do".)
                named::View::DepthPlane => return Err(never(format!("{place}: a view of the planes a depth texture is written through"))),
                named::View::Texture(t, key) => {
                    let described = described(&t).map_err(|why| never(format!("{place}: {why}")))?;
                    let name = format!("t{:x}", t.handle);
                    let (format, k, level, levels, slice, slices, swizzle) = key;
                    line = line
                        .with("texture", &name)
                        .with_all("view", [format, k, level.into(), levels.into(), slice.into(), slices.into(), swizzle]);
                    add(&name, Resource::Texture(t, described));
                }
                named::View::Typed(t) => {
                    let (element, _) = record::block(t.format).ok_or_else(|| never(format!("{place}: a typed view of format {}", t.format)))?;
                    let long = t.texels * element;
                    let own = match &memory {
                        Some((_, gpu, va)) => self.translate_cached(*va, bytes).filter(|p| p.gpu == *gpu && (p.handle, p.offset) == (t.buffer, t.offset)),
                        None => None,
                    };
                    // Over the memory of its own entry, no longer than that; else a copy of its own.
                    let name = match &memory {
                        Some((name, ..)) if own.is_some() && long <= bytes => name.clone(),
                        _ => {
                            let name = format!("s{:x}-{:x}-{long:x}", t.buffer, t.offset);
                            if t.offset != 0 || own.is_some() {
                                return Err((format!("{place}: a typed view of other memory than its entry's"), true));
                            }
                            add(&name, Resource::Shadow { buffer: t.buffer, bytes: long });
                            name
                        }
                    };
                    line = line.with("typed", name).with_all("texels", [t.format, t.texels, element]);
                }
            }
            lines.push(line);
        }

        let total: u64 = resources.iter().map(|(_, r, w)| r.bytes() * (1 + u64::from(*w))).sum();
        if total > most {
            return Err(never(format!("it takes {} MiB, more than VICTORY_RECORD_MIB", total >> 20)));
        }
        let title = shader.console_container();
        let dir = record::next_folder(into, &shader.hash).map_err(|e| never(format!("no folder made: {e}")))?;
        let mut made = Record {
            hash: shader.hash.clone(),
            dir,
            lines,
            files: vec![("form.dxil", form), ("title.cdxil", title)],
            copies: Vec::new(),
            slots,
            written: Vec::new(),
            broken: false,
            landed: AtomicBool::new(false),
        };
        self.current.stream.barrier();
        for (name, r, _) in &resources {
            if let Err(why) = self.record_copies(&mut made, "in", name, r) {
                // (Kept with the list: the copies made so far are in its commands.)
                made.broken = true;
                // (Its folder, still empty.)
                let _ = std::fs::remove_dir(&made.dir);
                self.current.records.push(Arc::new(made));
                return Err((why, true));
            }
        }
        self.current.stream.barrier();
        made.written = resources.into_iter().filter(|(_, _, w)| *w).map(|(n, r, _)| (n, r)).collect();
        Ok(made)
    }

    /// After the dispatch: what it may have written, again.
    pub(super) fn record_after(&mut self, mut made: Record) {
        self.current.stream.barrier();
        for (name, r) in std::mem::take(&mut made.written) {
            if let Err(why) = self.record_copies(&mut made, "out", &name, &r) {
                made.broken = true;
                tracing::warn!(hash = made.hash, why, "VICTORY_RECORD_PASS: not all it wrote is copied");
            }
        }
        self.current.stream.barrier();
        self.current.records.push(Arc::new(made));
    }

    /// The commands that copy resource `r` into buffers of `made`'s.
    fn record_copies(&mut self, made: &mut Record, what: &str, name: &str, r: &Resource) -> Result<(), String> {
        let m = crate::metal::metal().ok_or("no Metal")?;
        let buffer = |bytes: u64| {
            m.new_buffer_from((bytes as usize).next_multiple_of(1 << 16), crate::metal::buffer_sources::Source::Readback)
                .ok_or_else(|| format!("{name}: no buffer of {bytes} bytes"))
        };
        let line = Line::new(what).with("name", name);
        match r {
            Resource::Texture(t, d) => {
                self.current.keep.push(t.clone());
                for s in d.subs() {
                    let ours = buffer(s.bytes())?;
                    let image = s.pitch * u64::from(s.rows);
                    self.current.stream.download(t.handle, s.level, s.slice, [0; 3], s.size, ours.handle, 0, s.pitch, image);
                    let line = line.clone().with_all("of", d.numbers()).with_all("level", [s.level.into(), s.slice.into()]);
                    made.copies.push(Copy { line, buffer: ours, bytes: s.bytes() as usize });
                }
            }
            Resource::Memory { va, gpu, bytes } => {
                let place = self.translate_cached(*va, *bytes).filter(|p| p.gpu == *gpu).ok_or_else(|| format!("{name}: its memory has moved"))?;
                let ours = buffer(*bytes)?;
                self.current.stream.copy((place.handle, place.offset), (ours.handle, 0), *bytes);
                self.current.stream.fix_place(0, 1, *va, *bytes);
                made.copies.push(Copy { line, buffer: ours, bytes: *bytes as usize });
            }
            Resource::Shadow { buffer: from, bytes } => {
                let ours = buffer(*bytes)?;
                self.current.stream.copy((*from, 0), (ours.handle, 0), *bytes);
                made.copies.push(Copy { line, buffer: ours, bytes: *bytes as usize });
            }
        }
        Ok(())
    }
}

impl Resource {
    fn bytes(&self) -> u64 {
        match self {
            Resource::Texture(_, d) => d.subs().iter().map(record::Sub::bytes).sum(),
            Resource::Memory { bytes, .. } | Resource::Shadow { bytes, .. } => *bytes,
        }
    }
}

/// A texture as a record has it; why it cannot be recorded, if so.
fn described(t: &MetalTexture) -> Result<Texture, String> {
    if t.samples > 1 {
        return Err("a multisampled texture".into());
    }
    if t.wide_r8() {
        return Err("a texture kept in another format (VICTORY_METAL_R8_ATOMICS)".into());
    }
    if record::block(t.format).is_none() {
        return Err(format!("a texture of Metal format {}", t.format));
    }
    let at = |v: u32| v.checked_shr(t.drop).unwrap_or(0).max(1);
    Ok(Texture {
        format: t.format,
        kind: t.kind,
        usage: t.usage,
        width: at(t.width),
        height: at(t.height),
        depth: if t.kind == record::THREE { at(t.depth_or_layers) } else { t.depth_or_layers },
        levels: t.mips - t.drop,
    })
}

/// The GPU has run the segment that holds record `r` (`metal::queue`): a thread
/// writes it out. A list run again is written once, but its copies go to the
/// same buffers: said, since the two runs may be mixed in the files.
///
/// Called before the title is told that the GPU is done, so the heaps are still
/// there; the thread must not look at them, the title may let them go meanwhile.
pub(crate) fn landed(r: &Arc<Record>) {
    if r.broken {
        return;
    }
    let folder = |r: &Record| r.dir.file_name().map(|n| n.to_string_lossy().into_owned());
    if r.landed.swap(true, Ordering::AcqRel) {
        tracing::warn!(hash = r.hash, folder = folder(r), "VICTORY_RECORD_PASS: the list of a record ran again: two runs may be mixed in it");
        return;
    }
    let rewritten = r.rewritten();
    let r = r.clone();
    let spawned = std::thread::Builder::new().name("pass-record".into()).spawn(move || match write(&r, &rewritten) {
        Ok(bytes) => {
            tracing::info!(hash = r.hash, folder = folder(&r), copies = r.copies.len(), mib = bytes >> 20, caution = record::ARRAYS, "VICTORY_RECORD_PASS: a dispatch is recorded");
        }
        Err(error) => tracing::warn!(hash = r.hash, folder = folder(&r), %error, "VICTORY_RECORD_PASS: a record was not written"),
    });
    if let Err(error) = spawned {
        tracing::warn!(%error, "VICTORY_RECORD_PASS: no thread to write a record");
    }
}

impl Record {
    /// The slots it read whose entries are others now. Only while the title
    /// cannot have let the heaps go ([`landed`]).
    fn rewritten(&self) -> Vec<u32> {
        self.slots.iter().filter(|(heap, slot, entry)| heap.last_entry(*slot) != Some(*entry)).map(|s| s.1).collect()
    }
}

/// Writes the files of `r`, with the slots found `rewritten`; the bytes.
fn write(r: &Record, rewritten: &[u32]) -> std::io::Result<u64> {
    let mut index: Vec<String> = r.lines.iter().map(Line::text).collect();
    let mut all = 0;
    for (name, bytes) in &r.files {
        std::fs::write(r.dir.join(name), bytes)?;
    }
    for (n, c) in r.copies.iter().enumerate() {
        let file = format!("{n}.bin");
        // SAFETY: a shared buffer of ours of so many bytes and more, which the GPU has done with.
        let bytes = unsafe { std::slice::from_raw_parts(c.buffer.cpu as *const u8, c.bytes) };
        std::fs::write(r.dir.join(&file), bytes)?;
        all += c.bytes as u64;
        index.push(c.line.clone().with("bytes", c.bytes).with("file", file).text());
    }
    index.extend(rewritten.iter().map(|slot| Line::new("rewritten").with("index", slot).text()));
    index.push(Line::new("end").text());
    std::fs::write(r.dir.join("index.txt"), index.join("\n") + "\n")?;
    Ok(all)
}

impl Drop for Record {
    fn drop(&mut self) {
        // (`bury`: a list may be dropped that never ran, or whose copies are under way.)
        for c in &self.copies {
            crate::metal::memory::bury(c.buffer.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_is_read_as_it_was_written() {
        let sampler = victory_shader::emit::StaticSampler {
            filter: 0x15,
            address: [1, 3, 4],
            mip_lod_bias: -0.5,
            max_anisotropy: 4,
            comparison: 2,
            border: 1,
            min_lod: 0.0,
            max_lod: 13.0,
        };
        let shape = Shape {
            user: vec![(0, 2, "Constants".into(), 5), (4, 1, "Table".into(), 0), (5, 0, "Other(9)".into(), 0)],
            params: vec![Param::Constants(8), Param::Strides, Param::Marks, Param::Writes],
            samplers: vec![RootSampler { sampler, filter: 0x55, register: 1, space: 7, visibility: Visibility::All }],
        };
        let lines: Vec<Line> = shape.lines().iter().map(|l| Line::read(&l.text()).expect("a line")).collect();
        assert_eq!(Shape::read(&lines), Some(shape));
        assert_eq!(Shape::read(&[Line::new("param").with("kind", "other")]), None);
    }

    /// A dispatch recorded, run, written out, and run again from its folder: a
    /// program that reads a raw view and stores through a typed one, with a
    /// texture of two levels, an empty slot and a buffer that is written twice in
    /// its table beside them. The same bytes come back; the same record with one
    /// dword of an input changed does not give them.
    #[test]
    fn a_dispatch_recorded_gives_the_same_when_run_again() {
        use victory_shader::emit::{Options, test_programs};
        use victory_shader::{RootType, UsedResource};
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        let name = "a_dispatch_recorded_gives_the_same_when_run_again";
        let Some(m) = crate::metal::metal().filter(|_| std::env::var_os("VICTORY_MSC_LIB").is_some()) else {
            println!("SKIPPED {name}: no Metal bridge or converter");
            return;
        };
        const STEP: u64 = 32;
        // SAFETY: a fresh allocation of ours, zeros; kept for the run, as the twin that reads it.
        let records = unsafe { VirtualAlloc(std::ptr::null(), 1 << 16, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
        assert_ne!(records, 0);
        let place = |slot: u64| records + slot * STEP;
        let twin: &'static MetalHeap = Box::leak(Box::new(MetalHeap::new(false, 8).expect("a view heap")));

        // Its table 0 is the typed unordered view, its table 1 the raw view, then the rest.
        let host = test_programs::read_and_store(Options { store_guard: true, ..Options::default() }).expect("translated");
        let layout = crate::pipeline::layout::layout(&[(&host, Visibility::All)], true, true);
        let container = with_root_signature(&host.dxil, &layout.root.for_stage(Visibility::All).serialize()).expect("root signature");
        let made = m.compute_pipeline(&container).expect("pipeline");
        let used = |kind, slot, at: u32, dwords| UsedResource {
            kind,
            root: RootType::Table,
            table_offset_dwords: at * (STEP as u32 / 4),
            lower_bound: at,
            // (As the title's: 4 at every texture and raw buffer.)
            stride: 4,
            dwords,
            user_data: slot,
            slot,
        };
        let used = vec![
            used(ResourceType::Uav, 0, 0, 4),
            used(ResourceType::Srv, 1, 0, 4),
            used(ResourceType::Srv, 1, 1, 8),
            used(ResourceType::Srv, 1, 2, 8),
        ];
        let shader = crate::pipeline::Shader::for_test("compute", crate::pipeline::Translated { host, used, format: false, tables: Default::default() });
        let p = crate::pipeline::metal::MetalPipeline {
            compute: true,
            mesh: false,
            handle: made.handle,
            shared: None,
            threads: made.threads,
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

        let [data, out] = [(); 2].map(|_| crate::resource::test_buffer(1 << 16));
        let [data_at, out_at] = [data, out].map(|b| {
            let (at, len) = crate::resource::buffer_bytes(b).expect("buffer memory");
            crate::metal::memory::wrap(at as usize, len as usize);
            at
        });
        for k in 0..64usize {
            // SAFETY: inside the buffer; the GPU is idle.
            unsafe { data_at.cast::<f32>().add(k).write_unaligned(100.0 + k as f32) };
        }
        // R32_TYPELESS, raw, 16 dwords; R32G32B32A32_FLOAT, 16 elements from the fourth.
        let (mut srv, mut uav) = ([0u32; 10], [0u32; 10]);
        (srv[0], srv[1], srv[6], srv[8]) = (39, 1, 16, 1);
        (uav[0], uav[1], uav[2], uav[4]) = (2, 1, 4, 16);
        let title = std::ptr::null();
        crate::descriptor::create_uav(title, out, std::ptr::null(), &uav, place(1));
        crate::descriptor::create_srv(title, data, &srv, place(2));
        let texture = crate::resource::test_texture_written_mips(64, 32, 28, 2);
        crate::descriptor::create_srv(title, texture, std::ptr::null(), place(3));

        let mut r = Recording::default();
        r.heap_spans[0] = Some((records, records + 8 * STEP, STEP, twin));
        r.roots[1] = vec![Root::Table(place(1)), Root::Table(place(2)), Root::Constants(vec![0]), Root::Constants(vec![0])];
        let (mut args, mut fixes) = (Vec::new(), Vec::new());
        assert!(r.arguments_into_as(&p, 0, true, &mut args, &mut fixes, false), "{name}: its arguments");
        assert!(fixes.is_empty());
        let folder = std::env::temp_dir().join(format!("victory-record-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        twin.sync_ranges(&[(0, 8)], records, STEP);
        let few = r.record_of(&p, &args, [1, 1, 1], (&folder, 1000)).err();
        assert!(few.as_ref().is_some_and(|(why, again)| why.contains("MiB") && !*again), "{name}: the limit: {few:?}");
        assert!(r.current.stream.is_empty(), "{name}: a dispatch refused has left commands");
        let record = r.record_of(&p, &args, [1, 1, 1], (&folder, 1 << 30)).unwrap_or_else(|(why, _)| panic!("{name}: {why}"));
        let heaps = r.heap_handles();
        r.current.stream.dispatch(p.handle, p.threads, heaps, &args, [1, 1, 1]);
        r.record_after(record);
        let errors = m.errors();
        let serial = m.submit(&mut r.current.stream).expect("submit");
        assert!(m.wait(serial, std::time::Duration::from_secs(10)) >= serial, "{name}: the GPU did not finish");
        assert_eq!(m.errors(), errors, "{name}: GPU errors");
        // SAFETY: the GPU is done; the view's first element.
        assert_eq!(unsafe { out_at.cast::<f32>().add(16).read_unaligned() }, 100.0, "{name}: the program ran");
        let record = r.current.records.pop().expect("a record");
        assert!(r.current.records.is_empty() && !record.broken);
        assert_eq!(record.rewritten(), Vec::<u32>::new(), "{name}");
        // The empty slot, and one it does not read, written after the run: the first is told.
        crate::descriptor::create_srv(title, data, &srv, place(4));
        crate::descriptor::create_srv(title, data, &srv, place(6));
        twin.sync_ranges(&[(0, 8)], records, STEP);
        assert_eq!(record.rewritten(), [4], "{name}: a slot written since");
        // Once it has landed the heap is not looked at again, though the files are still to be written: the title may
        // have let it go. (Here a slot is written instead, which the record must not say.)
        landed(&record);
        crate::descriptor::create_srv(title, data, &srv, place(3));
        twin.sync_ranges(&[(0, 8)], records, STEP);
        assert_eq!(record.rewritten(), [3, 4], "{name}: a slot written since then");
        let index = record.dir.join("index.txt");
        let whole = || std::fs::read_to_string(&index).is_ok_and(|t| t.ends_with("\nend\n"));
        let since = std::time::Instant::now();
        while !whole() {
            assert!(since.elapsed().as_secs() < 30, "{name}: the record is not written");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let said = std::fs::read_to_string(&index).expect("the index");
        assert_eq!(said.lines().filter(|l| l.starts_with("rewritten")).collect::<Vec<_>>(), ["rewritten index=4"], "{name}");

        let outcomes = crate::metal::replay_tests::again(m, &record.dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(outcomes, [(16 * 4, 0)], "{name}: (dwords, those that differ) of all it may write");
        // Another input gives another output: what is compared is what was run.
        let index = std::fs::read_to_string(record.dir.join("index.txt")).expect("the index");
        let lines: Vec<Line> = index.lines().map(|l| Line::read(l).expect("a line")).collect();
        assert_eq!(lines.iter().filter(|l| l.what == "in" && l.get("of").is_some()).count(), 2, "{name}: the texture's levels");
        assert_eq!(lines.iter().filter(|l| l.what == "bind").count(), 4, "{name}");
        assert_eq!(lines.iter().filter(|l| **l == record::caution()).count(), 1, "{name}: what a record says of arrays of views");
        let raw = lines.iter().find(|l| l.what == "in" && l.get("of").is_none() && l.number("bytes") == Some(64)).expect("the raw view's bytes");
        let file = record.dir.join(raw.get("file").unwrap());
        let mut bytes = std::fs::read(&file).expect("an input");
        bytes[4..8].copy_from_slice(&7.0f32.to_le_bytes());
        std::fs::write(&file, bytes).expect("an input changed");
        assert_eq!(crate::metal::replay_tests::again(m, &record.dir), Ok(vec![(16 * 4, 4)]), "{name}: an element differs, of four dwords");
        // Not whole: not taken.
        std::fs::write(record.dir.join("index.txt"), index.replace("\nend\n", "\n")).expect("the index");
        assert!(crate::metal::replay_tests::again(m, &record.dir).is_err());

        let _ = std::fs::remove_dir_all(&folder);
        m.release(made.handle);
        for at in [data_at, out_at] {
            crate::metal::memory::unwrap(at as usize, 0);
        }
    }

    /// What a slot names is found whoever fills its texture: the CPU, shaders
    /// that write it, or a pass that has it as its depth. (A heap keeps a slot's
    /// texture only for the first; of the others the look-up said "a view that
    /// is not known", so without the switches that keep them no dispatch that
    /// reads a target was ever recorded.)
    #[test]
    fn a_slot_names_a_texture_the_gpu_writes() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        let name = "a_slot_names_a_texture_the_gpu_writes";
        if crate::metal::metal().is_none() {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        }
        const STEP: u64 = 32;
        // SAFETY: a fresh allocation of ours, zeros; kept for the run, as the twin that reads it.
        let records = unsafe { VirtualAlloc(std::ptr::null(), 1 << 16, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) } as u64;
        assert_ne!(records, 0);
        let place = |slot: u64| records + slot * STEP;
        let twin: &'static MetalHeap = Box::leak(Box::new(MetalHeap::new(false, 8).expect("a view heap")));
        let depth = crate::resource::test_texture_depth(64, 32);
        let textures = [
            ("fed by the CPU", crate::resource::test_texture(64, 32, 28, 1)),
            ("written by shaders", crate::resource::test_texture_written_mips(64, 32, 28, 2)),
            ("a depth target, read", depth),
        ];
        for (slot, (_, texture)) in (1u64..).zip(textures) {
            crate::descriptor::create_srv(std::ptr::null(), texture, std::ptr::null(), place(slot));
        }
        // And the depth target as shaders write it: R32_UINT, a 2D texture, which
        // is one of its colour planes.
        let mut uav = [0u32; 10];
        (uav[0], uav[1]) = (42, 4);
        crate::descriptor::create_uav(std::ptr::null(), depth, std::ptr::null(), &uav, place(4));
        twin.sync_ranges(&[(0, 8)], records, STEP);
        let found = |slot: u32| {
            assert!(!twin.needs_mirror(slot, place(slot.into())), "{name}: slot {slot} is not made from its record");
            match twin.named(slot).unwrap_or_else(|why| panic!("{name}: slot {slot}: {why}")).view {
                named::View::Texture(..) => "a texture",
                named::View::DepthPlane => "a depth plane",
                named::View::Typed(_) => "a typed view",
                named::View::StandIn(_) => "a stand-in",
            }
        };
        for (slot, (what, _)) in (1u32..).zip(textures) {
            assert_eq!(found(slot), "a texture", "{name}: {what}");
        }
        assert_eq!(found(4), "a depth plane", "{name}: a depth target, written");
    }
}
