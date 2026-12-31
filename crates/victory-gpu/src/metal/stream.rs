//! mac: the plain command stream the Metal library encodes
//! (tools/macos/metal-bridge.sh, `submit`): 64-bit words, each command a
//! header word (kind in bits 0-15, its length in words, header included, in
//! bits 16-31) and its operands. One stream becomes one Metal command
//! buffer, with one bridge call.
//!
//! A dispatch's root arguments (the converter's top-level argument buffer)
//! are copied into the stream's own byte area as it is recorded; their
//! addresses are written into the commands when the stream is sealed, so
//! the area may grow while recording.

/// Command kinds; tools/macos/metal-bridge.sh has the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub(crate) enum Kind {
    /// pipeline, resource heap, sampler heap, arguments address, argument
    /// bytes, groups x y z, threads x y z.
    Dispatch = 1,
    /// Earlier writes are visible to later commands.
    Barrier = 2,
    /// source buffer, source offset, destination buffer, destination offset, bytes.
    Copy = 3,
    /// buffer, offset, bytes, byte value.
    Fill = 4,
    /// A render pass ([`Stream::pass`]).
    Pass = 5,
    EndPass = 6,
    /// pipeline, depth-stencil state (0: none).
    RenderPipeline = 7,
    /// cull, winding, fill, depth bias, slope, clamp (float bits), depth clip.
    Raster = 8,
    Viewports = 9,
    Scissors = 10,
    BlendColor = 11,
    StencilRef = 12,
    /// stage (0 vertex, 1 fragment, 2 mesh, 3 object), arguments
    /// address, bytes, resource heap, sampler heap.
    Args = 13,
    /// primitive, vertex start, vertex count, instances, base instance.
    Draw = 14,
    /// primitive, index count, index type (0 16-bit, 1 32-bit), index
    /// buffer, index offset, instances, base vertex, base instance.
    DrawIndexed = 15,
    /// groups x y z, threads per mesh group x y z.
    DrawMesh = 16,
    /// A buffer's rows into a texture region ([`Stream::upload`]).
    Upload = 17,
    /// A texture region into a buffer's rows ([`Stream::download`]).
    Download = 18,
    /// A draw through a geometry pipeline ([`Stream::draw_geometry`]).
    DrawGeometry = 19,
    /// A texture region into another texture ([`Stream::copy_texture`]).
    CopyTexture = 20,
    /// ExecuteIndirect of one argument ([`Stream::indirect`]).
    Indirect = 21,
    /// The title's vertex buffers ([`Stream::vertex_buffers`]).
    VertexBuffers = 22,
    /// Depth-twin sync between a depth/stencil texture and its compute UAV twin.
    SyncDepth = 23,
    /// `VICTORY_AMBIENT=estimate` compute pass (keep/mean/place/gather/raise/air/hold).
    Ambient = 24,
    /// Clear a UAV buffer (u32 pattern) or writable texture (2D/2DArray/3D float/uint/sint).
    ClearUav = 25,
    /// GPU-side rectangle-list vertex expansion for an indirect non-indexed draw.
    ExpandRectsIndirect = 26,
    /// A merged draw's arguments for the indirect mesh draw that follows
    /// (`VICTORY_MERGE_DRAWS`, [`Stream::merge_args`]).
    MergeArgs = 27,
    /// The pull variant's arguments for the mesh draw that follows
    /// (`VICTORY_METAL_MESH_PULL`, [`Stream::pull_args`]).
    PullArgs = 28,
    /// One upscaling by the library's own upscaler
    /// (`VICTORY_METAL_UPSCALER=metalfx`, [`Stream::upscale`]).
    Upscale = 29,
    /// mac (`VICTORY_WIRE_OVERLAY`, `super::wire_overlay`; ABI 63): darkens an upscaled output by the wires'
    /// coverage ([`Stream::wire_resolve`]).
    WireResolve = 30,
    /// mac (`VICTORY_METAL_SMALL_PASSES`): a full-target pass of the title's as a compute kernel
    /// ([`Stream::small_pass`]).
    SmallPass = 31,
    /// mac (`VICTORY_METAL_OCCLUSION_QUERIES`; ABI 58): what the draws after it in the pass show is counted
    /// ([`Stream::visibility`]).
    Visibility = 32,
    /// mac (`VICTORY_RAIN_LAYER`; ABI 61): puts the layer of the raindrops over an upscaled output
    /// ([`Stream::rain_resolve`]).
    RainResolve = 33,
    /// mac (`VICTORY_METAL_COMPUTE_APART`, `super::apart`; ABI 64): whose work comes next
    /// ([`super::apart::words`], [`Stream::ours`]).
    Chain = 34,
}

/// What an indirect execution runs per record ([`Stream::indirect`]).
#[derive(Clone, Copy)]
pub(crate) enum Indirect<'a> {
    Draw { primitive: u64 },
    Indexed { primitive: u64, wide: bool, index: (Handle, u64) },
    Dispatch { pipeline: Handle, threads: [u64; 3], heaps: (Handle, Handle), arguments: &'a [u8] },
    Mesh { threads: [u64; 3] },
    Geometry { sizes: GeometrySizes, indices: Option<GeometryIndices> },
    /// Rectangle lists of three vertices each, for a vertex program that makes
    /// six of them (`VICTORY_METAL_RECT_VERTEX`): the library doubles the
    /// records' counts.
    Rectangles,
}

/// A render pass attachment: texture, mip level, array slice, load (0 load,
/// 1 clear, 2 don't care) and store (0 store, 1 don't care).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Attachment {
    pub(crate) texture: Handle,
    pub(crate) level: u16,
    pub(crate) slice: u16,
    pub(crate) load: u8,
    pub(crate) store: u8,
}

impl Attachment {
    fn place(&self) -> u64 {
        u64::from(self.level) | u64::from(self.slice) << 16
    }

    fn actions(&self) -> u64 {
        u64::from(self.load) | u64::from(self.store) << 8
    }
}

/// A Metal shader stage of a render pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub(crate) enum RenderStage {
    Vertex = 0,
    Fragment = 1,
    Mesh = 2,
    /// A geometry pipeline's vertex program (the converter's emulation).
    Object = 3,
}

/// A geometry pipeline's draw sizes (`Metal::render_pipeline`): vertices per
/// object thread group, input triangles per mesh thread group, instances of
/// the geometry program.
pub(crate) type GeometrySizes = [u64; 3];

/// A geometry draw's indices: 16-bit or 32-bit (`wide`), at a GPU address.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GeometryIndices {
    pub(crate) wide: bool,
    pub(crate) address: u64,
}

/// [`Stream::wire_resolve`]: `dst` (an upscaler's output, float or RGB9E5 packed in R32Uint, of `size`) darkened toward
/// `color` (linear), and to at most the part `dark` of itself (0: not by that), by `coverage` times `gain` where the wire
/// is not behind the scene depth. Both wires' targets are of `size`, with [`super::wire_overlay::SAMPLES`] samples.
pub(crate) struct WireResolve {
    pub(crate) coverage: Handle,
    /// The nearest wire's depth; one minus it where the scene's is not reversed.
    pub(crate) wire_depth: Handle,
    pub(crate) dst: Handle,
    pub(crate) size: [u32; 2],
    pub(crate) gain: f32,
    /// How far behind the scene depth a wire may be: a factor where it is reversed, else a distance in it.
    pub(crate) bias: f32,
    pub(crate) color: [f32; 3],
    pub(crate) reversed: bool,
    /// The upscaler's jitter in output pixels: the scene depth has it, and the coverage what is left of it once the
    /// draws were moved ([`Stream::pass_of_wires`]).
    pub(crate) look: [f32; 2],
    /// The upscaler's input over its output.
    pub(crate) scale: [f32; 2],
    pub(crate) depth_resource_id: u64,
    pub(crate) dark: f32,
}

/// [`Stream::rain_resolve`]: `dst` (an upscaler's output, float or RGB9E5 packed in R32Uint, of `size`) times the alpha
/// of `layer` (what lets the picture through) plus its colour. An output pixel is at `(p + 0.5) * scale + jitter` in it.
pub(crate) struct RainResolve {
    pub(crate) layer: Handle,
    pub(crate) dst: Handle,
    pub(crate) size: [u32; 2],
    /// The upscaler's jitter (pixels of the layer).
    pub(crate) jitter: [f32; 2],
    /// The upscaler's input over its output.
    pub(crate) scale: [f32; 2],
    /// The near plane and where the layer grows faint, in metres (0: nowhere), by the scene depth.
    pub(crate) near: f32,
    pub(crate) edge: f32,
    pub(crate) depth_resource_id: u64,
    /// How much of what the layer makes brighter, and of what it makes darker, counts (1: all).
    pub(crate) look: [f32; 2],
}

/// Two floats as one word, the first in the low half.
fn pair(a: f32, b: f32) -> u64 {
    u64::from(a.to_bits()) | u64::from(b.to_bits()) << 32
}

/// A handle the library handed out (a retained object), as it sees it.
pub(crate) type Handle = u64;

/// Where a title address resolved when the stream was recorded went in it,
/// to resolve again when it is submitted ([`Stream::resolved`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fix {
    /// `words[handle]` a buffer, `words[offset]` the byte offset in it.
    Place { handle: usize, offset: usize },
    /// mac (`VICTORY_METAL_INDIRECT_ZEROS=1`; from HybridMac 17f0c32): as
    /// `Place`, of what an indirect command reads its counts from: zeros
    /// where no wrap holds that memory any more
    /// ([`super::indirect_gone::counts_place`]).
    Counts { handle: usize, offset: usize },
    /// `words[word]` a GPU address.
    Gpu { word: usize },
    /// The 8 bytes at byte `byte` of argument unit `unit`: a GPU address.
    Bytes { unit: usize, byte: usize },
    /// The 4 bytes at byte `byte` of argument unit `unit`: a root view's
    /// heap pair index (`pages::pair_index_of(first, id) + uav`).
    PairIndex { unit: usize, byte: usize, first: u32, uav: bool },
    /// The 4 bytes at byte `byte` of argument unit `unit`: a root view's
    /// byte offset in its wrap.
    WrapOffset { unit: usize, byte: usize },
}

/// One argument-buffer fixup collected while building a stage's arguments.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ArgFix {
    Gpu { byte: usize, va: u64, len: u64 },
    PairIndex { byte: usize, va: u64, first: u32, uav: bool },
    WrapOffset { byte: usize, va: u64 },
}

/// A title address (`va`, `len` bytes from it) and where it went.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fixup {
    pub(crate) va: u64,
    pub(crate) len: u64,
    pub(crate) fix: Fix,
}

/// What [`Stream::wire_marks`] tells of.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WireMark {
    /// A pass of wires ([`Stream::pass_of_wires`]) of `view`, its first operand word at `op`: how far its draws were moved
    /// as it was recorded, and their viewports (the first one's first word, and how many).
    Pass { op: usize, view: super::wire_overlay::View, moved: [f32; 2], viewports: Vec<(usize, usize)> },
    /// The `number`th upscale recorded, of this jitter (input pixels).
    Upscale { number: u64, jitter: [f32; 2] },
}

