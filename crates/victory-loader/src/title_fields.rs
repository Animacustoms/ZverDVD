//! mac: the title's own picture settings, by name (`VICTORY_TITLE_SET`, `VICTORY_TITLE_DUMP`; both off without them).
//!
//! The title keeps its settings (what `settings.xml` in its storage holds, and more) in one block of 0x6F8 bytes and hands
//! it to the function at +0x1D70C40 (build 1.0.2.1) whenever it applies them: at the start and after a change in its menu.
//! Before that function runs:
//!
//! - `VICTORY_TITLE_DUMP=1` logs what the block holds for every field of [`FIELDS`], and at a later apply the fields that
//!   changed: what the console's profile chose, before anything of ours.
//! - `VICTORY_TITLE_SET=name=value,name=value` writes the named fields.
//!
//! A field is written only over a value of its kind, and only where the block's frame-rate limit is a rate, so another
//! layout is left alone. Some fields the title reads only when it makes the world again. If the title saves its settings
//! while a value of ours is in the block, its file may keep it: compare `settings.xml` after a run.
//!
//! What the fields do is known by their names only; none has been tried in the game here. `lod_scale`,
//! `small_cull_threshold` and `vehicle_lod_bias` are the ones [`crate::detail`] patches where the title reads them: its
//! switches win. The offsets of these three were checked without the title's file: the hashes [`crate::detail`] knows its
//! three places by are those of loads at `rsi` plus 0xD4, 0x10C and 0x184, all three 0x450 before the offsets here.
//!
//! After WinMac 412d7222 (sahib453; the fields as found by the projects its NOTICE names) and its place of the call,
//! GPL-3.0-or-later. Ours: the later changes in the log, the check of the layout, motion blur's three fields in the list.

use Kind::{Bool, F32, I32, U32};

use crate::title_code::Code;

/// The switch that writes.
pub const SET: &str = "VICTORY_TITLE_SET";
/// The switch that logs.
pub const DUMP: &str = "VICTORY_TITLE_DUMP";

/// The entry of the function that applies the block (`rcx` its manager, `rdx` the block): twelve bytes, eight whole
/// instructions that save registers.
const APPLY: Code = Code { at: 0x1D7_0C40, len: 12, hash: "8fe52c87864b237c" };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A quality level or a count, 4 bytes.
    I32,
    /// A whole number, 4 bytes.
    U32,
    /// A scale or a bias, 4 bytes.
    F32,
    /// One byte, 0 or 1.
    Bool,
}

impl Kind {
    fn len(self) -> usize {
        if self == Bool { 1 } else { 4 }
    }

    /// `raw` as text, if it is a value of this kind.
    fn text(self, raw: [u8; 4]) -> Option<String> {
        match self {
            // (Below zero: a level not chosen.)
            I32 => Some(i32::from_le_bytes(raw)).filter(|v| (-16..=65536).contains(v)).map(|v| v.to_string()),
            U32 => Some(u32::from_le_bytes(raw)).filter(|v| *v <= 65536).map(|v| v.to_string()),
            F32 => Some(f32::from_le_bytes(raw))
                .filter(|v| v.is_finite() && v.abs() <= 1024.0 && (*v == 0.0 || v.abs() >= 1.0e-4))
                .map(|v| v.to_string()),
            Bool => (raw[0] <= 1).then(|| raw[0].to_string()),
        }
    }

    /// The bytes of `value`; `None` if it is none of this kind.
    fn bytes(self, value: &str) -> Option<[u8; 4]> {
        match self {
            I32 => value.parse::<i32>().ok().filter(|v| (0..=65536).contains(v)).map(i32::to_le_bytes),
            U32 => value.parse::<u32>().ok().filter(|v| *v <= 65536).map(u32::to_le_bytes),
            F32 => value.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() <= 1024.0).map(f32::to_le_bytes),
            Bool => match value {
                "0" | "off" | "false" => Some([0; 4]),
                "1" | "on" | "true" => Some([1, 0, 0, 0]),
                _ => None,
            },
        }
    }
}

