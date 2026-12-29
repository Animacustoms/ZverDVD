//! A tool, not a test: the title's compute and pixel programs translated without a
//! switch and with it, to be compared outside this crate. It runs on the Mac
//! itself; `victory-gpu`'s `dump_both_ways` does the same with the title's
//! own switches, under Wine.

use super::{Options, switched, translate_with};

/// What the owner's profile (`tools/macos/profile-zverdvd.txt`, and the defaults
/// under Wine with native Metal) says of program `name`.
fn owners(name: &str, compute: bool, exact_rcp: &str) -> Options {
    let one_of = |list: &[&str]| list.contains(&name);
    // (`VICTORY_NOFENCE=1`: the light volume's programs alone.)
    let light_volume = include_str!("../../../victory-gpu/src/metal/light_volume.txt");
    Options {
        host_wave32: true,
        narrow_waves: true,
        atomic_locks: true,
        atomic_lock_rounds: true,
        atomic_lock_helpers: true,
        atomic_lock_keys: true,
        bias_as_gradients: true,
        early_depth: true,
        halves_local: true,
        halves_shared_lds: true,
        halves_walk: true,
        halves_exchange: true,
        halves_group_skip: true,
        halves_whole_wave: true,
        // (`VICTORY_HALVES_WHOLE_WAVE_LDS` lists seven, none of the dearest.)
        halves_whole_wave_no_lds: true,
        halves_site_slots: one_of(&["922e1d0ee1e19a85", "be6ce5d849d51127"]),
        halves_fast_first: true,
        lds_rounds: true,
        descriptor_as_data: true,
        quad_swap: true,
        wide_loads: true,
        own_reads: compute && light_volume.lines().any(|l| l == name),
        f16_host: true,
        plain_float: 7,
        host_daz: true,
        fast_minmax: true,
        med3_nan: true,
        rcp_fast: !exact_rcp.lines().any(|l| l == name),
        gather_clamp: true,
        plain_legacy_mul: true,
        // The programs built without bounds checks: every compute program, and
        // of the dearest pixel programs these.
        store_guard: compute || one_of(&["1cd9bc634417a981", "6318f669e4f17d65", "144249440a4b420e", "15c34c906ac8b908"]),
        store_guard_all: compute,
        ..Options::default()
    }
}

/// `VICTORY_FORMS_SHAKE=1`: every form with its cascades' masks by the threads'
/// places (`Module::shake_cascades`): not what the title draws, but every way
/// through the search is gone.
pub(super) fn shaken() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_FORMS_SHAKE").is_ok_and(|v| v == "1"))
}

/// `VICTORY_FORMS_DUTY=w25` (or `l25`): of what `guarded_work` puts behind
/// branches, 25 of 100 waves (or lanes) do not go in (`Module::set_duty`).
pub(super) fn duty() -> Option<(u32, bool)> {
    let v = std::env::var("VICTORY_FORMS_DUTY").ok()?;
    let (waves, share) = (v.starts_with('w'), v.trim_start_matches(['w', 'l']));
    Some((share.parse().expect("VICTORY_FORMS_DUTY: w or l and a share"), waves))
}

