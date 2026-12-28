//! mac: `VICTORY_PATH_TABLE=1` (off by default): empties the table of a path search by its entries instead of by its
//! slots.
//!
//! Every path search of the title keeps the places it has met in a hash table of its own: 52,021 slots, each the head
//! of a chain, and a pool of 24,576 nodes. Before the next search the title empties the table: it stores a null in one
//! slot after the other until it has met as many nodes as are in use. A search meets few places and they lie all over
//! the slots, so nearly all of that is a walk over empty ones.
//!
//! The title takes nodes from the head of the pool's free list and gives none back before the table is emptied. The list
//! starts out in the pool's order. The replacement keeps it in that order, so the nodes in use are the first ones of the
//! pool, and each one's key names its slot. It counts what it finds there: were a node in use anywhere else, it would
//! empty every slot and put the whole list in order again. It does that too when many nodes are in use.
//!
//! The function is compared whole before anything is written, and nothing is placed on another build. About every 5 s of
//! searches a line says how many tables were emptied, and how many of them by all their slots.
//!
//! From WinMac ea2450d (#584, GPL-3.0-or-later; `apps/winmac/src/path_table.rs` and `title_code.rs`), changed: one
//! file, the line, and the test against the title's own function reads the image the other tests here read.

use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The switch.
pub const SWITCH: &str = "VICTORY_PATH_TABLE";

/// The title's function (build 1.0.2.1): `push rsi ; mov rax, [rcx+0F0010h]`. It calls nothing and has one caller, the
/// loop of a thread that searches.
const RVA: usize = 0x55A_E100;
const LEN: usize = 0x82;
/// [`fnv1a`] of its code.
const HASH: u64 = 0x0D09_123A_CD88_D51E;
/// What the detour moves of it.
const ENTRY: [u8; 8] = [0x56, 0x48, 0x8B, 0x81, 0x10, 0x00, 0x0F, 0x00];

/// In a search: the pointer to its table, and the most nodes a search may use, which emptying the table sets.
const TABLE_AT: usize = 0xF_0010;
const MOST_AT: usize = 0xF_001C;
const MOST: u32 = 0x3000;

/// From this many nodes on, emptying all slots is quicker than finding those in use.
const MANY: usize = 6000;

/// The FNV-1a hash of `bytes`.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Whether `code`, the function's bytes in an image, is the function this replaces.
fn is_it(code: &[u8]) -> bool {
    code.len() == LEN && code.starts_with(&ENTRY) && fnv1a(code) == HASH
}

#[repr(C)]
struct Node {
    /// In use, its key; free, the next free node.
    key: u64,
    value: [u64; 3],
    /// In use, the next node of its slot.
    next: *mut Node,
}

/// What emptying a table needs of it.
#[repr(C)]
struct Table {
    slots: *mut *mut Node,
    slot_count: u32,
    _0c: u32,
    used: u32,
    _14: u32,
    _18: usize,
    pool: *mut Node,
    free: *mut Node,
    node_count: u32,
}

const _: () = {
    assert!(size_of::<Node>() == 40 && std::mem::offset_of!(Node, next) == 0x20);
    assert!(std::mem::offset_of!(Table, used) == 0x10 && std::mem::offset_of!(Table, pool) == 0x20);
    assert!(std::mem::offset_of!(Table, free) == 0x28 && std::mem::offset_of!(Table, node_count) == 0x30);
};

impl Table {
    /// Empties the table. Whether that took all its slots.
    ///
    /// # Safety
    /// A table of the title's, or one laid out as they are, that no other thread uses meanwhile.
    unsafe fn empty(&mut self) -> bool {
        let used = self.used as usize;
        let mut whole = false;
        if used != 0 && self.slot_count != 0 {
            // SAFETY: the caller's promise.
            unsafe {
                if used >= MANY || !self.unlink_first(used) {
                    whole = true;
                    self.slots.write_bytes(0, self.slot_count as usize);
                    self.free_first(self.node_count as usize, null_mut());
                }
            }
        }
        self.used = 0;
        whole
    }

