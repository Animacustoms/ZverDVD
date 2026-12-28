//! macOS port: the title's own code that writes descriptor records into its
//! shader-visible heap tells the layer which slots it wrote
//! (`VICTORY_HEAP_REPORTS`, read in `victory-gpu`'s `descriptor::reports`;
//! off unless asked for). From avatarmanz 9997d255 ("renderer port 2"): the
//! sites, their bytes and the code they jump to are that fork's.
//!
//! What the title does (Grand Theft Auto VI 1.0.2.1, b99f876b...): each
//! draw's and each dispatch's descriptor tables are taken from its frame
//! allocator, whose memory is the placed shader-visible view heap, and
//! filled by two functions, +0x4d9efd0 (graphics) and +0x4eec8e0 (compute),
//! three loops each, one record at a time: the slot's byte offset in the
//! table is masked, the record's 32 bytes are loaded and stored there by one
//! instruction each. The fork found them from the write faults they take and says a
//! search of all of the code for that instruction shape finds these six
//! stores and no other.
//!
//! Each store becomes a jump to code of ours that does the store, then, if
//! its address lies in the heap `victory-gpu` names in its cells, sets the
//! slot's byte in a map of slots and its 128 slots' byte in a map of
//! chunks, and jumps back. The flags are clobbered: at every site the next
//! instructions are a `movzx` and a `cmp`, which sets them before any use
//! (part of the bytes checked). Every register is put back.
//!
//! What it costs a store here: the store itself, unchanged (the same
//! instruction at another address: it faults on a guarded heap page as it
//! did, and is resumed as it was), two jumps and twenty plain
//! instructions; no call, no lock. The code touches the stack (three
//! pushes), the cells and the two maps, which are committed memory of
//! ours: nothing in it can raise an exception that the store did not.
//!
//! All six windows are compared with the bytes expected before anything
//! is written; if one differs (another build of the title, or a store
//! already patched by `VICTORY_PATCH_MASKED=<rva>`) none is patched and
//! the reason is returned.
//!
//! Only offsets and hashes of the build are stored here
//! (docs/asset-policy.md): the store that our code repeats is taken from the
//! image, once the hash says that its window is the known one.

use crate::title_code::Code;

/// The switch (its forms are `victory-gpu`'s).
pub const SWITCH: &str = "VICTORY_HEAP_REPORTS";

/// The cells the code reads, `#[repr(C)]` in `victory-gpu`
/// (`descriptor::reports::Marks`): the heap's first byte, its length in
/// bytes (0: none, nothing is marked), the map of slots (a byte each), the
/// map of chunks (a byte for 128 slots).
pub const MARKS_LEN: usize = 32;

/// A store of the title's to hook: the window around it (from the offset's
/// mask to the comparison that sets the flags), the store's offset in the
/// window and its length.
pub struct Site {
    pub window: Code,
    pub store: usize,
    pub len: usize,
}

/// The six record stores of the table fillers (image offsets).
pub const SITES: [Site; 6] = [
    // +0x4d9efd0, its three loops.
    Site { window: Code { at: 0x4d9f04f, len: 21, hash: "41d6f591bbddaa24" }, store: 10, len: 5 },
    Site { window: Code { at: 0x4d9f10d, len: 22, hash: "44979624e469c401" }, store: 10, len: 5 },
    Site { window: Code { at: 0x4d9f19c, len: 26, hash: "30f1290e6342125d" }, store: 12, len: 6 },
    // +0x4eec8e0, its three loops.
    Site { window: Code { at: 0x4eec95d, len: 23, hash: "4c0037f090c87348" }, store: 11, len: 6 },
    Site { window: Code { at: 0x4eeca08, len: 22, hash: "4eda30400962feda" }, store: 10, len: 6 },
    Site { window: Code { at: 0x4eeca82, len: 24, hash: "b1f5b86c9b4bfecc" }, store: 11, len: 6 },
];

