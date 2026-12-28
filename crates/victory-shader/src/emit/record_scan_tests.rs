//! A tool, not a test: which of the title's compute programs `VICTORY_RECORD_PASS`
//! (`victory-gpu/src/pass_record.rs`, `refused`, whose rule this repeats) can take,
//! before a run in the title is spent on it. (An entry's stride is the size of a
//! buffer's element, 4 for every texture; it does not say that a program indexes
//! an array in a table, and nothing in the container does.) Whether the title dispatches them
//! directly, which it needs as well, only the title tells.

use super::{Options, VIEW_STRIDES, translate_with};
use crate::{Container, FourCC, HwStage, ResourceType, RootType};

/// Why the program of `container` is not taken, if it is not.
fn refused(container: &[u8]) -> Result<Vec<&'static str>, String> {
    let host = translate_with(container, Options { store_guard: true, store_guard_all: true, ..Options::default() }).map_err(|e| e.to_string())?;
    let c = Container::parse(container).map_err(|e| e.to_string())?;
    let part = c.part(FourCC::DXIL).or(c.part(FourCC::ACCC)).ok_or("no program")?;
    let programs = crate::native_programs(part.data).map_err(|e| e.to_string())?;
    let used = programs.into_iter().find(|p| p.stage == HwStage::Cs).ok_or("no compute program")?.used;
    if std::env::var("VICTORY_FORMS_USED").is_ok_and(|v| v == "1") {
        used.iter().for_each(|u| println!("  used {:?} {:?} slot {} at {} register {} stride {} dwords {}", u.kind, u.root, u.slot, u.table_offset_dwords, u.lower_bound, u.stride, u.dwords));
    }
    let mut why = Vec::new();
    if host.memory || host.memory_writes || host.view_addresses {
        why.push("reads title memory");
    }
    if host.heap {
        why.push("takes views from the heap by indices of its own");
    }
    if !host.root_cbvs.is_empty()
        || !host.root_uavs.is_empty()
        || host.root_srvs.iter().any(|&s| s != VIEW_STRIDES)
        || host.user_data.iter().any(|u| u.root == RootType::Descriptor)
    {
        why.push("has root views");
    }
    for u in &used {
        let bad = match u.root {
            RootType::ImmediateSampler | RootType::Constants => None,
            RootType::Table if !matches!(u.kind, ResourceType::Srv | ResourceType::Uav | ResourceType::Cbv) => Some("has a sampler from a table"),
            RootType::Table => None,
            _ => Some("has a root argument other than tables and constants"),
        };
        why.extend(bad.filter(|b| !why.contains(b)));
    }
    Ok(why)
}

/// `VICTORY_FORMS_DIR` (`<hash>.compute.cdxil`) and `VICTORY_FORMS` (hashes);
/// `VICTORY_FORMS_USED=1` lists what each names as well.
#[test]
#[ignore = "needs the title's programs: VICTORY_FORMS_DIR, VICTORY_FORMS"]
fn what_a_recording_can_take() {
    let dir = std::env::var("VICTORY_FORMS_DIR").expect("VICTORY_FORMS_DIR");
    let names = std::env::var("VICTORY_FORMS").expect("VICTORY_FORMS");
    let mut read = 0;
    for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let Ok(container) = std::fs::read(std::path::Path::new(&dir).join(format!("{name}.compute.cdxil"))) else {
            println!("{name}: no compute program of that name");
            continue;
        };
        read += 1;
        match refused(&container) {
            Ok(why) if why.is_empty() => println!("{name}: taken"),
            Ok(why) => println!("{name}: refused: {}", why.join("; ")),
            Err(e) => println!("{name}: not read: {e}"),
        }
    }
    assert!(read > 0, "no program was read");
}
