//! mac: how the objects that are due are let go at the end of a frame ([`super::memory::reap`]). Two switches, both off by
//! default, that change how and when, never what:
//!
//! - `VICTORY_METAL_RELEASE_BATCH=1` (from WinMac #696, GPL-3.0-or-later): all of a frame's in one call of the bridge, where
//!   each took a call of its own, with the way from Rosetta to the Mac's side and back. `=count`: one by one as before, with
//!   the line. WinMac's gathers what leaves the residency set and the pools' pruning too; here the bridge only holds an
//!   object until the GPU is past it, and lets it go on a queue of its own, away from the frame.
//! - `VICTORY_METAL_REAP_MAX=1` (from Florida v0.10.2, `crates/fds-gpu/src/mem_caps.rs`, GPL-3.0-or-later): no more than
//!   [`MOST`] a frame, or as many as the number says; the rest goes with the next frames. Everything that is due goes where
//!   more than [`TOO_MANY`] wait or the oldest is [`TOO_OLD`] frames late, so that no more memory waits than that.
//!
//! Every 600 passes a line says how many went, how long it took, and how often there was more than the most.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Instant;

/// Florida's three numbers.
const MOST: usize = 2000;
const TOO_MANY: usize = 50_000;
const TOO_OLD: u64 = 64;

/// The least number the switch takes: a frame of driving lets go of some hundreds.
const LEAST: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    /// All in one call.
    together: bool,
    /// The most a frame.
    most: Option<usize>,
    counted: bool,
}

fn read(batch: Option<&str>, max: Option<&str>) -> Asked {
    let batch = batch.map(str::trim).unwrap_or_default();
    let most = match max.map(str::trim).and_then(|v| v.parse::<usize>().ok()) {
        Some(1) => Some(MOST),
        Some(n) if n >= LEAST => Some(n),
        _ => None,
    };
    Asked { together: batch == "1", most, counted: matches!(batch, "1" | "count") || most.is_some() }
}

fn asked() -> Asked {
    static ASKED: OnceLock<Asked> = OnceLock::new();
    *ASKED.get_or_init(|| {
        let var = |name| std::env::var(name).ok();
        let max = var("VICTORY_METAL_REAP_MAX");
        let asked = read(var("VICTORY_METAL_RELEASE_BATCH").as_deref(), max.as_deref());
        if asked.counted {
            tracing::info!(
                together = asked.together,
                most_a_frame = asked.most,
                "VICTORY_METAL_RELEASE_BATCH, VICTORY_METAL_REAP_MAX: how objects are let go at a frame's end (\"objects let go\" every 600 frames)"
            );
        }
        if asked.most.is_none() && max.is_some_and(|v| !matches!(v.trim(), "" | "0")) {
            tracing::warn!("VICTORY_METAL_REAP_MAX is neither 1 (for {MOST}) nor a number from {LEAST}: no limit");
        }
        asked
    })
}

/// How many may go now, with `waiting` in all and the oldest due `late` frames ago.
fn limit(most: Option<usize>, waiting: usize, late: u64) -> usize {
    match most {
        Some(most) if waiting <= TOO_MANY && late < TOO_OLD => most,
        _ => usize::MAX,
    }
}

/// [`limit`] as the switch has it.
pub(super) fn limit_now(waiting: usize, late: u64) -> usize {
    let most = asked().most;
    let limit = limit(most, waiting, late);
    if most.is_some_and(|most| limit > most && waiting > most) {
        ALL_OUT.fetch_add(1, Relaxed);
    }
    limit
}

/// Since the last line: passes, objects, microseconds; the longest pass and the most objects of one; passes that left
/// some for the next, and passes that had to let everything go.
static PASSES: AtomicU64 = AtomicU64::new(0);
static OBJECTS: AtomicU64 = AtomicU64::new(0);
static MICROS: AtomicU64 = AtomicU64::new(0);
static LONGEST: AtomicU64 = AtomicU64::new(0);
static LARGEST: AtomicU64 = AtomicU64::new(0);
static CUT: AtomicU64 = AtomicU64::new(0);
static ALL_OUT: AtomicU64 = AtomicU64::new(0);