/// The programs `VICTORY_FORMS_LIST` names (their hashes, by commas) of
/// `VICTORY_FORMS_DIR` (`<hash>.compute.cdxil` or `<hash>.pixel.cdxil`), written to the folders 0 and
/// 1 of `VICTORY_FORMS_OUT` as `<hash>.dxil`. `VICTORY_FORMS_WHICH`: `class`
/// (`Options::class_bits`), `chains` (`Options::number_chains`), `lamps`
/// (`Options::own_lamps`), `guards` (`Options::guard_chains`), `loose`, `contract`,
/// `every` (those of `emit::switched` together), `legacy` (without and with
/// `Options::min_legacy_mul` for `plain_legacy_mul`), `nearest` and `unbounded`
/// (`Options::f16_nearest`, with and without its limit); `exact` and
/// `exact_unbounded`: the same two against the integer form, which rounds as
/// IEEE 754 has it. Says of each which switches changed it.
#[test]
#[ignore = "a tool: needs VICTORY_FORMS_DIR, _LIST, _OUT and _WHICH"]
fn both_forms() {
    let var = |n: &str| std::env::var(format!("VICTORY_FORMS_{n}")).unwrap_or_else(|_| panic!("VICTORY_FORMS_{n}"));
    let [dir, list, out, which] = ["DIR", "LIST", "OUT", "WHICH"].map(var);
    // (`VICTORY_FORMS_CLEAN`: the clean-up's passes, a decimal mask.)
    let shader_clean = std::env::var("VICTORY_FORMS_CLEAN").map_or(0, |v| v.parse().expect("a mask"));
    let exact_rcp = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../victory-gpu/src/metal/rcp_exact.txt")).expect("the list of exact reciprocals");
    for name in list.split(',') {
        let read = |kind: &str| std::fs::read(std::path::Path::new(&dir).join(format!("{name}.{kind}.cdxil")));
        let (container, compute) = read("compute").map(|c| (c, true)).or_else(|_| read("pixel").map(|c| (c, false))).expect(name);
        let base = Options { shader_clean, ..owners(name, compute, &exact_rcp) };
        let nearest = Options { f16_nearest: true, ..base };
        let unbounded = Options { f16_unbounded: true, ..nearest };
        let exact = Options { f16_host: false, ..base };
        let forms = match &*which {
            "class" => [base, Options { class_bits: true, ..base }],
            "chains" => [base, Options { number_chains: true, ..base }],
            "lamps" => [base, Options { own_lamps: true, ..base }],
            "guards" => [base, Options { guard_chains: true, ..base }],
            "low_or" => [base, Options { low_or: true, ..base }],
            "fuse" => [base, Options { typed_fuse: true, ..base }],
            "lds" => [base, Options { lds_bounds: true, ..base }],
            "gvn" => [base, Options { srv_gvn: true, ..base }],
            "fence" => [base, Options { fenced_counts: true, ..base }],
            "once" => [base, Options { memory_marks_once: true, ..base }],
            "cascade" => [base, Options { first_cascade: true, ..base }],
            "step" => [base, Options { last_step: true, ..base }],
            "guarded" => [base, Options { guarded_work: true, ..base }],
            "decided" => [base, Options { decided_selects: true, ..base }],
            "joint" => [base, Options { joint_arms: true, ..base }],
            "constants" => [base, Options { native_constants: true, ..base }],
            "integer" => [base, Options { typed_integer: true, ..base }],
            "norm" => [base, Options { norm_products: true, ..base }],
            "cubes" => [base, Options { cube_arrays: true, ..base }],
            "slopes" => [base, Options { quad_slopes: true, ..base }],
            "zero" => [base, Options { legacy_zero: true, ..base }],
            "fast" => [base, Options { fast_floats: super::FastFloats::Near, contract: false, ..base }],
            "fast_zero" => [base, Options { fast_floats: super::FastFloats::Near, contract: false, legacy_zero: true, ..base }],
            "full" => [base, Options { fast_floats: super::FastFloats::Every, contract: false, legacy_zero: true, ..base }],
            "pairs" => [base, Options { barrier_pairs: true, ..base }],
            "powers" => [base, Options { root_powers: true, ..base }],
            // (Every switch of `emit::switched` but fast maths, as `every_program_without_one` has them.)
            "together" => {
                let set = keys();
                let all = set.iter().filter(|k| k.0 != "VICTORY_DXIL_FAST_MATH").fold(base, |mut o, k| {
                    (k.1)(&mut o, true, name, compute);
                    o
                });
                [base, Options { contract: all.contract && !all.loose, ..all }]
            }
            "loose" => [base, Options { loose: true, contract: false, ..base }],
            "contract" => [Options { contract: false, ..base }, Options { contract: true, ..base }],
            "every" => [base, Options { class_bits: true, number_chains: true, own_lamps: true, guard_chains: true, loose: true, contract: false, ..nearest }],
            // (The second marks where the console's "legacy" products are.)
            "legacy" => [base, Options { plain_legacy_mul: false, min_legacy_mul: true, ..base }],
            "nearest" => [base, nearest],
            "unbounded" => [base, unbounded],
            "exact" => [exact, nearest],
            "exact_unbounded" => [exact, unbounded],
            other => panic!("VICTORY_FORMS_WHICH={other}"),
        };
        // (`VICTORY_FORMS_ROOT=1`: with the root signature the game's own path gives each, for Apple's converter to hold it to.)
        let rooted = std::env::var("VICTORY_FORMS_ROOT").is_ok_and(|v| v == "1");
        let made = forms.map(|options| {
            let host = translate_with(&container, options).map_err(|e| e.to_string())?;
            if rooted { super::root::with_root_signature(&host.dxil, &root_of(&host, compute)) } else { Ok(host.dxil) }
        });
        let [Ok(old), Ok(new)] = &made else {
            println!("{name}: {}", made.iter().map(|m| m.as_ref().map_or_else(Clone::clone, |_| "made".into())).collect::<Vec<_>>().join(" and "));
            continue;
        };
        let by = switched::of(new);
        let by: Vec<&str> = (0..switched::NAMES.len()).filter(|n| by >> n & 1 != 0).map(|n| switched::NAMES[n]).collect();
        println!("{name}: {} and {} bytes, {} {}", old.len(), new.len(), if old == new { "THE SAME" } else { "two forms" }, by.join(" "));
        for (k, dxil) in [old, new].iter().enumerate() {
            let folder = std::path::Path::new(&out).join(k.to_string());
            std::fs::create_dir_all(&folder).expect("the folder");
            std::fs::write(folder.join(format!("{name}.dxil")), dxil).expect("written");
        }
        // (`VICTORY_FORMS_SPOILS`: so many more of the second, each with one of
        // the places a late pass made changed on purpose, for the comparison to tell.)
        let spoils = std::env::var("VICTORY_FORMS_SPOILS").map_or(0, |v| v.parse().expect("a number"));
        for (n, idle) in (0..spoils).map(|n| (n, false)).chain((0..spoils).map(|n| (n, true))) {
            super::bitcode::opt::judge::spoil_one(Some((n, spoils)), idle);
            let bad = translate_with(&container, forms[1]).map(|h| h.dxil);
            super::bitcode::opt::judge::spoil_one(None, false);
            let bad = bad.expect("a spoiled form");
            let kind = if idle { "idle" } else { "spoiled" };
            println!("{name} {kind} {n}: {} {}", if bad == *new { "NOT CHANGED" } else { "changed" }, super::bitcode::opt::judge::what());
            if bad != *new {
                let folder = std::path::Path::new(&out).join(kind).join(n.to_string());
                std::fs::create_dir_all(&folder).expect("the folder");
                std::fs::write(folder.join(format!("{name}.dxil")), bad).expect("written");
            }
        }
    }
}

