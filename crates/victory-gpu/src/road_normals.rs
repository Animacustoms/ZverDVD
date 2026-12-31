//! mac (`VICTORY_ROAD_NORMAL_BIAS=<n>`, off by default): the concrete road of
//! the bridge decks with its normal maps read `n` levels softer.
//!
//! The grooves of that concrete are in the normal maps of its four layers, a
//! few texels wide. Seen at a grazing angle they alias, and what a headlight
//! makes of the aliased normals is curved rings on the road that move with
//! the car. A highlight is not linear in the normal, so no upscaler averages
//! that away as it does a colour's.
//!
//! The finding is vodka-macos's (1951ae2 and 31f7b40, GPL-3.0,
//! `shaders/replace/d4f7cbbbf181e452.pixel.hlsl`): the program and which four
//! of its reads make the rings. Their fix takes back the title's own bias of
//! its material samplers there. Ours never applies that bias, so the same
//! number would change nothing here: `n` goes on from the level the render
//! size calls for. Each of the four `image_sample` becomes `image_sample_b`
//! with bias `n`: the level of a read whose gradients are 2^n times as long.
//!
//! The change is made in the program's console code, in its container, before
//! a [`crate::pipeline`] shader keeps it: the translator and its cache's key
//! are untouched, so every other program is read from the cache as before, and
//! this one has an entry of its own for each `n`. Only the container with the
//! hash below is changed, and only if the words at each place are the ones
//! expected ([`Place`]: no word of the program is written down here); the log
//! says which. `VICTORY_ROAD_GRADIENTS`
//! ([`crate::road_gradients`]) changes the same four reads another way, and
//! with both switches its change makes this one too.

use std::borrow::Cow;
use std::sync::OnceLock;

/// The four-layer ground material's pixel program (its BLAKE3's start).
pub(crate) const PROGRAM: &str = "d4f7cbbbf181e452";

/// The code's length in bytes.
pub(crate) const CODE_LEN: usize = 31424;

/// `N` words of the program's code: where they are, and what they are by the
/// first eight bytes of their BLAKE3. The words themselves are the title's:
/// what is made of them is made of the ones read from its code.
pub(crate) struct Place<const N: usize> {
    pub(crate) at: usize,
    hash: u64,
}

impl<const N: usize> Place<N> {
    pub(crate) const fn new(at: usize, hash: u64) -> Self {
        Place { at, hash }
    }

    fn bytes<'a>(&self, code: &'a [u8]) -> Option<&'a [u8]> {
        code.get(self.at..)?.get(..4 * N)
    }

    /// Whether the words there are the ones expected.
    pub(crate) fn known(&self, code: &[u8]) -> bool {
        self.bytes(code).is_some_and(|b| blake3::hash(b).as_bytes()[..8] == self.hash.to_be_bytes())
    }

    /// The words there, whatever they are.
    pub(crate) fn words(&self, code: &[u8]) -> Result<[u32; N], &'static str> {
        let bytes = self.bytes(code).ok_or("the code is too short")?;
        Ok(std::array::from_fn(|i| u32::from_le_bytes([bytes[4 * i], bytes[4 * i + 1], bytes[4 * i + 2], bytes[4 * i + 3]])))
    }
}

/// The program's first nine words (two padding instructions of three words,
/// then the first three that do something, the last of which turns every lane
/// of the quads on) and what they become: those three, `v_mov_b32 v111, <n>`,
/// and four `s_nop`. The program uses v0 to v110.
const START: Place<9> = Place::new(0, 0xBE42_3B63_2E14_E0F5);
const FREE: u32 = 111;
pub(crate) const S_NOP: u32 = 0xBF80_0000;

/// The four reads, `image_sample` of the layers' normal maps, each right after
/// its sampler is loaded from 0x4b0 of the sampler heap (sampler 75).
pub(crate) const READS: [Place<3>; 4] = [
    Place::new(0x4908, 0xEF32_03CF_5FF2_0DAB),
    Place::new(0x4F54, 0xDBD2_CBF3_F957_B622),
    Place::new(0x55A4, 0x5A5C_9BB4_FE7A_7C6A),
    Place::new(0x5BC0, 0x566C_4B7E_193F_0A98),
];