/// `lea rax, [base+index]` for a `vmovups [base+index], ymm0` (VEX, ModRM
/// 04h with a SIB byte, no displacement, the stack pointer not its base):
/// `None` for another form.
fn lea_of(store: &[u8]) -> Option<[u8; 4]> {
    let (x, b, op_at) = match *store.first()? {
        0xc5 => (false, false, 2),
        0xc4 => {
            let p = *store.get(1)?;
            if p & 0x1f != 1 {
                return None;
            }
            (p & 0x40 == 0, p & 0x20 == 0, 3)
        }
        _ => return None,
    };
    let (op, modrm, sib) = (*store.get(op_at)?, *store.get(op_at + 1)?, *store.get(op_at + 2)?);
    if op != 0x11 || modrm != 0x04 || store.len() != op_at + 3 {
        return None;
    }
    // No base (mode 0, base 101), or the stack pointer as base, or rsp as index (none).
    if sib & 7 == 5 || (sib & 7 == 4 && !b) || (sib >> 3 & 7 == 4 && !x) {
        return None;
    }
    Some([0x48 | u8::from(x) << 1 | u8::from(b), 0x8d, 0x04, sib])
}

/// The code at `to` for the store `store` at `at`: the store, the marks,
/// back to `at + store.len()`. `None` for a store of another form, or with
/// the way back out of a jump's reach.
fn stub(store: &[u8], at: u64, to: u64, marks: u64) -> Option<Vec<u8>> {
    let lea = lea_of(store)?;
    let mut out = store.to_vec();
    out.push(0x50); // push rax
    out.extend(lea); // lea rax, [base+index]
    out.extend([0x52, 0x51]); // push rdx ; push rcx
    out.extend([0x48, 0xba]); // mov rdx, marks
    out.extend(marks.to_le_bytes());
    out.extend([0x48, 0x2b, 0x02]); // sub rax, [rdx]
    out.extend([0x48, 0x3b, 0x42, 0x08]); // cmp rax, [rdx+8]
    out.extend([0x73, 0x18]); // jae past the marks
    let marking = out.len();
    out.extend([0x48, 0xc1, 0xe8, 0x05]); // shr rax, 5: the slot
    out.extend([0x48, 0x8b, 0x4a, 0x10]); // mov rcx, [rdx+16]
    out.extend([0xc6, 0x04, 0x01, 0x01]); // mov byte [rcx+rax], 1
    out.extend([0x48, 0xc1, 0xe8, 0x07]); // shr rax, 7: the chunk
    out.extend([0x48, 0x8b, 0x4a, 0x18]); // mov rcx, [rdx+24]
    out.extend([0xc6, 0x04, 0x01, 0x01]); // mov byte [rcx+rax], 1
    debug_assert_eq!(out.len() - marking, 0x18, "what the jae jumps over");
    out.extend([0x59, 0x5a, 0x58]); // pop rcx ; pop rdx ; pop rax
    let back = at as i64 + store.len() as i64;
    let next = to as i64 + out.len() as i64 + 5;
    out.push(0xe9); // jmp back
    out.extend(i32::try_from(back - next).ok()?.to_le_bytes());
    Some(out)
}

/// Why the stores were not patched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A window lies outside the image.
    Outside,
    /// The bytes at the window with this image offset are not the ones
    /// expected: another build, or already patched.
    Differs(usize),
    /// No memory for the code within a jump's reach of the title's.
    NoRoom,
    /// A store is not of the form the code is written for.
    Form(usize),
    /// The title's code could not be made writable.
    Protected,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Outside => write!(f, "not the build it was written for (the image is too small)"),
            Refused::Differs(at) => write!(f, "not the build it was written for (bytes differ at +{at:#x})"),
            Refused::NoRoom => write!(f, "no memory near the image for the code"),
            Refused::Form(at) => write!(f, "the store at +{at:#x} is not of the expected form, or out of reach"),
            Refused::Protected => write!(f, "the title's code could not be made writable"),
        }
    }
}