    /// Empties the slots of the pool's first `used` nodes and gives these back. `false`, with only some slots emptied,
    /// if they are not the `used` nodes in use.
    ///
    /// # Safety
    /// As [`Table::empty`].
    unsafe fn unlink_first(&mut self, used: usize) -> bool {
        if used > self.node_count as usize {
            return false;
        }
        // SAFETY: the caller's promise; the pool has `node_count` nodes, a chain's nodes are the pool's, and the
        // remainder names one of the `slot_count` slots.
        unsafe {
            let first = self.pool..self.pool.add(used);
            let mut met = 0;
            for i in 0..used {
                let slot = (*self.pool.add(i)).key % u64::from(self.slot_count);
                let mut node = self.slots.add(slot as usize).replace(null_mut());
                while !node.is_null() {
                    met += 1;
                    if met > used || !first.contains(&node) {
                        return false;
                    }
                    node = (*node).next;
                }
            }
            if met < used {
                return false;
            }
            self.free_first(used, self.free);
        }
        true
    }

    /// Makes the free list the pool's first `n` nodes in order, then `rest`.
    ///
    /// # Safety
    /// As [`Table::empty`]; the pool has `n` nodes, one or more, and none of them is in use or in `rest`.
    unsafe fn free_first(&mut self, n: usize, rest: *mut Node) {
        // SAFETY: the caller's promise.
        unsafe {
            for i in 1..n {
                (*self.pool.add(i - 1)).key = self.pool.add(i) as u64;
            }
            (*self.pool.add(n - 1)).key = rest as u64;
        }
        self.free = self.pool;
    }
}

/// Tables emptied, those by all their slots, and the nodes that were in use, since the last line.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// The clock is read at one emptying in this many.
const TOLD_EVERY: u64 = 64;

fn count(used: u32, whole: bool) {
    let n = COUNTS[0].fetch_add(1, Relaxed);
    COUNTS[1].fetch_add(u64::from(whole), Relaxed);
    COUNTS[2].fetch_add(u64::from(used), Relaxed);
    if n % TOLD_EVERY != 0 {
        return;
    }
    static SAID: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(mut said) = SAID.try_lock() else { return };
    let now = Instant::now();
    if said.is_some_and(|at| now.duration_since(at) < Duration::from_secs(5)) {
        return;
    }
    *said = Some(now);
    tracing::info!("{}", line(COUNTS.each_ref().map(|n| n.swap(0, Relaxed))));
}

fn line([emptied, whole, used]: [u64; 3]) -> String {
    format!(
        "{SWITCH}=1: {emptied} path searches' tables emptied since the last line, {:.0} places in each, {whole} of them by all their slots",
        used as f64 / emptied.max(1) as f64
    )
}

/// In place of the title's function.
///
/// # Safety
/// `search` is a search of the title's, called by the thread that runs it.
unsafe extern "system" fn empty(search: usize) {
    // SAFETY: the caller's promise.
    unsafe {
        let table = &mut **((search + TABLE_AT) as *const *mut Table);
        let used = table.used;
        let whole = table.empty();
        *((search + MOST_AT) as *mut u32) = MOST;
        count(used, whole);
    }
}

