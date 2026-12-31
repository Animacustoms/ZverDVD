//! mac (`VICTORY_NUMBER_LOCALE=1`, off by default; from HybridMac by bobaknabe, 9bc3a55, GPL-3.0-or-later, changed: off
//! unless set, and the log tells of the first call of each).
//!
//! The title's `strtod`, `strtof`, `atof` and `sscanf` with a locale of their own: Wine's can lose the thread's under them.
//!
//! Wine's fetch the thread's locale, skip the blanks before the number and take the decimal point from what they
//! fetched. Looking for a blank fetches the locale once more. If another thread has called `setlocale` in between, that
//! second time frees what the first one gave, and the title ends: c0000005, a read of address 0 in ucrtbase
//! (`strtod_helper`). A player of HybridMac's met it nine seconds after the start; none of
//! our journals up to 29 December 2026 has such an end. Nobody has to ask for another language: Wine's C++ runtime calls `setlocale` twice for every facet a stream is
//! given for the first time, and "C" after "C" is a new locale, too.
//!
//! Three threads that read numbers beside one that calls `setlocale` ended with c0000005 each of three times for
//! each of the four, with both of our Wines (11.23 and 11.0, 29 December 2026; `tests/number_locale.rs`). By the author, of
//! 33 functions of the C runtime that ask for the locale only these four did.
//!
//! Given a locale, they leave the thread's alone. Ours hand them "C", made once and never freed. Every thread has that one
//! as long as nobody asks for another language, so the title reads the same numbers. If the title does ask for one with a
//! comma, Wine's would take the comma and ours do not: the log says which locale there is ([`called`]). Without the switch the
//! title's imports go to Wine's as ever.
//!
//! Their relatives for 16-bit text (`wcstod`, `swscanf`) stay Wine's: those look a blank up in a table that never changes.
//! Wine's C++ runtime calls `strtod` itself for a `>>` into a `float` or a `double`, and that call does not come past here.
//! By the author the title imports `>>` for whole numbers only.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

use crate::{HleModule, hle_export};

/// On if it says 1.
const SWITCH: &str = "VICTORY_NUMBER_LOCALE";

/// What the log calls the four.
const NAMES: [&str; 4] = ["strtod", "strtof", "atof", "sscanf"];

/// `_locale_t`.
type Locale = *mut c_void;

/// Wine's functions that take a locale, and the one they get from us.
struct Host {
    strtod: unsafe extern "C" fn(*const c_char, *mut *mut c_char, Locale) -> f64,
    strtof: unsafe extern "C" fn(*const c_char, *mut *mut c_char, Locale) -> f32,
    atof: unsafe extern "C" fn(*const c_char, Locale) -> f64,
    sscanf: unsafe extern "C" fn(u64, *const c_char, usize, *const c_char, Locale, *mut c_void) -> i32,
    setlocale: unsafe extern "C" fn(i32, *const c_char) -> *mut c_char,
    c: Locale,
}

// SAFETY: functions of the C runtime for any thread, and a locale nobody changes or frees.
unsafe impl Send for Host {}
// SAFETY: as above.
unsafe impl Sync for Host {}

fn host() -> Option<&'static Host> {
    static HOST: OnceLock<Option<Host>> = OnceLock::new();
    let look = || {
        // SAFETY: NUL-terminated names; the types are those the C runtime documents for these functions.
        unsafe {
            let module = GetModuleHandleA(c"ucrtbase.dll".as_ptr().cast());
            if module.is_null() {
                return None;
            }
            let find = |name: &CStr| GetProcAddress(module, name.as_ptr().cast());
            let create: unsafe extern "C" fn(i32, *const c_char) -> Locale = std::mem::transmute(find(c"_create_locale")?);
            let host = Host {
                strtod: std::mem::transmute(find(c"_strtod_l")?),
                strtof: std::mem::transmute(find(c"_strtof_l")?),
                atof: std::mem::transmute(find(c"_atof_l")?),
                sscanf: std::mem::transmute(find(c"__stdio_common_vsscanf")?),
                setlocale: std::mem::transmute(find(c"setlocale")?),
                c: create(0, c"C".as_ptr()), // 0: LC_ALL
            };
            (!host.c.is_null()).then_some(host)
        }
    };
    HOST.get_or_init(look).as_ref()
}

/// `LC_NUMERIC`: the decimal point.
const NUMERIC: i32 = 4;

/// The locale this thread's numbers would be read with by the C runtime's own functions. A question alone: with no name
/// `setlocale` makes no locale and sets none. (What it gives lies in the thread's locale, which only this thread lets go of.)
fn numbers_locale(h: &Host) -> String {
    // SAFETY: a category and no name; a NUL-terminated text or nothing, read before anything else asks for the locale.
    unsafe {
        let name = (h.setlocale)(NUMERIC, std::ptr::null());
        if name.is_null() { "unknown".into() } else { CStr::from_ptr(name).to_string_lossy().into_owned() }
    }
}