/// A recorded stream.
#[derive(Default)]
pub(crate) struct Stream {
    words: Vec<u64>,
    /// Root-argument bytes, 16-byte aligned per dispatch.
    bytes: Vec<u128>,
    /// (word index of an argument address, its offset in `bytes` in units of 16 bytes).
    patches: Vec<(usize, usize)>,
    commands: usize,
    /// Title addresses its commands name. A title records a list once and
    /// may execute it frames on, after remapping pages behind those
    /// addresses: as on D3D12, an address means what is mapped there when
    /// the GPU runs it, so each is resolved again at submission (resolved
    /// once, a list kept GPU addresses of pages the title had given to
    /// other data: the GPU wrote into it and the title crashed, and
    /// released ones faulted the GPU).
    fixups: Vec<Fixup>,
    /// mac (`VICTORY_MODEL_FADE`; empty without it): where argument bytes hold the mask of a draw into colour targets
    /// (unit, byte): it is the full one where masks are held back at the submission ([`Stream::masked`]).
    masks: Vec<(usize, usize)>,
    /// mac (`VICTORY_WIRE_OVERLAY`; empty without it): its passes of wires and its upscales, in their order: the wires'
    /// place is settled at the submission ([`Stream::move_wires`]).
    wires: Vec<WireMark>,
    /// Log only (`VICTORY_METAL_INDIRECT_GONE`; empty without it): its
    /// indirect commands ([`Stream::note_indirect`]).
    indirects: Vec<super::indirect_gone::Note>,
    /// The first operand word of the last command recorded.
    last_op: usize,
    /// The argument unit the last command kept.
    last_kept: usize,
    /// Whether the most recently pushed command was a barrier (deduplicates consecutive barriers).
    last_barrier: bool,
    /// mac (`VICTORY_METAL_BARRIER_REACH`, `crate::barrier_reach`): the words
    /// there were with the last dispatch it was told of (0: none), and how
    /// many barriers were made one with the barrier before them.
    reach_mark: usize,
    joined: u32,
    /// Log only: the class of the title's barrier call the next barrier
    /// word is of ([`Stream::barrier_class`]; 0: none noted).
    class_next: u8,
    /// mac (`VICTORY_METAL_GEOMETRY_WAIT`): the `BARRIER_GEOMETRY_*` bits of
    /// the next barrier's word ([`Stream::barrier_geometry`]; 0: none).
    geometry_next: u64,
    /// Where the words after the last render pass begin (0: none has ended
    /// here), for [`Stream::between_passes`].
    pass_ended: usize,
    /// The first operand word of the last render pass begun, for
    /// [`Stream::visibility`].
    pass_op: usize,
    /// Log only: the bits of the next dispatch's word ([`Stream::run_bits`];
    /// 0: none).
    run_next: u64,
    /// Log only (`super::barrier_stats`): whether a compute dispatch was
    /// recorded with nothing but barriers since, and those barriers.
    dry_prev: bool,
    dry_barriers: u32,
    /// The passes recorded now are of half B ([`Stream::PASS_HALF_B_BIT`]).
    half_b: bool,
    /// mac (`VICTORY_METAL_ROOM=1`; `None` without it): the room to take
    /// with the first command.
    room: Option<super::room::Sizes>,
}

/// Where a title address is now: a buffer, the offset in it, the offset
/// within its wrap or span, the GPU address, and the page table's pair id.
type Found = (Handle, u64, u64, u64, Option<u32>);

impl Stream {
    /// Encoded header word of a standalone `Kind::Barrier` command.
    pub(crate) const BARRIER_WORD: u64 = Kind::Barrier as u64 | (1u64 << 16);
    // Hints in a `Kind::Barrier` header's high half
    // (`crate::list::metal::barrier_groups`; tools/macos/metal-bridge.sh has the
    // same). A header without them is the barrier it always was: every
    // earlier write, of buffers and textures, visible to every later command.
    /// Only textures were written or are read: a compute encoder's barrier
    /// is of that scope.
    pub(crate) const BARRIER_TEXTURES_BIT: u64 = 1 << 33;
    /// Only buffers.
    pub(crate) const BARRIER_BUFFERS_BIT: u64 = 1 << 34;
    /// Nothing a compute dispatch wrote is read after it and nothing one
    /// reads was written before: no barrier in a compute encoder.
    pub(crate) const BARRIER_NO_COMPUTE_BIT: u64 = 1 << 35;
    /// The same of draws: none in a render pass.
    pub(crate) const BARRIER_NO_RENDER_BIT: u64 = 1 << 36;
    /// In a render pass, what comes after reads it in its fragment stage alone.
    pub(crate) const BARRIER_FRAGMENT_BIT: u64 = 1 << 37;
    /// mac (`VICTORY_METAL_GEOMETRY_WAIT`, `super::geometry_wait`): vertices
    /// after it read what a pass before wrote, as the title names them, or as
    /// they are within a wider side. Unlike the hints, two barriers in a row
    /// have what either has: the bits only ever add a wait.
    pub(crate) const BARRIER_GEOMETRY_NAMED_BIT: u64 = 1 << 43;
    pub(crate) const BARRIER_GEOMETRY_WITHIN_BIT: u64 = 1 << 44;
    const BARRIER_GEOMETRY_BITS: u64 = Self::BARRIER_GEOMETRY_NAMED_BIT | Self::BARRIER_GEOMETRY_WITHIN_BIT;
    const BARRIER_SCOPE_BITS: u64 = Self::BARRIER_TEXTURES_BIT | Self::BARRIER_BUFFERS_BIT;

    /// The hints of two barriers recorded one after another, as one barrier:
    /// only what holds for both.
    fn merged_barrier(old: u64, new: u64) -> u64 {
        let both = old & new;
        let scope = if old & Self::BARRIER_SCOPE_BITS == new & Self::BARRIER_SCOPE_BITS { old & Self::BARRIER_SCOPE_BITS } else { 0 };
        // No render barrier only if neither wants one; the fragment stage
        // alone if each wants none or that.
        let lenient = Self::BARRIER_NO_RENDER_BIT | Self::BARRIER_FRAGMENT_BIT;
        let render = if both & Self::BARRIER_NO_RENDER_BIT != 0 {
            Self::BARRIER_NO_RENDER_BIT
        } else if old & lenient != 0 && new & lenient != 0 {
            Self::BARRIER_FRAGMENT_BIT
        } else {
            0
        };
        Self::BARRIER_WORD | scope | (both & Self::BARRIER_NO_COMPUTE_BIT) | render
    }

    fn push(&mut self, kind: Kind, operands: &[u64]) {
        if let Some(sizes) = self.room.take() {
            self.take_room(sizes);
        }
        match kind {
            Kind::Barrier => self.dry_barriers += u32::from(self.dry_prev),
            // A compute dispatch (an indirect one: kind 2).
            Kind::Dispatch => (self.dry_prev, self.dry_barriers) = (true, 0),
            Kind::Indirect if operands.first() == Some(&2) => (self.dry_prev, self.dry_barriers) = (true, 0),
            _ => (self.dry_prev, self.dry_barriers) = (false, 0),
        }
        self.last_barrier = matches!(kind, Kind::Barrier);
        self.last_op = self.words.len() + 1;
        let len = operands.len() as u64 + 1;
        // (`run_bits`: of the dispatch recorded next, whatever comes between.)
        let run = match kind {
            Kind::Dispatch => std::mem::take(&mut self.run_next),
            Kind::Indirect if operands.first() == Some(&2) => std::mem::take(&mut self.run_next),
            _ => 0,
        };
        self.words.push(kind as u64 | len << 16 | run);
        self.words.extend_from_slice(operands);
        self.commands += 1;
    }

    /// Copies `arguments` into the stream's bytes; their place, for a patch.
    fn keep(&mut self, arguments: &[u8]) -> usize {
        if let Some(sizes) = self.room.take() {
            self.take_room(sizes);
        }
        let at = self.bytes.len();
        self.last_kept = at;
        let units = arguments.len().div_ceil(16);
        self.bytes.resize(at + units, 0);
        // SAFETY: `bytes` has `units * 16` bytes from `at`; u128 has no
        // invalid bit patterns.
        unsafe {
            std::ptr::copy_nonoverlapping(arguments.as_ptr(), self.bytes.as_mut_ptr().add(at).cast::<u8>(), arguments.len());
        }
        at
    }

    /// A compute dispatch of `pipeline` (its thread-group size `threads`)
    /// with the heaps bound at buffers 0 and 1 and `arguments` at 2.
    pub(crate) fn dispatch(
        &mut self,
        pipeline: Handle,
        threads: [u64; 3],
        heaps: (Handle, Handle),
        arguments: &[u8],
        groups: [u32; 3],
    ) {
        let at = self.keep(arguments);
        self.patches.push((self.words.len() + 4, at));
        self.push(
            Kind::Dispatch,
            &[
                pipeline,
                heaps.0,
                heaps.1,
                0,
                arguments.len() as u64,
                u64::from(groups[0]),
                u64::from(groups[1]),
                u64::from(groups[2]),
                threads[0],
                threads[1],
                threads[2],
            ],
        );
    }

    pub(crate) fn barrier(&mut self) {
        self.barrier_scoped(0);
    }

    /// A barrier with hints (`BARRIER_*_BIT`; none: [`Stream::barrier`]).
    /// Right after another barrier the two are one, with the hints that hold
    /// for both (so a plain barrier after a hinted one is a plain one).
    pub(crate) fn barrier_scoped(&mut self, hints: u64) {
        super::barrier_stats::stream(!self.last_barrier);
        let class = u64::from(std::mem::take(&mut self.class_next));
        let geometry = std::mem::take(&mut self.geometry_next);
        if !self.last_barrier {
            let at = self.words.len();
            self.push(Kind::Barrier, &[]);
            self.words[at] |= hints | geometry | class << Self::BARRIER_CLASS_SHIFT;
        } else if let Some(last) = self.words.last_mut() {
            // (A barrier that coalesces is one word, the last. Of two with
            // a class it has the stricter; one with none, a call without
            // groups or a barrier of ours, leaves the two without.)
            let was = (*last & Self::BARRIER_CLASS_BITS) >> Self::BARRIER_CLASS_SHIFT;
            let class = if was == 0 || class == 0 { 0 } else { was.max(class) };
            let geometry = geometry | *last & Self::BARRIER_GEOMETRY_BITS;
            *last = Self::merged_barrier(*last & !Self::BARRIER_CLASS_BITS, hints) | geometry | class << Self::BARRIER_CLASS_SHIFT;
            self.joined = self.joined.wrapping_add(1);
        }
    }

    /// mac (`VICTORY_METAL_BARRIER_REACH`, this and the five below): the
    /// dispatch just recorded is one it was told of.
    pub(crate) fn reach_mark(&mut self) {
        self.reach_mark = self.words.len();
    }

    /// Whether nothing but a barrier was recorded since.
    pub(crate) fn reach_goes_on(&self) -> bool {
        self.reach_mark != 0 && self.words.len() == self.reach_mark + usize::from(self.last_barrier)
    }

    /// Whether the barrier the stream ends with is one for everything, a
    /// compute encoder's too; `None` where it ends with none.
    pub(crate) fn whole_barrier(&self) -> Option<bool> {
        let word = self.words.last().filter(|_| self.last_barrier)?;
        Some(word & (Self::BARRIER_SCOPE_BITS | Self::BARRIER_NO_COMPUTE_BIT) == 0)
    }

    pub(crate) fn joined(&self) -> u32 {
        self.joined
    }

    /// Takes the barrier the stream ends with out of it, for
    /// [`Stream::put_barrier`] after the dispatch recorded next.
    pub(crate) fn take_barrier(&mut self) -> Option<u64> {
        if !std::mem::take(&mut self.last_barrier) {
            return None;
        }
        self.commands -= 1;
        self.words.pop()
    }

