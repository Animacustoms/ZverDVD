//! Tests: places of the title's known by a hash ([`Code`]), looked at in the user's own copy of its image
//! (`VICTORY_TEST_TITLE_IMAGE`).

use victory_loader::title_code::Code;

/// What a test's own `bytes` at `at` are known by.
pub(crate) fn of(at: usize, bytes: &[u8]) -> Code {
    Code { at, len: bytes.len(), hash: Box::leak(blake3::hash(bytes).to_hex()[..16].to_owned().into_boxed_str()) }
}

/// The bytes of `code` in the image, which are that code; with any one of them another, one left out or one more they are
/// not. `None`, and said, without an image.
pub(crate) fn known(what: &str, code: &Code) -> Option<Vec<u8>> {
    let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty()) else {
        println!("SKIPPED {what}: VICTORY_TEST_TITLE_IMAGE names no image");
        return None;
    };
    let file = std::fs::read(path).expect("the image");
    let info = victory_pe::ImageInfo::parse(&file).expect("a PE image");
    let from = info.rva_to_file_offset(code.at as u32).expect("a section") as usize;
    let bytes = file[from..from + code.len].to_vec();
    is_only(code, &bytes);
    Some(bytes)
}

fn is_only(code: &Code, bytes: &[u8]) {
    assert!(code.is(bytes), "{:#x}: other bytes", code.at);
    for i in 0..bytes.len() {
        let mut other = bytes.to_vec();
        other[i] ^= 1;
        assert!(!code.is(&other), "{:#x}: byte {i} is not looked at", code.at);
    }
    assert!(!code.is(&bytes[1..]) && !code.is(&bytes[..bytes.len() - 1]) && !code.is(&[bytes, &[0xcc]].concat()));
}

#[test]
fn a_place_is_only_its_own_bytes() {
    let ours: Vec<u8> = (0..17).map(|i| 0xc3 ^ i).collect();
    is_only(&of(0x1000, &ours), &ours);
}
