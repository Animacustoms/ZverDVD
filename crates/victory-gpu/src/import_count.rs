//! mac: `VICTORY_IMPORT_COUNT=1` (off by default), log only: how often the title calls the C library, function by function
//! and thread by thread.
//!
//! In an ARM64 Wine the C library is the Mac's own code and the title is not: a call goes over that border and back, some
//! 36 ns that the function itself does not take. What functions of our own in the title's code would save is that times
//! the calls, and nobody had counted those. The sound's threads are told apart from the others, since a function put in
//! another's place by its name would be the sound's too.
//!
//! Each import counted is bound to a few instructions of its own in place of the function: they add one in a row of the
//! calling thread's, found by the thread's number, and jump to what the import would have been bound to, the program's own
//! copies (`VICTORY_OWN_COPY`) among them. (The number is read from the thread's block, and the block from `gs:[30h]`: in
//! an x86-64 Wine on a Mac `gs` is the Mac's own block of the thread, and `gs:[48h]` is not Windows' there.) They change
//! `rax`, `r10`, `r11` and the flags, which no function counted here is given anything in, write nothing below the stack
//! pointer, and leave the stack as it was: the function returns to the title, and an unwinder sees a function without a
//! frame. For the functions of mathematics they also keep which bits of MXCSR were ever set and ever clear, by way of the
//! caller's home space for the first argument.
//!
//! `qsort` and `bsearch` go over the border at each comparison as well: those are counted by a comparison of ours that
//! calls the title's.
//!
//! What it does not say: time. Two threads alive at once whose numbers are 8,192 apart share a row, and a thread given
//! the number of one of the sound's that has ended is taken for the sound's. The counting slows every call counted, so a
//! frame's time from a run with it is worth nothing.
//!
//! Not counted: names that are data (`?...`, and whatever does not lie in memory that can be run), what the unwinder and
//! `setjmp` are ([`LEFT_ALONE`]), and all of msvcp140 but four functions.

#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::BTreeMap;

const NAME: &str = "VICTORY_IMPORT_COUNT";

/// Whether the switch is on, read once.
fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on(NAME);
        if on {
            tracing::info!(
                "{NAME}=1: the title's calls of the C library are counted by function and thread and logged at each frame line; \
                 every such call is slower for it: no frame time from this run"
            );
        }
        on
    })
}

/// Not to be bound to anything but themselves: they look at the frame they are called from, or are given something in a
/// register the counting changes.
const LEFT_ALONE: [&str; 15] = [
    "__C_specific_handler",
    "__C_specific_handler_noexcept",
    "__CxxFrameHandler",
    "__CxxFrameHandler2",
    "__CxxFrameHandler3",
    "__CxxFrameHandler4",
    "_CxxThrowException",
    "__chkstk",
    "_local_unwind",
    "longjmp",
    "_setjmp",
    "_setjmpex",
    "setjmp",
    "__intrinsic_setjmp",
    "__intrinsic_setjmpex",
];

/// Of msvcp140, whose other names are classes and their data.
const OF_MSVCP: [&str; 4] = ["_Mtx_lock", "_Mtx_unlock", "_Query_perf_counter", "_Xtime_get_ticks"];

/// Whether the title's import of `name` from `dll` is one to count.
fn wanted(dll: &str, name: &str) -> bool {
    let dll = dll.to_ascii_lowercase();
    if name.starts_with('?') || LEFT_ALONE.contains(&name) {
        return false;
    }
    if dll.starts_with("msvcp140") {
        return OF_MSVCP.contains(&name);
    }
    dll == "ucrtbase.dll" || ["api-ms-win-crt-", "vcruntime140", "api-ms-win-core-heap-"].iter().any(|d| dll.starts_with(d))
}

/// Whether `name` is a function of mathematics: its answer can depend on MXCSR.
fn mathematics(name: &str) -> bool {
    const PLAIN: [&str; 37] = [
        "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "ceil", "cos", "cosh", "erf", "erfc", "exp",
        "exp2", "expm1", "floor", "fma", "fmod", "frexp", "hypot", "ldexp", "log", "log10", "log1p", "log2", "lround",
        "modf", "nearbyint", "pow", "remainder", "rint", "round", "sin", "sinh", "sqrt", "tan",
    ];
    const OTHERS: [&str; 13] = [
        "tanh", "trunc", "lrint", "llrint", "llround", "scalbn", "_hypot", "_dtest", "_dsign", "_dclass", "_fdtest", "_fdsign", "_fdclass",
    ];
    let plain = name.strip_suffix('f').unwrap_or(name);
    [name, plain].iter().any(|n| PLAIN.contains(n) || OTHERS.contains(n))
}