    /// The barrier with this word, as [`Stream::take_barrier`] gave it.
    pub(crate) fn put_barrier(&mut self, word: u64) {
        let at = self.words.len();
        self.push(Kind::Barrier, &[]);
        self.words[at] = word;
    }

    /// mac (`VICTORY_METAL_GEOMETRY_WAIT`, `super::geometry_wait`): the
    /// barrier recorded next is of a call that says this of the geometry
    /// after it. Never called without the switch.
    pub(crate) fn barrier_geometry(&mut self, says: super::geometry_wait::Says) {
        use super::geometry_wait::Says;
        self.geometry_next |= match says {
            Says::Nothing => 0,
            Says::Within => Self::BARRIER_GEOMETRY_WITHIN_BIT,
            Says::Named => Self::BARRIER_GEOMETRY_NAMED_BIT,
        };
    }

    /// Log only (`crate::barrier_classes`, `VICTORY_METAL_BARRIER_RUNS=1`): the
    /// barrier recorded next is of a call of the title's of this class (1 to
    /// 5); it goes in the barrier's word, in bits the bridge counts by and
    /// does nothing else with. Never called without the switch, and then a
    /// barrier's word is what it always was.
    pub(crate) fn barrier_class(&mut self, class: u8) {
        self.class_next = self.class_next.max(class.min(7));
    }

    /// The barrier recorded next is of no call with groups.
    pub(crate) fn no_barrier_class(&mut self) {
        self.class_next = 0;
    }

    /// Log only (`super::fence_causes`, `VICTORY_METAL_FENCE_DEPS=causes`):
    /// the dispatch recorded next, direct or indirect, has these `RUN_*`
    /// bits in its word; the bridge counts by them and does nothing else
    /// with them. Never called without the switch, and then a dispatch's
    /// word is what it always was.
    pub(crate) fn run_bits(&mut self, bits: u64) {
        self.run_next = bits;
    }

    /// The dispatch says what stands before it.
    pub(crate) const RUN_TOLD_BIT: u64 = 1 << 32;
    /// It comes right after a pass of the title's clears put off.
    pub(crate) const RUN_AFTER_CLEARS_BIT: u64 = 1 << 33;
    /// The steps at which it is let go, six bits.
    pub(crate) const RUN_STEPS_SHIFT: u32 = 34;
    /// Those of them whose series reaches the list's start, six bits.
    pub(crate) const RUN_START_SHIFT: u32 = 40;
    /// The rules of `super::barrier_journal` that let it go, ten bits,
    /// written at the submission.
    pub(crate) const RUN_RULES_SHIFT: u32 = 46;
    pub(crate) const RUN_RULES: usize = 10;
    /// The rules of `super::pick_waits` that let it go, three bits, written
    /// with those.
    pub(crate) const RUN_PICKS_SHIFT: u32 = 56;
    pub(crate) const RUN_PICKS: usize = 3;
    /// Its list was submitted on a queue of the title's for compute alone;
    /// written with those.
    pub(crate) const RUN_COMPUTE_QUEUE_BIT: u64 = 1 << 59;
    /// In any command's word, written at the submission with those: it is
    /// the first of a segment that the title has wait for a memory value
    /// (the bridge's `K_BEHIND`, counted by alone).
    pub(crate) const BEHIND_BIT: u64 = 1 << 63;

    pub(crate) const BARRIER_CLASS_SHIFT: u32 = 40;
    pub(crate) const BARRIER_CLASS_BITS: u64 = 7 << Self::BARRIER_CLASS_SHIFT;

    /// A barrier for one to eight Metal resources alone (`handles`), with
    /// hints; for none or more, [`Stream::barrier_scoped`]. It never joins
    /// a barrier before or after it.
    #[cfg(test)]
    pub(crate) fn barrier_resources(&mut self, hints: u64, handles: &[Handle]) {
        if handles.is_empty() || handles.len() > 8 {
            return self.barrier_scoped(hints);
        }
        super::barrier_stats::stream(true);
        let at = self.words.len();
        self.push(Kind::Barrier, handles);
        self.words[at] |= hints;
        self.last_barrier = false;
    }

    /// Log only (`super::barrier_stats`, the dry run of compute waves): the
    /// barriers recorded since the last compute dispatch, if nothing but
    /// barriers was recorded since; none where the next compute dispatch
    /// begins a run (the stream's first, or after any other command).
    pub(crate) fn dry_gap(&self) -> Option<u32> {
        self.dry_prev.then_some(self.dry_barriers)
    }

    pub(crate) fn copy(&mut self, from: (Handle, u64), to: (Handle, u64), bytes: u64) {
        self.push(Kind::Copy, &[from.0, from.1, to.0, to.1, bytes]);
    }

    /// ExecuteIndirect of one argument: `records` records `stride` bytes
    /// apart at `at` (buffer, offset), or as many of them as the count word
    /// at `count` says; the library clamps them on the GPU before they run
    /// (`widest`: the most groups in x a dispatch runs).
    pub(crate) fn indirect(
        &mut self,
        what: Indirect<'_>,
        at: (Handle, u64),
        stride: u32,
        records: u32,
        count: Option<(Handle, u64)>,
        widest: u32,
    ) {
        let (kind, rest) = match what {
            Indirect::Draw { primitive } => (0, [primitive, 0, 0, 0, 0, 0, 0, 0]),
            Indirect::Rectangles => (0, [3, 1, 0, 0, 0, 0, 0, 0]),
            Indirect::Indexed { primitive, wide, index } => (1, [primitive, u64::from(wide), index.0, index.1, 0, 0, 0, 0]),
            Indirect::Dispatch { pipeline, threads, heaps, arguments } => {
                let keep = self.keep(arguments);
                // The arguments' address: operand 11, after the header.
                self.patches.push((self.words.len() + 12, keep));
                (2, [pipeline, heaps.0, heaps.1, 0, arguments.len() as u64, threads[0], threads[1], threads[2]])
            }
            Indirect::Mesh { threads } => (3, [threads[0], threads[1], threads[2], 0, 0, 0, 0, 0]),
            Indirect::Geometry { sizes, indices } => match indices {
                None => (4, [sizes[0], sizes[1], sizes[2], 0, 0, 0, 0, 0]),
                Some(i) => (5, [sizes[0], sizes[1], sizes[2], if i.wide { 2 } else { 1 }, i.address, 0, 0, 0]),
            },
        };
        let (count, count_at) = count.unwrap_or((0, 0));
        let words = [
            kind,
            at.0,
            at.1,
            u64::from(stride),
            u64::from(records),
            count,
            count_at,
            u64::from(widest),
            rest[0],
            rest[1],
            rest[2],
            rest[3],
            rest[4],
            rest[5],
            rest[6],
            rest[7],
        ];
        self.push(Kind::Indirect, &words);
    }

    /// Binds vertex buffers for a pipeline with an input layout: per title
    /// slot, the buffer, offset and stride.
    pub(crate) fn vertex_buffers(&mut self, buffers: &[(u32, Handle, u64, u32)]) {
        let mut words = [0u64; 1 + 4 * 16];
        let n = buffers.len().min(16);
        words[0] = n as u64;
        for (i, &(slot, handle, offset, stride)) in buffers[..n].iter().enumerate() {
            let base = 1 + 4 * i;
            words[base] = u64::from(slot);
            words[base + 1] = handle;
            words[base + 2] = offset;
            words[base + 3] = u64::from(stride);
        }
        self.push(Kind::VertexBuffers, &words[..1 + 4 * n]);
    }

    /// Copies `size` texels of `from` (texture, level, slice) at `origin`
    /// into `to` (texture, level, slice) at `at`; same pixel format.
    pub(crate) fn copy_texture(&mut self, from: (Handle, u32, u32), origin: [u32; 3], size: [u32; 3], to: (Handle, u32, u32), at: [u32; 3]) {
        let w = |v: u32| u64::from(v);
        self.push(
            Kind::CopyTexture,
            &[
                from.0,
                w(from.2),
                w(from.1),
                w(origin[0]),
                w(origin[1]),
                w(origin[2]),
                w(size[0]),
                w(size[1]),
                w(size[2]),
                to.0,
                w(to.2),
                w(to.1),
                w(at[0]),
                w(at[1]),
                w(at[2]),
            ],
        );
    }

    pub(crate) fn fill(&mut self, buffer: Handle, offset: u64, bytes: u64, value: u8) {
        self.push(Kind::Fill, &[buffer, offset, bytes, u64::from(value)]);
    }

    /// Begins a render pass on up to 8 colour targets (their clear colours
    /// beside them), a depth and a stencil target; `size` and `samples` (and
    /// `layers`) matter when it has no target.
    pub(crate) fn pass(
        &mut self,
        colors: &[(Attachment, [f32; 4])],
        depth: Option<(Attachment, f32)>,
        stencil: Option<(Attachment, u8)>,
        size: (u32, u32),
        samples: u32,
        layers: u32,
    ) {
        let mut o = [0u64; 52];
        for (i, (a, c)) in colors.iter().take(8).enumerate() {
            o[5 * i..5 * i + 5].copy_from_slice(&[a.texture, a.place(), a.actions(), pair(c[0], c[1]), pair(c[2], c[3])]);
        }
        if let Some((a, clear)) = depth {
            o[40..44].copy_from_slice(&[a.texture, a.place(), a.actions(), u64::from(clear.to_bits())]);
        }
        if let Some((a, clear)) = stencil {
            o[44..48].copy_from_slice(&[a.texture, a.place(), a.actions(), u64::from(clear)]);
        }
        if self.half_b {
            o[42] |= Self::PASS_HALF_B_BIT;
        }
        o[48..52].copy_from_slice(&[u64::from(size.0), u64::from(size.1), u64::from(samples), u64::from(layers)]);
        self.push(Kind::Pass, &o);
        self.pass_op = self.last_op;
    }

    /// mac (`VICTORY_METAL_OCCLUSION_QUERIES`; from WinMac #313): from here on in the open pass the samples
    /// that pass the depth and stencil tests are counted into the 8 bytes at `offset` of `buffer` (`mode` 2; 1:
    /// whether there was any), until the next such command (0: not counted). A pass has one such buffer, and
    /// the bridge begins it as a pass of its own, whatever `VICTORY_METAL_MERGE_PASSES`. Where the bridge
    /// leaves a draw out while it counts, it writes 1 to the 8 bytes at `part` of the buffer.
    pub(crate) fn visibility(&mut self, mode: u64, buffer: Handle, offset: u64, part: u64) {
        if mode != 0 {
            debug_assert!(self.pass_op != 0, "outside a pass");
            if self.pass_op != 0 {
                debug_assert_eq!(self.words[self.pass_op - 1] & 0xffff, Kind::Pass as u64);
                self.words[self.pass_op + 42] |= Self::PASS_COUNTED_BIT;
            }
        }
        self.push(Kind::Visibility, &[mode, buffer, offset, part]);
    }

    /// In a pass's depth actions (operand 42), with a depth target or not: it
    /// has [`Stream::visibility`] commands (the bridge's `K_PASS_COUNTED`).
    pub(crate) const PASS_COUNTED_BIT: u64 = 1 << 18;

    /// In a pass's depth actions (operand 42): the title's depth view is
    /// read-only, so the pass may sample the depth it is bound to
    /// (tools/macos/metal-bridge.sh has the same, `K_PASS_DEPTH_READ_ONLY`;
    /// read by `VICTORY_METAL_MERGE_PASSES` alone, which does not keep such
    /// a pass in the encoder of one that may write that depth).
    pub(crate) const PASS_DEPTH_READ_ONLY_BIT: u64 = 1 << 16;

