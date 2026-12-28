//! Four busy places of the title's own code, rewritten where they stand
//! (`VICTORY_HOT_CODE`; off unless asked).
//!
//! `1` rewrites `jobs`, `stream` and `prefetch`; a list
//! (`lock,jobs,stream,prefetch`) those named; unset, empty or `0` none.
//! `lock` has to be named: under Rosetta and Wine it is the worse of the two
//! wherever threads do not queue all the time (`title_tests`, measured on an
//! M1 Max).
//!
//! - `lock` (the critical section's lock, +0x4b40): while it spins on a lock
//!   another thread has, the title repeats a locked exchange, which takes
//!   the lock's cache line for this core alone every time. Here it reads,
//!   and exchanges only when it has read a free lock.
//! - `jobs` (the pop of the 2,048-slot job queue, +0x4d9da60): a `pause`
//!   before it looks again after another thread was first.
//! - `stream` (the mark of a streamed object, +0x4d9edf0): the locked `or`
//!   only where the bit is not set yet.
//! - `prefetch` (the claim loop of the draw buckets, +0x4eea9a0): the record
//!   two further on is prefetched.
//!
//! From WinMac e1daf9f and bcec7a6 (`crates/winmac-loader/src/hot_code.rs`,
//! sahib453, GPL-3.0-or-later like this crate; "adapted from earlier
//! GPL-3.0-or-later projects" there). On an M5 Pro its author saw no gain in
//! frames a second; on an M1 nobody has measured it in the game.
//!
//! What differs here:
//!
//! - The lock's spin fits into the title's own bytes: no page of ours and
//!   no jumps there and back, which every uncontended lock would pay for, and
//!   a stack walk through it finds the function's own unwind data. WinMac's
//!   cap of 1,024 spins is left out: the title's own count stays (1,000 for
//!   the locks whose set-up was read), times a factor of ours.
//! - The streaming mark keeps the full barrier of the title's locked `or`.
//! - The queue's pop reads the position again after a `pause` in both cases;
//!   WinMac goes on with the position from before the `pause`.
//! - None of the title's code is stored here (docs/asset-policy.md): each
//!   place is known by the BLAKE3 of its bytes, all of them compared before
//!   one is written, and only what we write is spelled out.
//!
//! Written to the mapped image before any title thread runs. Each place
//! stands alone: one whose bytes are others is left as it is, and a start-up
//! line for each says which it was.

/// The switch: `1`, or a list of [`PLACES`]' names.
pub const SWITCH: &str = "VICTORY_HOT_CODE";

/// The place that `1` leaves out.
const BY_NAME_ONLY: &str = "lock";

/// How the BLAKE3 (hex) of the executable the offsets are for starts.
const BUILD: &str = "b99f876b74d4a77f";

/// A stretch of the title's code and what is made of it.
struct Place {
    name: &'static str,
    rva: usize,
    len: usize,
    /// How the BLAKE3 (hex) of its `len` bytes starts, as the title has them.
    hash: &'static str,
    /// Makes ours of the title's bytes.
    rewrite: fn(&mut [u8]),
    /// What the start-up line says of it.
    does: &'static str,
}

const PLACES: [Place; 4] = [
    // From behind the read of the thread's block (which `crate::tls`
    // rewrites) to the function's end.
    Place {
        name: "lock",
        rva: 0x4b67,
        len: 162,
        hash: "6e110833dcd71c1a4fa3021407c7956e",
        rewrite: lock,
        does: "a thread that spins on a lock reads it, and exchanges only when it is free",
    },
    Place {
        name: "jobs",
        rva: 0x4d9_da60,
        len: 80,
        hash: "6cb0cfb4cb9736094d7af13488ec30da",
        rewrite: jobs,
        does: "the job queue's pop pauses before it looks again",
    },
    Place {
        name: "stream",
        rva: 0x4d9_edf0,
        len: 96,
        hash: "c3c8c94dc718b100c53d7b577a05f3e3",
        rewrite: stream,
        does: "a streaming mark that is set already is not written again",
    },
    Place {
        name: "prefetch",
        rva: 0x4ee_a9a0,
        len: 205,
        hash: "45f47cb8dab55d69db4cbedb32a0707c",
        rewrite: prefetch,
        does: "the draw buckets' claim loop prefetches the record two further on",
    },
];