type Field = (&'static str, usize, Kind);

/// Name, offset in the block, kind.
const FIELDS: &[Field] = &[
    ("desired_fps", 0x49c, U32),
    ("directional_shadow_quality", 0x4a0, I32),
    ("global_illumination_quality", 0x4a8, I32),
    ("graphics_quality_preset", 0x4ac, F32),
    ("lighting_quality", 0x4b4, I32),
    ("local_shadow_quality", 0x4b8, I32),
    ("mirror_quality", 0x4bc, I32),
    ("particle_quality", 0x4c0, I32),
    ("reflection_quality", 0x4c4, I32),
    ("subsurface_scatter_quality", 0x4c8, I32),
    ("tessellation", 0x4d0, I32),
    ("texture_quality", 0x4d4, I32),
    ("volumetrics_quality", 0x4d8, I32),
    ("water_quality", 0x4dc, I32),
    ("async_compute_enabled", 0x4f0, Bool),
    ("alpha_transmission", 0x4f4, I32),
    ("bvh_quality", 0x4f8, I32),
    ("damage_models_enabled", 0x4fc, Bool),
    ("decal_quality", 0x500, I32),
    ("decoration_resolution_shift", 0x504, I32),
    ("deepsurface_quality", 0x508, I32),
    ("directional_screen_space_shadow_quality", 0x50c, F32),
    ("fur_display_quality", 0x514, I32),
    ("grass_lod", 0x518, F32),
    ("hair_gpu_memory_budget", 0x51c, I32),
    ("hair_simulation_quality", 0x520, I32),
    ("lod_scale", 0x524, F32),
    ("tex_lod_scale_global", 0x528, F32),
    ("tex_lod_scale_mat_high", 0x52c, F32),
    ("tex_lod_scale_mat_med", 0x530, F32),
    ("tex_lod_scale_mat_low", 0x534, F32),
    ("tex_lod_scale_buildings", 0x538, F32),
    ("tex_lod_scale_objects", 0x53c, F32),
    ("tex_lod_scale_hd", 0x540, F32),
    ("tex_lod_scale_orphan_hd", 0x544, F32),
    ("tex_lod_scale_lod", 0x548, F32),
    ("tex_lod_scale_slod1", 0x54c, F32),
    ("tex_lod_scale_slod2", 0x550, F32),
    ("tex_lod_scale_slod3", 0x554, F32),
    ("tex_lod_scale_slod4", 0x558, F32),
    ("small_cull_threshold", 0x55c, F32),
    ("max_tex_upgrades_per_frame", 0x560, I32),
    ("texture_streaming_quality", 0x564, I32),
    ("lens_flares_screen_res_div_exponent", 0x568, I32),
    ("motion_blur", 0x56c, Bool),
    ("motion_blur_limit", 0x570, F32),
    ("motion_blur_scale", 0x574, F32),
    ("ped_max_texture_quality", 0x57c, I32),
    ("ped_prop_max_texture_quality", 0x580, I32),
    ("pom_quality", 0x584, I32),
    ("rt_directional_shadows", 0x588, I32),
    ("rt_local_shadows", 0x58c, I32),
    ("rt_lod_light_shadows", 0x590, Bool),
    ("rt_dynamic_shadows", 0x591, Bool),
    ("shadow_alpha_shadow_quality", 0x59c, I32),
    ("shadow_alpha_tinted_shadows", 0x5a0, Bool),
    ("shadow_grass_shadows", 0x5a4, I32),
    ("shadow_long_shadows", 0x5a8, Bool),
    ("shadow_particle_shadows", 0x5a9, Bool),
    ("shadow_soft_shadows", 0x5ac, I32),
    ("sharpen_intensity", 0x5b4, F32),
    ("ssro_sample_count", 0x5b8, I32),
    ("transfer_queues_enabled", 0x5c4, Bool),
    ("tree_quality", 0x5c8, I32),
    ("tree_tessellation_enabled", 0x5cc, Bool),
    ("imposter_quality", 0x5d0, I32),
    ("vehicle_lod_bias", 0x5d4, F32),
    ("vehicle_max_texture_quality", 0x5d8, I32),
    ("vehicle_hd_count", 0x5dc, I32),
    ("volumetrics_lighting_quality", 0x5e0, I32),
    ("volumetrics_raymarch_resolution_unclamped", 0x5e8, Bool),
    ("water_lighting_quality", 0x5ec, I32),
    ("water_reflection_res_x", 0x5f0, I32),
    ("water_reflection_res_y", 0x5f4, I32),
    ("water_reflection_ssr", 0x5f8, Bool),
    ("water_simulation_quality", 0x604, I32),
    ("water_surface_wave_sim_quality", 0x608, I32),
    ("water_tessellation_quality", 0x60c, I32),
    ("weapon_max_texture_quality", 0x610, I32),
    ("world_height_shadow_quality", 0x614, F32),
    ("map_msaa", 0x618, Bool),
    ("vrs_enabled", 0x619, Bool),
    ("timecycle_quality", 0x61c, I32),
    ("manual_mip_bias", 0x620, F32),
    ("frame_rate_limit", FRAME_RATE_LIMIT, U32),
];

/// The block's size.
const BLOCK: usize = 0x6F8;
/// `video.frameRateLimit`, frames a second: a rate only where the layout is the one above.
///
/// The title makes two things of it: the frame interval it asks for, and (as WinMac's author found) the least step of its
/// timers, one over it. So with 60 here its time keeps to the clock above 30 frames a second, where `VICTORY_FRAME_HZ`
/// changes the interval alone.
const FRAME_RATE_LIMIT: usize = 0x660;
/// The rates [`known`] takes for one; no other is written, or the block would not be known at the next apply.
const RATES: std::ops::RangeInclusive<u32> = 1..=1000;

/// [`SET`]'s fields and their bytes, and what of it is not understood.
fn parse(text: &str) -> (Vec<(Field, [u8; 4])>, Vec<String>) {
    let (mut out, mut wrong) = (Vec::new(), Vec::new());
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let asked = part.split_once('=').and_then(|(name, value)| {
            let field = *FIELDS.iter().find(|f| f.0 == name.trim())?;
            let bytes = field.2.bytes(value.trim())?;
            (field.1 != FRAME_RATE_LIMIT || RATES.contains(&u32::from_le_bytes(bytes))).then_some((field, bytes))
        });
        match asked {
            Some(asked) => out.push(asked),
            None => wrong.push(part.to_owned()),
        }
    }
    (out, wrong)
}

