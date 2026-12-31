//! What the pre-build needs of the title's files, kept without the files: one is in memory at a time, and of it stay where each
//! shader container lies, by the instructions its native program starts with, the states its effects name, and the pack. A
//! container is read from its file again when a pipeline wants it. (With the files kept, the pre-build held them, half a
//! gigabyte, until its end, beside the pack's 280 MB.)

use std::collections::HashMap;
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use victory_game::pipelines::States;
use victory_game::{sgd5, shaderpack};
use victory_shader::{Container, FourCC, HwStage, native_programs};

use crate::shader::{MAX_FILE, Source, sources};
use crate::translate::lock;

/// Where a native program's container lies, and its stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Found {
    /// Which file, and which of its containers.
    file: usize,
    nth: usize,
    /// Its bytes in the file: a packed record's with its size once unpacked, or the container's own.
    at: u64,
    len: usize,
    unpacked: Option<usize>,
    stage: HwStage,
    /// The engine's hash of a packed one: some programs (308 mesh ones of 6328) start alike and are not the same, and a
    /// record names its first one, or its compute one, by this hash too. (As Florida Driving Sim 1.5.1's pre-build tells
    /// them apart, GPL-3.0.)
    hash: Option<u64>,
}

#[derive(Default)]
pub(super) struct Shaders {
    files: Vec<File>,
    programs: HashMap<[u8; 24], Vec<Found>>,
    /// The states the effects of all databases hold.
    pub(super) states: States,
    /// The first file with a shader pack, and the pack. (It ships beside the shader databases.)
    pub(super) pack: Option<(PathBuf, Vec<u8>)>,
}

impl Shaders {
    /// Of the files under `paths` that are `wanted`, one after the other, each on `threads` threads.
    pub(super) fn gather(paths: &[PathBuf], threads: usize, wanted: &dyn Fn(&Path) -> bool) -> Shaders {
        let mut all = Shaders::default();
        let files = (paths.iter())
            .flat_map(|root| walkdir::WalkDir::new(root).into_iter().filter_map(Result::ok))
            .filter(|e| e.file_type().is_file() && wanted(e.path()))
            .filter(|e| e.metadata().is_ok_and(|m| m.len() <= MAX_FILE));
        for e in files {
            if let Ok(data) = std::fs::read(e.path()) {
                all.add(e.path(), &data, threads);
            }
        }
        // (In the files' order, whichever thread was first.)
        all.programs.values_mut().for_each(|found| found.sort_unstable_by_key(|f| (f.file, f.nth)));
        all
    }

    fn add(&mut self, path: &Path, data: &[u8], threads: usize) {
        let list = sources(data);
        let is_pack = data.starts_with(shaderpack::MAGIC);
        if list.is_empty() && !is_pack {
            return;
        }
        if !list.is_empty()
            && let Ok(file) = File::open(path)
        {
            let databases = sgd5::databases(data);
            databases.iter().for_each(|db| self.states.add(db));
            let hashes: HashMap<usize, u64> = (databases.iter())
                .flat_map(|db| db.shaders.iter().flatten())
                .map(|s| (s.record.offset, s.hash))
                .collect();
            drop(databases);
            self.programs_of(&list, &hashes, threads);
            self.files.push(file);
        }
        if self.pack.is_none() && (is_pack || sgd5::is_sgd5(data)) {
            self.pack = shaderpack::find(data).map(|p| (path.to_owned(), p.into_owned()));
        }
    }