/// The counts a thread's row begins with, in place of functions: the comparisons of `qsort` and `bsearch`.
const COMPARISONS: [&str; 2] = ["qsort", "bsearch"];

/// What one thread called since the last line.
#[derive(Debug, Default)]
struct OfThread {
    id: u32,
    sound: bool,
    /// Bits of MXCSR ever set, ever clear, at its calls of mathematics since the start.
    set: u32,
    clear: u32,
    /// By place: [`COMPARISONS`], then the functions.
    calls: Vec<u64>,
}

impl OfThread {
    fn all(&self) -> u64 {
        self.calls.iter().skip(COMPARISONS.len()).sum()
    }
}

/// What was counted between `before` and `now`. A function first counted since has no count in `before`; and a count can
/// be less than it was, where two threads that share a row add to it at once (they take no lock): that is none.
fn since(now: &[u64], before: &[u64]) -> Vec<u64> {
    now.iter().enumerate().map(|(k, &n)| n.saturating_sub(before.get(k).copied().unwrap_or(0))).collect()
}

/// The calls of `threads` by the functions' `names` (one name may have two places), most first.
fn by_name<'a>(names: &'a [String], threads: &[&OfThread]) -> Vec<(u64, &'a str)> {
    let mut sums = BTreeMap::<&str, u64>::new();
    for thread in threads {
        for (name, calls) in names.iter().zip(thread.calls.iter().skip(COMPARISONS.len())) {
            *sums.entry(name).or_default() += calls;
        }
    }
    let mut by: Vec<_> = sums.into_iter().filter(|&(_, n)| n > 0).map(|(name, n)| (n, name)).collect();
    by.sort_unstable_by_key(|&(n, name)| (std::cmp::Reverse(n), name));
    by
}

/// MXCSR over `threads`, in words.
fn floats(threads: &[&OfThread]) -> String {
    let (set, clear) = threads.iter().fold((0, 0), |(s, c), t| (s | t.set, c | t.clear));
    if set | clear == 0 {
        return "no call of mathematics".into();
    }
    let often = |bit: u32| match (set & bit != 0, clear & bit != 0) {
        (true, true) => "at times",
        (true, false) => "always",
        _ => "never",
    };
    let rounding = if set & 0x6000 == 0 { "always" } else { "NOT always" };
    format!("denormals read as zero {}, results flushed to zero {}, rounding to nearest {rounding}", often(0x40), often(0x8000))
}

/// The lines for what `threads` called over `frames` frames; `called` gives a thread's name.
fn lines(names: &[String], threads: &[OfThread], frames: f64, called: impl Fn(u32) -> String) -> Vec<String> {
    let per = |n: u64| n as f64 / frames.max(1.0);
    let list = |by: Vec<(u64, &str)>, most: usize| {
        let text: Vec<_> = by.iter().take(most).map(|&(n, name)| format!("{name} {:.1}", per(n))).collect();
        if text.is_empty() { "none".to_string() } else { text.join(", ") }
    };
    let (sound, others): (Vec<_>, Vec<_>) = threads.iter().filter(|t| t.calls.iter().any(|&n| n > 0)).partition(|t| t.sound);
    let all = |of: &[&OfThread]| per(of.iter().map(|t| t.all()).sum());
    let compared = |of: &[&OfThread]| {
        let of: Vec<_> = COMPARISONS
            .iter()
            .enumerate()
            .map(|(k, name)| format!("{name} {:.1}", per(of.iter().filter_map(|t| t.calls.get(k)).sum())))
            .collect();
        of.join(", ")
    };
    let mut out = Vec::new();
    for (whose, of, most) in [("not the sound's", &others, 40), ("the sound's", &sound, 20)] {
        out.push(format!(
            "imports ({NAME}=1; calls per frame), threads that are {whose}: {:.0} by {} threads: {}; comparisons (each goes over the border too): {}; \
             at the calls of mathematics since the start: {}",
            all(of),
            of.len(),
            list(by_name(names, of), most),
            compared(of),
            floats(of),
        ));
    }
    let mut most: Vec<_> = sound.iter().chain(&others).collect();
    most.sort_unstable_by_key(|t| (std::cmp::Reverse(t.all()), t.id));
    let most: Vec<_> = most
        .iter()
        .take(12)
        .map(|t| {
            let sound = if t.sound { ", the sound's" } else { "" };
            format!("{}{sound}: {:.0} ({})", called(t.id), per(t.all()), list(by_name(names, &[**t]), 5))
        })
        .collect();
    out.push(format!(
        "imports by thread (calls per frame; {} functions counted): {}",
        names.len(),
        if most.is_empty() { "none".into() } else { most.join("; ") }
    ));
    out
}