/// `image_sample` with the bias in v111 before its coordinates
/// (`image_sample_b`, opcode 0x25 for 0x20): as long as it was.
fn biased([w0, w1, w2]: [u32; 3]) -> [u32; 3] {
    [w0 & !(0x7F << 18) | 0x25 << 18, w1 & !0xFF | FREE, w2 << 8 | w1 & 0xFF]
}

/// The switch's value: levels, over 0 and at most 4. `None`: off.
fn rule(value: Option<&str>) -> Result<Option<f32>, ()> {
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Ok(None) };
    match value.parse::<f32>() {
        Ok(0.0) => Ok(None),
        Ok(n) if n > 0.0 && n <= 4.0 => Ok(Some(n)),
        _ => Err(()),
    }
}

fn bias() -> Option<f32> {
    static BIAS: OnceLock<Option<f32>> = OnceLock::new();
    *BIAS.get_or_init(|| {
        let value = std::env::var("VICTORY_ROAD_NORMAL_BIAS").ok();
        let n = rule(value.as_deref()).unwrap_or_else(|()| {
            tracing::warn!(value, "VICTORY_ROAD_NORMAL_BIAS: not a number of levels from 0 to 4: off");
            None
        });
        if let Some(n) = n {
            tracing::info!("VICTORY_ROAD_NORMAL_BIAS={n}: the concrete road's normal maps are read {n} levels softer, a line when its program is met");
        }
        n
    })
}

/// The container to keep for the one passed, whose BLAKE3 is `digest`: itself,
/// or with the switch on and for the one program, its changed copy. (The two of
/// [`crate::shadow_tile`], the one of [`crate::glass_smooth`], the two of
/// [`crate::rain_drops`] and the four of [`crate::light_grow`] too, with switches of their own: this is the one place both
/// the title's pipelines and the warm-up ask.)
pub(crate) fn container<'a>(bytes: &'a [u8], digest: &blake3::Hash) -> Cow<'a, [u8]> {
    if let Some(changed) = crate::shadow_tile::container(bytes, digest) {
        return Cow::Owned(changed);
    }
    if let Some(changed) = crate::glass_smooth::container(bytes, digest) {
        return Cow::Owned(changed);
    }
    if let Some(changed) = crate::rain_drops::container(bytes, digest) {
        return Cow::Owned(changed);
    }
    if let Some(changed) = crate::light_grow::container(bytes, digest) {
        return Cow::Owned(changed);
    }
    let (n, gradients) = (bias(), crate::road_gradients::asked());
    if (n.is_none() && gradients.is_none()) || !digest.to_hex().starts_with(PROGRAM) {
        return Cow::Borrowed(bytes);
    }
    // With both switches one change makes both: the gradients 2^n times as long.
    if let Some(changed) = gradients.and_then(|reads| crate::road_gradients::container(bytes, n, reads)) {
        if let Some(n) = n {
            tracing::info!(program = PROGRAM, n, "VICTORY_ROAD_NORMAL_BIAS: the fix is applied: four reads of normal maps, in their gradients");
        }
        return Cow::Owned(changed);
    }
    let Some(n) = n else { return Cow::Borrowed(bytes) };
    match with_code(bytes, |code| soften(code, n)) {
        Ok(changed) => {
            tracing::info!(program = PROGRAM, n, "VICTORY_ROAD_NORMAL_BIAS: the fix is applied: four reads of normal maps");
            Cow::Owned(changed)
        }
        Err(why) => {
            tracing::warn!(program = PROGRAM, why, "VICTORY_ROAD_NORMAL_BIAS: NOT applied");
            Cow::Borrowed(bytes)
        }
    }
}

/// The program's code with its four reads `n` levels softer.
fn soften(code: &mut [u8], n: f32) -> Result<(), &'static str> {
    if code.len() != CODE_LEN {
        return Err("the code's length is another");
    }
    if !START.known(code) || !READS.iter().all(|read| read.known(code)) {
        return Err("the code's words are others");
    }
    soften_known(code, n)
}