/// Lets `objects` go; `more`: others that are due wait for the next frame.
pub(super) fn let_go(m: &super::Metal, objects: &[super::Handle], more: bool) {
    let asked = asked();
    let started = asked.counted.then(Instant::now);
    if asked.together {
        m.release_many(objects);
    } else {
        objects.iter().for_each(|&h| m.release(h));
    }
    let Some(started) = started else { return };
    let (us, n) = (started.elapsed().as_micros() as u64, objects.len() as u64);
    MICROS.fetch_add(us, Relaxed);
    LONGEST.fetch_max(us, Relaxed);
    OBJECTS.fetch_add(n, Relaxed);
    LARGEST.fetch_max(n, Relaxed);
    CUT.fetch_add(more.into(), Relaxed);
    if PASSES.fetch_add(1, Relaxed) + 1 >= 600 {
        let since = [&PASSES, &OBJECTS, &MICROS, &LONGEST, &LARGEST, &CUT, &ALL_OUT].map(|n| n.swap(0, Relaxed));
        tracing::info!("{}", line(asked.together, since));
    }
}

fn line(together: bool, [passes, objects, micros, longest, largest, cut, all_out]: [u64; 7]) -> String {
    format!(
        "metal: objects let go: {objects} in {passes} passes, {}: {:.3} ms a pass, {:.2} ms the longest; {largest} the most in one; {cut} passes left some \
         for the next, {all_out} let all go because too many waited or for too long",
        if together { "a call a pass" } else { "a call each" },
        micros as f64 / 1e3 / passes.max(1) as f64,
        longest as f64 / 1e3
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switches_are_read_apart() {
        let of = |batch, max| {
            let a = read(batch, max);
            (a.together, a.most, a.counted)
        };
        assert_eq!(of(None, None), (false, None, false));
        assert_eq!(of(Some("0"), Some("0")), (false, None, false));
        assert_eq!(of(Some("count"), None), (false, None, true));
        assert_eq!(of(Some(" 1 "), None), (true, None, true));
        assert_eq!(of(None, Some("1")), (false, Some(MOST), true));
        assert_eq!(of(None, Some("512")), (false, Some(512), true));
        assert_eq!(of(None, Some("7")), (false, None, false), "too few to keep up");
    }

    /// The most a frame, but everything where too many wait or for too long; without a most, everything always.
    #[test]
    fn everything_goes_where_too_much_waits() {
        assert_eq!(limit(Some(2000), 5_000, 10), 2000);
        assert_eq!(limit(Some(2000), TOO_MANY, TOO_OLD - 1), 2000);
        assert_eq!(limit(Some(2000), TOO_MANY + 1, 0), usize::MAX);
        assert_eq!(limit(Some(2000), 10, TOO_OLD), usize::MAX);
        assert_eq!(limit(None, 5_000, 0), usize::MAX);
    }

    #[test]
    fn the_line_says_what_went_and_what_waited() {
        let line = line(true, [600, 120_000, 60_000, 2_500, 9_000, 12, 1]);
        assert!(line.contains("120000 in 600 passes, a call a pass: 0.100 ms a pass, 2.50 ms the longest; 9000 the most in one"), "{line}");
        assert!(line.ends_with("12 passes left some for the next, 1 let all go because too many waited or for too long"), "{line}");
    }

    /// Buffers let go in one call are gone once the GPU is past them, like those let go one by one: the bridge's own count
    /// of its buffers' memory says so. None at all is let go too.
    #[test]
    fn objects_let_go_in_one_call_are_gone() {
        let name = "objects_let_go_in_one_call_are_gone";
        let Some(m) = crate::metal::metal() else {
            println!("SKIPPED {name}: no Metal bridge");
            return;
        };
        use crate::metal::bridge::ledger_words as lw;
        // (No multiple of 64 KiB: a buffer of its own, not one of the pool, whose memory is not in this count.)
        const EACH: usize = (4 << 20) + (16 << 10);
        const MANY: usize = 64;
        let held = || m.ledger(lw::FULL).w[lw::BUFFERS];
        let run = |let_go: &dyn Fn(&[crate::metal::Handle])| {
            let many: Vec<_> = (0..MANY).map(|_| m.new_buffer(EACH).expect("a buffer").handle).collect();
            let with = held();
            let_go(&many);
            // The bridge lets them go behind a submission, on a queue of its own. (Other tests' buffers come and go
            // meanwhile: three quarters of ours are enough.)
            let began = Instant::now();
            let gone = || held() + (MANY * EACH * 3 / 4) as u64 <= with;
            while !gone() && began.elapsed().as_secs() < 20 {
                let mut s = crate::metal::Stream::default();
                s.barrier();
                let serial = m.submit_words(s.words()).expect("the stream decodes");
                assert!(m.wait(serial, std::time::Duration::from_secs(5)) >= serial, "{name}: the GPU did not finish");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            gone()
        };
        assert!(run(&|many| many.iter().for_each(|&h| m.release(h))), "{name}: one by one");
        assert!(run(&|many| m.release_many(many)), "{name}: in one call");
        m.release_many(&[]);
        assert_eq!(m.errors(), 0, "{name}");
    }
}