/// Counts a call of the title's to one of [`NAMES`]. The log says each one's first, with the locale the C runtime would have
/// read it with; that is looked at again at every doubling of the calls, and one that is not "C" is a warning, once: there
/// the title may get another number than without the switch. (Before the reading, so that errno is the reading's.)
fn called(h: &Host, which: usize) {
    static CALLS: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
    static WARNED: AtomicBool = AtomicBool::new(false);
    let n = CALLS[which].fetch_add(1, Relaxed).wrapping_add(1);
    if !n.is_power_of_two() {
        return;
    }
    let (name, locale) = (NAMES[which], numbers_locale(h));
    if n == 1 {
        tracing::info!(%locale, "{SWITCH}: the first {name} of the title, read with our own \"C\"; the C runtime would take `locale`");
    }
    if locale != "C" && !WARNED.swap(true, Relaxed) {
        tracing::warn!(
            %locale,
            calls = n,
            "{SWITCH}: numbers have another locale than \"C\" in the title: {name} takes a point here, the C runtime perhaps a comma"
        );
    }
}

/// # Safety
/// As the C runtime's. So for all four.
unsafe extern "C" fn strtod(text: *const c_char, end: *mut *mut c_char) -> f64 {
    let Some(h) = host() else { return 0.0 };
    called(h, 0);
    // SAFETY: passed on as it came.
    unsafe { (h.strtod)(text, end, h.c) }
}

unsafe extern "C" fn strtof(text: *const c_char, end: *mut *mut c_char) -> f32 {
    let Some(h) = host() else { return 0.0 };
    called(h, 1);
    // SAFETY: passed on as it came.
    unsafe { (h.strtof)(text, end, h.c) }
}

unsafe extern "C" fn atof(text: *const c_char) -> f64 {
    let Some(h) = host() else { return 0.0 };
    called(h, 2);
    // SAFETY: passed on as it came.
    unsafe { (h.atof)(text, h.c) }
}

/// `sscanf` and its relatives all end here. A locale of the title's own stays.
unsafe extern "C" fn __stdio_common_vsscanf(
    options: u64,
    text: *const c_char,
    len: usize,
    format: *const c_char,
    locale: Locale,
    values: *mut c_void,
) -> i32 {
    let Some(h) = host() else { return -1 };
    called(h, 3);
    // SAFETY: passed on as it came.
    unsafe { (h.sscanf)(options, text, len, format, if locale.is_null() { h.c } else { locale }, values) }
}

/// Nothing without the switch, or if the C runtime has no functions that take a locale: then the title gets the host's.
pub(crate) fn module() -> Option<HleModule> {
    if std::env::var(SWITCH).as_deref() != Ok("1") {
        return None;
    }
    if host().is_none() {
        tracing::warn!("{SWITCH}: the C runtime has no functions that take a locale; the title gets its strtod, strtof, atof and sscanf");
        return None;
    }
    tracing::info!("{SWITCH}=1: the title's strtod, strtof, atof and sscanf read with a locale of our own");
    Some(HleModule {
        name: "number_locale",
        dlls: &["api-ms-win-crt-convert-*", "api-ms-win-crt-stdio-*", "ucrtbase.dll"],
        exports: vec![hle_export!(strtod), hle_export!(strtof), hle_export!(atof), hle_export!(__stdio_common_vsscanf)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A locale with a comma, on a thread of its own that alone has it: the log's question finds it, and shows what the
    /// warning is about: the C runtime's `strtod` takes the comma, ours does not.
    #[test]
    fn another_locale_for_numbers_is_found_and_not_taken() {
        let h = host().expect("the C runtime has the functions that take a locale");
        std::thread::spawn(move || {
            let find = |name: &CStr| {
                // SAFETY: NUL-terminated names.
                unsafe { GetProcAddress(GetModuleHandleA(c"ucrtbase.dll".as_ptr().cast()), name.as_ptr().cast()) }.expect("the C runtime has it")
            };
            // SAFETY: the C runtime's functions of these names, and NUL-terminated texts.
            unsafe {
                let own_for_thread: unsafe extern "C" fn(i32) -> i32 = std::mem::transmute(find(c"_configthreadlocale"));
                let theirs: unsafe extern "C" fn(*const c_char, *mut *mut c_char) -> f64 = std::mem::transmute(find(c"strtod"));
                own_for_thread(1); // _ENABLE_PER_THREAD_LOCALE
                assert_eq!(numbers_locale(h), "C");
                assert!(!(h.setlocale)(NUMERIC, c"de-DE".as_ptr()).is_null(), "no such locale here");
                assert_ne!(numbers_locale(h), "C");
                let text = c"1,5".as_ptr();
                assert_eq!((strtod(text, std::ptr::null_mut()), theirs(text, std::ptr::null_mut())), (1.0, 1.5));
            }
        })
        .join()
        .unwrap();
    }
}