    /// Every container of the next file by the hash instructions its native programs start with, which the pack's programs
    /// start with too.
    fn programs_of(&mut self, list: &[Source], hashes: &HashMap<usize, u64>, threads: usize) {
        let file = self.files.len();
        let programs = Mutex::new(&mut self.programs);
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..threads.min(list.len()) {
                s.spawn(|| {
                    loop {
                        let nth = next.fetch_add(1, Ordering::Relaxed);
                        let Some(source) = list.get(nth) else { break };
                        let Some(bytes) = source.bytes() else { continue };
                        let (at, len, unpacked, hash) = match source {
                            Source::Raw { offset, .. } => (*offset, own_size(&bytes).unwrap_or(0), None, None),
                            Source::Packed(r) => {
                                let (at, len, unpacked) = r.packed();
                                (at, len, Some(unpacked), hashes.get(&r.offset).copied())
                            }
                        };
                        for (id, stage) in program_ids(&bytes) {
                            let found = Found { file, nth, at: at as u64, len, unpacked, stage, hash };
                            lock(&programs).entry(id).or_default().push(found);
                        }
                    }
                });
            }
        });
    }

    /// The container of the pack's program `code`, as the title passes it, and its stage: of those that start alike the one
    /// of `stages` with the engine's `hash`, else the first of `stages`, else the first.
    pub(super) fn container(&self, code: &[u8], hash: Option<u64>, stages: &[HwStage]) -> Option<(Vec<u8>, HwStage)> {
        let found = pick(self.programs.get(&shaderpack::program_id(code)?)?, hash, stages)?;
        let mut bytes = read_at(&self.files[found.file], found.at, found.len)?;
        if let Some(size) = found.unpacked {
            bytes = sgd5::unpack(&bytes, size)?;
        }
        // The container's own size.
        let size = own_size(&bytes)?;
        if size > bytes.len() {
            return None;
        }
        bytes.truncate(size);
        Some((bytes, found.stage))
    }
}

fn pick<'a>(found: &'a [Found], hash: Option<u64>, stages: &[HwStage]) -> Option<&'a Found> {
    let mut of_stage = found.iter().filter(|f| stages.contains(&f.stage));
    (of_stage.clone().find(|f| hash.is_some() && f.hash == hash)).or_else(|| of_stage.next()).or(found.first())
}

/// The size a container gives itself.
fn own_size(container: &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(container.get(0x18..0x1c)?.try_into().ok()?) as usize)
}

/// `len` bytes of `file` from `at` on, all of them or none. (With a place of its own: threads share the file.)
fn read_at(file: &File, at: u64, len: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; len];
    let mut done = 0;
    while done < len {
        match file.seek_read(&mut bytes[done..], at + done as u64) {
            Ok(0) => return None,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(bytes)
}

/// The hash instructions each native program of a container starts with.
fn program_ids(bytes: &[u8]) -> Vec<([u8; 24], HwStage)> {
    let Ok(c) = Container::parse(bytes) else {
        return Vec::new();
    };
    let Some(part) = c.part(FourCC::DXIL).or(c.part(FourCC::ACCC)) else {
        return Vec::new();
    };
    native_programs(part.data)
        .map(|programs| {
            (programs.iter())
                .filter_map(|p| Some((shaderpack::program_id(&p.code)?, p.stage)))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_programs_that_start_alike_the_one_the_record_names_is_taken() {
        let one = |nth, stage, hash| Found { file: 0, nth, at: 0, len: 0, unpacked: None, stage, hash };
        let all = [one(0, HwStage::Vs, None), one(1, HwStage::Ms, Some(7)), one(2, HwStage::Ms, Some(8)), one(3, HwStage::Vs, Some(8))];
        let nth = |hash, stages: &[HwStage]| pick(&all, hash, stages).map(|f| f.nth);
        assert_eq!(nth(Some(8), &[HwStage::Ms]), Some(2));
        assert_eq!(nth(Some(8), &[HwStage::Vs]), Some(3));
        assert_eq!(nth(Some(9), &[HwStage::Ms]), Some(1), "no such hash: the first of the stage");
        assert_eq!(nth(None, &[HwStage::Vs, HwStage::Ms]), Some(0));
        assert_eq!(nth(Some(8), &[HwStage::Cs]), Some(0), "no such stage: the first");
        assert_eq!(pick(&[], None, &[]), None);
    }

    #[test]
    fn a_piece_of_a_file_is_read_whole_or_not_at_all() {
        let path = std::env::temp_dir().join(format!("victory-shaders-{}", std::process::id()));
        std::fs::write(&path, (0..=255).collect::<Vec<u8>>()).unwrap();
        let file = File::open(&path).unwrap();
        std::thread::scope(|s| {
            for from in 0..4u8 {
                let file = &file;
                s.spawn(move || {
                    for _ in 0..200 {
                        assert_eq!(read_at(file, u64::from(from) * 50, 50).unwrap(), (from * 50..from * 50 + 50).collect::<Vec<u8>>());
                    }
                });
            }
        });
        assert_eq!(read_at(&file, 250, 6).map(|b| b.len()), Some(6));
        assert_eq!(read_at(&file, 250, 7), None);
        drop(file);
        std::fs::remove_file(&path).unwrap();
    }
}
