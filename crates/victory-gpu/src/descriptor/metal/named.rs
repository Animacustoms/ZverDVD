//! mac (`VICTORY_RECORD_PASS`, `crate::pass_record`): what an entry of a view
//! heap names, looked up backwards from its numbers. Slow (whole tables are
//! searched), and asked only for a dispatch that is recorded.

use std::sync::Arc;

use super::{Entry, MetalHeap, SHADOW_TYPED, TYPED, null_texture, pages, stand_in};
use crate::metal::Handle;
use crate::metal::format::{self, mtl};
use crate::metal::texture::{MetalTexture, ViewKey};

/// Which of the memories of ours that stand for none an entry's address is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Nowhere {
    /// Address 0.
    Zero,
    /// The zeros reads get ([`pages::null_gpu`] of a read).
    Zeros,
    /// The scratch writes are lost in.
    Scratch,
}

impl Nowhere {
    fn of(gpu: u64) -> Option<Nowhere> {
        match gpu {
            0 => Some(Nowhere::Zero),
            _ if gpu == pages::null_gpu(false) => Some(Nowhere::Zeros),
            _ if gpu == pages::null_gpu(true) => Some(Nowhere::Scratch),
            _ => None,
        }
    }

    /// As a number of a record, and back: the address in this process.
    pub(crate) fn number(self) -> u64 {
        self as u64
    }

    pub(crate) fn gpu(number: u64) -> Option<u64> {
        match number {
            0 => Some(0),
            1 => Some(pages::null_gpu(false)),
            2 => Some(pages::null_gpu(true)),
            _ => None,
        }
    }
}

/// A view of ours an entry has in place of one of the title's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StandIn {
    /// Id 0: none.
    None,
    /// The texture buffer over zeros, of a DXGI format's kind ([`KINDS`]).
    Buffer(u32),
    /// The 1x1 texture of this Metal type, likewise.
    Texture(u64, u32),
}

/// A DXGI format of each kind of numbers: float, unsigned, signed.
const KINDS: [u32; 3] = [2, 3, 4];

impl StandIn {
    fn of(id: u64) -> Option<StandIn> {
        if id == 0 {
            return Some(StandIn::None);
        }
        if let Some(&k) = KINDS.iter().find(|&&k| stand_in(k) == Some(id)) {
            return Some(StandIn::Buffer(k));
        }
        (2..=8)
            .flat_map(|kind| KINDS.map(|k| (kind, k)))
            .find(|&(kind, k)| null_texture(kind, k, false) == Some(id))
            .map(|(kind, k)| StandIn::Texture(kind, k))
    }

    /// As numbers of a record, and back: its id in this process.
    pub(crate) fn numbers(self) -> [u64; 2] {
        match self {
            StandIn::None => [0, 0],
            StandIn::Buffer(k) => [1, k.into()],
            StandIn::Texture(kind, k) => [16 + kind, k.into()],
        }
    }

    pub(crate) fn id(numbers: &[u64]) -> Option<u64> {
        let &[what, k] = numbers else { return None };
        let k = u32::try_from(k).ok()?;
        match what {
            0 => Some(0),
            1 => stand_in(k),
            18..=24 => null_texture(what - 16, k, false),
            _ => None,
        }
    }
}

/// A texture buffer over `texels` texels of `format` at `offset` in `buffer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Typed {
    pub(crate) buffer: Handle,
    pub(crate) offset: u64,
    pub(crate) texels: u64,
    pub(crate) format: u64,
}

/// What an entry's view is.
pub(crate) enum View {
    Texture(Arc<MetalTexture>, ViewKey),
    Typed(Typed),
    StandIn(StandIn),
    /// A colour plane that a depth texture is written through
    /// (`crate::metal::texture::Viewed::Plane`): not a texture of a record.
    DepthPlane,
}

/// An entry of a heap, and what it names.
pub(crate) struct Named {
    pub(crate) entry: Entry,
    pub(crate) stride: u32,
    /// Its address, if it is none of a buffer's.
    pub(crate) nowhere: Option<Nowhere>,
    pub(crate) view: View,
}