/// With `value` (of [`SWITCH`]) `1`, replaces the function in the image of `size` bytes at `base`: the start-up line,
/// `None` without the switch.
///
/// # Safety
/// `base` is the mapped title image; no title thread runs yet.
#[cfg(windows)]
pub unsafe fn at_start(value: Option<&str>, base: usize, size: usize) -> Option<String> {
    if value.map(str::trim) != Some("1") {
        return None;
    }
    let known = RVA + LEN <= size && {
        // SAFETY: inside the image, just checked.
        is_it(unsafe { std::slice::from_raw_parts((base + RVA) as *const u8, LEN) })
    };
    if !known {
        return Some(format!("not applied: title+{RVA:#x} is not the code expected (another build?)"));
    }
    static AS_IT_WAS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    // SAFETY: the caller's promises; the function was compared whole, and its first two instructions are moved.
    Some(match unsafe { crate::detour::detour(base + RVA, &ENTRY, &[], empty as *const () as usize, &AS_IT_WAS) } {
        Ok(()) => "on: a path search's table is emptied by its entries".to_owned(),
        Err(why) => format!("not applied: {why}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const SLOTS: u32 = 52_021;
    const NODES: usize = 24_576;

    /// A search as the title lays it out, as far as its table goes: the pool in it, the pointer to the table, the limit.
    struct Search {
        memory: Vec<u64>,
        table: Box<Table>,
        slots: Vec<*mut Node>,
    }

    impl Search {
        fn new() -> Search {
            let mut s = Search {
                memory: vec![0; MOST_AT / 8 + 1],
                slots: vec![null_mut(); SLOTS as usize],
                table: Box::new(Table {
                    slots: null_mut(),
                    slot_count: SLOTS,
                    _0c: 0,
                    used: 0,
                    _14: 0,
                    _18: 0,
                    pool: null_mut(),
                    free: null_mut(),
                    node_count: NODES as u32,
                }),
            };
            s.table.slots = s.slots.as_mut_ptr();
            // The pool starts 8 bytes in.
            s.table.pool = s.memory[1..].as_mut_ptr().cast();
            // SAFETY: the pool is `NODES` nodes long, up to the pointer to the table.
            unsafe { s.table.free_first(NODES, null_mut()) };
            s.memory[TABLE_AT / 8] = (&raw mut *s.table) as u64;
            s.limit(MOST);
            s
        }

        fn address(&mut self) -> usize {
            self.memory.as_mut_ptr() as usize
        }

        fn limit(&mut self, most: u32) {
            // SAFETY: the last word of `memory` holds it.
            unsafe { *((self.address() + MOST_AT) as *mut u32) = most };
        }

        /// The node of `key`, taken from the free list if there was none, as the title takes it.
        fn meet(&mut self, key: u64) -> *mut Node {
            let slot = &mut self.slots[(key % u64::from(SLOTS)) as usize];
            let mut node = *slot;
            // SAFETY: chains and the free list hold nodes of the pool.
            unsafe {
                while !node.is_null() {
                    if (*node).key == key {
                        return node;
                    }
                    node = (*node).next;
                }
                // (The title can raise a search's limit from [`MOST`] to all the pool's nodes.)
                assert!((self.table.used as usize) < NODES);
                let node = self.table.free;
                self.table.free = (*node).key as *mut Node;
                *node = Node { key, value: [key; 3], next: *slot };
                *slot = node;
                self.table.used += 1;
                node
            }
        }

        /// Whether the table is empty and every node on the free list once; whether that list is in order.
        fn is_empty(&mut self) -> (bool, bool) {
            let (mut on_list, mut in_order) = (vec![false; NODES], true);
            let (mut node, mut n) = (self.table.free, 0);
            while !node.is_null() {
                // SAFETY: a node of the pool, checked by `on_list`'s bounds before it is read.
                let i = unsafe { node.offset_from(self.table.pool) } as usize;
                if std::mem::replace(&mut on_list[i], true) {
                    return (false, false);
                }
                in_order &= i == n;
                n += 1;
                // SAFETY: as above.
                node = unsafe { (*node).key } as *mut Node;
            }
            let limit = self.memory[MOST_AT / 8] >> 32;
            let empty = n == NODES && self.table.used == 0 && self.slots.iter().all(|s| s.is_null()) && limit == u64::from(MOST);
            (empty, in_order)
        }
    }

    /// The same numbers each time.
    struct Dice(u64);
    impl Dice {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            (self.0 >> 33) % n
        }
        /// An address as the title's keys are, of one of `places` places.
        fn key(&mut self, places: u64) -> u64 {
            0x2_1000_0000 + 0x2c * self.below(places)
        }
    }

    #[test]
    fn a_function_is_known_by_its_whole_code() {
        // The published check value of FNV-1a.
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
        let mut code = vec![0; LEN];
        code[..ENTRY.len()].copy_from_slice(&ENTRY);
        assert!(!is_it(&code) && !is_it(&ENTRY) && !is_it(&[]), "the entry alone is not the function");
        assert_eq!(line([4, 1, 100]), "VICTORY_PATH_TABLE=1: 4 path searches' tables emptied since the last line, 25 places in each, 1 of them by all their slots");
    }

    /// Searches of all sizes one after the other on one table, each checked against a map that starts empty.
    #[test]
    fn every_search_starts_on_an_empty_table() {
        let (mut s, mut dice) = (Search::new(), Dice(3));
        for round in 0..400 {
            let met = match round % 8 {
                0 if round % 80 == 40 => 24_000,
                0 => 0,
                1 => 1,
                7 => MANY as u64 - 50 + dice.below(100),
                6 => dice.below(u64::from(MOST)),
                _ => dice.below(400),
            };
            let mut plain = HashMap::new();
            for _ in 0..met {
                let key = dice.key(1 << 20);
                let node = s.meet(key);
                assert_eq!(*plain.entry(key).or_insert(node), node, "one node for a key");
                // SAFETY: a node of the pool.
                assert_eq!(unsafe { ((*node).key, (*node).value) }, (key, [key; 3]));
            }
            assert_eq!(s.table.used as usize, plain.len());
            s.limit(7);
            // SAFETY: a search of ours, laid out as the title's.
            unsafe { empty(s.address()) };
            assert_eq!(s.is_empty(), (true, true), "round {round}, {met} met");
        }
    }

    /// The nodes in use are not the pool's first ones: a free list in another order, as the title's own function leaves
    /// it, or a node given back during the search.
    #[test]
    fn nodes_in_use_elsewhere_are_found_too() {
        let mut dice = Dice(9);
        for round in 0..60 {
            let mut s = Search::new();
            // The free list the other way around, or with two nodes changed over.
            let turned = match round % 3 {
                0 => (0..NODES).rev().collect::<Vec<_>>(),
                1 => (0..NODES).map(|i| if i < 2 { 1 - i } else { i }).collect(),
                _ => (0..NODES).map(|i| [i, 5000, 3][usize::from(i == 3) + 2 * usize::from(i == 5000)]).collect(),
            };
            for pair in turned.windows(2) {
                // SAFETY: nodes of the pool.
                unsafe { (*s.table.pool.add(pair[0])).key = s.table.pool.add(pair[1]) as u64 };
            }
            // SAFETY: as above.
            unsafe {
                (*s.table.pool.add(turned[NODES - 1])).key = 0;
                s.table.free = s.table.pool.add(turned[0]);
            }
            for _ in 0..1 + dice.below(500) {
                s.meet(dice.key(1 << 20));
            }
            // SAFETY: a search of ours.
            unsafe { empty(s.address()) };
            assert_eq!(s.is_empty(), (true, true), "round {round}");
        }
    }

    #[test]
    fn a_table_not_made_yet_stays_as_it_is() {
        let mut s = Search::new();
        s.table.slot_count = 0;
        s.limit(1);
        // SAFETY: a search of ours.
        unsafe { empty(s.address()) };
        assert_eq!(s.is_empty(), (true, true));
    }

    /// Beside the title's own function, from the user's copy of the image (`VICTORY_TEST_TITLE_IMAGE`, as `hot_code`'s
    /// tests; skipped without it): the same searches leave both tables empty, each node on the free list once, and the
    /// same limit; and what each takes, printed.
    #[test]
    #[cfg(windows)]
    fn the_titles_own_leaves_the_same() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        type Empty = unsafe extern "system" fn(usize);
        let Some(path) = std::env::var_os("VICTORY_TEST_TITLE_IMAGE").filter(|p| !p.is_empty()) else {
            eprintln!("SKIPPED: VICTORY_TEST_TITLE_IMAGE names no image");
            return;
        };
        let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let u16_at = |at: usize| usize::from(u16::from_le_bytes(file[at..at + 2].try_into().unwrap()));
        let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let pe = u32_at(0x3c);
        let (sections, table) = (u16_at(pe + 6), pe + 24 + u16_at(pe + 20));
        let code = (0..sections)
            .map(|i| table + 40 * i)
            .find_map(|s| {
                let (len, va, raw) = (u32_at(s + 16), u32_at(s + 12), u32_at(s + 20));
                (va..va + len).contains(&RVA).then(|| &file[raw + RVA - va..][..LEN])
            })
            .expect("the function's section");
        assert!(is_it(code), "the function is not in this image");
        // SAFETY: fresh memory, written inside it; the function calls nothing and holds no address, so it runs anywhere.
        let title: Empty = unsafe {
            let at = VirtualAlloc(std::ptr::null(), LEN, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE).cast::<u8>();
            assert!(!at.is_null());
            at.copy_from_nonoverlapping(code.as_ptr(), LEN);
            std::mem::transmute(at)
        };
        let ways = [title, empty as Empty];
        let mut dice = Dice(5);
        for met in [0usize, 1, 10, 100, 300, 1000, 3000, 5900, 6000, 12_000, 24_000] {
            let mut tables = ways.map(|_| Search::new());
            let mut best = [f64::MAX; 2];
            for _ in 0..20 {
                let keys: Vec<u64> = (0..met).map(|_| dice.key(1 << 22)).collect();
                for ((f, s), best) in ways.iter().zip(&mut tables).zip(&mut best) {
                    for &key in &keys {
                        s.meet(key);
                    }
                    s.limit(7);
                    let from = Instant::now();
                    // SAFETY: a search of ours, laid out as the title's.
                    unsafe { f(s.address()) };
                    *best = best.min(from.elapsed().as_secs_f64() * 1e6);
                    assert!(s.is_empty().0, "{met} met");
                }
            }
            println!("{met:>6} places met: emptying takes {:.2} us (the title's), {:.2} us (ours)", best[0], best[1]);
        }
    }
}