fn raw(block: &[u8; BLOCK], at: usize) -> [u8; 4] {
    std::array::from_fn(|i| block[at + i])
}

/// Whether the block is laid out as [`FIELDS`] says, as far as one value tells.
fn known(block: &[u8; BLOCK]) -> bool {
    RATES.contains(&u32::from_le_bytes(raw(block, FRAME_RATE_LIMIT)))
}

/// What the block holds for `field`: the value, or the bytes with a `?` where they are none of its kind.
fn held(block: &[u8; BLOCK], &(_, at, kind): &Field) -> String {
    let raw = raw(block, at);
    kind.text(raw).unwrap_or_else(|| format!("?{:#x}", u32::from_le_bytes(raw)))
}

/// Writes `asked` into the block and says what became of each: written over another value, or left alone. Nothing for one
/// that holds the value already.
fn write(block: &mut [u8; BLOCK], asked: &[(Field, [u8; 4])]) -> Vec<String> {
    let mut said = Vec::new();
    for (field, bytes) in asked {
        let &(name, at, kind) = field;
        let was = held(block, field);
        if was.starts_with('?') {
            said.push(format!("{name} left alone ({was})"));
            continue;
        }
        let n = kind.len();
        if block[at..at + n] != bytes[..n] {
            block[at..at + n].copy_from_slice(&bytes[..n]);
            said.push(format!("{name} {was} to {}", held(block, field)));
        }
    }
    said
}

#[cfg(windows)]
mod hook {
    use std::sync::{Mutex, OnceLock, PoisonError};

    use super::{BLOCK, FIELDS, FRAME_RATE_LIMIT, Field, held, known, raw, write};
    use crate::callhook::Regs;

    /// What is asked, set before the function is hooked.
    pub(super) static ASKED: OnceLock<(bool, Vec<(Field, [u8; 4])>)> = OnceLock::new();

    /// The fields' values at the last apply, and how many lines were written.
    static SEEN: Mutex<(Vec<String>, u32)> = Mutex::new((Vec::new(), 0));

