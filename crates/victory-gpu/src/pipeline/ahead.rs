//! mac: the pre-build of the title's pipelines on Metal, before the game (`victory translate --cache --pipelines` with
//! `VICTORY_GPU=metal`): what it needs of the pipelines and of the bridge's archive. The run's own code makes them
//! ([`super::make::Pending`], every form of a pipeline the run makes with it), so what it asks the archive for later is
//! what lies there. The title's run calls nothing of this.
//!
//! The idea of a pre-build on Metal, which pipelines go first without a list ([`Prebuild::structural`]) and that the
//! buried ones are let go as it runs are Florida Driving Sim's (v1.5.1, `crates/fds-gpu/src/pipeline.rs`, GPL-3.0-or-later).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::D3D12_DEPTH_WRITE_MASK_ALL;

use super::{Prebuild, host, make};
use crate::metal::{bridge::text, metal};

/// The pipeline archive as a pre-build finds it.
pub struct Archive {
    /// Its folder, as the Mac names it.
    pub folder: String,
    /// What the pipelines made here hang on: the system's build, the GPU's family and the converter's flags, the bridge's
    /// bytes and the converter's.
    pub made_by: String,
    /// Free bytes of its disk, and the Mac's memory.
    pub free: u64,
    pub memory: u64,
    /// The archives opened, and their bytes.
    pub opened: u64,
    pub bytes: u64,
}

/// What [`save`] did.
pub struct Saved {
    /// All that was added so far is on the disk and was opened from there, or there was nothing.
    pub ok: bool,
    /// The archive it went to; empty if nothing was added.
    pub file: String,
    pub free: u64,
    /// Archives saved by this process, and saves that failed.
    pub saves: u64,
    pub failed: u64,
}

/// What a pipeline is to the archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Compute,
    Graphics,
    /// With no pixel program: the archive does not take it (`arc_with` in tools/macos/metal-bridge.sh).
    DepthOnly,
}

/// A title pipeline made: what became of its Metal pipelines, one or more.
#[derive(Clone, Copy, Debug, Default)]
pub struct Made {
    /// Found in the archive, not found, added to it, not taken by it, and never asked for (with no pixel program).
    pub found: u64,
    pub missed: u64,
    pub added: u64,
    pub refused: u64,
    pub left_out: u64,
    pub ms: f64,
}

/// Whether pipelines go to Metal (`VICTORY_GPU=metal`).
pub fn on_metal() -> bool {
    crate::metal::on()
}

/// The pre-build begins: the archive is saved by [`save`] alone from here on; with `look_only` nothing is added to it.
/// `None`: there is no archive.
pub fn begin(look_only: bool) -> Option<Archive> {
    let a = metal()?.archive(1, u64::from(look_only));
    let said = text(&a.text);
    let (folder, made_by) = said.split_once('\n')?;
    let [free, memory, opened, bytes, _] = a.n;
    (a.ok != 0).then(|| Archive { folder: folder.to_owned(), made_by: made_by.to_owned(), free, memory, opened, bytes })
}

/// Saves what was added so far. No [`Prebuild::make_on_metal`] may run meanwhile.
pub fn save() -> Saved {
    let Some(m) = metal() else {
        return Saved { ok: false, file: String::new(), free: 0, saves: 0, failed: 0 };
    };
    crate::metal::memory::release_buried_of_prebuild();
    let a = m.archive(2, 0);
    let [free, saves, failed, ..] = a.n;
    Saved { ok: a.ok != 0, file: text(&a.text), free, saves, failed }
}

/// Pipelines made between two rounds of letting go of the buried ones.
const LET_GO_EVERY: u64 = 64;

impl Prebuild {
    pub fn kind(&self) -> Kind {
        match &self.graphics {
            None => Kind::Compute,
            Some(_) if self.shaders.iter().any(|s| s.stage == "pixel") => Kind::Graphics,
            Some(_) => Kind::DepthOnly,
        }
    }

