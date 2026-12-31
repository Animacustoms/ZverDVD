//! mac: `VICTORY_RESOLVE_NO_WAIT=1` (off by default, in no profile): no frame waits for a `CS_RaytracingResolve`
//! program. It is made in the background, and its dispatches run from then on.
//!
//! The title has 1,000 of them, one a material of the reflections (`crate::ray_skip`), and asks for two or three new
//! ones at once in a new place. The large ones take 1.1 to 1.9 s, so a frame that waits its `VICTORY_COMPUTE_WAIT_MS`
//! (100) for one waits in vain; and as each has a wait of its own, the second one asked for holds the next frame as
//! long again. In a drive of 40 minutes on 29 December 15 of the 16 frames that waited all they were allowed did so
//! for these.
//!
//! What the picture has less: the dispatches of a program until it is made. That is so without the switch too, but for the
//! first 100 to 200 ms; with it the program is made later, though: of three asked for at once the last after some 3 to 6 s
//! (a guess) and not 2, as they are made one after another (below), and while loading behind all that are started early.
//! A program that is made, now or in an earlier run, runs as without the switch. (`VICTORY_RAY_SKIP` with `resolve` leaves out all of them, always, and is asked first.)
//!
//! They stand behind the pipelines draws wait for and behind those started early, one of them is made at a time, and at
//! the background workers' own priority also with `VICTORY_PIPELINE_WAITED_FAST=1` ([`super::short_first::Lines`]):
//! Metal compiles only a few at once, and faces and hair wait for theirs. One an earlier run used is started early, at
//! the title's creation, as ever, and is not put ahead when it is asked for.
//!
//! Known by name, as `crate::ray_skip` knows them. No program and no cache key depends on it.
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

const SWITCH: &str = "VICTORY_RESOLVE_NO_WAIT";
/// The programs' name, as their containers hold it (a part of their own follows).
const NAME: &[u8] = b"CS_RaytracingResolve";

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(SWITCH);
        if on {
            tracing::info!("{SWITCH}=1: no frame waits for a CS_RaytracingResolve program; they are made in the background, one at a time");
        }
        on
    })
}

/// Those the title has passed so far, by their hash as logged.
static PROGRAMS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn is_one(stage: &str, container: &[u8]) -> bool {
    stage == "compute" && container.windows(NAME.len()).any(|w| w == NAME)
}

/// The title passed the shader container `container` of `stage` for the first time, `hash` as logged. Nothing while the
/// switch is off.
pub(super) fn note_program(stage: &str, hash: &str, container: &[u8]) {
    if on() && is_one(stage, container) {
        PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(hash.to_owned());
    }
}

/// Whether a pipeline of the programs with these hashes is not to be waited for; never while the switch is off.
pub(super) fn names<'a>(mut hashes: impl Iterator<Item = &'a str>) -> bool {
    on() && PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|programs| hashes.any(|h| programs.contains(h)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_are_known_by_name_among_compute_containers() {
        let with = |name: &str| [&b"DXBC\0\x01"[..], name.as_bytes(), b"_Wrapped\0"].concat();
        assert!(is_one("compute", &with("CS_RaytracingResolve_Skin")));
        assert!(!is_one("pixel", &with("CS_RaytracingResolve_Skin")), "a compute program alone");
        assert!(!is_one("compute", &with("CS_ScreenProbes_TemporalResolve")));
        assert!(!is_one("compute", b"CS_Raytracing"), "shorter than the name");
    }
}