/// The serialized root signature of a pipeline of this one program, as
/// `victory-gpu`'s `pipeline::layout` makes it.
fn root_of(t: &super::HostShader, compute: bool) -> Vec<u8> {
    use super::root::{Param, ParamKind, RootLayout, RootSampler, Visibility};
    let visibility = if compute { Visibility::All } else { Visibility::Pixel };
    let mut params = Vec::new();
    let mut push = |kind, register: u32, space, visibility| params.push(Param { kind, register, space, visibility });
    let dwords = t.user_data_dwords();
    if dwords > 0 {
        push(ParamKind::Constants { dwords }, 0, super::USER_DATA_SPACE, visibility);
    }
    for (slots, kind) in [(&t.root_cbvs, ParamKind::Cbv), (&t.root_srvs, ParamKind::Srv), (&t.root_uavs, ParamKind::Uav)] {
        slots.iter().for_each(|&slot| push(kind, u32::from(slot), super::ROOT_CBV_SPACE, visibility));
    }
    for (used, kind, register) in [(t.memory, ParamKind::Srv, 0), (t.memory_writes, ParamKind::Uav, 0), (t.view_addresses, ParamKind::Srv, 1)] {
        if used {
            push(kind, register, super::MEMORY_SPACE, visibility);
        }
    }
    if t.view_marks {
        push(ParamKind::Srv, super::VIEW_MARKS, super::MEMORY_SPACE, Visibility::All);
        push(ParamKind::Uav, super::VIEW_WRITES, super::MEMORY_SPACE, Visibility::All);
    }
    let samplers = t.static_samplers.iter().enumerate().map(|(n, s)| RootSampler { sampler: *s, filter: s.filter_for_host(true), register: n as u32, space: super::SAMPLER_SPACE, visibility });
    RootLayout { samplers: samplers.collect(), params, flags: RootLayout::flags_for(compute) }.serialize()
}

/// Those with [`Options::memory_marks_once`].
const MEMORY_MARKS: &str = include_str!("../../../victory-gpu/src/metal/title_memory_marks.txt");

/// A tool: each program of [`MEMORY_MARKS`] in `VICTORY_FORMS_DIR` lowered as it
/// is and with the marks of a block's reads together, both run on
/// `VICTORY_FORMS_INPUTS` made-up inputs (12), and on up to `VICTORY_FORMS_MOST`
/// until it marks as many pages: the same pages marked, the same done, and a mark
/// left out told.
#[test]
#[ignore = "a tool: needs VICTORY_FORMS_DIR"]
fn the_same_pages_marked() {
    use super::bitcode::opt::judge::{keep_lowered, same_marks, take_lowered};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let var = |n: &str| std::env::var(format!("VICTORY_FORMS_{n}")).ok();
    let dir = var("DIR").expect("VICTORY_FORMS_DIR");
    let shader_clean = var("CLEAN").map_or(0, |v| v.parse().expect("a mask"));
    let threads: usize = var("THREADS").map_or(4, |v| v.parse().expect("a number"));
    let inputs: u64 = var("INPUTS").map_or(12, |v| v.parse().expect("a number"));
    let most = inputs.max(var("MOST").map_or(0, |v| v.parse().expect("a number")));
    let exact_rcp = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../victory-gpu/src/metal/rcp_exact.txt")).expect("the list of exact reciprocals");
    let only = var("LIST");
    let names: Vec<&str> = MEMORY_MARKS.lines().filter(|n| only.as_ref().is_none_or(|o| o.split(',').any(|o| o == *n))).collect();
    let (next, wrong) = (AtomicUsize::new(0), std::sync::Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..threads {
            let work = || {
                while let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let container = std::fs::read(std::path::Path::new(&dir).join(format!("{name}.compute.cdxil"))).expect("read");
                    let base = Options { shader_clean, store_guard: true, ..owners(name, true, &exact_rcp) };
                    let run = |once, drop| {
                        keep_lowered(true, drop);
                        let made = translate_with(&container, Options { memory_marks_once: once, ..base });
                        let kept = take_lowered();
                        keep_lowered(false, None);
                        made.ok().and(kept)
                    };
                    let (Some(old), Some(new)) = (run(false, None), run(true, None)) else {
                        println!("{name}: not made");
                        wrong.lock().unwrap().push(*name);
                        continue;
                    };
                    let said = same_marks(&old, &new, inputs, most);
                    let told = (0..2).filter(|&n| run(true, Some(n)).is_some_and(|bad| same_marks(&old, &bad, inputs, most).differs.is_some())).count();
                    println!("{name}: {} of {} ended, {} marks in {} threads, {} inputs race, {told} of 2 left out told, {}", said.ended, said.inputs, said.marks, said.threads, said.races, said.differs.as_deref().or(said.fault.as_deref()).unwrap_or(if said.saw == 0 { "NOT CHECKED: every read gave 0" } else if said.marks == 0 { "NOT CHECKED: no page was missing" } else { "the same" }));
                    if said.differs.is_some() || said.saw == 0 {
                        wrong.lock().unwrap().push(*name);
                    }
                }
            };
            std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// `victory_gpu::mac_switches`'s programs with [`Options::fenced_counts`].
const FAR_TREES: [&str; 6] = ["1c4b3c0547e3e6fa", "651c3e09492461e5", "038bdace6570bb21", "508bd37c5156bbe2", "a80875c42562d595", "67988243e32ad516"];

/// The hashes `switch` lists in the owner's profile.
fn listed<'a>(profile: &'a str, switch: &str) -> Vec<&'a str> {
    profile.lines().find_map(|l| l.strip_prefix(switch)?.strip_prefix('=')).map_or(Vec::new(), |l| l.split(',').map(str::trim).collect())
}