impl MetalHeap {
    /// The entry slot `index` has once all the GPU is yet to write is there.
    pub(crate) fn last_entry(&self, index: u32) -> Option<Entry> {
        if index >= self.count {
            return None;
        }
        let mut late = None;
        self.waiting(index as usize, |w| late = w.waiting.last().map(|_| w.last.1));
        // SAFETY: inside the entries, which live as long as `self`; plain words.
        Some(late.unwrap_or_else(|| unsafe { self.entries.add(index as usize).read_volatile() }))
    }

    /// What slot `index` names; why it is not known, if it is not.
    pub(crate) fn named(&self, index: u32) -> Result<Named, String> {
        let entry = self.last_entry(index).ok_or_else(|| format!("slot {index} is not of the heap"))?;
        let stride = match &self.strides {
            // SAFETY: a dword for each entry of the heap.
            Some(s) => unsafe { s.at.cast::<u32>().add(index as usize).read_volatile() },
            None => return Err("a heap with no strides".into()),
        };
        let texture = {
            let stripe = self.slot_locks[(index as usize >> 8) & (super::SLOT_LOCKS - 1)].lock().unwrap_or_else(|e| e.into_inner());
            stripe.get(&index).cloned()
        };
        // The slot's own texture, if it has the view. (It may keep one and the view
        // be another's: with `VICTORY_METAL_TARGET_EVICT` set a slot keeps a depth
        // target that shaders write, and the view is of one of its colour planes.)
        let kept = texture.is_some();
        let own = texture.and_then(|t| {
            let t = t.promoted().unwrap_or(t);
            t.key_of(entry.view).map(|key| View::Texture(t, key))
        });
        let view = if let Some(own) = own {
            own
        } else if let Some(s) = StandIn::of(entry.view) {
            // (A texture not made yet is viewed as nothing.)
            View::StandIn(s)
        } else if let Some(typed) = typed_of(entry.view) {
            View::Typed(typed)
        } else {
            // A slot keeps its texture only when the CPU feeds it, or with that
            // switch: a target, a depth texture or one shaders write is looked for
            // among them all, and a depth texture's planes with it.
            let unknown = || format!("slot {index}: {}", if kept { "a view its texture does not have" } else { "a view that is not known" });
            match crate::metal::texture::viewed_as(entry.view).ok_or_else(unknown)? {
                crate::metal::texture::Viewed::Texture(t, key) => View::Texture(t, key),
                crate::metal::texture::Viewed::Plane => View::DepthPlane,
            }
        };
        Ok(Named { entry, stride, nowhere: Nowhere::of(entry.gpu), view })
    }
}

/// The typed view of this id: one over the title's memory, or over a copy.
fn typed_of(id: u64) -> Option<Typed> {
    for shard in &TYPED {
        let views = shard.read().unwrap_or_else(|e| e.into_inner());
        let found = views.iter().flat_map(|m| m.values()).flatten().find(|(_, v)| v.id == id);
        if let Some((&(buffer, offset, texels, format), _)) = found {
            return Some(Typed { buffer, offset, texels, format });
        }
    }
    let shadows = SHADOW_TYPED.read().unwrap_or_else(|e| e.into_inner());
    let (&(_, bytes, dxgi), s) = shadows.iter().flat_map(|m| m.values()).flatten().find(|(_, s)| s.resource_id == id)?;
    let pc = crate::resource::pc_format(dxgi);
    // (As `typed_view` makes them.)
    let (format, element) = match pc {
        6 => (mtl::RGBA32_FLOAT, 12),
        7 => (mtl::RGBA32_UINT, 12),
        8 => (mtl::RGBA32_SINT, 12),
        _ => (format::pixel(pc), crate::resource::element(dxgi)?.0),
    };
    Some(Typed { buffer: s.buf_handle, offset: 0, texels: bytes / element, format })
}