/// The lock's spin phase and the slow wait's first instruction, which loads
/// R14 with the word of a free lock (+0x4b8a to +0x4bb5): ours has it there
/// from the start.
///
/// In: RSI the lock (its first word is `owner << 32 | the holder and those
/// that wait`, with an owner of -1 for none), R15 that word for this thread,
/// EBP how often to spin, 0 for not at all. Out, to the slow wait (+0x4bb5,
/// where its own loop comes back to as well): R14 as said, RSI, RDI, RBX, R15
/// as they came in; it reads no other register before it writes it. Out, to
/// "taken" (+0x4bdf): it reads RSI alone. The flags are read at neither. The
/// title's own spin calls a function that is `pause; ret`.
///
/// The lock is taken by the title's own exchange, free word to our word, so
/// who owns it, how often, and who waits stay as they were; a thread that
/// waits in the slow wait has made the word another than the free one, and
/// is not overtaken here either.
///
/// The title's count is taken times [`SPIN_EIGHTHS`] / 8. The loop goes on
/// while the count is above 0 as a signed number: a product that comes out
/// as 0 is one spin and not 2^32.
const LOCK_SPIN: [u8; 43] = [
    0x49, 0x83, 0xce, 0xff, // or r14, -1
    0x49, 0xc1, 0xe6, 0x20, // shl r14, 32: the word of a free lock
    0x85, 0xed, // test ebp, ebp
    0x74, 0x1f, // je slow
    0x6b, 0xed, SPIN_EIGHTHS, // imul ebp, ebp, SPIN_EIGHTHS
    0xc1, 0xed, 0x03, // shr ebp, 3
    0x48, 0x8b, 0x06, // spin: mov rax, [rsi]
    0x4c, 0x39, 0xf0, // cmp rax, r14
    0x75, 0x07, // jne held
    0xf0, 0x4c, 0x0f, 0xb1, 0x3e, // lock cmpxchg [rsi], r15
    0x74, 0x34, // je taken
    0xf3, 0x90, // held: pause
    0xff, 0xcd, // dec ebp
    0x7f, 0xeb, // jg spin
    0x0f, 0x1f, 0x40, 0x00, // slow is next
];

/// How many of our spins stand for eight of the title's (1 to 127). One of
/// ours is much shorter than one of the title's (1,000 take 0.8 us for its
/// 16 to 21, `title_tests::price_of_the_spin`), so as many of them send the
/// thread to sleep sooner, which is dear under Wine. The most a byte holds,
/// 15.9 for one, is still short of the title's 19 to 28.
const SPIN_EIGHTHS: u8 = 127;

fn lock(code: &mut [u8]) {
    code[0x23..0x4e].copy_from_slice(&LOCK_SPIN);
}

/// The pop's two ways back to its start become one with a `pause`. "Empty"
/// (the slot's number is behind the position) is told by the same compare as
/// before, whose flags the `js` reads.
fn jobs(code: &mut [u8]) {
    // The exchange lost: jne again.
    code[0x26..0x28].copy_from_slice(&[0x75, 0x16]);
    code[0x3c..0x45].copy_from_slice(&[
        0x78, 0x04, // js empty
        0xf3, 0x90, // again: pause
        0xeb, 0xbe, // jmp the pop's start
        0x31, 0xc0, 0xc3, // empty: xor eax, eax; ret
    ]);
}

/// The mark: R8D the object's number over 503 (its bit is the low five bits
/// of it), RAX the word's index, RCX and RDX the way to the table.
///
/// The title's locked `or` is a full barrier too: what the thread wrote
/// before the mark is visible to whoever clears the bit and then reads. A bit
/// that is only read gives no such promise, so an `mfence` stands before the
/// read. WinMac has none. (A locked `or` of nothing on the thread's own stack
/// is as good and took 12 to 15 ns a mark under Rosetta, for the title's and
/// the `mfence`'s 3 to 6: `title_tests::price_of_the_mark`.)
fn stream(code: &mut [u8]) {
    // The branch for "no object" and its code go two bytes further.
    code.copy_within(0x4a..0x5d, 0x4c);
    // The object's low 28 bits and the compare with "no object" (all of them
    // set), in 11 bytes for 14: room for the barrier.
    code.copy_within(0x0e..0x2c, 0x0b);
    code[..0x0b].copy_from_slice(&[
        0xc1, 0xe2, 0x04, // shl edx, 4
        0x83, 0xfa, 0xf0, // cmp edx, -16
        0x74, 0x44, // je none
        0xc1, 0xea, 0x04, // shr edx, 4
    ]);
    code[0x29..0x4c].copy_from_slice(&[
        0x45, 0x31, 0xc9, // xor r9d, r9d
        0x45, 0x0f, 0xab, 0xc1, // bts r9d, r8d: the bit
        0x8d, 0x14, 0x92, // lea edx, [rdx + rdx * 4]
        0xc1, 0xe2, 0x05, // shl edx, 5
        0x48, 0x8b, 0x4c, 0x11, 0x58, // mov rcx, [rcx + rdx + 0x58]
        0x0f, 0xae, 0xf0, // mfence
        0x66, 0x90, // two bytes of nothing
        0x44, 0x85, 0x0c, 0x81, // test [rcx + rax * 4], r9d
        0x75, 0x05, // jne done
        0xf0, 0x44, 0x09, 0x0c, 0x81, // lock or [rcx + rax * 4], r9d
        0xc3, // done: ret
    ]);
}