    /// In the same operand, with a depth target or not: the pass is of half B
    /// of a run with `VICTORY_METAL_AB=clearpass` (the bridge's
    /// `K_PASS_HALF_B`, read for its "ab clearpass" line alone).
    pub(crate) const PASS_HALF_B_BIT: u64 = 1 << 17;

    /// In the same operand: the pass has an encoder of its own, whatever
    /// `VICTORY_METAL_MERGE_PASSES` (the bridge's `K_PASS_APART`). It says
    /// nothing to the pass behind it.
    pub(crate) const PASS_APART_BIT: u64 = 1 << 19;

    /// Marks the pass just begun as one that does not go on in the encoder
    /// of the pass before it (`PASS_APART_BIT`).
    pub(crate) fn pass_apart(&mut self) {
        debug_assert_eq!(self.words[self.last_op - 1] & 0xffff, Kind::Pass as u64);
        self.words[self.last_op + 42] |= Self::PASS_APART_BIT;
    }

    /// In the same operand: the pass draws raindrops into their layer (the
    /// bridge's `K_PASS_RAIN`): its colour is cleared where it is the first
    /// since the layer was put over a picture, else loaded.
    pub(crate) const PASS_RAIN_BIT: u64 = 1 << 20;

    /// Marks the pass just begun as one of `VICTORY_RAIN_LAYER`'s
    /// (`PASS_RAIN_BIT`).
    pub(crate) fn pass_of_rain(&mut self) {
        debug_assert_eq!(self.words[self.last_op - 1] & 0xffff, Kind::Pass as u64);
        self.words[self.last_op + 42] |= Self::PASS_RAIN_BIT;
    }

    /// In the same operand: the pass draws overhead wires into their targets
    /// (the bridge's `K_PASS_WIRES`), which are cleared where it is the first
    /// since they were put over a picture, else loaded.
    pub(crate) const PASS_WIRES_BIT: u64 = 1 << 21;

    /// Marks the pass just begun, which has no depth, as one of
    /// `VICTORY_WIRE_OVERLAY`'s (`PASS_WIRES_BIT`), its draws moved by `moved`
    /// output pixels against the upscaler's jitter (in the depth's clear word) for a picture of `view`.
    pub(crate) fn pass_of_wires(&mut self, view: super::wire_overlay::View, moved: [f32; 2]) {
        debug_assert_eq!(self.words[self.last_op - 1] & 0xffff, Kind::Pass as u64);
        debug_assert_eq!(self.words[self.last_op + 40], 0, "a depth target");
        self.words[self.last_op + 42] |= Self::PASS_WIRES_BIT;
        self.words[self.last_op + 43] = pair(moved[0], moved[1]);
        self.wires.push(WireMark::Pass { op: self.last_op, view, moved, viewports: Vec::new() });
    }

    /// mac (`VICTORY_WIRE_OVERLAY`; from WinMac 219b658d, GPL-3.0-or-later): [`Stream::viewports`] of a draw in the pass of
    /// wires begun last, which are moved by what that pass was told.
    pub(crate) fn wire_viewports(&mut self, viewports: &[[f32; 6]]) {
        self.viewports(viewports);
        let place = (self.last_op + 1, viewports.len());
        match self.wires.last_mut() {
            Some(WireMark::Pass { viewports, .. }) => viewports.push(place),
            _ => debug_assert!(false, "outside a pass of wires"),
        }
    }

    /// Says that the `number`th upscale, of `jitter`, stands here.
    pub(crate) fn upscale_of_wires(&mut self, number: u64, jitter: [f32; 2]) {
        self.wires.push(WireMark::Upscale { number, jitter });
    }

    /// Its passes of wires and its upscales, in their order.
    pub(crate) fn wire_marks(&self) -> &[WireMark] {
        &self.wires
    }

    /// Moves in `words` (a copy of this stream's, with the addresses of now or without) the draws of the passes of wires
    /// `to` names (which mark, and by how much now) by that instead of what they were recorded with, and has the passes
    /// say so.
    pub(crate) fn move_wires(&self, words: &mut [u64], to: &[(usize, [f32; 2])]) {
        for &(mark, now) in to {
            let Some(WireMark::Pass { op, moved, viewports, .. }) = self.wires.get(mark) else { continue };
            words[op + 43] = pair(now[0], now[1]);
            for &(at, n) in viewports {
                for v in 0..n {
                    let word = &mut words[at + 3 * v];
                    let (x, y) = (f32::from_bits(*word as u32), f32::from_bits((*word >> 32) as u32));
                    *word = pair(x + moved[0] - now[0], y + moved[1] - now[1]);
                }
            }
        }
    }

    /// Whether the passes recorded from here on are of half B.
    pub(crate) fn set_half_b(&mut self, b: bool) {
        self.half_b = b;
    }

    /// Marks the pass just begun ([`Stream::pass`], the last command) as one
    /// with a read-only depth view (`PASS_DEPTH_READ_ONLY_BIT`).
    pub(crate) fn pass_reads_depth(&mut self) {
        debug_assert_eq!(self.words[self.last_op - 1] & 0xffff, Kind::Pass as u64);
        self.words[self.last_op + 42] |= Self::PASS_DEPTH_READ_ONLY_BIT;
    }

    pub(crate) fn end_pass(&mut self) {
        self.push(Kind::EndPass, &[]);
        self.pass_ended = self.words.len();
    }

    /// mac (`VICTORY_METAL_GEOMETRY_WAIT`, its line alone): whether nothing
    /// but a barrier was recorded since the last pass ended (barriers in a
    /// row are one word); `None` where no pass has ended in this stream.
    pub(crate) fn between_passes(&self) -> Option<bool> {
        let since = self.words.len() - self.pass_ended;
        (self.pass_ended != 0).then_some(since == 0 || since == 1 && self.last_barrier)
    }

    pub(crate) fn render_pipeline(&mut self, pipeline: Handle, depth_stencil: Handle) {
        self.push(Kind::RenderPipeline, &[pipeline, depth_stencil]);
    }

    /// Cull (`MTLCullMode`), winding (`MTLWinding`), fill
    /// (`MTLTriangleFillMode`), depth bias, slope and clamp, depth clip
    /// (`MTLDepthClipMode`).
    pub(crate) fn raster(&mut self, cull: u64, winding: u64, fill: u64, bias: [f32; 3], clip: u64) {
        let b = bias.map(|f| u64::from(f.to_bits()));
        self.push(Kind::Raster, &[cull, winding, fill, b[0], b[1], b[2], clip]);
    }

    /// Viewports: x, y, width, height, near, far each.
    pub(crate) fn viewports(&mut self, viewports: &[[f32; 6]]) {
        let mut o = vec![viewports.len() as u64];
        for v in viewports {
            o.extend([pair(v[0], v[1]), pair(v[2], v[3]), pair(v[4], v[5])]);
        }
        self.push(Kind::Viewports, &o);
    }

    /// Scissor rectangles: x, y, width, height each.
    pub(crate) fn scissors(&mut self, rects: &[[u32; 4]]) {
        let mut o = vec![rects.len() as u64];
        for r in rects {
            o.extend([u64::from(r[0]) | u64::from(r[1]) << 32, u64::from(r[2]) | u64::from(r[3]) << 32]);
        }
        self.push(Kind::Scissors, &o);
    }

    pub(crate) fn blend_color(&mut self, c: [f32; 4]) {
        self.push(Kind::BlendColor, &[pair(c[0], c[1]), pair(c[2], c[3])]);
    }

    pub(crate) fn stencil_ref(&mut self, front: u32, back: u32) {
        self.push(Kind::StencilRef, &[u64::from(front), u64::from(back)]);
    }