/// Hooks every one of `sites` in the image of `size` bytes at `base`, or
/// none: the code reads the cells at `marks` ([`MARKS_LEN`] bytes). How
/// many were hooked.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet; `marks` stays
/// valid for as long as the image runs.
#[cfg(windows)]
pub unsafe fn apply(base: usize, size: usize, marks: usize, sites: &[Site]) -> Result<usize, Refused> {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc,
        VirtualProtect,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // Every window first: nothing is written unless all are as expected.
    let mut stores: Vec<Vec<u8>> = Vec::with_capacity(sites.len());
    for site in sites {
        if site.window.at.checked_add(site.window.len).is_none_or(|end| end > size)
            || site.store + site.len > site.window.len
        {
            return Err(Refused::Outside);
        }
        // SAFETY: inside the mapped image (checked above).
        let Some(window) = (unsafe { site.window.bytes_in(base) }) else {
            return Err(Refused::Differs(site.window.at));
        };
        stores.push(window[site.store..site.store + site.len].to_vec());
    }
    // One page of code within reach of a rel32 jump: below the image, as
    // the other patches' code; above it if nothing is free below (an image
    // mapped low, as a test's is).
    const PAGE: usize = 0x1000;
    let above = (base + size).next_multiple_of(1 << 20);
    let wants = (1..2048usize)
        .filter_map(|step| base.checked_sub(step << 20))
        .chain((0..2048usize).filter_map(|step| above.checked_add(step << 20)).take_while(|want| want - base < 1 << 31));
    let mut page = std::ptr::null_mut();
    for want in wants {
        // SAFETY: a plain reservation at a hint; failure returns null.
        page = unsafe { VirtualAlloc(want as *const _, PAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        if !page.is_null() {
            break;
        }
    }
    if page.is_null() {
        return Err(Refused::NoRoom);
    }
    // The code of every store, then the jumps to it.
    let mut code: Vec<u8> = Vec::new();
    let mut jumps: Vec<(usize, Vec<u8>)> = Vec::new();
    for (site, store) in sites.iter().zip(&stores) {
        let at = base + site.window.at + site.store;
        let to = page as usize + code.len();
        let (Some(body), Some(jump)) =
            (stub(store, at as u64, to as u64, marks as u64), crate::masked::jump(at as u64, site.len, to as u64))
        else {
            return Err(Refused::Form(site.window.at + site.store));
        };
        code.extend(body);
        code.resize(code.len().next_multiple_of(16), 0xcc);
        jumps.push((at, jump));
    }
    if code.len() > PAGE {
        return Err(Refused::NoRoom);
    }
    let mut old = 0;
    // SAFETY: our page holds the code and is made executable before a jump
    // leads to it; each site is the title's store, made writable for the
    // write and put back, before any title thread runs.
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast::<u8>(), code.len());
        VirtualProtect(page, PAGE, PAGE_EXECUTE_READ, &mut old);
        // Writable first, all of them: none is patched if one cannot be.
        for (at, jump) in &jumps {
            if VirtualProtect(*at as *const _, jump.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
                return Err(Refused::Protected);
            }
            VirtualProtect(*at as *const _, jump.len(), old, &mut old);
        }
        for (at, jump) in &jumps {
            if VirtualProtect(*at as *const _, jump.len(), PAGE_EXECUTE_READWRITE, &mut old) != 0 {
                std::ptr::copy_nonoverlapping(jump.as_ptr(), *at as *mut u8, jump.len());
                VirtualProtect(*at as *const _, jump.len(), old, &mut old);
            }
        }
        FlushInstructionCache(GetCurrentProcess(), std::ptr::null(), 0);
    }
    Ok(jumps.len())
}