/// [`soften`] once the words are known to be the ones expected.
fn soften_known(code: &mut [u8], n: f32) -> Result<(), &'static str> {
    let start = START.words(code)?;
    let reads = [READS[0].words(code)?, READS[1].words(code)?, READS[2].words(code)?, READS[3].words(code)?];
    let mut put = |at: usize, words: &[u32]| {
        for (i, w) in words.iter().enumerate() {
            code[at + 4 * i..][..4].copy_from_slice(&w.to_le_bytes());
        }
    };
    let set = 0x7E00_02FF | FREE << 17; // v_mov_b32 v111, literal
    put(0, &[start[6], start[7], start[8], set, n.to_bits(), S_NOP, S_NOP, S_NOP, S_NOP]);
    for (read, words) in READS.iter().zip(reads) {
        put(read.at, &biased(words));
    }
    Ok(())
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn u64_at(b: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?)).ok()
}

/// A copy of `container` whose pixel program's code `edit` has changed in its
/// place and whose count of vector registers takes in [`FREE`].
fn with_code(container: &[u8], edit: impl FnOnce(&mut [u8]) -> Result<(), &'static str>) -> Result<Vec<u8>, &'static str> {
    with_program(container, FREE + 1, |code| edit(code).map(|()| Vec::new()))
}

/// Where an offset of the code is once words have been added to it: `added`
/// has the first byte that moved and by how many, for each place.
pub(crate) fn moved(added: &[(usize, usize)], at: usize) -> usize {
    at + added.iter().filter(|(first, _)| *first <= at).map(|(_, by)| by).sum::<usize>()
}

/// A copy of `container` whose pixel program's code `edit` has changed and
/// that has at least `registers` vector registers. The layout is
/// `victory_shader::native`'s. The packed code goes behind its part's data and
/// the part's index names it there, so nothing else in the container moves
/// but the parts after it. `edit` may make the code longer and says where
/// ([`moved`]): then the code goes behind the rest of its payload, the record
/// names it there, and the exports' places in it follow.
pub(crate) fn with_program(
    container: &[u8],
    registers: u32,
    edit: impl FnOnce(&mut Vec<u8>) -> Result<Vec<(usize, usize)>, &'static str>,
) -> Result<Vec<u8>, &'static str> {
    with_stage(container, PIXEL, registers, edit)
}

/// Where a pixel program's record is named in the native payload.
const PIXEL: usize = 0x30;