    /// The bytes of its programs together, as the title has them: how long it takes goes by that (`super::short_first`).
    pub fn program_bytes(&self) -> usize {
        self.shaders.iter().map(|s| s.size).sum()
    }

    /// Whether it is one of those worth making with no list of what the game draws: solid models (a mesh program that
    /// writes depth and five targets or more), a target of whole numbers, a rectangle list.
    pub fn structural(&self) -> bool {
        let Some(g) = &self.graphics else { return false };
        let targets = (g.targets.NumRenderTargets as usize).min(g.targets.RTFormats.len());
        let solid = self.shaders.iter().any(|s| s.stage == "mesh")
            && targets >= 5
            && g.depth.DepthEnable.as_bool()
            && g.depth.DepthWriteMask == D3D12_DEPTH_WRITE_MASK_ALL;
        solid || g.topology.0 == host::RECTANGLES || g.targets.RTFormats[..targets].iter().any(|f| whole_numbers(f.0))
    }

    /// Makes the pipeline as a run does, with all its forms, and lets it go: what stays is in the archive.
    pub fn make_on_metal(self) -> Result<Made, String> {
        let m = metal().ok_or("no Metal")?;
        let shaders = self.shaders.clone();
        // (This thread's counts from here on.)
        m.archive(3, 0);
        let started = Instant::now();
        // Without the run's log lines per shader and pipeline, as `make`.
        let quiet = tracing::Dispatch::none();
        let made = tracing::dispatcher::with_default(&quiet, || {
            make::Pending::new(self.shaders, self.graphics, &[]).make_ahead()
        });
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let [found, missed, added, refused, left_out] = m.archive(3, 0).n;
        static MADE: AtomicU64 = AtomicU64::new(0);
        if MADE.fetch_add(1, Ordering::Relaxed) % LET_GO_EVERY == LET_GO_EVERY - 1 {
            crate::metal::memory::release_buried_of_prebuild();
        }
        if made {
            return Ok(Made { found, missed, added, refused, left_out, ms });
        }
        Err(match shaders.iter().find(|s| s.translated().is_none()) {
            Some(s) => format!("{} shader does not translate", s.stage),
            None => "Metal refuses it".into(),
        })
    }
}

/// Whether a DXGI format's channels are integers a shader reads as such (the `_UINT` and `_SINT` ones a target may have).
fn whole_numbers(format: i32) -> bool {
    matches!(format, 3 | 4 | 7 | 8 | 12 | 14 | 17 | 18 | 25 | 30 | 32 | 36 | 38 | 42 | 43 | 50 | 52 | 57 | 59 | 62 | 64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    #[test]
    fn whole_number_formats_are_the_uint_and_sint_ones() {
        for f in [
            DXGI_FORMAT_R32G32B32A32_UINT,
            DXGI_FORMAT_R16G16B16A16_SINT,
            DXGI_FORMAT_R10G10B10A2_UINT,
            DXGI_FORMAT_R8G8B8A8_UINT,
            DXGI_FORMAT_R32_UINT,
            DXGI_FORMAT_R16_UINT,
            DXGI_FORMAT_R8_SINT,
        ] {
            assert!(whole_numbers(f.0), "{f:?}");
        }
        for f in [
            DXGI_FORMAT_UNKNOWN,
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            DXGI_FORMAT_R10G10B10A2_UNORM,
            DXGI_FORMAT_R11G11B10_FLOAT,
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
            DXGI_FORMAT_D32_FLOAT,
            DXGI_FORMAT_R8_UNORM,
        ] {
            assert!(!whole_numbers(f.0), "{f:?}");
        }
    }

    #[test]
    fn a_container_alone_is_a_compute_pipeline_and_no_structural_one() {
        let p = Prebuild::compute(b"not a container");
        assert_eq!(p.kind(), Kind::Compute);
        assert!(!p.structural());
    }
}