#[cfg(windows)]
pub use hook::{sound_thread, wrap};
#[cfg(windows)]
pub(crate) use hook::log;

#[cfg(windows)]
mod hook {
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
    use std::sync::{Mutex, MutexGuard};

    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
        PAGE_EXECUTE_WRITECOPY, PAGE_READWRITE, VirtualAlloc, VirtualProtect, VirtualQuery,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId};

    use super::{COMPARISONS, NAME, OfThread, lines, mathematics, on, since, wanted};

    /// A row's bytes, a page: the thread's number, MXCSR's bits (ever set at 8, ever clear at 12), whether the thread is
    /// the sound's (16), then from [`COUNTS`] the counts.
    const ROW: usize = 0x1000;
    const COUNTS: usize = 64;
    /// Rows, one for each thread number (a multiple of 4) up to 8,192 and again from there.
    const ROWS: usize = 2048;
    /// Counts a row has room for.
    const PLACES: usize = (ROW - COUNTS) / 8;

    struct Counted {
        /// The functions, by place less [`COMPARISONS`]; and what is already made: (name, address) to its code.
        names: Vec<String>,
        made: HashMap<(String, usize), usize>,
        /// The rows' counts at the last line: a row is only ever added to.
        before: HashMap<usize, Vec<u64>>,
    }

    static COUNTED: Mutex<Option<Counted>> = Mutex::new(None);
    /// The rows; 0 until the first import is counted.
    static TABLE: AtomicUsize = AtomicUsize::new(0);

    fn counted() -> MutexGuard<'static, Option<Counted>> {
        COUNTED.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn row_of(thread: u32) -> usize {
        (thread as usize / 4 % ROWS) * ROW
    }

    /// The word at `at` of the rows, which are there for good once [`TABLE`] is not 0.
    fn word(table: usize, at: usize) -> &'static AtomicU32 {
        debug_assert!(table != 0 && at + 4 <= ROWS * ROW);
        // SAFETY: inside the rows, aligned, never freed.
        unsafe { AtomicU32::from_ptr((table + at) as *mut u32) }
    }

    fn count(table: usize, row: usize, place: usize) -> &'static AtomicU64 {
        debug_assert!(table != 0 && row < ROWS * ROW && place < PLACES);
        // SAFETY: as in `word`.
        unsafe { AtomicU64::from_ptr((table + row + COUNTS + 8 * place) as *mut u64) }
    }

    /// The instructions that count at `place` and go on to `to`.
    pub(super) fn code(table: usize, place: usize, to: usize, floats: bool) -> Vec<u8> {
        let mut c = Vec::with_capacity(80);
        c.extend([0x65, 0x48, 0x8B, 0x04, 0x25, 0x30, 0, 0, 0]); // mov rax, gs:[30h]: the thread's block
        c.extend([0x8B, 0x40, 0x48]); // mov eax, [rax+48h]: the thread's number
        c.extend([0x41, 0x89, 0xC2]); // mov r10d, eax
        c.extend([0x25, 0xFC, 0x1F, 0, 0]); // and eax, 1FFCh
        c.extend([0xC1, 0xE0, 0x0A]); // shl eax, 10: its row (`row_of`)
        c.extend([0x49, 0xBB]); // mov r11, table
        c.extend((table as u64).to_le_bytes());
        c.extend([0x4C, 0x01, 0xD8]); // add rax, r11
        c.extend([0x44, 0x89, 0x10]); // mov [rax], r10d
        c.extend([0x48, 0xFF, 0x80]); // inc qword [rax + the count's]
        c.extend(((COUNTS + 8 * place) as u32).to_le_bytes());
        if floats {
            c.extend([0x0F, 0xAE, 0x5C, 0x24, 0x08]); // stmxcsr [rsp+8]: home space, the called function's to use
            c.extend([0x44, 0x8B, 0x54, 0x24, 0x08]); // mov r10d, [rsp+8]
            c.extend([0x44, 0x09, 0x50, 0x08]); // or [rax+8], r10d
            c.extend([0x41, 0xF7, 0xD2]); // not r10d
            c.extend([0x44, 0x09, 0x50, 0x0C]); // or [rax+12], r10d
        }
        c.extend([0x49, 0xBB]); // mov r11, to
        c.extend((to as u64).to_le_bytes());
        c.extend([0x41, 0xFF, 0xE3]); // jmp r11
        c
    }

    /// Whether `address` lies in memory that can be run: an import of data does not.
    fn runs(address: usize) -> bool {
        // SAFETY: plain old data the call fills; it reads nothing at `address`.
        let info = unsafe {
            let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            if VirtualQuery(address as *const c_void, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
                return false;
            }
            info
        };
        info.Protect & (PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) != 0
    }

    /// New memory of `size` bytes, zeroes, never freed.
    fn memory(size: usize) -> Option<usize> {
        // SAFETY: fresh memory; nothing that exists is touched.
        let at = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) } as usize;
        (at != 0).then_some(at)
    }

    /// `code` in memory of its own that can be run. An allocation each: another's code may be running meanwhile, and a
    /// page of the Mac's holds four of Windows'.
    fn place_code(code: &[u8]) -> Option<usize> {
        let at = memory(ROW)?;
        let mut was = 0;
        // SAFETY: `at` is a page of ours that nobody else knows of yet, longer than the code.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len());
            if VirtualProtect(at as *const c_void, ROW, PAGE_EXECUTE_READ, &mut was) == 0 {
                return None;
            }
            FlushInstructionCache(GetCurrentProcess(), at as *const c_void, code.len());
        }
        Some(at)
    }

    /// What the title's import of `name` from `dll`, that would be bound to `address`, is bound to: the same address
    /// without the switch, and for what is not counted.
    pub fn wrap(dll: &str, name: &str, address: usize) -> usize {
        if !on() || !wanted(dll, name) {
            return address;
        }
        match counting(name, address) {
            Ok(code) => code,
            Err(why) => {
                tracing::warn!("{NAME}: {name} of {dll} is not counted: {why}");
                address
            }
        }
    }

    /// The code that counts the calls of `name` at `address`, made once.
    pub(super) fn counting(name: &str, address: usize) -> Result<usize, &'static str> {
        let mut counted = counted();
        let of = counted.get_or_insert_with(|| Counted { names: Vec::new(), made: HashMap::new(), before: HashMap::new() });
        let key = (name.to_string(), address);
        if let Some(&code) = of.made.get(&key) {
            return Ok(code);
        }
        if !runs(address) {
            return Err("it is not in memory that can be run");
        }
        let place = COMPARISONS.len() + of.names.len();
        if place >= PLACES {
            return Err("no room for more functions");
        }
        let table = match TABLE.load(Relaxed) {
            0 => {
                let table = memory(ROWS * ROW).ok_or("no memory for the counts")?;
                TABLE.store(table, Relaxed);
                table
            }
            table => table,
        };
        // One of each: a second address by the same name keeps its comparisons uncounted.
        let to = match COMPARISONS.iter().position(|&n| n == name) {
            Some(k) if REAL[k].compare_exchange(0, address, Relaxed, Relaxed).is_ok() => OURS[k](),
            _ => address,
        };
        let code = place_code(&code(table, place, to, mathematics(name))).ok_or("no memory for its code")?;
        of.names.push(key.0.clone());
        of.made.insert(key, code);
        Ok(code)
    }

    /// The calling thread works on the title's sound: its calls are counted apart. Two loads without the switch.
    pub fn sound_thread() {
        if on() {
            mark_sound();
        }
    }

    pub(super) fn mark_sound() {
        let table = TABLE.load(Relaxed);
        if table != 0 {
            // SAFETY: no preconditions.
            word(table, row_of(unsafe { GetCurrentThreadId() }) + 16).store(1, Relaxed);
        }
    }

    pub(super) type Compare = unsafe extern "system-unwind" fn(*const c_void, *const c_void) -> i32;
    type Sort = unsafe extern "system-unwind" fn(*mut c_void, usize, usize, Option<Compare>);
    type Search = unsafe extern "system-unwind" fn(*const c_void, *const c_void, usize, usize, Option<Compare>) -> *mut c_void;

    /// The host's `qsort` and `bsearch`.
    static REAL: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
    const OURS: [fn() -> usize; 2] = [|| sort as *const () as usize, || search as *const () as usize];

    thread_local! {
        /// The title's comparison for the `qsort` or `bsearch` this thread is in.
        pub(super) static COMPARE: Cell<Option<Compare>> = const { Cell::new(None) };
    }

    /// The title's comparison is `compare` until this goes: a comparison may sort, and may leave by an exception.
    pub(super) struct Within(Option<Compare>);

    impl Within {
        pub(super) fn new(compare: Option<Compare>) -> Self {
            Self(COMPARE.replace(compare))
        }
    }

    impl Drop for Within {
        fn drop(&mut self) {
            COMPARE.set(self.0);
        }
    }

    unsafe extern "system-unwind" fn compared<const WHICH: usize>(a: *const c_void, b: *const c_void) -> i32 {
        let table = TABLE.load(Relaxed);
        // SAFETY: no preconditions.
        let row = row_of(unsafe { GetCurrentThreadId() });
        count(table, row, WHICH).fetch_add(1, Relaxed);
        let compare = COMPARE.get().expect("set by the sort or the search this is called from");
        // SAFETY: the title's own function, with the arguments the library gives it.
        unsafe { compare(a, b) }
    }

    unsafe extern "system-unwind" fn sort(base: *mut c_void, n: usize, size: usize, compare: Option<Compare>) {
        let _within = Within::new(compare);
        // SAFETY: the host's `qsort`, stored before this could be called, with the title's arguments. No comparison is
        // the library's to complain of, as ever.
        unsafe {
            let real: Sort = std::mem::transmute(REAL[0].load(Relaxed));
            real(base, n, size, compare.map(|_| compared::<0> as Compare));
        }
    }

    unsafe extern "system-unwind" fn search(
        key: *const c_void,
        base: *const c_void,
        n: usize,
        size: usize,
        compare: Option<Compare>,
    ) -> *mut c_void {
        let _within = Within::new(compare);
        // SAFETY: as in `sort`, the host's `bsearch`.
        unsafe {
            let real: Search = std::mem::transmute(REAL[1].load(Relaxed));
            real(key, base, n, size, compare.map(|_| compared::<1> as Compare))
        }
    }

    /// The functions' names, and each thread's calls since the last time this was asked.
    pub(super) fn take() -> (Vec<String>, Vec<OfThread>) {
        let mut counted = counted();
        let table = TABLE.load(Relaxed);
        let (Some(of), true) = (counted.as_mut(), table != 0) else { return Default::default() };
        let places = COMPARISONS.len() + of.names.len();
        let mut threads = Vec::new();
        for row in (0..ROWS).map(|n| n * ROW) {
            let id = word(table, row).load(Relaxed);
            if id == 0 {
                continue;
            }
            let now: Vec<u64> = (0..places).map(|place| count(table, row, place).load(Relaxed)).collect();
            let before = of.before.entry(row).or_default();
            let calls = since(&now, before);
            *before = now;
            threads.push(OfThread {
                id,
                sound: word(table, row + 16).load(Relaxed) != 0,
                set: word(table, row + 8).load(Relaxed),
                clear: word(table, row + 12).load(Relaxed),
                calls,
            });
        }
        (of.names.clone(), threads)
    }

    /// At the frame line: what was called since the last one, over `frames` presented frames; nothing without the switch.
    pub(crate) fn log(frames: f64) {
        if !on() {
            return;
        }
        let (names, threads) = take();
        for line in lines(&names, &threads, frames, crate::exception_stats::thread_name) {
            tracing::info!("{line}");
        }
    }
}

#[cfg(test)]
mod tests;