    /// `VICTORY_MERGE_DRAWS`: one stage's root arguments for the merged
    /// pipeline `merged` of the indirect mesh draw that follows, with where
    /// its user data are (`user_at` bytes in, `user_dwords` long) and where
    /// its draw-table address goes (`table_at`, `u64::MAX` for none). The
    /// bridge merges a run of such draws into one.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn merge_args(
        &mut self,
        stage: RenderStage,
        heaps: (Handle, Handle),
        arguments: &[u8],
        user_at: u64,
        user_dwords: u64,
        table_at: u64,
        merged: Handle,
    ) {
        let at = self.keep(arguments);
        self.patches.push((self.words.len() + 2, at));
        self.push(
            Kind::MergeArgs,
            &[stage as u64, 0, arguments.len() as u64, heaps.0, heaps.1, user_at, user_dwords, table_at, merged],
        );
    }

    /// `VICTORY_METAL_MESH_PULL`: the mesh draw that follows (direct with
    /// groups in x alone, or indirect with one record and no count) runs as
    /// compute pipeline `compute` (thread group `threads`) before the pass
    /// and as an indexed draw in it of the render pipeline set (the pull
    /// variant's, not a mesh pipeline). `arguments` are the compute
    /// program's root arguments, where the bridge writes the address of the
    /// draw's record (`record_at` bytes in) and of its scratch ring
    /// (`ring_at`); `stride` is the bytes of a vertex there. `merged` is the
    /// compute pipeline for a run of such draws (0: none), which takes the
    /// same arguments, and `user` where they hold the user data (bytes in,
    /// dwords), all that may differ in a run (`VICTORY_METAL_PULL_MERGE`).
    /// `names`: `crate::pipeline::metal::PullPipeline::names`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn pull_args(
        &mut self,
        heaps: (Handle, Handle),
        arguments: &[u8],
        record_at: u64,
        ring_at: u64,
        compute: Handle,
        stride: u64,
        threads: [u64; 3],
        merged: Handle,
        user: (u64, u64),
        names: (u64, u64),
    ) {
        let at = self.keep(arguments);
        self.patches.push((self.words.len() + 1, at));
        let [x, y, z] = threads;
        self.push(
            Kind::PullArgs,
            &[0, arguments.len() as u64, heaps.0, heaps.1, record_at, ring_at, compute, stride, x, y, z, merged, user.0, user.1, names.0, names.1],
        );
    }

    /// mac (`VICTORY_WIRE_OVERLAY`; from WinMac 0e60f97 and d58509e1, GPL-3.0-or-later): darkens an upscaler's output by
    /// the wires ([`WireResolve`]), if any pass of theirs was encoded since the last. Outside a render pass.
    pub(crate) fn wire_resolve(&mut self, r: &WireResolve) {
        self.push(
            Kind::WireResolve,
            &[
                r.coverage,
                r.wire_depth,
                r.dst,
                u64::from(r.size[0]) | u64::from(r.size[1]) << 32,
                pair(r.gain, r.bias),
                pair(r.color[0], r.color[1]),
                u64::from(r.color[2].to_bits()) | u64::from(r.reversed) << 32,
                pair(r.look[0], r.look[1]),
                pair(r.scale[0], r.scale[1]),
                r.depth_resource_id,
                pair(r.dark, 0.0),
            ],
        );
    }

    /// mac (`VICTORY_RAIN_LAYER`; from WinMac f59aed94, GPL-3.0-or-later): puts the layer of the raindrops over an
    /// upscaler's output ([`RainResolve`]), if any pass of theirs was encoded since the last. Outside a render pass.
    pub(crate) fn rain_resolve(&mut self, r: &RainResolve) {
        let size = u64::from(r.size[0]) | u64::from(r.size[1]) << 32;
        self.push(
            Kind::RainResolve,
            &[r.layer, r.dst, size, pair(r.jitter[0], r.jitter[1]), pair(r.scale[0], r.scale[1]), pair(r.near, r.edge), r.depth_resource_id, pair(r.look[0], r.look[1])],
        );
    }

    /// mac (`VICTORY_METAL_COMPUTE_APART=1`; nothing without it): what is recorded from `begins` to its end is ours, unknown
    /// to the title, which may have either of its chains read or write the same. Outside a render pass.
    pub(crate) fn ours(&mut self, begins: bool) {
        if super::apart::on() {
            self.push(Kind::Chain, &[if begins { 4 } else { 5 }, 0]);
        }
    }

    /// Tests: [`super::apart::words`] in a stream, whatever the switch says; `mask` 0 ends it.
    #[cfg(test)]
    #[cfg_attr(not(victory_dxc_metal), allow(dead_code))]
    pub(crate) fn chain(&mut self, mask: u64, join: bool) {
        self.push(Kind::Chain, &[mask, u64::from(join)]);
    }

    /// mac (`VICTORY_METAL_SMALL_PASSES`): kernel `which` (0: pairs of samples along x, 1: along y; 2: the bloom's step down) over
    /// `size` texels of `target`, a 2D view of one level that shaders may write. Its resources are in
    /// `heap` at the slots the title program's user data word `user` gives, its sampler is the first of
    /// the static ones at GPU address `samplers`. Behind all work recorded before it and before all
    /// recorded after it, as a pass is. Outside a render pass.
    pub(crate) fn small_pass(&mut self, which: u64, heap: Handle, samplers: u64, user: u32, target: Handle, size: (u32, u32)) {
        self.push(Kind::SmallPass, &[which, heap, samplers, u64::from(user), target, u64::from(size.0) | u64::from(size.1) << 32]);
    }

    /// Says of the open pass that a kernel of [`Self::small_pass`] could stand for it: for the times of
    /// the two (`VICTORY_METAL_GPU_TIMES`), nothing is drawn or changed.
    pub(crate) fn small_pass_left(&mut self) {
        self.push(Kind::SmallPass, &[2]);
    }

    /// mac (`VICTORY_WIRE_OVERLAY`; from WinMac 0e60f97): `other`'s commands after this stream's, with its
    /// argument bytes and the title addresses to resolve.
    pub(crate) fn append(&mut self, other: &Stream) {
        if other.commands == 0 {
            return;
        }
        let (w, u) = (self.words.len(), self.bytes.len());
        self.words.extend_from_slice(&other.words);
        self.bytes.extend_from_slice(&other.bytes);
        self.patches.extend(other.patches.iter().map(|&(word, at)| (word + w, at + u)));
        self.fixups.extend(other.fixups.iter().map(|f| Fixup {
            fix: match f.fix {
                Fix::Place { handle, offset } => Fix::Place { handle: handle + w, offset: offset + w },
                Fix::Counts { handle, offset } => Fix::Counts { handle: handle + w, offset: offset + w },
                Fix::Gpu { word } => Fix::Gpu { word: word + w },
                Fix::Bytes { unit, byte } => Fix::Bytes { unit: unit + u, byte },
                Fix::PairIndex { unit, byte, first, uav } => Fix::PairIndex { unit: unit + u, byte, first, uav },
                Fix::WrapOffset { unit, byte } => Fix::WrapOffset { unit: unit + u, byte },
            },
            va: f.va,
            len: f.len,
        }));
        self.masks.extend(other.masks.iter().map(|&(unit, byte)| (unit + u, byte)));
        self.wires.extend(other.wires.iter().cloned().map(|mark| match mark {
            WireMark::Pass { op, view, moved, viewports } => {
                WireMark::Pass { op: op + w, view, moved, viewports: viewports.into_iter().map(|(at, n)| (at + w, n)).collect() }
            }
            upscale => upscale,
        }));
        self.indirects.extend(other.indirects.iter().map(|n| super::indirect_gone::Note { op: n.op + w, ..*n }));
        self.commands += other.commands;
        self.last_op = other.last_op + w;
        self.last_kept = other.last_kept + u;
        self.last_barrier = other.last_barrier;
        self.pass_ended = if other.pass_ended == 0 { 0 } else { other.pass_ended + w };
        self.pass_op = if other.pass_op == 0 { 0 } else { other.pass_op + w };
        (self.dry_prev, self.dry_barriers) = (false, 0);
    }

    /// One stage's root arguments (at buffer 2) and heaps (at 0 and 1).
    pub(crate) fn args(&mut self, stage: RenderStage, heaps: (Handle, Handle), arguments: &[u8]) {
        let at = self.keep(arguments);
        self.patches.push((self.words.len() + 2, at));
        self.push(Kind::Args, &[stage as u64, 0, arguments.len() as u64, heaps.0, heaps.1]);
    }

    /// Non-indexed draw: `MTLPrimitiveType`, first vertex, vertices,
    /// instances, first instance.
    pub(crate) fn draw(&mut self, primitive: u64, start: u32, count: u32, instances: u32, base_instance: u32) {
        self.push(
            Kind::Draw,
            &[primitive, u64::from(start), u64::from(count), u64::from(instances), u64::from(base_instance)],
        );
    }

    /// Indexed draw from `index` (buffer, byte offset), 32-bit indices when
    /// `wide`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_indexed(
        &mut self,
        primitive: u64,
        count: u32,
        wide: bool,
        index: (Handle, u64),
        instances: u32,
        base_vertex: i32,
        base_instance: u32,
    ) {
        self.push(
            Kind::DrawIndexed,
            &[
                primitive,
                u64::from(count),
                u64::from(wide),
                index.0,
                index.1,
                u64::from(instances),
                base_vertex as i64 as u64,
                u64::from(base_instance),
            ],
        );
    }

    /// Mesh thread groups, each of `threads` (the program's group size).
    /// A triangle-list draw through a geometry pipeline with `sizes`:
    /// `count` vertices (or indices) per instance from `first`; indexed
    /// draws add `base_vertex`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_geometry(
        &mut self,
        sizes: GeometrySizes,
        indices: Option<GeometryIndices>,
        count: u32,
        instances: u32,
        first: u32,
        base_vertex: i32,
        base_instance: u32,
    ) {
        let (kind, address) = indices.map_or((0, 0), |i| (if i.wide { 2 } else { 1 }, i.address));
        self.push(
            Kind::DrawGeometry,
            &[
                kind,
                address,
                u64::from(count),
                u64::from(instances),
                u64::from(first),
                base_vertex as i64 as u64,
                u64::from(base_instance),
                sizes[0],
                sizes[1],
                sizes[2],
            ],
        );
    }

    pub(crate) fn draw_mesh(&mut self, groups: [u32; 3], threads: [u64; 3]) {
        self.push(
            Kind::DrawMesh,
            &[u64::from(groups[0]), u64::from(groups[1]), u64::from(groups[2]), threads[0], threads[1], threads[2]],
        );
    }

    /// Converts/copies between a 2D depth/stencil view and its compute-writable twin.
    /// `mode`: 0 u16->depth, 1 depth->u16, 2 u32->depth, 3 depth->u32, 4 u8->stencil, 5 stencil->u8.
    pub(crate) fn sync_depth(&mut self, mode: u64, src: Handle, dst: Handle, width: u32, height: u32) {
        self.push(Kind::SyncDepth, &[mode, src, dst, u64::from(width), u64::from(height)]);
    }

    /// Dispatches one `VICTORY_AMBIENT=estimate` pass (`pass`: 0 keep, 1 mean,
    /// 2 place, 3 gather, 4 raise, 5 air, 6 hold) with constants bytes copied into
    /// the stream.
    pub(crate) fn ambient(&mut self, pass: u64, uav: Handle, srv: Handle, sky: Handle, groups: [u32; 3], constants: &[u8]) {
        let at = self.keep(constants);
        // Header + pass(1) + uav(2) + srv(3) + sky(4) + gx(5) + gy(6) + gz(7) + const_ptr(8) + const_len(9)
        self.patches.push((self.words.len() + 8, at));
        self.push(
            Kind::Ambient,
            &[
                pass,
                uav,
                srv,
                sky,
                u64::from(groups[0]),
                u64::from(groups[1]),
                u64::from(groups[2]),
                0,
                constants.len() as u64,
            ],
        );
    }

    /// One upscaling by the library's own upscaler
    /// (`VICTORY_METAL_UPSCALER=metalfx`): colour, depth, motion vectors,
    /// exposure (0: none) and output textures, and the constants
    /// (`crate::list::metal::Upscale::constants`), copied into the stream.
    /// The library ends the open encoders around it.
    pub(crate) fn upscale(&mut self, textures: [Handle; 5], constants: &[u8]) {
        let at = self.keep(constants);
        // Header + five textures (1-5) + const_ptr (6) + const_len (7).
        self.patches.push((self.words.len() + 6, at));
        let [color, depth, motion, exposure, output] = textures;
        self.push(Kind::Upscale, &[color, depth, motion, exposure, output, 0, constants.len() as u64]);
    }

    /// Clears a UAV buffer (`mode == 0`) or writable texture view (`mode 1..=9`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn clear_uav(&mut self, mode: u64, handle: Handle, p2: u64, p3: u64, p4: u64, values: [u32; 4]) {
        self.push(
            Kind::ClearUav,
            &[
                mode,
                handle,
                p2,
                p3,
                p4,
                u64::from(values[0]) | (u64::from(values[1]) << 32),
                u64::from(values[2]) | (u64::from(values[3]) << 32),
            ],
        );
    }

    /// Schedules GPU-side rectangle-list vertex expansion before the open pass
    /// for the immediately following indirect draw (indexed or non-indexed), and
    /// binds the expanded vertex buffer at `slot` during the pass.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn expand_rects_indirect(
        &mut self,
        slot: u32,
        src_buf: Handle,
        src_off: u64,
        stride: u32,
        src_verts: u32,
        max_rects: u32,
        index: Option<(Handle, u64, bool)>,
        elems: &[u64],
    ) {
        let n = elems.len().min(16);
        let mut words = [0u64; 8 + 16];
        let (idx_buf, idx_off, flags) = match index {
            Some((h, off, wide)) => (h, off, (1u64 << 33) | (u64::from(wide) << 32)),
            None => (0, 0, 0),
        };
        words[0] = u64::from(slot) | flags;
        words[1] = src_buf;
        words[2] = src_off;
        words[3] = u64::from(stride) | (u64::from(src_verts) << 32);
        words[4] = u64::from(max_rects);
        words[5] = n as u64;
        words[6] = idx_buf;
        words[7] = idx_off;
        words[8..8 + n].copy_from_slice(&elems[..n]);
        self.push(Kind::ExpandRectsIndirect, &words[..8 + n]);
    }

    /// Copies rows from `buffer` at `offset` (`row` bytes apart, `image`
    /// bytes per depth slice) into `size` texels of `texture`'s level and
    /// slice at `origin`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn upload(
        &mut self,
        buffer: Handle,
        offset: u64,
        row: u64,
        image: u64,
        texture: Handle,
        level: u32,
        slice: u32,
        origin: [u32; 3],
        size: [u32; 3],
    ) {
        let o = origin.map(u64::from);
        let n = size.map(u64::from);
        self.push(
            Kind::Upload,
            &[buffer, offset, row, image, texture, u64::from(level), u64::from(slice), o[0], o[1], o[2], n[0], n[1], n[2]],
        );
    }

    /// Copies `size` texels of `texture`'s level and slice at `origin` into
    /// `buffer` at `offset`, `row` bytes apart (`image` per depth slice).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn download(
        &mut self,
        texture: Handle,
        level: u32,
        slice: u32,
        origin: [u32; 3],
        size: [u32; 3],
        buffer: Handle,
        offset: u64,
        row: u64,
        image: u64,
    ) {
        let o = origin.map(u64::from);
        let n = size.map(u64::from);
        self.push(
            Kind::Download,
            &[texture, u64::from(level), u64::from(slice), o[0], o[1], o[2], n[0], n[1], n[2], buffer, offset, row, image],
        );
    }

    /// Commands recorded.
    /// Tests: the kinds of the commands recorded, in order.
    #[cfg(test)]
    pub(crate) fn kinds(&self) -> Vec<u64> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < self.words.len() {
            let w = self.words[at];
            out.push(w & 0xffff);
            at += ((w >> 16) & 0xffff).max(1) as usize;
        }
        out
    }

    /// Tests: the operands of each command of `kind`, in order.
    #[cfg(test)]
    pub(crate) fn operands(&self, kind: Kind) -> Vec<Vec<u64>> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < self.words.len() {
            let w = self.words[at];
            let len = ((w >> 16) & 0xffff).max(1) as usize;
            if w & 0xffff == kind as u64 {
                out.push(self.words[at + 1..at + len].to_vec());
            }
            at += len;
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn commands(&self) -> usize {
        self.commands
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.commands == 0
    }

    /// The last command's operands `handle` and `offset` (a buffer and an
    /// offset in it) hold where title address `va` (`len` bytes) is.
    pub(crate) fn fix_place(&mut self, handle: usize, offset: usize, va: u64, len: u64) {
        let fix = Fix::Place { handle: self.last_op + handle, offset: self.last_op + offset };
        self.fixups.push(Fixup { va, len, fix });
    }

    /// mac (`VICTORY_METAL_INDIRECT_ZEROS=1`): [`Stream::fix_place`] for
    /// the counts of an indirect command ([`Fix::Counts`]).
    pub(crate) fn fix_counts(&mut self, handle: usize, offset: usize, va: u64, len: u64) {
        let fix = Fix::Counts { handle: self.last_op + handle, offset: self.last_op + offset };
        self.fixups.push(Fixup { va, len, fix });
    }

    /// mac (`VICTORY_METAL_INDIRECT_GONE`, log only): what the last command,
    /// an indirect one, runs and reads.
    pub(crate) fn note_indirect(&mut self, note: super::indirect_gone::Note) {
        self.indirects.push(super::indirect_gone::Note { op: self.last_op, ..note });
    }

    /// The indirect commands noted.
    pub(super) fn indirects(&self) -> &[super::indirect_gone::Note] {
        &self.indirects
    }

    /// The last command's operand `operand` holds title address `va`'s GPU
    /// address.
    pub(crate) fn fix_gpu(&mut self, operand: usize, va: u64, len: u64) {
        self.fixups.push(Fixup { va, len, fix: Fix::Gpu { word: self.last_op + operand } });
    }

    /// The last command's argument bytes hold these title-address fixups.
    pub(crate) fn fix_bytes(&mut self, fixes: &[ArgFix]) {
        let unit = self.last_kept;
        for &f in fixes {
            let (va, len, fix) = match f {
                ArgFix::Gpu { byte, va, len } => (va, len, Fix::Bytes { unit, byte }),
                ArgFix::PairIndex { byte, va, first, uav } => (va, 1, Fix::PairIndex { unit, byte, first, uav }),
                ArgFix::WrapOffset { byte, va } => (va, 1, Fix::WrapOffset { unit, byte }),
            };
            self.fixups.push(Fixup { va, len, fix });
        }
    }

    /// mac (`VICTORY_MODEL_FADE`): the last command's argument bytes hold at `byte` the mask of a draw into colour
    /// targets. A depth pass in front of it may turn out whole after this was recorded (`crate::model_fade`): what is
    /// submitted together is recorded by then, so it is asked again at the submission.
    pub(crate) fn masked(&mut self, byte: usize) {
        self.masks.push((self.last_kept, byte));
    }

    /// Whether its masks are to be the full one now.
    pub(crate) fn masks_whole(&self) -> bool {
        !self.masks.is_empty() && crate::model_fade::held(false)
    }

    /// The stream as it runs now: when a title address it names resolves
    /// elsewhere than recorded (`resolve`: `(va, len, root_view)` -> buffer,
    /// buffer offset, offset within its wrap/span, GPU address, and page-table
    /// pair id), its words and argument bytes with every one written in, the
    /// argument addresses sealed to those bytes; `None` when nothing moved.
    /// Valid while the returned bytes live.
    pub(crate) fn resolved(&self, resolve: impl Fn(u64, u64, bool) -> Found) -> Option<(Vec<u64>, Vec<u128>)> {
        let mut now = Vec::new();
        let whole = self.masks_whole();
        if !self.found_elsewhere(resolve, &mut now) && !whole {
            return None;
        }
        let mut words = self.words.clone();
        let bytes = self.written_in(&now, whole, &mut words);
        Some((words, bytes))
    }

    /// mac (`VICTORY_METAL_ROOM=1`): [`resolved`](Self::resolved), with the
    /// words put behind those of `onto`: the stream's own where nothing
    /// moved, and its argument bytes where something did.
    pub(crate) fn resolved_onto(&self, onto: &mut Vec<u64>, resolve: impl Fn(u64, u64, bool) -> Found) -> Option<Vec<u128>> {
        thread_local! {
            static NOW: std::cell::Cell<Vec<Found>> = const { std::cell::Cell::new(Vec::new()) };
        }
        let mut now = NOW.take();
        now.clear();
        let whole = self.masks_whole();
        let moved = self.found_elsewhere(resolve, &mut now) || whole;
        let at = onto.len();
        onto.extend_from_slice(&self.words);
        let bytes = moved.then(|| self.written_in(&now, whole, &mut onto[at..]));
        NOW.set(now);
        bytes
    }

    /// Finds every title address anew, into the empty `now`; whether any is
    /// elsewhere than its words and argument bytes say.
    fn found_elsewhere(&self, resolve: impl Fn(u64, u64, bool) -> Found, now: &mut Vec<Found>) -> bool {
        if self.fixups.is_empty() {
            return false;
        }
        let read_u64 = |bytes: &[u128], unit: usize, byte: usize| -> u64 {
            // SAFETY: inside the unit run the command kept (8 bytes at a
            // root parameter's offset).
            unsafe { bytes.as_ptr().cast::<u8>().add(unit * 16 + byte).cast::<u64>().read_unaligned() }
        };
        let read_u32 = |bytes: &[u128], unit: usize, byte: usize| -> u32 {
            // SAFETY: inside the unit run the command kept (4 bytes at a
            // root constant's offset).
            unsafe { bytes.as_ptr().cast::<u8>().add(unit * 16 + byte).cast::<u32>().read_unaligned() }
        };
        let mut last_root: Option<(u64, Found)> = None;
        now.extend(self.fixups.iter().map(|f| {
            if matches!(f.fix, Fix::PairIndex { .. } | Fix::WrapOffset { .. }) {
                if let Some((va, res)) = last_root
                    && va == f.va
                {
                    return res;
                }
                let res = resolve(f.va, f.len, true);
                last_root = Some((f.va, res));
                res
            } else {
                resolve(f.va, f.len, false)
            }
        }));
        self.fixups.iter().zip(now.iter()).any(|(f, &(handle, offset, wrap_offset, gpu, id))| match f.fix {
            Fix::Place { handle: h, offset: o } => self.words[h] != handle || self.words[o] != offset,
            Fix::Counts { handle: h, offset: o } => (self.words[h], self.words[o]) != super::indirect_gone::counts_place(handle, offset, f.len),
            Fix::Gpu { word } => self.words[word] != gpu,
            Fix::Bytes { unit, byte } => read_u64(&self.bytes, unit, byte) != gpu,
            Fix::PairIndex { unit, byte, first, uav } => {
                read_u32(&self.bytes, unit, byte) != super::pages::pair_index_of(first, id) + u32::from(uav)
            }
            Fix::WrapOffset { unit, byte } => read_u32(&self.bytes, unit, byte) != wrap_offset as u32,
        })
    }

    /// Writes the addresses `now` into `words` (a copy of the stream's) and
    /// into a copy of its argument bytes, which it gives, and that copy's
    /// addresses into the words; `whole`: the full mask for every mask.
    fn written_in(&self, now: &[Found], whole: bool, words: &mut [u64]) -> Vec<u128> {
        let mut bytes = self.bytes.clone();
        if whole {
            for &(unit, byte) in &self.masks {
                // SAFETY: inside the unit run the command kept (4 bytes at a root constant's offset).
                unsafe { bytes.as_mut_ptr().cast::<u8>().add(unit * 16 + byte).cast::<u32>().write_unaligned(0xF) };
            }
            crate::model_fade::made_whole(self.masks.len());
        }
        for (f, &(handle, offset, wrap_offset, gpu, id)) in self.fixups.iter().zip(now) {
            match f.fix {
                Fix::Place { handle: h, offset: o } => (words[h], words[o]) = (handle, offset),
                Fix::Counts { handle: h, offset: o } => {
                    (words[h], words[o]) = super::indirect_gone::counts_place(handle, offset, f.len);
                    super::indirect_gone::counts_written(f.va, f.len, handle, words[h]);
                }
                Fix::Gpu { word } => words[word] = gpu,
                // SAFETY: inside the unit run the command kept (8 bytes at a
                // root parameter's offset), as where it is read.
                Fix::Bytes { unit, byte } => unsafe {
                    bytes.as_mut_ptr().cast::<u8>().add(unit * 16 + byte).cast::<u64>().write_unaligned(gpu);
                },
                // SAFETY: as above (4 bytes at a root constant's offset).
                Fix::PairIndex { unit, byte, first, uav } => unsafe {
                    let value = super::pages::pair_index_of(first, id) + u32::from(uav);
                    bytes.as_mut_ptr().cast::<u8>().add(unit * 16 + byte).cast::<u32>().write_unaligned(value);
                },
                // SAFETY: as above.
                Fix::WrapOffset { unit, byte } => unsafe {
                    bytes.as_mut_ptr().cast::<u8>().add(unit * 16 + byte).cast::<u32>().write_unaligned(wrap_offset as u32);
                },
            }
        }
        let base = bytes.as_ptr() as u64;
        for &(word, at) in &self.patches {
            words[word] = base + at as u64 * 16;
        }
        bytes
    }

    /// mac (`VICTORY_METAL_ROOM=1`, [`super::room`]): an empty stream with
    /// room for `sizes`, taken when its first command is recorded.
    pub(crate) fn with_room(sizes: super::room::Sizes) -> Stream {
        Stream { room: Some(sizes), ..Stream::default() }
    }

    /// The room it was given to begin with, taken now.
    #[cold]
    fn take_room(&mut self, [words, bytes, patches, fixups]: super::room::Sizes) {
        self.words.reserve_exact(words);
        self.bytes.reserve_exact(bytes);
        self.patches.reserve_exact(patches);
        self.fixups.reserve_exact(fixups);
    }

    /// What it holds, as [`with_room`](Self::with_room) takes it.
    pub(crate) fn sizes(&self) -> super::room::Sizes {
        [self.words.len(), self.bytes.len(), self.patches.len(), self.fixups.len()]
    }

    /// The words as they are: sealed once [`Stream::sealed`] ran and nothing
    /// was recorded since.
    pub(crate) fn words(&self) -> &[u64] {
        &self.words
    }

    /// The words, with the argument addresses written in: valid while
    /// `self` lives unchanged (its buffers do not move when it does).
    pub(crate) fn sealed(&mut self) -> &[u64] {
        let base = self.bytes.as_ptr() as u64;
        for &(word, at) in &self.patches {
            self.words[word] = base + at as u64 * 16;
        }
        &self.words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// mac (`VICTORY_WIRE_OVERLAY`): a pass of wires moved at the submission has the words of one recorded so, in the copy
    /// alone, and no other pass and no other viewport changes.
    #[test]
    fn wires_are_moved_at_the_submission_and_nothing_else() {
        let view = crate::metal::wire_overlay::View { input: [1120, 630], output: [1920, 1080], reversed: true, near: 0.1 };
        let port = |x: f32, y: f32| [x, y, 1920.0, 1080.0, 0.0, 1.0];
        // (Values a float holds exactly, so that moved twice is moved once.)
        let build = |first: [f32; 2], second: [f32; 2]| {
            let mut s = Stream::default();
            s.viewports(&[port(5.0, 6.0)]);
            for moved in [first, second] {
                let mut draw = Stream::default();
                draw.draw(3, 0, 3, 1, 0);
                s.pass(&[(Attachment { texture: 7, ..Default::default() }, [0.0; 4])], None, None, (1920, 1080), 4, 1);
                s.pass_of_wires(view, moved);
                for at in [-0.25f32, 0.25] {
                    s.wire_viewports(&[port(at - moved[0], at - moved[1]), port(1.0 - moved[0], 2.0 - moved[1])]);
                    s.append(&draw);
                }
                s.end_pass();
            }
            s.upscale_of_wires(3, [0.5, 0.25]);
            s.viewports(&[port(8.0, 9.0)]);
            // Behind what a list recorded before.
            let mut whole = Stream::default();
            whole.fill(1, 0, 4, 1);
            whole.append(&s);
            whole
        };
        let (was, now) = ([0.5, -0.25], [-0.125, 0.75]);
        let s = build(was, was);
        assert_eq!(s.wire_marks().len(), 3);
        let mut words = s.words().to_vec();
        s.move_wires(&mut words, &[]);
        assert_eq!(words, s.words());
        s.move_wires(&mut words, &[(1, now)]);
        assert_eq!(words, build(was, now).words());
        s.move_wires(&mut words, &[(0, now)]);
        assert_eq!(words, build(now, now).words());
        assert_eq!(s.words(), build(was, was).words());
    }

    /// mac (`VICTORY_MODEL_FADE`): the full mask is written where a mask was, in a copy, whatever stood before the draw,
    /// and nothing else of the arguments changes.
    #[test]
    fn masks_made_whole_are_written_over_in_the_copy_alone() {
        let mut other = Stream::default();
        let mut arguments = [5u8; 40];
        arguments[20..24].copy_from_slice(&6u32.to_le_bytes());
        other.args(RenderStage::Fragment, (3, 4), &arguments);
        other.masked(20);
        other.draw(3, 0, 3, 1, 0);
        let mut first = Stream::default();
        first.args(RenderStage::Vertex, (1, 2), &[7u8; 20]);
        first.append(&other);
        let as_bytes = |b: &[u128]| b.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>();
        let was = as_bytes(&first.bytes);
        let mut words = first.words.clone();
        let made = first.written_in(&[], true, &mut words);
        let now = as_bytes(&made);
        let at = first.masks[0].0 * 16 + 20;
        assert_eq!(was[at..at + 4], 6u32.to_le_bytes());
        assert_eq!(now[at..at + 4], 0xFu32.to_le_bytes());
        assert_eq!((&now[..at], &now[at + 4..]), (&was[..at], &was[at + 4..]));
        assert_eq!(as_bytes(&first.bytes), was, "the recorded stream stays as it was: it may run again");
        let kept = first.written_in(&[], false, &mut words);
        assert_eq!(as_bytes(&kept), was);
    }

    /// mac (`VICTORY_WIRE_OVERLAY`): a stream appended to another keeps its commands, its argument bytes
    /// and the places of the title addresses to resolve, each moved on by what stood before it.
    #[test]
    fn an_appended_stream_keeps_its_arguments_and_its_addresses() {
        let mut first = Stream::default();
        first.args(RenderStage::Vertex, (1, 2), &[7u8; 20]);
        first.draw(3, 0, 3, 1, 0);
        let mut other = Stream::default();
        other.args(RenderStage::Mesh, (3, 4), &[9u8; 40]);
        other.fix_bytes(&[ArgFix::Gpu { byte: 8, va: 0x1000, len: 16 }]);
        other.draw_indexed(3, 6, false, (5, 64), 1, 0, 0);
        other.fix_place(3, 4, 0x2000, 12);
        let (words, units, commands) = (first.words.len(), first.bytes.len(), first.commands);
        let (other_fixups, other_patches) = (other.fixups.len(), other.patches.clone());
        assert!(other_fixups >= 2);
        first.append(&other);
        assert_eq!(first.words[words..], other.words[..]);
        assert_eq!(first.bytes[units..], other.bytes[..]);
        assert_eq!(first.commands, commands + other.commands);
        assert_eq!(first.patches[first.patches.len() - other_patches.len()..], other_patches.iter().map(|&(w, u)| (w + words, u + units)).collect::<Vec<_>>()[..]);
        assert_eq!(first.fixups.len(), other_fixups);
        for (moved, was) in first.fixups.iter().zip(&other.fixups) {
            assert_eq!((moved.va, moved.len), (was.va, was.len));
            match (moved.fix, was.fix) {
                (Fix::Place { handle, offset }, Fix::Place { handle: h, offset: o }) => assert_eq!((handle, offset), (h + words, o + words)),
                (Fix::Bytes { unit, byte }, Fix::Bytes { unit: u, byte: b }) => assert_eq!((unit, byte), (u + units, b)),
                (a, b) => panic!("a fix of another kind: {a:?} from {b:?}"),
            }
        }
        // The sealed words point into the stream's own bytes.
        let base = first.bytes.as_ptr() as u64;
        let sealed = first.sealed().to_vec();
        for &(word, unit) in &first.patches {
            assert_eq!(sealed[word], base + unit as u64 * 16);
        }
        let empty = Stream::default();
        first.append(&empty);
        assert_eq!(first.commands, commands + other.commands);
    }

    /// `Stream::run_bits` (log only): the bits go into the next dispatch's
    /// word, direct or indirect, once, and into no other command's; the
    /// stream is the same but for them, and without them it is what it was.
    #[test]
    fn a_dispatchs_run_bits_change_nothing_but_its_own_word() {
        let rules = ((1 << Stream::RUN_RULES) - 1) << Stream::RUN_RULES_SHIFT | ((1 << Stream::RUN_PICKS) - 1) << Stream::RUN_PICKS_SHIFT;
        let all = Stream::RUN_COMPUTE_QUEUE_BIT | Stream::RUN_TOLD_BIT | Stream::RUN_AFTER_CLEARS_BIT | 0x3f << Stream::RUN_STEPS_SHIFT | 0x3f << Stream::RUN_START_SHIFT | rules;
        assert_eq!(all.count_ones(), 28, "the bits are apart");
        assert_eq!(all & 0xffff_ffff, 0, "and above the kind and the length");
        let barriers = Stream::BARRIER_CLASS_BITS | Stream::BARRIER_SCOPE_BITS | Stream::BARRIER_GEOMETRY_BITS;
        assert_eq!(Stream::BEHIND_BIT & (all | barriers | 0xffff_ffff), 0, "any command may have it");
        let record = |bits: [u64; 2]| {
            let mut s = Stream::default();
            let mut at = Vec::new();
            for bits in bits {
                if bits != 0 {
                    s.run_bits(bits);
                }
                s.barrier();
                at.push(s.words.len());
                if at.len() == 1 {
                    s.dispatch(9, [64, 1, 1], (3, 4), &[1u8; 16], [1, 1, 1]);
                } else {
                    let what = Indirect::Dispatch { pipeline: 9, threads: [64, 1, 1], heaps: (3, 4), arguments: &[1u8; 16] };
                    s.indirect(what, (5, 0), 12, 1, None, 1);
                }
                s.dispatch(9, [64, 1, 1], (3, 4), &[1u8; 16], [1, 1, 1]);
            }
            (s.words, at)
        };
        let (plain, at) = record([0, 0]);
        assert!(at.iter().all(|&i| plain[i] >> 32 == 0), "without them a dispatch's word has nothing there");
        let (mut told, _) = record([all, Stream::RUN_TOLD_BIT]);
        assert_eq!((told[at[0]] & !0xffff_ffff, told[at[1]] & !0xffff_ffff), (all, Stream::RUN_TOLD_BIT));
        for &i in &at {
            told[i] &= 0xffff_ffff;
        }
        assert_eq!(told, plain);
    }

    /// `Stream::barrier_class` (log only): the class goes in bits of the
    /// barrier's word that are apart from its hints; without it the word is
    /// what it always was, and with it the stream is the same but for those
    /// bits. Of two barriers in a row with a class the word has the
    /// stricter; one without a class leaves the two without.
    #[test]
    fn a_barriers_class_changes_nothing_but_its_own_bits() {
        let record = |classes: Option<[u8; 3]>| {
            let mut s = Stream::default();
            let barrier = |s: &mut Stream, k: usize, hints: u64| {
                if let Some(classes) = classes {
                    s.barrier_class(classes[k]);
                }
                s.barrier_scoped(hints);
            };
            barrier(&mut s, 0, 0);
            s.push(Kind::EndPass, &[]);
            barrier(&mut s, 1, Stream::BARRIER_NO_RENDER_BIT);
            barrier(&mut s, 2, Stream::BARRIER_NO_RENDER_BIT);
            s.words().to_vec()
        };
        let plain = record(None);
        assert_eq!(plain[0], Stream::BARRIER_WORD);
        assert_eq!(*plain.last().unwrap(), Stream::BARRIER_WORD | Stream::BARRIER_NO_RENDER_BIT);
        let classed = record(Some([1, 2, 4]));
        let class = |word: u64| (word & Stream::BARRIER_CLASS_BITS) >> Stream::BARRIER_CLASS_SHIFT;
        assert_eq!((class(classed[0]), class(*classed.last().unwrap())), (1, 4), "its own, and the stricter of two in a row");
        let bare: Vec<u64> = classed.iter().map(|w| w & !Stream::BARRIER_CLASS_BITS).collect();
        assert_eq!(bare, plain, "the same stream but for the class");
        assert_eq!(Stream::BARRIER_CLASS_BITS & (Stream::BARRIER_SCOPE_BITS | Stream::BARRIER_NO_COMPUTE_BIT | Stream::BARRIER_NO_RENDER_BIT | Stream::BARRIER_FRAGMENT_BIT | 0xffff_ffff), 0);
        // A barrier of no class after one with: none.
        let mut s = Stream::default();
        s.barrier_class(3);
        s.barrier();
        s.barrier();
        assert_eq!(s.words()[0], Stream::BARRIER_WORD);
        // A class noted and then a call without groups: none either.
        let mut s = Stream::default();
        s.barrier_class(3);
        s.no_barrier_class();
        s.barrier();
        assert_eq!(s.words()[0], Stream::BARRIER_WORD);
    }

    /// `Stream::barrier_geometry`: without it a barrier's word is what it
    /// was; two in a row have what either says, whatever their hints, and a
    /// barrier after that has none of it.
    #[test]
    fn what_a_barrier_says_of_the_geometry_after_it_is_never_lost() {
        use super::super::geometry_wait::Says;
        let (named, within) = (Stream::BARRIER_GEOMETRY_NAMED_BIT, Stream::BARRIER_GEOMETRY_WITHIN_BIT);
        let mut s = Stream::default();
        s.barrier_geometry(Says::Nothing);
        s.barrier();
        assert_eq!(s.words()[0], Stream::BARRIER_WORD);
        s.barrier_geometry(Says::Named);
        s.barrier();
        s.barrier_scoped(Stream::BARRIER_TEXTURES_BIT);
        s.barrier_geometry(Says::Within);
        s.barrier();
        assert_eq!((s.words().len(), s.words()[0]), (1, Stream::BARRIER_WORD | named | within));
        assert_eq!(s.between_passes(), None);
        s.end_pass();
        assert_eq!(s.between_passes(), Some(true));
        s.barrier();
        assert_eq!(*s.words().last().unwrap(), Stream::BARRIER_WORD);
        s.barrier();
        assert_eq!(s.between_passes(), Some(true));
        s.fill(1, 0, 16, 0);
        s.barrier();
        assert_eq!(s.between_passes(), Some(false));
        assert_eq!((named | within) & (Stream::BARRIER_CLASS_BITS | Stream::BARRIER_SCOPE_BITS | Stream::BARRIER_FRAGMENT_BIT | 0xffff_ffff), 0);
    }

    #[test]
    fn barriers_one_after_another_keep_the_hints_of_both() {
        let (tex, buf) = (Stream::BARRIER_TEXTURES_BIT, Stream::BARRIER_BUFFERS_BIT);
        let (no_compute, no_render, fragment) = (Stream::BARRIER_NO_COMPUTE_BIT, Stream::BARRIER_NO_RENDER_BIT, Stream::BARRIER_FRAGMENT_BIT);
        let two = |a: u64, b: u64| {
            let mut s = Stream::default();
            s.barrier_scoped(a);
            s.barrier_scoped(b);
            assert_eq!(s.commands(), 1);
            s.words()[0]
        };
        let plain = Stream::BARRIER_WORD;
        assert_eq!(two(0, 0), plain);
        // A plain barrier after or before a hinted one is a plain one.
        assert_eq!(two(tex | no_compute | no_render, 0), plain);
        assert_eq!(two(0, buf | fragment), plain);
        assert_eq!(two(tex | no_render, tex | no_render | no_compute), plain | tex | no_render);
        assert_eq!(two(tex, buf), plain);
        assert_eq!(two(no_render | no_compute, fragment | no_compute), plain | fragment | no_compute);
        // A barrier for resources joins nothing, and its header carries its length.
        let mut s = Stream::default();
        s.barrier();
        s.barrier_resources(tex, &[5, 6]);
        s.barrier();
        s.barrier();
        assert_eq!(s.words(), &[plain, 2 | 3 << 16 | tex, 5, 6, plain]);
        // None or more than eight: a barrier of that scope.
        let mut s = Stream::default();
        s.barrier_resources(tex, &[]);
        s.barrier_resources(tex, &[1; 9]);
        assert_eq!(s.words(), &[plain | tex]);
    }

    #[test]
    fn a_read_only_depth_view_is_a_bit_beside_the_depth_actions() {
        let depth = Attachment { texture: 9, level: 1, slice: 2, load: 1, store: 0 };
        let mut s = Stream::default();
        s.pass(&[], Some((depth, 1.0)), None, (64, 32), 1, 1);
        let plain = s.words().to_vec();
        assert_eq!(plain.len(), 53);
        s.pass_reads_depth();
        // Only the depth actions' word changes, and neither its load nor its store.
        let marked = s.words();
        assert_eq!(marked[43], plain[43] | Stream::PASS_DEPTH_READ_ONLY_BIT);
        assert_eq!(marked[43] & 0xffff, 1);
        assert!(plain.iter().zip(marked).enumerate().all(|(i, (a, b))| i == 43 || a == b));
    }

    #[test]
    fn title_addresses_resolve_again_at_submission() {
        let mut s = Stream::default();
        s.copy((7, 0x10), (8, 0x20), 32);
        s.fix_place(0, 1, 0x1000, 32);
        s.fix_place(2, 3, 0x2000, 32);
        let mut args = [0u8; 24];
        args[8..16].copy_from_slice(&0xaaaa_0000u64.to_le_bytes());
        s.dispatch(9, [64, 1, 1], (3, 4), &args, [1, 1, 1]);
        s.fix_bytes(&[ArgFix::Gpu { byte: 8, va: 0x3000, len: 4 }]);
        // Where they were recorded: nothing to patch.
        let same = |va: u64, _len: u64, _root: bool| match va {
            0x1000 => (7, 0x10, 0x10, 0, None),
            0x2000 => (8, 0x20, 0x20, 0, None),
            _ => (0, 0, 0, 0xaaaa_0000, None),
        };
        assert!(s.resolved(same).is_none());
        // The destination remapped: its place and the root view move.
        let moved = |va: u64, _len: u64, _root: bool| match va {
            0x1000 => (7, 0x10, 0x10, 0, None),
            0x2000 => (11, 0x40, 0x40, 0, None),
            _ => (0, 0, 0, 0xbbbb_0000, None),
        };
        let (words, bytes) = s.resolved(moved).expect("patched");
        assert_eq!(&words[1..5], &[7, 0x10, 11, 0x40], "the copy's destination");
        // The dispatch's argument address points into the patched bytes.
        let dispatch = 6;
        assert_eq!(words[dispatch + 4], bytes.as_ptr() as u64);
        // SAFETY: the first unit's 8 bytes at byte 8.
        let gpu = unsafe { bytes.as_ptr().cast::<u8>().add(8).cast::<u64>().read_unaligned() };
        assert_eq!(gpu, 0xbbbb_0000, "the root view's GPU address");
    }

    /// `VICTORY_METAL_ROOM=1`: the words put behind a submission's are those
    /// of [`Stream::resolved`], moved or not, and the ones before them stay;
    /// a stream that began with room, enough or not, records the same.
    #[test]
    fn a_stream_resolved_onto_others_words_is_the_one_resolved_alone() {
        let record = |mut s: Stream| {
            s.fill(5, 0, 16, 1);
            s.fix_place(0, 1, 0x1000, 16);
            let mut args = [0u8; 32];
            args[8..16].copy_from_slice(&0xaaaa_0000u64.to_le_bytes());
            args[16..20].copy_from_slice(&0x40u32.to_le_bytes());
            s.dispatch(9, [64, 1, 1], (3, 4), &args, [1, 1, 1]);
            s.fix_bytes(&[ArgFix::Gpu { byte: 8, va: 0x3000, len: 4 }, ArgFix::WrapOffset { byte: 16, va: 0x4000 }]);
            s.sealed();
            s
        };
        let plain = record(Stream::default());
        for (handle, moves) in [(5, false), (6, true)] {
            let find = |va: u64, _: u64, root: bool| match va {
                0x1000 => (handle, 0, 0, 0, None),
                0x3000 => (0, 0, 0, if moves { 0xbbbb_0000 } else { 0xaaaa_0000 }, None),
                _ => {
                    assert!(root);
                    (0, 0, if moves { 0x80 } else { 0x40 }, 0, None)
                }
            };
            for s in [record(Stream::with_room([1, 0, 1, 1])), record(Stream::with_room([500, 60, 40, 30]))] {
                let mut onto = vec![1, 2, 3];
                let bytes = s.resolved_onto(&mut onto, find);
                assert_eq!(onto[..3], [1, 2, 3]);
                // (The dispatch's argument address is that of each one's own bytes.)
                let at = s.patches[0].0;
                let alone = plain.resolved(find);
                assert_eq!((bytes.is_some(), alone.is_some()), (moves, moves));
                let (mut want, want_bytes) = alone.unwrap_or_else(|| (plain.words.clone(), plain.bytes.clone()));
                let kept = bytes.as_ref().unwrap_or(&s.bytes);
                assert_eq!(kept, &want_bytes);
                want[at] = kept.as_ptr() as u64;
                assert_eq!(onto[3..], want[..]);
            }
        }
        let roomy = record(Stream::with_room([500, 60, 40, 30]));
        assert!(roomy.words.capacity() >= 500 && roomy.bytes.capacity() >= 60 && roomy.fixups.capacity() >= 30);
        assert_eq!(roomy.sizes(), plain.sizes());
        assert_eq!(Stream::with_room([500; 4]).words.capacity(), 0, "nothing is taken before a command");
    }

    #[test]
    fn root_view_pair_and_offset_resolve_again_at_submission() {
        let mut s = Stream::default();
        let mut args = [0u8; 16];
        // Pair index for id=5 (first=100, uav=true -> 100 + 2*5 + 1 = 111) and offset 0x40.
        args[0..4].copy_from_slice(&111u32.to_le_bytes());
        args[4..8].copy_from_slice(&0x40u32.to_le_bytes());
        s.dispatch(9, [64, 1, 1], (3, 4), &args, [1, 1, 1]);
        s.fix_bytes(&[
            ArgFix::PairIndex { byte: 0, va: 0x4000, first: 100, uav: true },
            ArgFix::WrapOffset { byte: 4, va: 0x4000 },
        ]);
        assert!(s.resolved(|_, _, root| { assert!(root); (1, 0x10040, 0x40, 0, Some(5)) }).is_none());
        let (_, bytes) = s.resolved(|_, _, root| { assert!(root); (2, 0x20080, 0x80, 0, Some(9)) }).expect("patched");
        // SAFETY: the first unit's two dwords at bytes 0 and 4.
        let pair = unsafe { bytes.as_ptr().cast::<u32>().read_unaligned() };
        let offset = unsafe { bytes.as_ptr().cast::<u32>().add(1).read_unaligned() };
        assert_eq!((pair, offset), (119, 0x80));
    }

    #[test]
    fn commands_are_framed_and_argument_addresses_sealed_in() {
        let mut s = Stream::default();
        s.fill(7, 64, 128, 0xab);
        s.dispatch(9, [64, 1, 1], (3, 4), &[1u8; 20], [2, 1, 1]);
        s.barrier();
        s.copy((7, 0), (8, 16), 32);
        assert_eq!(s.commands(), 4);
        let base = s.bytes.as_ptr() as u64;
        let w = s.sealed().to_vec();
        assert_eq!(w[0], 4 | 5 << 16);
        assert_eq!(&w[1..5], &[7, 64, 128, 0xab]);
        assert_eq!(w[5], 1 | 12 << 16);
        assert_eq!(&w[6..9], &[9, 3, 4]);
        assert_eq!(w[9], base);
        assert_eq!(w[10], 20);
        assert_eq!(&w[11..17], &[2, 1, 1, 64, 1, 1]);
        assert_eq!(w[17], 2 | 1 << 16);
        assert_eq!(w[18], 3 | 6 << 16);
        // SAFETY: the sealed address points at the stream's own bytes.
        let copied = unsafe { std::slice::from_raw_parts(w[9] as *const u8, 20) };
        assert_eq!(copied, &[1u8; 20]);
    }
}
