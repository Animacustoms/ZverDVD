//! mac: by which functions the title learns this computer's name, and how
//! often (always on, log only); with `VICTORY_COMPUTER_NAME=1` (off by
//! default) it is told [`NAME`] whatever the Mac is called.
//!
//! Under Wine the computer's name is the Mac's, and a Mac is often named
//! after its owner. The title looks its own name up at every start
//! (`super::net` refuses the lookup), so it does ask; this tells how. The
//! functions here call the host's with the title's own arguments and give
//! back its result and its last error. The name itself is never printed.
//!
//! With the switch the functions of [`COUNTED`] and the reads of [`VALUES`]
//! answer [`NAME`] (the domain is empty), with the host's sizes and errors;
//! the variables are given it when the modules are listed, before the title
//! runs, so that every way to read the environment has it; and where
//! `super::net` passes on a name the host found for a local address, this
//! computer's is replaced ([`replace_narrow`]). Not covered: the
//! asynchronous Winsock lookups, the aliases in a `hostent`, and
//! [`WATCHED`]. The Mac's own name and Wine's registry are not changed.
//!
//! ```text
//! the title is bound to a function that can tell this computer's name function=<name> by=<import|GetProcAddress>
//! the title asks for this computer's name function=<name> times=<n> given=<ZverDVD|the host's> from=<+offset < +offset ..>
//! ```
//!
//! The first line comes once a function; the second at the 1st, 2nd, 4th,
//! 8th .. call, with the callers in the title's image at the first. `given`
//! is what the switch is set to give; a variable or a registry value that is
//! not there is still not there. Of the
//! environment only reads of [`VARIABLES`] count, of the registry only
//! those of [`VALUES`] (`super::xsystem`). [`WATCHED`] are functions that
//! can tell the name too, or that a save could be tied to a computer with:
//! only their binding is noted, the calls go to the host as before.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::Mutex;

use super::lock;

/// What the title is told with `VICTORY_COMPUTER_NAME=1`.
pub(crate) const NAME: &str = "ZverDVD";

#[cfg(test)]
thread_local! {
    /// Tests: this thread runs as with the switch.
    pub(crate) static FORCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `VICTORY_COMPUTER_NAME=1`.
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if FORCED.get() {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_COMPUTER_NAME").is_ok_and(|v| v == "1"))
}

/// The variables Wine fills from the computer's name.
static VARIABLES: [&str; 3] = ["COMPUTERNAME", "USERDOMAIN", "LOGONSERVER"];

/// The registry values that hold it (`Control\ComputerName\..`,
/// `Services\Tcpip\Parameters`).
static VALUES: [&str; 3] = ["ComputerName", "Hostname", "NV Hostname"];

/// The functions of this module, by the names a title binds.
static COUNTED: [&str; 14] = [
    "GetComputerNameA",
    "GetComputerNameW",
    "GetComputerNameExA",
    "GetComputerNameExW",
    "gethostname",
    "GetHostNameW",
    "GetEnvironmentVariableA",
    "GetEnvironmentVariableW",
    "getenv",
    "_wgetenv",
    "getenv_s",
    "_wgetenv_s",
    "_dupenv_s",
    "_wdupenv_s",
];

/// Bound only: see the module's text.
static WATCHED: [&str; 17] = [
    "GetEnvironmentStrings",
    "GetEnvironmentStringsA",
    "GetEnvironmentStringsW",
    "GetNetworkParams",
    "GetUserNameExA",
    "GetUserNameExW",
    "LookupAccountNameA",
    "LookupAccountNameW",
    "LookupAccountSidA",
    "LookupAccountSidW",
    "CryptProtectData",
    "CryptUnprotectData",
    "NCryptProtectSecret",
    "NCryptUnprotectSecret",
    "RegGetValueA",
    "RegGetValueW",
    "RegQueryValueExA",
];

/// The function `symbol` of `dll` as the lists above name it.
fn listed(dll: &str, symbol: &str) -> Option<&'static str> {
    // `gethostname` is Winsock's ordinal 57.
    let symbol = match symbol {
        "#57" if dll.eq_ignore_ascii_case("ws2_32.dll") => "gethostname",
        symbol => symbol,
    };
    let mut all = COUNTED.iter().chain(&WATCHED);
    all.find(|name| **name == symbol).copied()
}

