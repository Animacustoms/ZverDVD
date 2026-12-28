//! mac (`VICTORY_DSTORAGE_REREAD=1`, off by default; from larp 1d6b05b7,
//! `dstorage.rs`, GPL-3.0-or-later): a zlib stream that does not inflate is
//! read once more, past the file cache, and inflated again.
//!
//! The title stops at a failed read. Where the file is whole and what was
//! read of it is not, the second try gives the right bytes. It goes into
//! memory of ours: `out` may be the title's, and the stream was good if
//! another thread wrote there meanwhile. It has to fill `out`, as the title's
//! chunks do: behind a shorter one would lie what the failed try wrote, in a
//! read that counts as good.
//!
//! What is asked for is a read past Windows' cache; Wine may answer it from
//! the Mac's, and then only what went wrong after that is made good.
//!
//! Beside larp's: where the file cannot be opened so, it is read again the
//! usual way. A stream the helper process could not unpack
//! (`VICTORY_DSTORAGE_UNPACK`) comes back to a worker here, and so to this.
//! With `VICTORY_DSTORAGE_SKIP_ADLER=1` a stream whose wrong bytes still
//! inflate is not found out, here or before.

use std::os::windows::fs::FileExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{File, HRESULT, Instance, MEMORY_SOURCE, Request};

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_DSTORAGE_REREAD").is_some_and(|v| v == "1");
        if on {
            tracing::info!("VICTORY_DSTORAGE_REREAD=1: a compressed read that does not inflate is read and inflated once more (\"second try\" says each)");
        }
        on
    })
}

/// [`super::inflate`] of what was read for `request`, with the second try
/// where the switch is on.
pub(super) fn inflate(request: &Request, source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    super::inflate(source, out).or_else(|hr| if on() { second_try(request, source, out, hr) } else { Err(hr) })
}

/// The second tries, and those that were good.
static TRIES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// After a try that failed with `first`; that is the error too where this one fails.
#[cold]
fn second_try(request: &Request, source: &[u8], out: &mut [u8], first: HRESULT) -> Result<usize, HRESULT> {
    let tries = TRIES[0].fetch_add(1, Ordering::Relaxed) + 1;
    let again = past_the_cache(request, source.len());
    let uncached = again.is_some();
    let again = again.or_else(|| the_usual_way(request, source.len()));
    let mut beside = Vec::new();
    beside.try_reserve_exact(out.len()).map_err(|_| first)?;
    beside.resize(out.len(), 0);
    let good = super::inflate(again.as_deref().unwrap_or(source), &mut beside).is_ok_and(|n| n == out.len());
    if good {
        out.copy_from_slice(&beside);
        TRIES[1].fetch_add(1, Ordering::Relaxed);
    }
    tracing::warn!(
        good,
        tries,
        good_so_far = TRIES[1].load(Ordering::Relaxed),
        offset = request.offset,
        source_size = request.source_size,
        uncached,
        bytes_changed = again.as_deref().is_some_and(|again| again != source),
        "dstorage: a compressed read did not inflate: the second try"
    );
    if good { Ok(out.len()) } else { Err(first) }
}

/// The request's `size` source bytes read again as the first time; `None` for a memory source and on any failure.
fn the_usual_way(request: &Request, size: usize) -> Option<Vec<u8>> {
    if request.options & MEMORY_SOURCE != 0 {
        return None;
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).ok()?;
    bytes.resize(size, 0);
    super::read_into(request, &mut bytes).ok()?;
    Some(bytes)
}

