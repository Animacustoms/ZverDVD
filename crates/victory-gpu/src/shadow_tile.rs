//! mac (`VICTORY_SHADOW_TILE_WAVES=1`, off by default): two of the sun's shadow
//! programs find a tile's nearest and farthest depth over the whole wave.
//!
//! The two (`CS_ShadowUnifiedClearRaster` and `CS_ShadowUnifiedClearRT`, groups
//! of 16x16, four waves of 64) leave for each wave the smallest and the largest
//! depth of its marked pixels, and the wave's first lane writes both for the
//! tile's classifier. A wave of 64 runs here as two halves of 32, which put
//! together what each found through the group's memory, and that takes a barrier
//! all of the group comes to. The two reductions stand behind a branch a wave
//! takes when none of its pixels is marked: the group's waves decide it apart,
//! no barrier can stand there, and each half was left with its own answer. The
//! lower half's was written, so what the upper one had found (rows 2, 3, 6, 7,
//! 10, 11, 14 and 15 of the tile) was lost.
//!
//! With the switch that branch is not taken: every wave makes the reductions,
//! all of the group comes to them, and the halves exchange as they do anywhere
//! else. For a wave without marked pixels it changes nothing it writes: what is
//! passed over only makes the two depths, and the program stores them behind a
//! check of its own, of the same count, which stays.
//!
//! The change is made in the programs' console code, in their containers, as
//! [`crate::road_normals`] makes its own and for its reasons: the translator and
//! its cache's key are untouched, so every other program is read from the cache
//! as before, and these two have entries of their own. Only the containers with
//! the hashes below are changed, and only if the words there are the ones
//! expected ([`Place`]: no word of the programs is written down here); the log
//! says which.

use crate::road_normals::{Place, S_NOP, with_stage};
use std::sync::OnceLock;

/// From the word after the count of the wave's marked pixels (`s_cselect_b32`) to
/// the first one after what the branch passes over: the same words in both
/// programs.
const WORDS: usize = 55;

/// The branch among them, `s_cbranch_scc1`.
const BRANCH: usize = 6;

/// One of the programs.
struct Program {
    /// Its container's BLAKE3's start.
    hash: &'static str,
    /// Its code's length in bytes.
    len: usize,
    place: Place<WORDS>,
}

const PROGRAMS: [Program; 2] = [
    Program { hash: "0c028454b58543f0", len: 2560, place: Place::new(0x6D0, 0x380D_948A_5FD6_96B9) },
    Program { hash: "eab96ed5d1684967", len: 2624, place: Place::new(0x704, 0x380D_948A_5FD6_96B9) },
];

/// Where a compute program's record is named in the native payload
/// (`victory_shader::native`).
const COMPUTE: usize = 0x60;

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::mac_switches::setting(std::env::var("VICTORY_SHADOW_TILE_WAVES").ok().as_deref(), false);
        if on {
            tracing::info!("VICTORY_SHADOW_TILE_WAVES=1: two programs of the sun's shadows find a tile's depths over the whole wave, a line when each is met");
        }
        on
    })
}

/// The changed copy of the container passed, whose BLAKE3 is `digest`: with the
/// switch on and for the two programs. [`crate::road_normals::container`] asks.
pub(crate) fn container(bytes: &[u8], digest: &blake3::Hash) -> Option<Vec<u8>> {
    if !on() {
        return None;
    }
    let hex = digest.to_hex();
    let program = PROGRAMS.iter().find(|p| hex.starts_with(p.hash))?;
    match changed(bytes, program) {
        Ok(changed) => {
            tracing::info!(program = program.hash, "VICTORY_SHADOW_TILE_WAVES: the fix is applied: both depths are made by all of the group");
            Some(changed)
        }
        Err(why) => {
            tracing::warn!(program = program.hash, why, "VICTORY_SHADOW_TILE_WAVES: NOT applied");
            None
        }
    }
}