/// [`with_program`] for the program whose record is named at `stage` of the
/// payload. Only a pixel program's code may grow.
pub(crate) fn with_stage(
    container: &[u8],
    stage: usize,
    registers: u32,
    edit: impl FnOnce(&mut Vec<u8>) -> Result<Vec<(usize, usize)>, &'static str>,
) -> Result<Vec<u8>, &'static str> {
    const SHAPE: &str = "the container has another layout";
    let count = u32_at(container, 0x1C).ok_or(SHAPE)?;
    let part = (0..count)
        .filter_map(|i| u32_at(container, 0x20 + 4 * i))
        .find(|&at| container.get(at..at + 4) == Some(b"DXIL"))
        .ok_or(SHAPE)?;
    let len = u32_at(container, part + 4).ok_or(SHAPE)?;
    let data = container.get(part + 8..part + 8 + len).ok_or(SHAPE)?;
    if data.get(0x18..0x1C) != Some(b"XDAT") {
        return Err(SHAPE);
    }
    // The index's entry of the native code (kind 0x0d).
    let entry = (0..u32_at(data, 0x1C).ok_or(SHAPE)?.min(64))
        .map(|i| 0x24 + 12 * i)
        .find(|&at| u32_at(data, at) == Some(0x0D))
        .ok_or(SHAPE)?;
    let blob = u32_at(data, entry + 4)
        .zip(u32_at(data, entry + 8))
        .and_then(|(at, size)| data.get(at..at.checked_add(size)?))
        .filter(|b| b.starts_with(b"XBCH"))
        .ok_or(SHAPE)?;
    let (packed, unpacked) = u64_at(blob, 8).zip(u64_at(blob, 16)).ok_or(SHAPE)?;
    let stream = blob.get(0x18..).and_then(|b| b.get(..packed)).ok_or(SHAPE)?;
    let mut native = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(stream, unpacked.min(1 << 24)).map_err(|_| SHAPE)?;
    // Its payload, the program's record there, the code the record names.
    let payload = native.get_mut(0x10..).ok_or(SHAPE)?;
    let record = u64_at(payload, stage).ok_or(SHAPE)?;
    let (at, size) = u64_at(payload, record).zip(record.checked_add(8).and_then(|r| u64_at(payload, r))).ok_or(SHAPE)?;
    let place = at.checked_add(size).and_then(|end| payload.get_mut(at..end)).ok_or(SHAPE)?;
    let mut code = place.to_vec();
    let added = edit(&mut code)?;
    let longer = code.len() != size;
    if longer && stage != PIXEL {
        return Err("only a pixel program's code may grow");
    }
    if !longer {
        place.copy_from_slice(&code);
    }
    let had = u32_at(payload, record + 0x50).ok_or(SHAPE)? as u32;
    let registers = had & !0x3FF | (had & 0x3FF).max(registers);
    payload[record + 0x50..][..4].copy_from_slice(&registers.to_le_bytes());
    if longer {
        // The eight render targets' export patches: each its place in the code
        // in dwords (or none), then ten forms of ten dwords.
        for target in 0..8 {
            let slot = record + 0x54 + 0x14C + target * 404;
            let patch = u32_at(payload, slot).ok_or(SHAPE)?;
            if patch != u32::MAX as usize {
                payload[slot..slot + 4].copy_from_slice(&((moved(&added, patch * 4) / 4) as u32).to_le_bytes());
            }
        }
        let code_at = payload.len().next_multiple_of(8);
        payload[record..record + 8].copy_from_slice(&(code_at as u64).to_le_bytes());
        payload[record + 8..record + 16].copy_from_slice(&(code.len() as u64).to_le_bytes());
        native.resize(0x10 + code_at, 0);
        native.extend_from_slice(&code);
        let whole = (native.len() - 0x10) as u64;
        native[8..16].copy_from_slice(&whole.to_le_bytes());
    }

    let stream = miniz_oxide::deflate::compress_to_vec_zlib(&native, 6);
    let mut new = data.to_vec();
    new.resize(len.next_multiple_of(8), 0);
    let blob_at = new.len();
    new.extend_from_slice(&blob[..8]);
    new.extend_from_slice(&(stream.len() as u64).to_le_bytes());
    new.extend_from_slice(&(native.len() as u64).to_le_bytes());
    new.extend_from_slice(&stream);
    new.resize(new.len().next_multiple_of(8), 0);
    let blob_len = 0x18 + stream.len();
    new[entry + 4..][..4].copy_from_slice(&(blob_at as u32).to_le_bytes());
    new[entry + 8..][..4].copy_from_slice(&(blob_len as u32).to_le_bytes());

    let grown = new.len() - len;
    let mut out = container[..part + 4].to_vec();
    out.extend_from_slice(&(new.len() as u32).to_le_bytes());
    out.extend_from_slice(&new);
    out.extend_from_slice(&container[part + 8 + len..]);
    let total = u32_at(container, 0x18).ok_or(SHAPE)? + grown;
    out[0x18..0x1C].copy_from_slice(&(total as u32).to_le_bytes());
    for i in 0..count {
        let slot = 0x20 + 4 * i;
        let at = u32_at(container, slot).ok_or(SHAPE)?;
        if at > part {
            out[slot..slot + 4].copy_from_slice(&((at + grown) as u32).to_le_bytes());
        }
    }
    Ok(out)
}