/// The claimed record's address is worked out first (the `mov eax, eax` that
/// goes did nothing: the exchange before it leaves the upper half of RAX 0),
/// then `prefetcht0 [rax + 0x40]`: records are 32 bytes. A prefetch past the
/// last record reads nothing and cannot fault.
fn prefetch(code: &mut [u8]) {
    code[0x63..0x7b].copy_from_slice(&[
        0x48, 0xc1, 0xe0, 0x05, // shl rax, 5
        0x48, 0x01, 0xd8, // add rax, rbx: the record
        0x0f, 0x18, 0x48, 0x40, // prefetcht0 [rax + 0x40]
        0xf6, 0x40, 0x0c, 0x01, // test byte [rax + 12], 1
        0x74, 0x55, // je without
        0x48, 0x8b, 0x10, // mov rdx, [rax]
        0x48, 0x8b, 0x4a, 0x28, // go on: mov rcx, [rdx + 0x28]
    ]);
    // `without: xor edx, edx; jmp go on`.
    code[0xcc] = 0xaa;
}

/// The places `value` asks for, in the table's order, and the names in it
/// that are none.
fn asked(value: Option<&str>) -> (Vec<&'static Place>, Vec<String>) {
    let value = value.unwrap_or_default().trim();
    if matches!(value, "" | "0") {
        return (Vec::new(), Vec::new());
    }
    if value == "1" {
        return (PLACES.iter().filter(|p| p.name != BY_NAME_ONLY).collect(), Vec::new());
    }
    let names: Vec<&str> = value.split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
    let has = |place: &Place| names.iter().any(|n| n.eq_ignore_ascii_case(place.name));
    let unknown = names.iter().filter(|n| !PLACES.iter().any(|p| p.name.eq_ignore_ascii_case(n)));
    (PLACES.iter().filter(|p| has(p)).collect(), unknown.map(|n| n.to_string()).collect())
}

/// Ours for the title's bytes of a place, if they are the ones it is for.
fn rewritten(place: &Place, title: &[u8]) -> Result<Vec<u8>, &'static str> {
    if title.len() != place.len || !blake3::hash(title).to_hex().starts_with(place.hash) {
        return Err("the bytes there are other ones");
    }
    let mut code = title.to_vec();
    (place.rewrite)(&mut code);
    Ok(code)
}

/// The start-up line of a place, after the `hot code` label.
fn line(place: &Place, done: &Result<(), String>) -> String {
    let Place { name, rva, does, .. } = place;
    match done {
        Ok(()) => format!("{name}: placed at +{rva:#x}: {does} ({SWITCH})"),
        Err(why) => format!("{name}: NOT placed at +{rva:#x}, the title's code as it was ({SWITCH}): {why}"),
    }
}

/// Rewrites `place` in the image mapped at `base`.
///
/// # Safety
/// The place lies in the mapped image, and no thread runs its code.
unsafe fn put(base: usize, place: &Place) -> Result<(), String> {
    let at = base + place.rva;
    // SAFETY: mapped code, by contract.
    let title = unsafe { std::slice::from_raw_parts(at as *const u8, place.len) }.to_vec();
    let ours = rewritten(place, &title)?;
    // SAFETY: whole functions (the lock: from an instruction of its to its
    // end), known by their hash; what stands there now is entered and left
    // where the title's was, as the rewrites say.
    unsafe { crate::detour::patch(at, &title, &ours) }.map_err(|e| e.to_string())
}