fn changed(bytes: &[u8], program: &Program) -> Result<Vec<u8>, &'static str> {
    with_stage(bytes, COMPUTE, 0, |code| {
        if code.len() != program.len {
            return Err("the code's length is another");
        }
        if !program.place.known(code) {
            return Err("the code's words are others");
        }
        pass_on(code, program.place.at);
        Ok(Vec::new())
    })
}

/// The branch of the words at `at` made an `s_nop`.
fn pass_on(code: &mut [u8], at: usize) {
    code[at + 4 * BRANCH..][..4].copy_from_slice(&S_NOP.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    /// The container `container` gives for `bytes` with the switch on, whatever
    /// this run's is.
    fn with_switch(bytes: &[u8]) -> Cow<'_, [u8]> {
        let hex = blake3::hash(bytes).to_hex();
        match PROGRAMS.iter().find(|p| hex.starts_with(p.hash)) {
            Some(program) => Cow::Owned(changed(bytes, program).expect("the program is the one expected")),
            None => Cow::Borrowed(bytes),
        }
    }

    /// The branch goes, and nothing else changes: not a word, not a place.
    #[test]
    fn the_branch_alone_is_passed_on() {
        let mut words = vec![S_NOP; 100];
        let (at, scc1) = (20, 0xBF85_0000 | (WORDS - BRANCH - 2) as u32);
        words[at + BRANCH] = scc1;
        words[at + WORDS] = scc1;
        words[99] = 0xBF81_0000; // s_endpgm
        let code = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
        let mut changed = code(&words);
        pass_on(&mut changed, 4 * at);
        words[at + BRANCH] = S_NOP;
        assert_eq!(changed, code(&words));
    }

    #[test]
    fn other_programs_are_left_alone() {
        let bytes = b"any other program";
        assert!(container(bytes, &blake3::hash(bytes)).is_none());
        assert!(matches!(with_switch(bytes), Cow::Borrowed(_)));
        for program in &PROGRAMS {
            assert!(changed(bytes, program).is_err());
            assert!(program.place.at + 4 * WORDS <= program.len && !program.place.known(&vec![0; program.len]));
        }
    }

    /// The program of a container, and its other parts.
    fn native(bytes: &[u8]) -> (Vec<Vec<u8>>, victory_shader::NativeProgram) {
        let c = victory_shader::Container::parse(bytes).unwrap();
        let others = c.parts.iter().filter(|p| p.fourcc != victory_shader::FourCC::DXIL).map(|p| p.data.to_vec()).collect();
        let mut all = victory_shader::native_programs(c.part(victory_shader::FourCC::DXIL).unwrap().data).unwrap();
        assert_eq!(all.len(), 1);
        (others, all.remove(0))
    }

    /// The title's own two (`VICTORY_TEST_DUMP_DIR`, a folder of dumps with
    /// `<hash>.compute.cdxil`): one word of the program is another, the branch
    /// over the rest of the words known, and nothing else of the container's.
    /// Both translations are written to `VICTORY_TEST_DUMP_OUT`
    /// (`<hash>.0.dxil` without the switch, `.1.dxil` with it) for
    /// `tools/macos/tests/shadow-tile.py`, which finds both reductions there
    /// handed over between the halves.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs VICTORY_TEST_DUMP_DIR, _OUT"]
    fn the_titles_two_programs_lose_one_branch() {
        let [from, to] = ["DIR", "OUT"].map(|n| std::path::PathBuf::from(std::env::var_os(format!("VICTORY_TEST_DUMP_{n}")).expect(n)));
        for program in &PROGRAMS {
            let bytes = std::fs::read(from.join(format!("{}.compute.cdxil", program.hash))).expect("the program's dump");
            let changed_bytes = with_switch(&bytes);
            let ((others, was), (o, mut is)) = (native(&bytes), native(&changed_bytes));
            assert_eq!(o, others);
            let words = |code: &[u8]| code.chunks_exact(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect::<Vec<_>>();
            let (before, after) = (words(&was.code), words(&is.code));
            let differ: Vec<usize> = (0..before.len()).filter(|&i| before[i] != after[i]).collect();
            let branch = program.place.at / 4 + BRANCH;
            assert_eq!((before.len(), &differ[..]), (after.len(), &[branch][..]), "{}", program.hash);
            // `s_cbranch_scc1` to the last of the words, over all between.
            assert_eq!((before[branch], after[branch]), (0xBF85_0000 | (WORDS - BRANCH - 2) as u32, S_NOP));
            is.code.clone_from(&was.code);
            assert_eq!(is, was, "nothing else of the program changed");
            // One bit another at any of the words, and it is left alone.
            for word in 0..WORDS {
                let mut other = was.code.clone();
                other[program.place.at + 4 * word] ^= 1;
                assert!(!program.place.known(&other), "word {word}");
            }
            // As the title's pipelines ask for a compute program, under the title's own hash.
            let options = crate::shader_cache::first_options(true, program.hash, crate::shader_cache::runtime_options());
            for (k, bytes) in [&bytes[..], &changed_bytes].into_iter().enumerate() {
                let made = crate::shader_cache::host_shader_with(bytes, options).0.expect("translates");
                println!("{} {k}: {}", program.hash, &blake3::hash(&made.dxil).to_hex()[..32]);
                std::fs::write(to.join(format!("{}.{k}.dxil", program.hash)), &made.dxil).expect("written");
            }
        }
    }

    /// A tool: what the warm-up and the title's pipelines translate for every
    /// program of `VICTORY_TEST_DUMP_DIR` (`<hash>.<stage>.cdxil`; compute, or
    /// `VICTORY_TEST_DUMP_STAGE`) with this run's switches, a line each with
    /// the translation's hash, to the file `VICTORY_TEST_DUMP_OUT`. Two runs,
    /// with the switch and without, are compared: two lines are to differ.
    /// (`VICTORY_TEST_DUMP_SKIP`: hashes left out.)
    #[cfg(windows)]
    #[test]
    #[ignore = "a tool: needs VICTORY_TEST_DUMP_DIR, _OUT"]
    fn list_every_translation() {
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let ending = format!(".{}.cdxil", std::env::var("VICTORY_TEST_DUMP_STAGE").unwrap_or("compute".into()));
        let skip = std::env::var("VICTORY_TEST_DUMP_SKIP").unwrap_or_default();
        let [from, to] = ["DIR", "OUT"].map(|n| std::env::var(format!("VICTORY_TEST_DUMP_{n}")).expect(n));
        let files: Vec<_> = std::fs::read_dir(&from)
            .expect("the folder")
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.to_string_lossy().ends_with(&ending) && !skip.contains(&p.file_name().unwrap().to_string_lossy()[..16]))
            .collect();
        let (next, lines) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
        std::thread::scope(|s| {
            for _ in 0..9 {
                let work = || {
                    while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let bytes = std::fs::read(path).expect("read");
                        let made = match crate::shader_cache::host_shader(&bytes).0 {
                            Ok(made) => blake3::hash(&made.dxil).to_hex()[..32].to_owned(),
                            Err(why) => format!("not translated: {}", why.lines().next().unwrap_or("")),
                        };
                        let name = path.file_name().unwrap().to_string_lossy()[..16].to_owned();
                        let mut lines = lines.lock().unwrap();
                        lines.push(format!("{name} {made}"));
                        if lines.len() % 100 == 0 {
                            println!("{} of {}", lines.len(), files.len());
                        }
                    }
                };
                std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).expect("a thread");
            }
        });
        let mut lines = lines.into_inner().unwrap();
        lines.sort();
        std::fs::write(&to, lines.join("\n") + "\n").expect("written");
    }
}