/// The same from the file opened again without Windows' cache.
fn past_the_cache(request: &Request, size: usize) -> Option<Vec<u8>> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_SHARE_READ, ReOpenFile};
    const GENERIC_READ: u32 = 0x8000_0000;
    /// Such a read starts, ends and lands on whole sectors, of 4 KiB at most.
    const SECTOR: usize = 4096;
    #[derive(Clone, Copy)]
    #[repr(align(4096))]
    struct Sector(#[allow(dead_code)] [u8; SECTOR]);

    if request.options & MEMORY_SOURCE != 0 || size == 0 {
        return None;
    }
    // SAFETY: a file object we created; the title keeps it open.
    let state = &unsafe { &*request.source.cast::<Instance<File>>() }.state;
    // SAFETY: a live handle of ours, opened again with the same access.
    let handle = unsafe { ReOpenFile(state.file.as_raw_handle(), GENERIC_READ, FILE_SHARE_READ, FILE_FLAG_NO_BUFFERING) };
    if handle.is_null() || handle as isize == -1 {
        return None;
    }
    // SAFETY: a handle just opened that nothing else owns.
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let skip = (request.offset % SECTOR as u64) as usize;
    let start = request.offset - skip as u64;
    let wanted = skip.checked_add(size)?;
    let mut sectors: Vec<Sector> = Vec::new();
    sectors.try_reserve_exact(wanted.div_ceil(SECTOR)).ok()?;
    sectors.resize(wanted.div_ceil(SECTOR), Sector([0; SECTOR]));
    // SAFETY: initialized arrays of bytes, one after another, with no padding.
    let bytes = unsafe { std::slice::from_raw_parts_mut(sectors.as_mut_ptr().cast::<u8>(), sectors.len() * SECTOR) };
    let mut done = 0;
    while done < wanted {
        let n = file.seek_read(&mut bytes[done..], start + done as u64).ok()?;
        done += n;
        // The file's last sector comes short; nothing can be read after it.
        if n == 0 || (n % SECTOR != 0 && done < wanted) {
            return None;
        }
    }
    Some(bytes[skip..wanted].to_vec())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{file_with, pattern, request};
    use super::super::{INVALID_DATA, ZLIB};
    use super::*;

    /// A stream spoiled on its way is good at the second try, one spoiled in the file or that does not fill the buffer
    /// fails as before, and nothing is written into the title's bytes then but what the first try wrote.
    #[test]
    fn a_stream_spoiled_on_its_way_is_read_again() {
        let plain = pattern(300_000);
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&plain, 6);
        let mut spoiled = packed.clone();
        // (Its head: no inflater takes it, with the check of the bytes or without.)
        spoiled[0] ^= 0xff;
        // The good stream at an odd place, the spoiled one after it, to the file's end.
        const AT: usize = 5003;
        let mut contents = vec![0x11; AT];
        contents.extend_from_slice(&packed);
        contents.extend_from_slice(&spoiled);
        let (_dir, file) = file_with(&contents);
        let mut out = vec![0u8; plain.len()];
        let at = out.as_mut_ptr().cast();

        let good = request(ZLIB, at, plain.len(), file, AT as u64, packed.len());
        assert_eq!(the_usual_way(&good, packed.len()).as_ref(), Some(&packed));
        let uncached = past_the_cache(&good, packed.len());
        println!("read past the cache: {}", uncached.is_some());
        assert!(uncached.is_none_or(|bytes| bytes == packed));
        assert_eq!(super::super::inflate(&spoiled, &mut out), Err(INVALID_DATA));
        assert_eq!(second_try(&good, &spoiled, &mut out, INVALID_DATA), Ok(plain.len()));
        assert!(out == plain);

        // The file itself is bad (and its stream ends with the file).
        let bad = request(ZLIB, at, plain.len(), file, (AT + packed.len()) as u64, spoiled.len());
        assert!(past_the_cache(&bad, spoiled.len()).is_none_or(|bytes| bytes == spoiled));
        out.fill(0xa5);
        assert_eq!(second_try(&bad, &spoiled, &mut out, INVALID_DATA), Err(INVALID_DATA));
        // A stream that ends short of the buffer.
        let mut long = vec![0xa5u8; plain.len() + 1];
        assert_eq!(second_try(&good, &spoiled, &mut long, INVALID_DATA), Err(INVALID_DATA));
        assert!(out.iter().chain(&long).all(|&b| b == 0xa5));
        // A memory source: the same bytes once more.
        let memory = request(ZLIB | MEMORY_SOURCE, at, plain.len(), packed.as_ptr().cast(), 0, packed.len());
        assert_eq!(second_try(&memory, &packed, &mut out, INVALID_DATA), Ok(plain.len()));
        assert!(out == plain);
    }
}