/// The six windows in an image's code (`VICTORY_TEST_TITLE_IMAGE`): those and no other, of the shape our code is written
/// for, and each hooked in a copy does what it did and marks its slot. For the test of all guards
/// ([`crate::title_guards`]).
#[cfg(all(test, windows))]
pub(crate) fn known_in<'a>(code: impl Fn(usize, usize) -> &'a [u8]) {
    for site in &SITES {
        let bytes = code(site.window.at, site.window.len);
        site.window.is_only(bytes);
        tests::has_the_shape(site, bytes);
        tests::stores_and_marks(site, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window of our own that does what the title's do, with other registers, another mask and another byte compared:
    /// `base` holds the offset, `index` the table, `record` the record; `rdx` and `ecx` are read at the end.
    fn window(at: usize, base: u8, index: u8, record: u8) -> (Site, Vec<u8>) {
        let mut w = Vec::new();
        // and base, 3FE0h
        if base > 7 {
            w.push(0x41);
        }
        w.extend([0x81, 0xe0 | base & 7]);
        w.extend(0x3fe0u32.to_le_bytes());
        // vmovups ymm0, [record]
        if record > 7 {
            w.extend([0xc4, 0xc1, 0x7c, 0x10, record & 7]);
        } else {
            w.extend([0xc5, 0xfc, 0x10, record]);
        }
        // vmovups [base+index], ymm0
        let store = w.len();
        let sib = (index & 7) << 3 | base & 7;
        if base > 7 || index > 7 {
            w.extend([0xc4, 0x81 | u8::from(index < 8) << 6 | u8::from(base < 8) << 5, 0x7c, 0x11, 0x04, sib]);
        } else {
            w.extend([0xc5, 0xfc, 0x11, 0x04, sib]);
        }
        let len = w.len() - store;
        w.extend([0x0f, 0xb6, 0x42, 0x13]); // movzx eax, byte [rdx+13h]
        w.extend([0x39, 0xc1]); // cmp ecx, eax
        (Site { window: Code::of(at, &w), store, len }, w)
    }

    /// One of each form of the store: neither register, the base, the index, both of the upper eight.
    fn ours() -> [(Site, Vec<u8>); 4] {
        [window(0x1000, 7, 6, 1), window(0x2000, 11, 6, 0), window(0x3000, 1, 9, 8), window(0x4000, 10, 9, 1)]
    }

    /// The window starts with the mask that makes the offset a slot's, the store follows the record's load, and a movzx
    /// and the cmp that sets the flags follow the store, which has room for the jump.
    pub(super) fn has_the_shape(site: &Site, bytes: &[u8]) {
        assert!(lea_of(&bytes[site.store..site.store + site.len]).is_some());
        let rex = usize::from(bytes[0] == 0x41);
        let mask = u32::from_le_bytes(bytes[rex + 2..rex + 6].try_into().unwrap());
        assert_eq!((bytes[rex], mask & 0x1f, mask >> 16), (0x81, 0, 0));
        let after = &bytes[site.store + site.len..];
        let movzx = usize::from(after[0] != 0x0f);
        assert_eq!(&after[movzx..movzx + 2], &[0x0f, 0xb6]);
        assert_eq!(after[after.len() - 2], 0x39, "cmp");
        assert!(site.len >= 5);
    }

    #[test]
    fn the_sites_lea_their_stores_address() {
        let ours = ours();
        let leas = ours.each_ref().map(|(s, bytes)| lea_of(&bytes[s.store..s.store + s.len]).unwrap());
        assert_eq!(leas[0], [0x48, 0x8d, 0x04, 0x37]); // lea rax, [rdi+rsi]
        assert_eq!(leas[1], [0x49, 0x8d, 0x04, 0x33]); // [r11+rsi]
        assert_eq!(leas[2], [0x4a, 0x8d, 0x04, 0x09]); // [rcx+r9]
        assert_eq!(leas[3], [0x4b, 0x8d, 0x04, 0x0a]); // [r10+r9]
        for (site, bytes) in &ours {
            has_the_shape(site, bytes);
            site.window.is_only(bytes);
        }
        // Every site's store and its room lie in its window.
        assert!(SITES.iter().all(|s| s.len >= 5 && s.store + s.len < s.window.len && s.window.hash.len() == 16));
        // A store with a displacement, of the stack, of another kind: not taken.
        assert!(lea_of(&[0xc5, 0xfc, 0x11, 0x44, 0x31, 0x08]).is_none());
        assert!(lea_of(&[0xc5, 0xfc, 0x11, 0x04, 0x24]).is_none());
        assert!(lea_of(&[0xc5, 0xfc, 0x10, 0x04, 0x31]).is_none());
    }

    /// The code for each store: the store's own bytes first, the cells'
    /// address, pushes and pops that pair up, and a jump that lands right
    /// behind the store; out of a jump's reach there is none.
    #[test]
    fn the_code_does_the_store_first_and_comes_back_behind_it() {
        for (s, bytes) in &ours() {
            let store = &bytes[s.store..s.store + s.len];
            let (at, to, marks) = (0x1_4000_0000u64 + s.window.at as u64, 0x1_3ff0_0040u64, 0x7ff6_1234_5678u64);
            let code = stub(store, at, to, marks).expect("the store's form");
            assert_eq!(&code[..s.len], store, "the store itself, unchanged");
            assert_eq!(code[s.len], 0x50, "then rax is saved");
            let cells = code.windows(10).position(|w| w[..2] == [0x48, 0xba]).expect("mov rdx, marks");
            assert_eq!(code[cells + 2..cells + 10], marks.to_le_bytes());
            assert_eq!(code[code.len() - 8..code.len() - 5], [0x59, 0x5a, 0x58], "rcx, rdx, rax are put back");
            let rel = i32::from_le_bytes(code[code.len() - 4..].try_into().unwrap());
            assert_eq!(code[code.len() - 5], 0xe9);
            assert_eq!((to + code.len() as u64).wrapping_add_signed(i64::from(rel)), at + s.len as u64);
            // The jump past the marks lands on the pops.
            let jae = code.windows(2).position(|w| w == [0x73, 0x18]).expect("jae");
            assert_eq!(jae + 2 + 0x18, code.len() - 8);
            assert!(code.len() <= 80, "{} bytes", code.len());
            assert!(stub(store, at, at + (3 << 30), marks).is_none(), "out of reach");
        }
    }

    /// The cells `victory-gpu` keeps, for a test.
    #[cfg(windows)]
    #[repr(C)]
    struct Marks {
        start: u64,
        len: u64,
        slots: *mut u8,
        chunks: *mut u8,
    }

    #[cfg(windows)]
    #[test]
    fn a_hooked_site_stores_and_marks_its_slot() {
        for (site, bytes) in &ours() {
            stores_and_marks(site, bytes);
        }
    }

    /// The site's window in code of a test's, twice, one copy hooked, both
    /// run (under Wine: by Rosetta): the record is stored as before, the
    /// registers the window leaves are the same, and the slot and its chunk
    /// are marked when the table is in the heap, not otherwise. (The
    /// fork's test, with this line's `apply`.)
    #[cfg(windows)]
    pub(super) fn stores_and_marks(site: &Site, bytes: &[u8]) {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        // mov to, from (64 bits)
        let mov = |to: u8, from: u8| [0x48 | (from >> 3) << 2 | (to >> 3), 0x89, 0xc0 | (from & 7) << 3 | (to & 7)];
        let store = &bytes[site.store..site.store + site.len];
        let lea = lea_of(store).unwrap();
        let base = lea[3] & 7 | (lea[0] & 1) << 3;
        let index = lea[3] >> 3 & 7 | (lea[0] & 2) << 2;
        let load_at = site.store - if bytes[site.store - 5] == 0xc4 { 5 } else { 4 };
        let load = &bytes[load_at..site.store];
        let load_reg = if load[0] == 0xc4 { load[4] & 7 | 8 } else { load[3] & 7 };
        // fn(offset: rcx, table: rdx, record: r8, scratch: r9) -> rax:
        // the store's address as the window leaves its registers.
        let mut code: Vec<u8> = vec![0x56, 0x57, 0x53]; // push rsi ; push rdi ; push rbx
        code.extend(mov(11, 1)); // r11 = offset
        code.extend(mov(3, 2)); // rbx = table
        code.extend(mov(6, 8)); // rsi = record
        for scratch in [7, 10, 2] {
            code.extend(mov(scratch, 9)); // rdi, r10, rdx: what the movzx reads
        }
        // The window's `and` masks the offset's register; the table is in
        // the other. (The record first: rsi may be one of them.)
        let rex = usize::from(bytes[0] == 0x41);
        let offset = bytes[rex + 1] & 7 | if rex == 1 { 8 } else { 0 };
        assert!(offset == base || offset == index);
        let table = if offset == base { index } else { base };
        code.extend(mov(load_reg, 6));
        code.extend(mov(table, 3));
        code.extend(mov(offset, 11));
        let at = code.len();
        code.extend(bytes);
        code.extend(lea); // lea rax, [base+index]
        code.extend([0x5b, 0x5f, 0x5e]); // pop rbx ; pop rdi ; pop rsi
        code.extend([0xc5, 0xf8, 0x77, 0xc3]); // vzeroupper ; ret
        type F = unsafe extern "system" fn(u64, *mut u8, *const u8, *mut u8) -> u64;
        // SAFETY: fresh memory for code and data, one copy changed before it runs.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(place, 0);
            let (plain, hooked) = (place + 0x100 - at, place + 0x1100 - at);
            std::ptr::copy_nonoverlapping(code.as_ptr(), plain as *mut u8, code.len());
            std::ptr::copy_nonoverlapping(code.as_ptr(), hooked as *mut u8, code.len());
            let heap = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            let scratch = [0u8; 64];
            let (mut slots, mut chunks) = (vec![0u8; 0x8000 / 32], vec![0u8; 0x8000 / 32 / 128]);
            let marks = Box::new(Marks { start: heap as u64 + 0x2000, len: 0x8000, slots: slots.as_mut_ptr(), chunks: chunks.as_mut_ptr() });
            let mine = [Site { window: Code { at: 0x1100, ..site.window }, ..*site }];
            assert_eq!(apply(place, 0x10000, &raw const *marks as usize, &mine), Ok(1));
            assert_eq!(*((place + 0x1100 + site.store) as *const u8), 0xe9);
            let (plain, hooked): (F, F) = (std::mem::transmute(plain), std::mem::transmute(hooked));
            let record: [u8; 32] = std::array::from_fn(|k| k as u8 ^ 0x5a);
            // In the heap: slot 0x40 + 3 of its start.
            let table = heap.add(0x2000 + 0x40 * 32);
            let first = plain(0x60 | 0x8000_0000, table.add(0x4000), record.as_ptr(), scratch.as_ptr().cast_mut());
            let second = hooked(0x60 | 0x8000_0000, table, record.as_ptr(), scratch.as_ptr().cast_mut());
            assert_eq!(first.wrapping_sub(0x4000), second, "the registers the window leaves");
            assert_eq!(std::slice::from_raw_parts(table.add(0x60), 32), &record);
            assert_eq!(std::slice::from_raw_parts(table.add(0x4060), 32), &record);
            let slot = 0x40 + 3;
            assert_eq!(slots[slot], 1);
            assert_eq!(slots.iter().filter(|&&b| b != 0).count(), 1);
            assert_eq!(chunks[slot / 128], 1);
            // Before the heap, and past it: stored, not marked.
            slots.fill(0);
            chunks.fill(0);
            for outside in [heap.add(0x1000), heap.add(0x2000 + 0x8000)] {
                hooked(0x20, outside, record.as_ptr(), scratch.as_ptr().cast_mut());
                assert_eq!(std::slice::from_raw_parts(outside.add(0x20), 32), &record);
                assert!(slots.iter().chain(&chunks).all(|&b| b == 0));
            }
            // No heap named (length 0): stored, not marked.
            let none = Box::new(Marks { start: 0, len: 0, slots: std::ptr::null_mut(), chunks: std::ptr::null_mut() });
            let copy = place + 0x2100 - at;
            std::ptr::copy_nonoverlapping(code.as_ptr(), copy as *mut u8, code.len());
            assert_eq!(apply(place, 0x10000, &raw const *none as usize, &[Site { window: Code { at: 0x2100, ..site.window }, ..*site }]), Ok(1));
            let unnamed: F = std::mem::transmute(copy);
            unnamed(0x40, table, record.as_ptr(), scratch.as_ptr().cast_mut());
            assert_eq!(std::slice::from_raw_parts(table.add(0x40), 32), &record);
            drop((marks, none));
        }
    }

    /// One window that differs: nothing is written anywhere.
    #[cfg(windows)]
    #[test]
    fn other_bytes_leave_every_store_alone() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        // SAFETY: fresh memory of our own.
        unsafe {
            let place = VirtualAlloc(std::ptr::null(), 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
            let ((one, good), (two, other)) = (window(0x100, 7, 6, 1), window(0x200, 10, 9, 1));
            std::ptr::copy_nonoverlapping(good.as_ptr(), place.add(0x100), good.len());
            let mine = [one, two];
            // Any byte of it, the store's and those around it.
            for i in 0..other.len() {
                let mut bad = other.clone();
                bad[i] ^= 0x10;
                std::ptr::copy_nonoverlapping(bad.as_ptr(), place.add(0x200), bad.len());
                assert_eq!(apply(place as usize, 0x10000, 0, &mine), Err(Refused::Differs(0x200)), "byte {i}");
                assert_eq!(std::slice::from_raw_parts(place.add(0x100), good.len()), &good[..], "the good one is not patched");
                assert_eq!(std::slice::from_raw_parts(place.add(0x200), bad.len()), &bad[..]);
            }
            let outside = [Site { window: Code { at: 0xfff0, ..mine[0].window }, ..mine[0] }];
            assert_eq!(apply(place as usize, 0x10000, 0, &outside), Err(Refused::Outside));
        }
    }
}