    /// At the entry of the function that applies the block.
    ///
    /// # Safety
    /// From the thunk of [`crate::callhook::hook_entry`] at [`super::APPLY`]: `rdx` is the title's block, writable, on the
    /// thread that applies it.
    pub(super) unsafe extern "C" fn before(regs: *mut Regs) {
        let Some((dump, asked)) = ASKED.get() else { return };
        // SAFETY: the saved registers.
        let block = unsafe { (*regs).rdx } as *mut [u8; BLOCK];
        if block.is_null() {
            return;
        }
        // SAFETY: the caller's block; bytes have no alignment, and nobody else is given it during the call.
        let block = unsafe { &mut *block };
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        // (Enough for a start and some visits to the menu, not for an apply every frame.)
        let say = seen.1 < 64;
        seen.1 += 1;
        if !known(block) {
            if say {
                let rate = u32::from_le_bytes(raw(block, FRAME_RATE_LIMIT));
                tracing::warn!(rate, "title settings: the block's frame-rate limit is no rate (another layout?); nothing read or written");
            }
            return;
        }
        if *dump && say {
            let now: Vec<String> = FIELDS.iter().map(|f| held(block, f)).collect();
            let first = seen.0.is_empty();
            let changed: Vec<String> = FIELDS
                .iter()
                .zip(&now)
                .enumerate()
                .filter(|&(i, (_, value))| first || seen.0[i] != *value)
                .map(|(_, (f, value))| format!("{}={value}", f.0))
                .collect();
            if first {
                tracing::info!("VICTORY_TITLE_DUMP: the title's settings: {}", changed.join(" "));
            } else if !changed.is_empty() {
                tracing::info!("VICTORY_TITLE_DUMP: applied again, changed: {}", changed.join(" "));
            }
            seen.0 = now;
        }
        let said = write(block, asked);
        if say && !said.is_empty() {
            tracing::info!("VICTORY_TITLE_SET: {}", said.join(", "));
        }
    }
}