/// Tests: an `image_sample` of three words, into registers from v`data` on,
/// at the addresses in `at`, of a texture in s[40:47] with a sampler in
/// s[48:51]; `dim` 1 is a flat texture, 5 an array of them. (Our own, for
/// programs made up here: the title's are not in the repository.)
#[cfg(test)]
pub(crate) fn made_up_sample(dmask: u32, dim: u32, data: u32, at: [u32; 3]) -> [u32; 3] {
    [0xF080_0002 | dmask << 8 | dim << 3, 12 << 21 | 10 << 16 | data << 8 | at[0], at[1] | at[2] << 8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_from_0_to_4_and_0_is_off() {
        for off in [None, Some(""), Some("0"), Some("0.0"), Some(" 0 ")] {
            assert_eq!(rule(off), Ok(None), "{off:?}");
        }
        assert_eq!(rule(Some("1")), Ok(Some(1.0)));
        assert_eq!(rule(Some("1.585")), Ok(Some(1.585)));
        for wrong in ["-1", "5", "on", "NaN", "inf"] {
            assert_eq!(rule(Some(wrong)), Err(()), "{wrong}");
        }
    }

    /// A made-up program with reads where the fix goes, three instructions of
    /// the start's nine words, `s_nop` elsewhere, `s_endpgm` last.
    fn code() -> Vec<u8> {
        let mut words = vec![S_NOP; CODE_LEN / 4];
        words[CODE_LEN / 4 - 1] = 0xBF81_0000;
        words[6..9].copy_from_slice(&[0xBE81_0302, 0xBE83_0304, 0xBE85_0306]); // s_mov_b32
        for (k, read) in (0..).zip(&READS) {
            words[read.at / 4..][..3].copy_from_slice(&made_up_sample(3, 1, 30 + 10 * k, [31 + 10 * k, 30 + 10 * k, 0]));
        }
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The four reads take v111 as their bias before the coordinates they had,
    /// and nothing else but the program's start changes.
    #[test]
    fn four_reads_take_the_bias_and_nothing_else_changes() {
        let (plain, mut soft) = (code(), code());
        soften_known(&mut soft, 1.0).unwrap();
        let text = |code: &[u8]| -> Vec<(usize, String)> {
            victory_shader::gfx10::decode(code).unwrap().iter().map(|i| (i.offset, i.text(false))).collect()
        };
        let (was, is) = (text(&plain), text(&soft));
        let from = |all: &[(usize, String)]| all.iter().filter(|(at, _)| *at >= 36).cloned().collect::<Vec<_>>();
        let changed: Vec<_> = from(&was).into_iter().zip(from(&is)).filter(|(a, b)| a != b).collect();
        assert_eq!(changed.iter().map(|(a, _)| a.0).collect::<Vec<_>>(), READS.map(|r| r.at));
        assert_eq!(changed[0].0.1, "image_sample v[30:31], [v31,v30], s[40:47], s[48:51] dmask:0x3 dim:SQ_RSRC_IMG_2D");
        assert_eq!(changed[0].1.1, "image_sample_b v[30:31], [v111,v31,v30], s[40:47], s[48:51] dmask:0x3 dim:SQ_RSRC_IMG_2D");
        // The program's start: its own three first, then the bias in every lane of the quads.
        let start: Vec<&str> = is.iter().take_while(|(at, _)| *at < 36).map(|(_, t)| t.as_str()).collect();
        assert_eq!(start[..3], was[6..9].iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>());
        assert_eq!(start[3], "v_mov_b32 v111, lit(0x3f800000)");
        assert!(start[4..].iter().all(|t| t.starts_with("s_nop")) && start.len() == 8);
    }

    #[test]
    fn other_code_is_left_alone() {
        assert!(soften(&mut code()[4..], 1.0).is_err());
        let mut other = code();
        let before = other.clone();
        assert!(soften(&mut other, 1.0).is_err(), "a made-up program is not the title's");
        assert_eq!(other, before);
        assert!(soften_known(&mut other[..CODE_LEN / 2], 1.0).is_err(), "no place there");
        let bytes = b"any other program";
        assert!(matches!(container(bytes, &blake3::hash(bytes)), Cow::Borrowed(_)));
        assert!(with_code(bytes, |_| Ok(())).is_err());
    }

    /// A place is known by its words, all of them and in their order, where it is.
    #[test]
    fn a_place_is_known_by_its_words() {
        let code: Vec<u8> = [1u32, 2, 3, 4].iter().flat_map(|w| w.to_le_bytes()).collect();
        let hash = blake3::hash(&code[4..12]);
        let place = |at| Place::<2>::new(at, u64::from_be_bytes(hash.as_bytes()[..8].try_into().unwrap()));
        assert!(place(4).known(&code) && place(4).words(&code) == Ok([2, 3]));
        assert!([0, 8, 12, 16, usize::MAX].iter().all(|&at| !place(at).known(&code)));
        assert!(place(12).words(&code).is_err() && place(usize::MAX).words(&code).is_err());
        for bit in 32..96 {
            let mut other = code.clone();
            other[bit / 8] ^= 1 << (bit % 8);
            assert!(!place(4).known(&other), "bit {bit}");
        }
    }

    /// The title's own program (`VICTORY_TEST_MESH_DIR`, a folder of dumps with
    /// `<hash>.pixel.cdxil`): its changed container still parses, everything the
    /// translator reads of it but the code and the register count is the same,
    /// and both translate. With `VICTORY_TEST_DUMP_DIR` both translations and
    /// the changed containers are written there, to be compared.
    #[test]
    #[ignore = "needs VICTORY_TEST_MESH_DIR"]
    fn the_titles_program_translates_with_four_softer_reads() {
        let Some(dir) = std::env::var_os("VICTORY_TEST_MESH_DIR") else { return };
        let bytes = std::fs::read(std::path::Path::new(&dir).join(format!("{PROGRAM}.pixel.cdxil"))).expect("the program's dump");
        assert!(blake3::hash(&bytes).to_hex().starts_with(PROGRAM));
        let native = |bytes: &[u8]| {
            let c = victory_shader::Container::parse(bytes).unwrap();
            let kinds: Vec<_> = c.parts.iter().map(|p| p.fourcc).collect();
            let others: Vec<Vec<u8>> = c.parts.iter().filter(|p| p.fourcc != victory_shader::FourCC::DXIL).map(|p| p.data.to_vec()).collect();
            let mut all = victory_shader::native_programs(c.part(victory_shader::FourCC::DXIL).unwrap().data).unwrap();
            assert_eq!(all.len(), 1);
            (kinds, others, all.remove(0))
        };
        let options = crate::shader_cache::runtime_options();
        // As a run translates it: with what the switches say of a container by its own hash.
        let translate = |bytes: &[u8]| crate::shader_cache::host_shader_with(bytes, options).0.expect("translates");
        let (kinds, others, was) = native(&bytes);
        let plain = translate(&bytes);
        // One bit another at any of the places, and it is left alone.
        for at in [START.at].into_iter().chain(READS.map(|r| r.at)) {
            let mut other = was.code.clone();
            other[at + 7] ^= 1;
            let before = other.clone();
            assert!(soften(&mut other, 1.0).is_err() && other == before, "{at:#x}");
        }
        let out = std::env::var_os("VICTORY_TEST_DUMP_DIR").map(std::path::PathBuf::from);
        let dump = |name: &str, dxil: &[u8]| {
            if let Some(out) = &out {
                std::fs::write(out.join(name), dxil).expect("written");
            }
        };
        dump("plain.dxil", &plain.dxil);
        for n in [1.0f32, 1.585, 2.0] {
            let changed = with_code(&bytes, |code| soften(code, n)).unwrap();
            let (k, o, mut is) = native(&changed);
            assert_eq!((&k, &o), (&kinds, &others));
            let mut code = was.code.clone();
            soften(&mut code, n).unwrap();
            assert!(is.code == code, "the code is the edited one");
            assert_eq!((is.vgprs, was.vgprs), (112, 111));
            (is.code, is.vgprs) = (was.code.clone(), was.vgprs);
            assert_eq!(is, was, "nothing else of the program changed");
            let soft = translate(&changed);
            assert_ne!(soft.dxil, plain.dxil);
            assert_eq!(soft.user_data, plain.user_data);
            dump(&format!("soft-{n}.dxil"), &soft.dxil);
            dump(&format!("soft-{n}.cdxil"), &changed);
            println!("n {n}: container {} -> {} bytes, translation {} -> {} bytes", bytes.len(), changed.len(), plain.dxil.len(), soft.dxil.len());
        }
    }
}