/// Rewrites what `switch_value` ([`SWITCH`]) names in the image of `size`
/// bytes mapped at `base`, whose original's BLAKE3 (hex) is `build`. Returns
/// a line for each place asked for; none when nothing is.
///
/// # Safety
/// The title's image is mapped at `base` for `size` bytes and stays so; no
/// thread runs its code yet.
pub unsafe fn at_start(switch_value: Option<&str>, build: &str, base: usize, size: u32) -> Vec<String> {
    let (places, unknown) = asked(switch_value);
    let known = build.get(..BUILD.len()).is_some_and(|start| start.eq_ignore_ascii_case(BUILD));
    let mut lines: Vec<String> = places
        .into_iter()
        .map(|place| {
            let done = if !known {
                Err("not the build it was written for (another executable)".into())
            } else if place.rva + place.len > size as usize {
                Err("not the build it was written for (the image is too small)".into())
            } else {
                // SAFETY: the caller's promise; inside the image, just checked.
                unsafe { put(base, place) }
            };
            line(place, &done)
        })
        .collect();
    if switch_value.is_some_and(|v| v.trim() == "1") {
        lines.push(format!(
            "{BY_NAME_ONLY}: left out on purpose, the title's code as it was: {SWITCH}=1 does not include it, only its name does ({SWITCH}={BY_NAME_ONLY},jobs,stream,prefetch)"
        ));
    }
    lines.extend(unknown.iter().map(|name| {
        let names = PLACES.map(|p| p.name).join(", ");
        format!("{name:?} is no part of {SWITCH} (1, or a list of {names}): nothing done for it")
    }));
    lines
}

#[cfg(test)]
pub(crate) mod title_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn names(value: Option<&str>) -> Vec<&'static str> {
        asked(value).0.iter().map(|p| p.name).collect()
    }

    #[test]
    fn the_switch_names_one_some_or_all() {
        for none in [None, Some(""), Some("0"), Some(" 0 ")] {
            assert!(names(none).is_empty() && asked(none).1.is_empty(), "{none:?}");
        }
        assert_eq!(names(Some("1")), ["jobs", "stream", "prefetch"]);
        assert_eq!(names(Some("lock,jobs,stream,prefetch")), ["lock", "jobs", "stream", "prefetch"]);
        assert_eq!(names(Some(" prefetch, LOCK ,")), ["lock", "prefetch"]);
        let (places, unknown) = asked(Some("lock,looks"));
        assert_eq!((places.len(), unknown), (1, vec!["looks".to_string()]));
    }

    /// Every branch of ours, by the instruction decoder: it lands on the
    /// start of an instruction of the place or on its way out, and the
    /// rewrite ends where the title's next instruction begins.
    #[test]
    fn the_locks_spin_decodes_and_ends_where_the_slow_wait_begins() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic};
        let at = 0x4b8a;
        let code: Vec<_> = Decoder::with_ip(64, &LOCK_SPIN, at, DecoderOptions::NONE).into_iter().collect();
        assert!(code.iter().all(|i| !i.is_invalid()));
        assert_eq!(code.last().unwrap().next_ip(), 0x4bb5);
        let to = |m| -> Vec<u64> { code.iter().filter(|i| i.mnemonic() == m).map(|i| i.near_branch_target()).collect() };
        assert_eq!(to(Mnemonic::Je), [0x4bb5, 0x4bdf], "slow, and taken");
        let within = |target: u64, m| code.iter().any(|i| i.ip() == target && i.mnemonic() == m);
        assert!(within(to(Mnemonic::Jne)[0], Mnemonic::Pause), "held");
        assert!(within(to(Mnemonic::Jg)[0], Mnemonic::Mov), "spin");
        assert!((1..=127).contains(&SPIN_EIGHTHS));
        let exchange = code.iter().find(|i| i.mnemonic() == Mnemonic::Cmpxchg).unwrap();
        assert!(exchange.has_lock_prefix());
    }

    #[test]
    fn other_bytes_are_refused_and_the_line_says_so() {
        for place in &PLACES {
            assert!(rewritten(place, &vec![0x90; place.len]).is_err(), "{}", place.name);
            assert!(rewritten(place, &[]).is_err());
            let off = line(place, &Err("why".into()));
            assert!(off.contains("NOT placed") && off.ends_with(": why"), "{off}");
            assert!(line(place, &Ok(())).starts_with(&format!("{}: placed at +0x", place.name)));
        }
    }

    #[test]
    fn another_build_and_a_small_image_are_left_alone() {
        // SAFETY: nothing is read: the build and the size are refused first.
        let said = |build: &str, size| unsafe { at_start(Some("lock,looks"), build, 0x1000, size) };
        let other = said("c99f876b74d4a77f", u32::MAX);
        assert!(other.len() == 2 && other[0].contains("another executable") && other[1].contains("\"looks\""), "{other:?}");
        assert!(said("b99f876b74d4a77f03", 0x4000)[0].contains("too small"));
        // SAFETY: as above.
        let one = unsafe { at_start(Some(" 1 "), "c99f876b74d4a77f", 0x1000, u32::MAX) };
        assert!(one.len() == 4 && one[3].starts_with("lock: left out on purpose"), "{one:?}");
        // SAFETY: as above.
        assert!(unsafe { at_start(None, "b99f876b74d4a77f", 0x1000, u32::MAX) }.is_empty());
    }
}