/// With either switch, puts the routine at the entry of the title's function in the image of `size` bytes at `base`: the
/// start-up line, `None` without them. Only in a build that is `known` by the hash of the title's file: the twelve bytes
/// at the entry are ones many functions begin with.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(known: bool, base: usize, size: usize) -> Option<String> {
    let set = std::env::var(SET).unwrap_or_default();
    let dump = std::env::var(DUMP).is_ok_and(|v| v.trim() == "1");
    if !dump && set.trim().is_empty() {
        return None;
    }
    if !known {
        return Some("not applied: unknown build".to_owned());
    }
    let (asked, wrong) = parse(&set);
    let wrong = if wrong.is_empty() { String::new() } else { format!("; not understood and left out: {}", wrong.join(", ")) };
    if !dump && asked.is_empty() {
        return Some(format!("not applied: nothing to write{wrong}"));
    }
    let bytes = if APPLY.at + APPLY.len <= size {
        // SAFETY: inside the image, just checked; nobody writes it yet.
        unsafe { APPLY.bytes_in(base) }
    } else {
        None
    };
    let Some(bytes) = bytes else {
        return Some(format!("not applied: title+{:#x} is not the code expected (another build?)", APPLY.at));
    };
    let names: Vec<&str> = asked.iter().map(|a| a.0.0).collect();
    let line = format!("on: {} fields to write ({}), dump {}{wrong}", names.len(), names.join(", "), if dump { "on" } else { "off" });
    let _ = hook::ASKED.set((dump, asked));
    // SAFETY: the caller's promises; the bytes are whole instructions that only save registers, and the title jumps to none
    // of them but the first (WinMac moves the same twelve).
    Some(match unsafe { crate::callhook::hook_entry(base + APPLY.at, &bytes, hook::before) } {
        Ok(()) => line,
        Err(why) => format!("not applied: {why}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> [u8; BLOCK] {
        let mut block = [0; BLOCK];
        block[FRAME_RATE_LIMIT] = 30;
        block
    }

    fn field(name: &str) -> &'static Field {
        FIELDS.iter().find(|f| f.0 == name).unwrap()
    }

    #[test]
    fn fields_lie_in_the_block_apart_and_have_one_name_each() {
        let mut names = std::collections::HashSet::new();
        for (i, &(name, at, kind)) in FIELDS.iter().enumerate() {
            // (Four bytes are read whatever the kind.)
            assert!(at + 4 <= BLOCK, "{name}");
            assert!(names.insert(name), "{name} twice");
            assert!(FIELDS.get(i + 1).is_none_or(|next| at + kind.len() <= next.1), "{name} reaches into the next");
        }
    }

    #[test]
    fn a_setting_is_parsed_by_its_fields_kind() {
        let (got, wrong) = parse("ssro_sample_count=1, grass_lod=0.5,rt_dynamic_shadows=off,nothing=3,grass_lod=x,water_quality=-1,tree_quality");
        let got: Vec<_> = got.iter().map(|g| (g.0.0, g.1)).collect();
        assert_eq!(
            got,
            [("ssro_sample_count", 1i32.to_le_bytes()), ("grass_lod", 0.5f32.to_le_bytes()), ("rt_dynamic_shadows", [0; 4])]
        );
        assert_eq!(wrong, ["nothing=3", "grass_lod=x", "water_quality=-1", "tree_quality"]);
    }

    /// Only the bytes of the fields asked for change, and a second apply finds nothing to do.
    #[test]
    fn a_field_is_written_only_over_a_value_of_its_kind() {
        let mut b = block();
        let (_, grass, _) = *field("grass_lod");
        let (_, pom, _) = *field("pom_quality");
        let (_, rays, _) = *field("rt_dynamic_shadows");
        b[grass..grass + 4].copy_from_slice(&0.8f32.to_le_bytes());
        b[pom..pom + 4].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        // The byte after a bool belongs to another field or to none.
        b[rays..rays + 2].copy_from_slice(&[1, 7]);
        let before = b;
        let (asked, _) = parse("grass_lod=0.5,pom_quality=0,rt_dynamic_shadows=0,water_quality=0");
        assert_eq!(write(&mut b, &asked), ["grass_lod 0.8 to 0.5", "pom_quality left alone (?0xdeadbeef)", "rt_dynamic_shadows 1 to 0"]);
        for (at, (a, b)) in before.iter().zip(&b).enumerate() {
            assert!(a == b || (grass..grass + 4).contains(&at) || at == rays, "{at:#x}");
        }
        let once = b;
        assert_eq!(write(&mut b, &asked), ["pom_quality left alone (?0xdeadbeef)"]);
        assert_eq!(b, once);
    }

    /// 30 becomes 60, in its four bytes alone, and the block is still known; what is no rate is not taken.
    #[test]
    fn the_frame_rate_limit_is_written_and_stays_a_rate() {
        let mut b = block();
        let before = b;
        let (asked, wrong) = parse("frame_rate_limit=60");
        assert!(wrong.is_empty());
        assert_eq!(write(&mut b, &asked), ["frame_rate_limit 30 to 60"]);
        assert!(known(&b));
        for (at, (a, b)) in before.iter().zip(&b).enumerate() {
            assert!(a == b || (0x660..0x664).contains(&at), "{at:#x}");
        }
        assert_eq!(b[0x660..0x664], 60u32.to_le_bytes());
        assert!(write(&mut b, &asked).is_empty());
        let (asked, wrong) = parse("frame_rate_limit=0,frame_rate_limit=1001,frame_rate_limit=59.94,frame_rate_limit=-1");
        assert!(asked.is_empty());
        assert_eq!(wrong.len(), 4);
    }

    #[test]
    fn another_layout_is_not_taken_for_this_one() {
        assert!(known(&block()));
        let mut b = block();
        for rate in [0u32, 1001, 0x3F80_0000] {
            b[FRAME_RATE_LIMIT..FRAME_RATE_LIMIT + 4].copy_from_slice(&rate.to_le_bytes());
            assert!(!known(&b), "{rate}");
        }
    }

    /// What says where three of the fields are: the title's loads that [`crate::detail`] knows by their hashes, `vmovss
    /// xmm0, [rsi + field - 0x450]` and the store or the call after it.
    #[test]
    fn the_offsets_are_the_ones_the_titles_loads_have() {
        use crate::detail::{LOD_SCALE, LOD_SCALE_GLOBAL, SMALL_CULL, SMALL_CULL_GLOBAL, VEHICLE_LOD_BIAS};
        let places = [
            ("lod_scale", &LOD_SCALE, &[0xc5, 0xfa, 0x11, 0x05][..], LOD_SCALE_GLOBAL),
            ("small_cull_threshold", &SMALL_CULL, &[0xc5, 0xfa, 0x11, 0x05], SMALL_CULL_GLOBAL),
            // The setter called.
            ("vehicle_lod_bias", &VEHICLE_LOD_BIAS, &[0xe8], 0x5ee_f340),
        ];
        for (name, place, then, to) in places {
            let mut code = vec![0xc5, 0xfa, 0x10, 0x86];
            code.extend((field(name).1 as u32 - 0x450).to_le_bytes());
            code.extend(then);
            code.extend(((to as i64 - (place.code.at + place.code.len) as i64) as i32).to_le_bytes());
            assert!(place.code.is(&code), "{name}");
        }
    }
}