/// A tool: `emit::strips_in` says of every container of `VICTORY_FORMS_DIR`
/// which screen effects it carries, and the shader cache keys a program on those
/// alone; here each is translated with none left out and with all four, and
/// the two differ only where it carries one. Prints the programs that do and
/// what the question costs. `VICTORY_FORMS_THREADS` (default 4).
#[test]
#[ignore = "a tool: needs VICTORY_FORMS_DIR"]
fn effects_change_only_the_programs_that_carry_them() {
    use super::{Strips, strips_in};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    let dir = std::env::var("VICTORY_FORMS_DIR").expect("VICTORY_FORMS_DIR");
    let threads: usize = std::env::var("VICTORY_FORMS_THREADS").map_or(4, |v| v.parse().expect("a number"));
    // (`VICTORY_FORMS_ASK=1`: only the question's cost, nothing translated.)
    let ask_only = std::env::var("VICTORY_FORMS_ASK").is_ok_and(|v| v == "1");
    let all = Strips { vignette: true, gradient: true, dof: true, heat_haze: true };
    let mut files: Vec<_> = std::fs::read_dir(dir).expect("the folder").map(|e| e.expect("an entry").path()).filter(|p| p.extension().is_some_and(|e| e == "cdxil")).collect();
    files.sort();
    let (next, asked_us, slowest_us) = (AtomicUsize::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let (carry, wrong, refused) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..threads {
            let work = || {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let container = std::fs::read(path).expect("read");
                    let name = path.file_name().unwrap().to_string_lossy().into_owned();
                    let started = std::time::Instant::now();
                    let found = strips_in(&container, all);
                    let us = started.elapsed().as_micros() as u64;
                    asked_us.fetch_add(us, Ordering::Relaxed);
                    slowest_us.fetch_max(us, Ordering::Relaxed);
                    if ask_only {
                        continue;
                    }
                    let of = |postfx| translate_with(&container, Options { postfx, ..Options::default() }).map(|h| h.dxil).map_err(|e| e.to_string());
                    let (kept, out, own) = (of(Strips::default()), of(all), of(found));
                    if kept.is_err() {
                        refused.fetch_add(1, Ordering::Relaxed);
                    }
                    if found.any() {
                        carry.lock().unwrap().push(format!("{name}: {found:?}"));
                    }
                    if own != out || (kept == out) == (found.any() && kept.is_ok()) {
                        wrong.lock().unwrap().push(name);
                    }
                }
            };
            std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
    let mut carry = carry.into_inner().unwrap();
    carry.sort();
    println!("{}", carry.join("\n"));
    let (asked, slowest) = (asked_us.into_inner(), slowest_us.into_inner());
    println!("{} programs, {} carry an effect, {} refused; asking {} us a program, {slowest} us the slowest", files.len(), carry.len(), refused.into_inner(), asked / files.len().max(1) as u64);
    assert_eq!(wrong.into_inner().unwrap(), Vec::<String>::new());
}

/// A tool: the passes of the newer switches (not those of the lowering itself)
/// over the title's programs, each judged on whole groups of threads before and after
/// it (`bitcode::opt::judge`). `VICTORY_FORMS_LIST`: files with the hashes'
/// names, one a line (`<hash>.<stage>`); every container of `VICTORY_FORMS_DIR` if
/// unset. `VICTORY_FORMS_SPOILS` (default 0): changes on purpose to try for each.
/// `VICTORY_FORMS_OUT`: a line for each pass of each program. `VICTORY_FORMS_CLEAN`,
/// `_THREADS`, `_STAGE` as below.
#[test]
#[ignore = "a tool: needs VICTORY_FORMS_DIR and _OUT"]
fn every_program_judged() {
    use super::bitcode::opt::judge;
    use std::io::Write;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let var = |n: &str| std::env::var(format!("VICTORY_FORMS_{n}")).ok();
    let number = |n: &str, or: usize| var(n).map_or(or, |v| v.parse().expect("a number"));
    let (dir, out) = (var("DIR").expect("VICTORY_FORMS_DIR"), var("OUT").expect("VICTORY_FORMS_OUT"));
    let (shader_clean, threads, spoils) = (number("CLEAN", 0) as u32, number("THREADS", 4), number("SPOILS", 0));
    let exact_rcp = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../victory-gpu/src/metal/rcp_exact.txt")).expect("the list of exact reciprocals");
    let mut names: Vec<String> = match var("LIST") {
        Some(list) => std::fs::read_to_string(list).expect("the list").lines().map(str::to_owned).collect(),
        None => std::fs::read_dir(&dir).expect("the folder").filter_map(|e| Some(e.ok()?.file_name().into_string().ok()?.strip_suffix(".cdxil")?.to_owned())).collect(),
    };
    let only = var("KEYS");
    // (`none`: no switch, for the two passes of the clean-up that are judged, `VICTORY_FORMS_CLEAN=2529`.)
    assert!(only.as_ref().is_none_or(|o| o == "none" || o.split(',').all(|n| switched::NAMES.contains(&n))), "{only:?}");
    let stage = var("STAGE");
    names.retain(|n| if let Some(s) = &stage { n.ends_with(&format!(".{s}")) } else { n.ends_with(".compute") || n.ends_with(".pixel") });
    names.sort();
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(std::fs::File::create(&out).expect("the list")));
    std::thread::scope(|s| {
        for _ in 0..threads {
            let work = || {
                while let Some(name) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let container = std::fs::read(std::path::Path::new(&dir).join(format!("{name}.cdxil"))).expect("read");
                    let (hash, compute) = (name.split('.').next().unwrap(), name.ends_with(".compute"));
                    let options = Options { shader_clean, own_lamps: true, guard_chains: true, lds_bounds: true, srv_gvn: true, typed_fuse: true, low_or: true, first_cascade: true, last_step: true, barrier_pairs: true, guarded_work: true, joint_arms: true, decided_selects: true, ..owners(hash, compute, &exact_rcp) };
                    // (`VICTORY_FORMS_KEYS`: those of the passes alone, by their switches' names.)
                    let options = match &only {
                        Some(names) => keys().iter().filter(|k| names.split(',').any(|n| n == k.0)).fold(Options { shader_clean, ..owners(hash, compute, &exact_rcp) }, |mut o, k| {
                            (k.1)(&mut o, true, hash, compute);
                            o
                        }),
                        None => options,
                    };
                    judge::arm(Some(spoils));
                    let made = catch_unwind(AssertUnwindSafe(|| translate_with(&container, options).map(|_| ()).map_err(|e| e.to_string()))).unwrap_or_else(|_| Err("panicked".into()));
                    let found = judge::take();
                    judge::arm(None);
                    let mut lines = lines.lock().unwrap();
                    if let Err(e) = made {
                        writeln!(lines, "{name} not made: {}", e.lines().next().unwrap_or("")).expect("written");
                    }
                    for j in found {
                        let pass = judge::name(j.pass);
                        let alike = if j.saw == 0 { "NOT CHECKED: every read gave 0" } else if j.choices != 0 && j.come_to == 0 { "NOT CHECKED: no thread came there" } else { "the same" };
                        let said = j.differs.as_ref().map_or(alike.into(), |d| format!("DIFFERS: {}", d.chars().take(400).collect::<String>()));
                        let fault = j.fault.map_or(String::new(), |f| format!(" ({f})"));
                        writeln!(lines, "{name} {pass} inputs {} ran {} saw {} ended {} told {} of {} places {} idle {} of {} choices {} of {} far {} near {} | {said}{fault} lamps done {:?}", j.inputs, j.ran, j.saw, j.ended, j.told, j.spoiled, j.places, j.idle_told, j.idle, j.come_to, j.choices, j.far, j.near, j.bodies).expect("written");
                        // (`VICTORY_JUDGE_MISSED=1`: and each change nothing told.)
                        if std::env::var("VICTORY_JUDGE_MISSED").is_ok_and(|v| v == "1") {
                            j.missed.iter().for_each(|m| writeln!(lines, "    not told: {m}").expect("written"));
                        }
                    }
                }
            };
            std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
}

/// A tool: how many of the title's programs each new switch changes, over every
/// container of `VICTORY_FORMS_DIR`, with the owner's switches. Each is
/// translated as it is, with the guard chains alone (compute and pixel) and with
/// every switch of [`switched`]; a line in `VICTORY_FORMS_OUT` for each says what
/// it was and which switches did something. `VICTORY_FORMS_SET=late`: with the
/// four of Florida's and the three after larp's alone and with every switch
/// instead, and how many reads of title memory mark a page no copy holds;
/// `marks`: that number alone. `VICTORY_FORMS_CLEAN` as above,
/// `VICTORY_FORMS_THREADS` (default 4), `VICTORY_FORMS_STAGE` (all if unset).
#[test]
#[ignore = "a tool: needs VICTORY_FORMS_DIR and _OUT"]
fn every_program_counted() {
    use std::io::Write;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let var = |n: &str| std::env::var(format!("VICTORY_FORMS_{n}")).ok();
    let (dir, out) = (var("DIR").expect("VICTORY_FORMS_DIR"), var("OUT").expect("VICTORY_FORMS_OUT"));
    let shader_clean = var("CLEAN").map_or(0, |v| v.parse().expect("a mask"));
    let threads: usize = var("THREADS").map_or(4, |v| v.parse().expect("a number"));
    let only = var("STAGE");
    let [late, marks] = ["late", "marks"].map(|set| var("SET").as_deref() == Some(set));
    let exact_rcp = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../victory-gpu/src/metal/rcp_exact.txt")).expect("the list of exact reciprocals");
    let profile = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/macos/profile-zverdvd.txt")).expect("the owner's profile");
    let (guarded, with_lds) = (listed(&profile, "VICTORY_METAL_NOBOUNDS_PS"), listed(&profile, "VICTORY_HALVES_WHOLE_WAVE_LDS"));
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
        .expect("the folder")
        .filter_map(|e| {
            let name = e.ok()?.file_name().into_string().ok()?;
            let (hash, stage) = name.strip_suffix(".cdxil")?.split_once('.')?;
            only.as_ref().is_none_or(|o| o == stage).then(|| (hash.to_owned(), stage.to_owned()))
        })
        .collect();
    files.sort();
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(std::fs::File::create(&out).expect("the list")));
    std::thread::scope(|s| {
        for _ in 0..threads {
            // (The largest programs' value chains are walked by recursion.)
            let work = || {
                while let Some((name, stage)) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let container = std::fs::read(std::path::Path::new(&dir).join(format!("{name}.{stage}.cdxil"))).expect("read");
                    let compute = stage == "compute";
                    let mut base = Options { shader_clean, ..owners(name, compute, &exact_rcp) };
                    base.store_guard = compute || (stage == "pixel" && guarded.contains(&&**name));
                    base.halves_whole_wave_no_lds = !with_lds.contains(&&**name);
                    base.min_gather_samples = name == "2dc602192abf6288";
                    let mut forms = vec![base];
                    let first_six = Options { class_bits: true, number_chains: true, own_lamps: true, guard_chains: true, f16_nearest: true, loose: compute, contract: base.contract && !compute, ..base };
                    let later = |o| Options { low_or: true, typed_fuse: true, lds_bounds: true, srv_gvn: true, first_cascade: true, last_step: true, root_powers: true, norm_products: true, barrier_pairs: true, guarded_work: true, joint_arms: true, decided_selects: true, ..o };
                    let all = Options { fenced_counts: FAR_TREES.contains(&&**name), memory_marks_once: MEMORY_MARKS.lines().any(|h| h == name), ..later(first_six) };
                    if marks {
                        // (As it is, no more.)
                    } else if late {
                        forms.extend([later(base), all]);
                    } else {
                        if compute || stage == "pixel" {
                            forms.push(Options { guard_chains: true, ..base });
                        }
                        forms.push(first_six);
                    }
                    let made: Vec<_> = forms
                        .iter()
                        .map(|&o| catch_unwind(AssertUnwindSafe(|| translate_with(&container, o).map(|h| h.dxil).map_err(|e| e.to_string()))).unwrap_or_else(|_| Err("panicked".into())))
                        .collect();
                    let line = match &made[0] {
                        Err(e) => format!("not made: {}", e.lines().next().unwrap_or("")),
                        Ok(old) => {
                            let said = made[1..].iter().map(|new| match new {
                                Err(e) => format!("LOST: {}", e.lines().next().unwrap_or("")),
                                Ok(new) => {
                                    let by = switched::of(new);
                                    let by: Vec<&str> = (0..switched::NAMES.len()).filter(|n| by >> n & 1 != 0).map(|n| switched::NAMES[n]).collect();
                                    format!("{} {}", if new == old { "same" } else { "changed" }, by.join(" "))
                                }
                            });
                            let said = said.collect::<Vec<_>>().join(" | ");
                            if late || marks { format!("{said} | {} marks of reads", switched::read_marks(old)) } else { said }
                        }
                    };
                    writeln!(lines.lock().unwrap(), "{name} {stage} {line}").expect("written");
                }
            };
            std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
}

/// One of the switches a set is made of, by its name in the environment.
type Key = (String, fn(&mut Options, bool, &str, bool));

/// Every switch of [`switched::NAMES`], and each pass of the clean-up a set
/// has (`clean 64`): how it is set or taken away in the options of program
/// `name`, a compute one or not.
fn keys() -> Vec<Key> {
    let of = |name: &str| -> fn(&mut Options, bool, &str, bool) {
        match name {
            "VICTORY_NUMBER_CHAINS" => |o, on, _, _| o.number_chains = on,
            "VICTORY_OWN_LAMPS" => |o, on, _, _| o.own_lamps = on,
            "VICTORY_GUARD_CHAINS" => |o, on, _, _| o.guard_chains = on,
            "VICTORY_CLASS_BITS" => |o, on, _, _| o.class_bits = on,
            "VICTORY_F16_NEAREST" => |o, on, _, _| o.f16_nearest = on,
            "VICTORY_FLOAT_LOOSE" => |o, on, _, compute| o.loose = on && compute,
            "VICTORY_LOW_OR" => |o, on, _, _| o.low_or = on,
            "VICTORY_TYPED_FUSE" => |o, on, _, _| o.typed_fuse = on,
            "VICTORY_LDS_BOUNDS" => |o, on, _, _| o.lds_bounds = on,
            "VICTORY_SRV_GVN" => |o, on, _, _| o.srv_gvn = on,
            "VICTORY_FAR_TREES_FENCE" => |o, on, name, _| o.fenced_counts = on && FAR_TREES.contains(&name),
            "VICTORY_ROOT_POWERS" => |o, on, _, _| o.root_powers = on,
            "VICTORY_FIRST_CASCADE" => |o, on, _, _| o.first_cascade = on,
            "VICTORY_LAST_STEP" => |o, on, _, _| o.last_step = on,
            "VICTORY_MEMORY_MARKS_ONCE" => |o, on, name, _| o.memory_marks_once = on && MEMORY_MARKS.lines().any(|h| h == name),
            "VICTORY_BARRIER_PAIRS" => |o, on, _, _| o.barrier_pairs = on,
            "VICTORY_DXIL_FAST_MATH" => |o, on, _, _| o.fast_floats = if on { super::FastFloats::Near } else { super::FastFloats::Off },
            "VICTORY_LEGACY_ZERO" => |o, on, _, _| o.legacy_zero = on,
            "VICTORY_NORM_PRODUCTS" => |o, on, _, _| o.norm_products = on,
            "VICTORY_GUARDED_WORK" => |o, on, _, _| o.guarded_work = on,
            "VICTORY_DECIDED_SELECTS" => |o, on, _, _| o.decided_selects = on,
            "VICTORY_JOINT_GUARDS" => |o, on, _, _| o.joint_arms = on,
            "VICTORY_METAL_CONSTANTS" => |o, on, _, _| o.native_constants = on,
            "VICTORY_TYPED_INTEGER" => |o, on, _, _| o.typed_integer = on,
            other => panic!("{other}: not among the tool's switches"),
        }
    };
    switched::NAMES.iter().map(|n| ((*n).to_owned(), of(n))).collect()
}

/// A tool: what each switch does among the others, over the programs of
/// `VICTORY_FORMS_DIR` (those of the file `VICTORY_FORMS_LIST`, if set;
/// `VICTORY_FORMS_STAGE`; `VICTORY_FORMS_THREADS`). `VICTORY_FORMS_KEYS` names the
/// set (commas; unset: all but `VICTORY_DXIL_FAST_MATH`), with the clean-up's
/// passes in `VICTORY_FORMS_CLEAN`. Each program is translated with the whole
/// set, then without each switch that did something there, and without each
/// pass of the clean-up; a line in `VICTORY_FORMS_OUT` says which of them change
/// it. A program lost with the whole set is made without each switch in turn,
/// and with none, to find which it takes. `VICTORY_FORMS_ALONE=1`: for each
/// switch that did nothing, whether it does something by itself.
#[test]
#[ignore = "a tool: needs VICTORY_FORMS_DIR and _OUT"]
fn every_program_without_one() {
    use std::io::Write;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let var = |n: &str| std::env::var(format!("VICTORY_FORMS_{n}")).ok();
    let (dir, out) = (var("DIR").expect("VICTORY_FORMS_DIR"), var("OUT").expect("VICTORY_FORMS_OUT"));
    let shader_clean: u32 = var("CLEAN").map_or(0, |v| v.parse().expect("a mask"));
    let threads: usize = var("THREADS").map_or(4, |v| v.parse().expect("a number"));
    let alone = var("ALONE").as_deref() == Some("1");
    let mut set = keys();
    match var("KEYS") {
        Some(names) => {
            let names: Vec<&str> = names.split(',').collect();
            assert!(names.iter().all(|n| set.iter().any(|k| k.0 == *n)), "{names:?}");
            set.retain(|k| names.contains(&&*k.0));
        }
        None => set.retain(|k| k.0 != "VICTORY_DXIL_FAST_MATH"),
    }
    let exact_rcp = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../victory-gpu/src/metal/rcp_exact.txt")).expect("the list of exact reciprocals");
    let profile = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/macos/profile-zverdvd.txt")).expect("the owner's profile");
    let (bounds, with_lds) = (listed(&profile, "VICTORY_METAL_NOBOUNDS_PS"), listed(&profile, "VICTORY_HALVES_WHOLE_WAVE_LDS"));
    let mut names: Vec<String> = match var("LIST") {
        Some(list) => std::fs::read_to_string(list).expect("the list").lines().map(str::to_owned).collect(),
        None => std::fs::read_dir(&dir).expect("the folder").filter_map(|e| Some(e.ok()?.file_name().into_string().ok()?.strip_suffix(".cdxil")?.to_owned())).collect(),
    };
    let only = var("STAGE");
    names.retain(|n| only.as_ref().is_none_or(|s| n.ends_with(&format!(".{s}"))));
    names.sort();
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(std::fs::File::create(&out).expect("the list")));
    std::thread::scope(|s| {
        for _ in 0..threads {
            let work = || {
                while let Some(file) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let container = std::fs::read(std::path::Path::new(&dir).join(format!("{file}.cdxil"))).expect("read");
                    let (name, stage) = file.split_once('.').expect("a hash and a stage");
                    let compute = stage == "compute";
                    let mut base = Options { ..owners(name, compute, &exact_rcp) };
                    base.store_guard = compute || (stage == "pixel" && bounds.contains(&name));
                    base.halves_whole_wave_no_lds = !with_lds.contains(&name);
                    base.min_gather_samples = name == "2dc602192abf6288";
                    let whole = set.iter().fold(Options { shader_clean, ..base }, |mut o, k| {
                        (k.1)(&mut o, true, name, compute);
                        o
                    });
                    let whole = Options { contract: whole.contract && !whole.loose, ..whole };
                    let make = |o: Options| catch_unwind(AssertUnwindSafe(|| translate_with(&container, o).map(|h| h.dxil).map_err(|e| e.to_string()))).unwrap_or_else(|_| Err("panicked".into()));
                    // Without each switch, and without each pass of the clean-up.
                    let bits = (0..32).map(|n| 1u32 << n).filter(|b| shader_clean & b != 0);
                    let less: Vec<(String, u32, Options)> = set
                        .iter()
                        .map(|k| {
                            let mut o = whole;
                            (k.1)(&mut o, false, name, compute);
                            (k.0.clone(), 1 << switched::NAMES.iter().position(|n| *n == k.0).expect("a name"), o)
                        })
                        .chain(bits.map(|b| (format!("clean {b}"), 0, Options { shader_clean: shader_clean & !b, ..whole })))
                        .collect();
                    let short = |e: &str| e.lines().next().unwrap_or("").chars().take(120).collect::<String>();
                    let said = match make(whole) {
                        Err(e) => {
                            let cured: Vec<&str> = less.iter().filter(|l| make(l.2).is_ok()).map(|l| &*l.0).collect();
                            let plain = if make(base).is_ok() { "LOST" } else { "not made without the set either" };
                            format!("{plain}: {} | made without: {}", short(&e), cured.join(", "))
                        }
                        Ok(all) => {
                            let by = switched::of(&all);
                            let mut parts = Vec::new();
                            for (key, bit, options) in &less {
                                if *bit != 0 && by & bit == 0 {
                                    if alone {
                                        let mut o = base;
                                        (set.iter().find(|k| k.0 == *key).expect("a switch").1)(&mut o, true, name, compute);
                                        if let Ok(new) = make(o)
                                            && switched::of(&new) & bit != 0
                                        {
                                            parts.push(format!("{key} ONLY ALONE"));
                                        }
                                    }
                                    continue;
                                }
                                match make(*options) {
                                    Ok(new) if new == all => {
                                        if *bit != 0 {
                                            parts.push(format!("{key} noted but THE SAME without"));
                                        }
                                    }
                                    Ok(_) => parts.push(key.clone()),
                                    Err(e) => parts.push(format!("{key} NEEDED: {}", short(&e))),
                                }
                            }
                            parts.join(", ")
                        }
                    };
                    writeln!(lines.lock().unwrap(), "{file} | {said}").expect("written");
                }
            };
            std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
}

/// A tool: each program of the file `VICTORY_FORMS_LIST` (every container of
/// `VICTORY_FORMS_DIR` if unset; `VICTORY_FORMS_STAGE`) translated once, with the
/// owner's switches, those `VICTORY_FORMS_KEYS` names (commas; `none`: no more;
/// unset: all but `VICTORY_DXIL_FAST_MATH`) and the clean-up's passes
/// `VICTORY_FORMS_CLEAN`. A line for each in `VICTORY_FORMS_OUT`, as soon as it is
/// made: the translation's length and a mark of its bytes, the milliseconds it
/// took, the switches that did something, what `VICTORY_LAST_STEP` cost
/// (`bitcode::opt::last_step`) and the switches that gave the program up for
/// what it would have cost. With one thread
/// (`VICTORY_FORMS_THREADS`, the default here) the lines come in the names' order,
/// so a program that takes long is the one after the last line.
#[test]
#[ignore = "a tool: needs VICTORY_FORMS_DIR and _OUT"]
fn every_program_made() {
    use std::io::Write;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let var = |n: &str| std::env::var(format!("VICTORY_FORMS_{n}")).ok();
    let (dir, out) = (var("DIR").expect("VICTORY_FORMS_DIR"), var("OUT").expect("VICTORY_FORMS_OUT"));
    let shader_clean: u32 = var("CLEAN").map_or(0, |v| v.parse().expect("a mask"));
    let threads: usize = var("THREADS").map_or(1, |v| v.parse().expect("a number"));
    let mut set = keys();
    match var("KEYS").as_deref() {
        Some("none") => set.clear(),
        Some(names) => {
            let names: Vec<&str> = names.split(',').collect();
            assert!(names.iter().all(|n| set.iter().any(|k| k.0 == *n)), "{names:?}");
            set.retain(|k| names.contains(&&*k.0));
        }
        None => set.retain(|k| k.0 != "VICTORY_DXIL_FAST_MATH"),
    }
    let exact_rcp = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../victory-gpu/src/metal/rcp_exact.txt")).expect("the list of exact reciprocals");
    let profile = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/macos/profile-zverdvd.txt")).expect("the owner's profile");
    let (bounds, with_lds) = (listed(&profile, "VICTORY_METAL_NOBOUNDS_PS"), listed(&profile, "VICTORY_HALVES_WHOLE_WAVE_LDS"));
    let mut names: Vec<String> = match var("LIST") {
        Some(list) => std::fs::read_to_string(list).expect("the list").lines().map(str::to_owned).collect(),
        None => std::fs::read_dir(&dir).expect("the folder").filter_map(|e| Some(e.ok()?.file_name().into_string().ok()?.strip_suffix(".cdxil")?.to_owned())).collect(),
    };
    let only = var("STAGE");
    names.retain(|n| only.as_ref().is_none_or(|s| n.ends_with(&format!(".{s}"))));
    names.sort();
    // (As `capture_scan::translations_scan` marks them.)
    let mark = |bytes: &[u8]| bytes.iter().fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128, |h, &b| (h ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b));
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(std::fs::File::create(&out).expect("the list")));
    std::thread::scope(|s| {
        for _ in 0..threads {
            let work = || {
                while let Some(file) = names.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let container = std::fs::read(std::path::Path::new(&dir).join(format!("{file}.cdxil"))).expect("read");
                    let (name, stage) = file.split_once('.').expect("a hash and a stage");
                    let compute = stage == "compute";
                    let mut base = Options { ..owners(name, compute, &exact_rcp) };
                    base.store_guard = compute || (stage == "pixel" && bounds.contains(&name));
                    base.halves_whole_wave_no_lds = !with_lds.contains(&name);
                    base.min_gather_samples = name == "2dc602192abf6288";
                    let whole = set.iter().fold(Options { shader_clean, ..base }, |mut o, k| {
                        (k.1)(&mut o, true, name, compute);
                        o
                    });
                    let whole = Options { contract: whole.contract && !whole.loose, ..whole };
                    super::bitcode::opt::last_step_cost();
                    let began = std::time::Instant::now();
                    let made = catch_unwind(AssertUnwindSafe(|| translate_with(&container, whole).map(|h| h.dxil).map_err(|e| e.to_string()))).unwrap_or_else(|_| Err("panicked".into()));
                    let ms = began.elapsed().as_millis();
                    // (What `VICTORY_LAST_STEP` cost at most in one of the program's forms, of
                    // what it may; and the switches that left the program as it was.)
                    let cost = super::bitcode::opt::last_step_cost();
                    let said = match &made {
                        Ok(dxil) => {
                            let names = |bits: u32| (0..switched::NAMES.len()).filter(|n| bits >> n & 1 != 0).map(|n| switched::NAMES[n]).collect::<Vec<&str>>().join(" ");
                            format!("{}:{:032x} {ms} ms | {} | last step cost {cost} | given up: {}", dxil.len(), mark(dxil), names(switched::of(dxil)), names(switched::given_up(dxil)))
                        }
                        Err(e) => format!("none:{:032x} {ms} ms | {}", mark(e.as_bytes()), e.lines().next().unwrap_or("").chars().take(120).collect::<String>()),
                    };
                    writeln!(lines.lock().unwrap(), "{file} {said}").expect("written");
                }
            };
            std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, work).expect("a thread");
        }
    });
}

/// The tool knows every switch there is.
#[test]
fn every_switch_can_be_taken_away() {
    let off = Options::default();
    for (name, set) in keys() {
        let mut o = off;
        let program = if name == "VICTORY_FAR_TREES_FENCE" { FAR_TREES[0] } else { MEMORY_MARKS.lines().next().expect("a program") };
        set(&mut o, true, program, true);
        assert_ne!(o, off, "{name}");
        set(&mut o, false, program, true);
        assert_eq!(o, off, "{name}");
    }
}