/// Notes that the title is bound to `symbol` of `dll`, once a function.
pub(crate) fn bound(dll: &str, symbol: &str, by: &'static str) {
    static SEEN: Mutex<Vec<(&str, &str)>> = Mutex::new(Vec::new());
    let Some(function) = listed(dll, symbol) else {
        return;
    };
    let mut seen = lock(&SEEN);
    if !seen.contains(&(function, by)) {
        seen.push((function, by));
        tracing::info!(
            function,
            by,
            "the title is bound to a function that can tell this computer's name"
        );
    }
}

/// How often each function was asked.
static ASKED: Mutex<Vec<(&str, u64)>> = Mutex::new(Vec::new());

/// Counts a call of `function`; the new count.
fn count(function: &'static str) -> u64 {
    let mut asked = lock(&ASKED);
    match asked.iter_mut().find(|(name, _)| *name == function) {
        Some((_, times)) => {
            *times += 1;
            *times
        }
        None => {
            asked.push((function, 1));
            1
        }
    }
}

/// The one of `names` that `asked` is, whatever its case.
fn one_of(names: &[&'static str], asked: &str) -> Option<&'static str> {
    let mut names = names.iter();
    names.find(|n| n.eq_ignore_ascii_case(asked)).copied()
}

#[cfg(windows)]
pub(crate) use calls::{GetHostNameW, gethostname, module, replace_narrow, replace_wide, value};

#[cfg(windows)]
mod calls {
    use std::ffi::{CStr, c_char};

    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};

    use super::{NAME, VALUES, VARIABLES, count, on, one_of};
    use crate::modules::event_watch::title_callers;
    use crate::modules::files::host;
    use crate::modules::net::is_own;
    use crate::modules::xgameruntime::wide;
    use crate::{HleModule, hle_export};

    const ERROR_INVALID_PARAMETER: u32 = 87;
    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const ERROR_MORE_DATA: u32 = 234;
    const WSAEFAULT: u32 = 10014;
    const REG_SZ: u32 = 1;

    /// Counts a call of `function` and tells of it in the log; the thread's
    /// last error stays as it was. True: the answer is [`NAME`].
    fn asks(function: &'static str) -> bool {
        // SAFETY: no pointers.
        let error = unsafe { GetLastError() };
        let ours = on();
        let times = count(function);
        if times.is_power_of_two() {
            let from: Vec<_> = if times == 1 {
                let callers = title_callers();
                let callers = callers.iter().take_while(|c| **c != 0);
                callers.map(|c| format!("+{c:#x}")).collect()
            } else {
                Vec::new()
            };
            let from = from.join(" < ");
            tracing::info!(
                function,
                times,
                given = if ours { NAME } else { "the host's" },
                from,
                "the title asks for this computer's name"
            );
        }
        // SAFETY: no pointers.
        unsafe { SetLastError(error) };
        ours
    }

    /// [`NAME`] in the title's characters, with the NUL.
    fn narrow_name() -> Vec<u8> {
        NAME.bytes().chain([0]).collect()
    }

    /// See [`narrow_name`].
    fn wide_name() -> Vec<u16> {
        NAME.encode_utf16().chain([0]).collect()
    }

    /// A refusal with the last error `error`.
    fn refuse(error: u32, answer: i32) -> i32 {
        // SAFETY: no pointers.
        unsafe { SetLastError(error) };
        answer
    }

    /// `GetComputerName`'s answer: `text` (with its NUL) into `out`, which
    /// has room for `size` characters; the size becomes the length without
    /// the NUL, or what is needed with it.
    fn fill<T: Copy>(text: &[T], out: *mut T, size: *mut u32, too_short: u32) -> i32 {
        if size.is_null() {
            return refuse(ERROR_INVALID_PARAMETER, 0);
        }
        // SAFETY: the title passes a size, and room for as many characters.
        unsafe {
            if out.is_null() || (size.read() as usize) < text.len() {
                size.write(text.len() as u32);
                return refuse(too_short, 0);
            }
            out.copy_from_nonoverlapping(text.as_ptr(), text.len());
            size.write(text.len() as u32 - 1);
        }
        1
    }

    /// `GetComputerNameEx`'s answer for `kind`, `None` if there is no such.
    fn of_kind<T: Copy>(name: Vec<T>, kind: i32) -> Option<Vec<T>> {
        match kind {
            // The DNS domain, and the physical one: none.
            2 | 6 => Some(name[name.len() - 1..].to_vec()),
            0..=7 => Some(name),
            _ => None,
        }
    }

    /// `gethostname`'s answer, where the host's own call `host` works (it
    /// does not before Winsock is started).
    fn fill_host<T: Copy>(text: &[T], out: *mut T, len: i32, host: impl FnOnce() -> i32) -> i32 {
        if host() != 0 {
            return -1;
        }
        if out.is_null() || usize::try_from(len).unwrap_or(0) < text.len() {
            return refuse(WSAEFAULT, -1);
        }
        // SAFETY: the title passes room for `len` characters.
        unsafe { out.copy_from_nonoverlapping(text.as_ptr(), text.len()) };
        0
    }

    /// With the switch: [`NAME`] over the NUL-terminated `text` if that is
    /// this computer's name, cut to its length.
    pub(crate) fn replace_narrow(text: *mut c_char) {
        if text.is_null() || !on() {
            return;
        }
        // SAFETY: the host's answer, NUL-terminated and ours to write.
        unsafe {
            let found = CStr::from_ptr(text).to_bytes().len();
            if is_own(&CStr::from_ptr(text).to_string_lossy()) {
                let len = found.min(NAME.len());
                text.cast::<u8>()
                    .copy_from_nonoverlapping(NAME.as_ptr(), len);
                text.add(len).write(0);
            }
        }
    }

    /// See [`replace_narrow`].
    pub(crate) fn replace_wide(text: *mut u16) {
        if !on() {
            return;
        }
        let Some(found) = wide(text).filter(|name| is_own(name)) else {
            return;
        };
        let len = found.encode_utf16().count().min(NAME.len());
        // SAFETY: the host's answer, NUL-terminated and ours to write.
        unsafe {
            text.copy_from_nonoverlapping(wide_name().as_ptr(), len);
            text.add(len).write(0);
        }
    }

    /// Gives those of [`VARIABLES`] that are set [`NAME`], in the C
    /// runtime's copy of the environment and in the process's; how many.
    pub(super) fn rename_variables() -> usize {
        let put = host!("ucrtbase.dll", "_wputenv_s": extern "C" fn(*const u16, *const u16) -> i32);
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
        let mut renamed = 0;
        for name in VARIABLES {
            // The server is written `\\<name>`.
            let server = if name == "LOGONSERVER" { r"\\" } else { "" };
            let value = wide(&format!("{server}{NAME}"));
            if std::env::var_os(name).is_some() && put(wide(name).as_ptr(), value.as_ptr()) == 0 {
                renamed += 1;
            }
        }
        renamed
    }

    /// A read of the environment variable `name`, if it is one of ours.
    fn asks_variable(name: Option<&str>) {
        match name.and_then(|name| one_of(&VARIABLES, name)) {
            Some("COMPUTERNAME") => asks("the variable COMPUTERNAME"),
            Some("USERDOMAIN") => asks("the variable USERDOMAIN"),
            Some(_) => asks("the variable LOGONSERVER"),
            None => return,
        };
    }

    fn asks_narrow(name: *const c_char) {
        if !name.is_null() {
            // SAFETY: the title passes a NUL-terminated string.
            asks_variable(unsafe { CStr::from_ptr(name) }.to_str().ok());
        }
    }

    fn asks_wide(name: *const u16) {
        asks_variable(wide(name).as_deref());
    }

    /// The title's `RegQueryValueExW` of the value `name`: counted if that
    /// holds the computer's name, and with the switch answered with
    /// [`NAME`] where the host has such a text (`host` asks it with a kind,
    /// data and size of ours). `None`: the host is to answer.
    pub(crate) fn value(
        name: *const u16,
        kind: *mut u32,
        data: *mut u8,
        size: *mut u32,
        host: impl FnOnce(*mut u32, *mut u8, *mut u32) -> u32,
    ) -> Option<u32> {
        one_of(&VALUES, &wide(name)?)?;
        if !asks("RegQueryValueExW") {
            return None;
        }
        let (mut held, mut len) = (0, 0);
        if host(&mut held, std::ptr::null_mut(), &mut len) != 0 || held != REG_SZ {
            return None;
        }
        if size.is_null() && !data.is_null() {
            return Some(ERROR_INVALID_PARAMETER);
        }
        let text: Vec<u8> = wide_name().iter().flat_map(|c| c.to_le_bytes()).collect();
        // SAFETY: the title passes valid or null pointers, sized by `size`.
        unsafe {
            if !kind.is_null() {
                kind.write(REG_SZ);
            }
            if size.is_null() {
                return Some(0);
            }
            let room = size.read() as usize;
            size.write(text.len() as u32);
            if data.is_null() {
                return Some(0);
            }
            if room < text.len() {
                return Some(ERROR_MORE_DATA);
            }
            data.copy_from_nonoverlapping(text.as_ptr(), text.len());
        }
        Some(0)
    }

    pub extern "system" fn GetComputerNameA(name: *mut u8, size: *mut u32) -> i32 {
        if asks("GetComputerNameA") {
            return fill(&narrow_name(), name, size, ERROR_BUFFER_OVERFLOW);
        }
        host!("kernel32.dll", "GetComputerNameA": extern "system" fn(*mut u8, *mut u32) -> i32)(
            name, size,
        )
    }

    pub extern "system" fn GetComputerNameW(name: *mut u16, size: *mut u32) -> i32 {
        if asks("GetComputerNameW") {
            return fill(&wide_name(), name, size, ERROR_BUFFER_OVERFLOW);
        }
        host!("kernel32.dll", "GetComputerNameW": extern "system" fn(*mut u16, *mut u32) -> i32)(
            name, size,
        )
    }

    pub extern "system" fn GetComputerNameExA(kind: i32, name: *mut u8, size: *mut u32) -> i32 {
        if asks("GetComputerNameExA")
            && let Some(text) = of_kind(narrow_name(), kind)
        {
            return fill(&text, name, size, ERROR_MORE_DATA);
        }
        host!("kernel32.dll", "GetComputerNameExA": extern "system" fn(i32, *mut u8, *mut u32) -> i32)(
            kind, name, size,
        )
    }

    pub extern "system" fn GetComputerNameExW(kind: i32, name: *mut u16, size: *mut u32) -> i32 {
        if asks("GetComputerNameExW")
            && let Some(text) = of_kind(wide_name(), kind)
        {
            return fill(&text, name, size, ERROR_MORE_DATA);
        }
        host!("kernel32.dll", "GetComputerNameExW": extern "system" fn(i32, *mut u16, *mut u32) -> i32)(
            kind, name, size,
        )
    }

    /// Winsock's (`super::super::net` lists it, by name and as ordinal 57).
    pub extern "system" fn gethostname(name: *mut u8, len: i32) -> i32 {
        let ours = asks("gethostname");
        let host = host!("ws2_32.dll", "gethostname": extern "system" fn(*mut u8, i32) -> i32);
        if ours {
            let mut own = [0; 256];
            return fill_host(&narrow_name(), name, len, || host(own.as_mut_ptr(), 256));
        }
        host(name, len)
    }

    /// See [`gethostname`].
    pub extern "system" fn GetHostNameW(name: *mut u16, len: i32) -> i32 {
        let ours = asks("GetHostNameW");
        let host = host!("ws2_32.dll", "GetHostNameW": extern "system" fn(*mut u16, i32) -> i32);
        if ours {
            let mut own = [0; 256];
            return fill_host(&wide_name(), name, len, || host(own.as_mut_ptr(), 256));
        }
        host(name, len)
    }

    pub extern "system" fn GetEnvironmentVariableA(
        name: *const c_char,
        value: *mut u8,
        size: u32,
    ) -> u32 {
        asks_narrow(name);
        host!("kernel32.dll", "GetEnvironmentVariableA": extern "system" fn(*const c_char, *mut u8, u32) -> u32)(
            name, value, size,
        )
    }

    pub extern "system" fn GetEnvironmentVariableW(
        name: *const u16,
        value: *mut u16,
        size: u32,
    ) -> u32 {
        asks_wide(name);
        host!("kernel32.dll", "GetEnvironmentVariableW": extern "system" fn(*const u16, *mut u16, u32) -> u32)(
            name, value, size,
        )
    }

    pub extern "C" fn getenv(name: *const c_char) -> *mut c_char {
        asks_narrow(name);
        host!("ucrtbase.dll", "getenv": extern "C" fn(*const c_char) -> *mut c_char)(name)
    }

    pub extern "C" fn _wgetenv(name: *const u16) -> *mut u16 {
        asks_wide(name);
        host!("ucrtbase.dll", "_wgetenv": extern "C" fn(*const u16) -> *mut u16)(name)
    }

    pub extern "C" fn getenv_s(
        needed: *mut usize,
        value: *mut c_char,
        size: usize,
        name: *const c_char,
    ) -> i32 {
        asks_narrow(name);
        host!("ucrtbase.dll", "getenv_s": extern "C" fn(*mut usize, *mut c_char, usize, *const c_char) -> i32)(
            needed, value, size, name,
        )
    }

    pub extern "C" fn _wgetenv_s(
        needed: *mut usize,
        value: *mut u16,
        size: usize,
        name: *const u16,
    ) -> i32 {
        asks_wide(name);
        host!("ucrtbase.dll", "_wgetenv_s": extern "C" fn(*mut usize, *mut u16, usize, *const u16) -> i32)(
            needed, value, size, name,
        )
    }

    pub extern "C" fn _dupenv_s(
        value: *mut *mut c_char,
        size: *mut usize,
        name: *const c_char,
    ) -> i32 {
        asks_narrow(name);
        host!("ucrtbase.dll", "_dupenv_s": extern "C" fn(*mut *mut c_char, *mut usize, *const c_char) -> i32)(
            value, size, name,
        )
    }

    pub extern "C" fn _wdupenv_s(value: *mut *mut u16, size: *mut usize, name: *const u16) -> i32 {
        asks_wide(name);
        host!("ucrtbase.dll", "_wdupenv_s": extern "C" fn(*mut *mut u16, *mut usize, *const u16) -> i32)(
            value, size, name,
        )
    }

    pub(crate) fn module() -> HleModule {
        if on() {
            let variables = rename_variables();
            tracing::info!(
                variables,
                "VICTORY_COMPUTER_NAME=1: the title is told that this computer is called {NAME}"
            );
        }
        HleModule {
            name: "computer name",
            dlls: &[
                "kernel32.dll",
                "kernelbase.dll",
                "api-ms-win-core-*",
                "ucrtbase.dll",
                "api-ms-win-crt-environment-*",
            ],
            exports: vec![
                hle_export!(GetComputerNameA),
                hle_export!(GetComputerNameW),
                hle_export!(GetComputerNameExA),
                hle_export!(GetComputerNameExW),
                hle_export!(GetEnvironmentVariableA),
                hle_export!(GetEnvironmentVariableW),
                hle_export!(getenv),
                hle_export!(_wgetenv),
                hle_export!(getenv_s),
                hle_export!(_wgetenv_s),
                hle_export!(_dupenv_s),
                hle_export!(_wdupenv_s),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_functions_that_tell_the_name_are_known() {
        assert_eq!(listed("ws2_32.dll", "#57"), Some("gethostname"));
        assert_eq!(listed("WS2_32.dll", "gethostname"), Some("gethostname"));
        assert_eq!(
            listed("kernel32.dll", "GetComputerNameExW"),
            Some("GetComputerNameExW")
        );
        assert_eq!(listed("kernel32.dll", "#57"), None);
        assert_eq!(listed("kernel32.dll", "Sleep"), None);
        assert_eq!(one_of(&VARIABLES, "ComputerName"), Some("COMPUTERNAME"));
        assert_eq!(one_of(&VARIABLES, "PATH"), None);
        assert_eq!(count("a test's function"), 1);
        assert_eq!(count("a test's function"), 2);
    }

    /// Each counted function is what a title gets, by import and by name,
    /// and the host has it: taking it makes no import appear that was
    /// missing before.
    #[cfg(windows)]
    #[test]
    fn a_title_is_given_the_counted_functions() {
        for function in COUNTED {
            let dll = match function {
                "gethostname" | "GetHostNameW" => "ws2_32.dll",
                f if f.contains("env") => "ucrtbase.dll",
                _ => "kernel32.dll",
            };
            let host = crate::host::function(dll, function);
            let ours = crate::registry::lookup(dll, function);
            assert!(host.is_some(), "{dll} lacks {function}");
            assert!(ours.is_some(), "{function} is not taken");
            assert_ne!(ours, host, "{function}");
        }
        assert_eq!(
            crate::registry::lookup("ws2_32.dll", "#57"),
            crate::registry::lookup("ws2_32.dll", "gethostname")
        );
        for dll in [
            "api-ms-win-core-sysinfo-l1-2-0.dll",
            "api-ms-win-core-processenvironment-l1-1-0.dll",
            "api-ms-win-crt-environment-l1-1-0.dll",
        ] {
            assert!(crate::modules::computer_name::module().serves(dll), "{dll}");
        }
    }

    /// With the switch every way to ask gives [`NAME`], whatever this
    /// computer is called.
    #[cfg(windows)]
    #[test]
    fn with_the_switch_the_title_is_told_our_name() {
        use std::ffi::CStr;
        use windows_sys::Win32::Foundation::GetLastError;

        // Starts Winsock.
        let _listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        FORCED.set(true);
        let narrow = |b: &[u8]| {
            let text = CStr::from_bytes_until_nul(b).unwrap();
            text.to_str().unwrap().to_string()
        };
        let wide = |b: &[u16]| {
            let len = b.iter().position(|c| *c == 0).unwrap();
            String::from_utf16(&b[..len]).unwrap()
        };
        // SAFETY: no pointers.
        let error = || unsafe { GetLastError() };

        let (mut a, mut w) = ([1u8; 64], [1u16; 64]);
        let mut size = 64;
        assert_eq!(calls::GetComputerNameA(a.as_mut_ptr(), &mut size), 1);
        assert_eq!((narrow(&a).as_str(), size), (NAME, 7));
        size = 8;
        assert_eq!(calls::GetComputerNameW(w.as_mut_ptr(), &mut size), 1);
        assert_eq!((wide(&w).as_str(), size), (NAME, 7));
        size = 7;
        assert_eq!(calls::GetComputerNameW(w.as_mut_ptr(), &mut size), 0);
        assert_eq!((error(), size), (111, 8)); // ERROR_BUFFER_OVERFLOW
        for kind in 0..8 {
            let expected = if kind % 4 == 2 { "" } else { NAME };
            (a, w) = ([1; 64], [1; 64]);
            size = 64;
            assert_eq!(
                calls::GetComputerNameExA(kind, a.as_mut_ptr(), &mut size),
                1
            );
            assert_eq!(
                (narrow(&a).as_str(), size as usize),
                (expected, expected.len())
            );
            size = 64;
            assert_eq!(
                calls::GetComputerNameExW(kind, w.as_mut_ptr(), &mut size),
                1
            );
            assert_eq!(
                (wide(&w).as_str(), size as usize),
                (expected, expected.len())
            );
        }
        size = 0;
        assert_eq!(
            calls::GetComputerNameExW(1, std::ptr::null_mut(), &mut size),
            0
        );
        assert_eq!((error(), size), (234, 8)); // ERROR_MORE_DATA

        (a, w) = ([1; 64], [1; 64]);
        assert_eq!(calls::gethostname(a.as_mut_ptr(), 8), 0);
        assert_eq!(narrow(&a), NAME);
        assert_eq!(calls::gethostname(a.as_mut_ptr(), 7), -1);
        assert_eq!(error(), 10014); // WSAEFAULT
        assert_eq!(calls::GetHostNameW(w.as_mut_ptr(), 64), 0);
        assert_eq!(wide(&w), NAME);

        // The environment, for the C runtime's readers and Windows'.
        let before = VARIABLES.map(|name| (name, std::env::var_os(name)));
        for name in VARIABLES {
            // SAFETY: the host's environment calls lock it.
            unsafe { std::env::set_var(name, "somebodys-mac") };
        }
        assert_eq!(calls::rename_variables(), 3);
        assert_eq!(std::env::var("USERDOMAIN").as_deref(), Ok(NAME));
        assert_eq!(std::env::var("LOGONSERVER").as_deref(), Ok(r"\\ZverDVD"));
        // SAFETY: the runtime's own text, NUL-terminated.
        let found = unsafe { CStr::from_ptr(calls::getenv(c"COMPUTERNAME".as_ptr())) };
        assert_eq!(found.to_str(), Ok(NAME));
        let variable: Vec<u16> = "COMPUTERNAME\0".encode_utf16().collect();
        w = [1; 64];
        assert_eq!(
            calls::GetEnvironmentVariableW(variable.as_ptr(), w.as_mut_ptr(), 64),
            7
        );
        assert_eq!(wide(&w), NAME);
        for (name, value) in before {
            // SAFETY: as above.
            unsafe {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }

        // The registry: a text the host has, and one it lacks.
        let hostname: Vec<u16> = "Hostname\0".encode_utf16().collect();
        let ask = |found: u32, data: *mut u8, size: *mut u32| {
            value(
                hostname.as_ptr(),
                std::ptr::null_mut(),
                data,
                size,
                |kind, _, _| {
                    // SAFETY: a kind to fill.
                    unsafe { kind.write(1) };
                    found
                },
            )
        };
        (w, size) = ([1; 64], 128);
        assert_eq!(ask(0, w.as_mut_ptr().cast(), &mut size), Some(0));
        assert_eq!((wide(&w).as_str(), size), (NAME, 16));
        size = 15;
        assert_eq!(ask(0, w.as_mut_ptr().cast(), &mut size), Some(234));
        assert_eq!(ask(2, w.as_mut_ptr().cast(), &mut size), None);
        // Its size alone, neither, and data without a size.
        let null = std::ptr::null_mut();
        size = 0;
        assert_eq!((ask(0, null, &mut size), size), (Some(0), 16));
        assert_eq!(ask(0, null, std::ptr::null_mut()), Some(0));
        assert_eq!(
            ask(0, w.as_mut_ptr().cast(), std::ptr::null_mut()),
            Some(87)
        );
        // The kind is told; a value that is no text is the host's to give.
        let of = |held: u32| {
            let mut kind = 0;
            let given = value(
                hostname.as_ptr(),
                &mut kind,
                null,
                std::ptr::null_mut(),
                |k, _, _| {
                    // SAFETY: a kind to fill.
                    unsafe { k.write(held) };
                    0
                },
            );
            (given, kind)
        };
        assert_eq!(of(1), (Some(0), 1));
        assert_eq!(of(4), (None, 0));

        // A name the host found: this computer's is replaced, others not.
        FORCED.set(false);
        let mut own = [0u8; 256];
        assert_eq!(calls::gethostname(own.as_mut_ptr(), 256), 0);
        FORCED.set(true);
        replace_narrow(own.as_mut_ptr().cast());
        assert!(NAME.starts_with(&narrow(&own)), "the name is still there");
        let mut other = *b"not-this-computer.invalid\0";
        replace_narrow(other.as_mut_ptr().cast());
        assert_eq!(&other, b"not-this-computer.invalid\0");
        FORCED.set(false);
    }

    /// Each reader of the environment gives what is there, and a call that
    /// succeeds leaves the last error as it was, counted or not.
    #[cfg(windows)]
    #[test]
    fn the_readers_of_the_environment_pass_through() {
        use crate::modules::files::host;
        use std::ffi::{CStr, c_char};
        use windows_sys::Win32::Foundation::{GetLastError, SetLastError};

        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
        let put = host!("ucrtbase.dll", "_wputenv_s": extern "C" fn(*const u16, *const u16) -> i32);
        let (name, value) = (c"ZVERDVD_TEST_READERS", c"one two");
        let (name_w, value_w) = (wide("ZVERDVD_TEST_READERS"), wide("one two"));
        assert_eq!(put(name_w.as_ptr(), value_w.as_ptr()), 0);
        // SAFETY (each block): the host's answers end with a NUL.
        let narrow = |p: *const c_char| unsafe { CStr::from_ptr(p) } == value;
        let same = |p: *const u16| unsafe { std::slice::from_raw_parts(p, 8) } == value_w;

        assert!(narrow(calls::getenv(name.as_ptr())));
        assert!(same(calls::_wgetenv(name_w.as_ptr())));
        let (mut a, mut w) = ([1 as c_char; 32], [1u16; 32]);
        let mut size = 0usize;
        assert_eq!(
            calls::getenv_s(&mut size, a.as_mut_ptr(), 32, name.as_ptr()),
            0
        );
        assert!(narrow(a.as_ptr()) && size == 8);
        size = 0;
        assert_eq!(
            calls::_wgetenv_s(&mut size, w.as_mut_ptr(), 32, name_w.as_ptr()),
            0
        );
        assert!(same(w.as_ptr()) && size == 8);
        let (mut made, mut made_w) = (std::ptr::null_mut(), std::ptr::null_mut());
        size = 0;
        assert_eq!(calls::_dupenv_s(&mut made, &mut size, name.as_ptr()), 0);
        assert!(narrow(made) && size == 8);
        size = 0;
        assert_eq!(
            calls::_wdupenv_s(&mut made_w, &mut size, name_w.as_ptr()),
            0
        );
        assert!(same(made_w) && size == 8);

        // The first call of each finds the host's function; then:
        let (mut a, mut w) = ([1u8; 32], [1u16; 32]);
        for _ in 0..2 {
            // SAFETY: no pointers.
            unsafe { SetLastError(1234) };
            assert_eq!(
                calls::GetEnvironmentVariableA(name.as_ptr(), a.as_mut_ptr(), 32),
                7
            );
            assert_eq!(
                calls::GetEnvironmentVariableW(name_w.as_ptr(), w.as_mut_ptr(), 32),
                7
            );
        }
        // SAFETY: no pointers.
        assert_eq!(unsafe { GetLastError() }, 1234);
        assert!(narrow(a.as_ptr().cast()) && same(w.as_ptr()));
        // `GetComputerNameEx` leaves what the host's own leaves.
        let own = host!("kernel32.dll", "GetComputerNameExW": extern "system" fn(i32, *mut u16, *mut u32) -> i32);
        let ours: extern "system" fn(i32, *mut u16, *mut u32) -> i32 = calls::GetComputerNameExW;
        let left = [own, ours, own, ours].map(|call| {
            let (mut buf, mut size) = ([0u16; 256], 256);
            // SAFETY: no pointers.
            unsafe { SetLastError(1234) };
            let answer = call(1, buf.as_mut_ptr(), &mut size);
            // SAFETY: no pointers.
            (answer, unsafe { GetLastError() })
        });
        assert_eq!(left[2], left[3]);
    }

    /// The answer and the last error are the host's.
    #[cfg(windows)]
    #[test]
    fn a_counted_call_answers_as_the_host() {
        use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
        use windows_sys::Win32::System::SystemInformation::GetComputerNameExW as host_name;

        let (mut host, mut ours) = ([0u16; 256], [0u16; 256]);
        let (mut host_len, mut our_len) = (256, 256);
        // SAFETY: a buffer of the length given.
        let answer = unsafe { host_name(1, host.as_mut_ptr(), &mut host_len) };
        let given = calls::GetComputerNameExW(1, ours.as_mut_ptr(), &mut our_len);
        assert!(given == answer && our_len == host_len && ours == host);
        // Too little room: the same refusal, error and size.
        let null = std::ptr::null_mut();
        let (mut host_len, mut our_len) = (0, 0);
        // SAFETY: no room is claimed.
        let refusal = unsafe { (host_name(1, null, &mut host_len), GetLastError()) };
        let given = calls::GetComputerNameExW(1, null, &mut our_len);
        // SAFETY: no pointers.
        assert_eq!((given, unsafe { GetLastError() }), refusal);
        assert_eq!((given, our_len), (0, host_len));

        // Reads of the name's variables are counted, of others not.
        // SAFETY: no pointers.
        unsafe { SetLastError(0) };
        let absent: Vec<u16> = "VICTORY_NOT_SET_ANYWHERE\0".encode_utf16().collect();
        let got = calls::GetEnvironmentVariableW(absent.as_ptr(), std::ptr::null_mut(), 0);
        // SAFETY: no pointers.
        assert_eq!((got, unsafe { GetLastError() }), (0, 203)); // ERROR_ENVVAR_NOT_FOUND
        calls::getenv(c"ComputerName".as_ptr());
        let asked = lock(&ASKED);
        assert!(asked.iter().any(|(f, _)| *f == "the variable COMPUTERNAME"));
        assert!(!asked.iter().any(|(f, _)| f.contains("NOT_SET")));
    }
}
