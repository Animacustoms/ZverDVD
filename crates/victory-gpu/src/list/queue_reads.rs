//! mac (`VICTORY_QUEUE_ORDER=2|3`, log only): what the graphics segments that
//! went before a late compute segment ([`crate::metal::queue_order`]) touch of
//! what it touches, by the pieces of [`super::frame_seam`].
//!
//! `queue order reads` says, every 5 s, of the late compute segments:
//!
//! - `pairs sure` and `may`: pairs of programs where a graphics segment read
//!   what the compute writes (`may`: one of the two only opened it for
//!   unordered access, by which it may be read and written). On the console the compute could have written it by then: the reader has what
//!   was there before. To be 0; `other` counts the pairs the other way (the
//!   graphics segment wrote what the compute reads or writes).
//! - **`open` is to be read first.** `compute open writes`: late segments with
//!   a program whose writes are not all known; `gfx open reads`: graphics
//!   segments whose reads are not. With either, 0 pairs is no proof. With the
//!   value 2, whatever a program takes from the heap is open; most of the
//!   title's compute writes so.
//! - `not read`: segments recorded in a frame that was not read (every fourth
//!   is), or too long, or too far back.
//! - `sides ms`: the time the submissions took to put together what their
//!   lists touch, on the title's submitting thread; `met in`: that of the
//!   counting, on a thread of its own; `left out`: late segments there was no
//!   time for.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::frame_seam::{Log, What, meet, touched};
use super::light_sets::Access;

/// What is told of a program that takes resources from the heap, where the
/// translation does not list them ([`super::light_sets::Dispatch::stop`]).
pub(super) const HEAP_READ: &str = "heap resources not listed, Read";
pub(super) const HEAP_WRITE: &str = "heap resources not listed, MayWrite";

/// What a segment touches.
#[derive(Clone, Debug, Default)]
pub(crate) struct Side {
    touches: HashSet<(Arc<str>, Access, What)>,
    open_reads: bool,
    open_writes: bool,
    not_read: bool,
}

/// What each of a list's `segments` touches.
pub(crate) fn sides(log: Option<&Log>, segments: usize) -> Vec<Arc<Side>> {
    let not_read = || Arc::new(Side { not_read: true, ..Side::default() });
    let Some(log) = log else { return vec![Arc::default(); segments] };
    if log.lacks || log.cuts.len() != segments {
        return (0..segments).map(|_| not_read()).collect();
    }
    let mut from = 0;
    log.cuts
        .iter()
        .map(|&to| {
            let mut side = Side::default();
            for p in log.pieces.get(from..to).unwrap_or_default() {
                let (name, touches, _) = touched(p, &log.places);
                let name: Arc<str> = name.replace(' ', "-").into();
                side.touches.extend(touches.into_iter().map(|(access, what)| (name.clone(), access, what)));
                let (reads, writes) = p.open();
                side.open_reads |= reads;
                side.open_writes |= writes;
            }
            from = to;
            Arc::new(side)
        })
        .collect()
}

/// A late compute segment and the graphics segments before it, as they are
/// kept for the counting (none: no longer).
pub(crate) type Case = (Option<Arc<Side>>, Vec<Option<Arc<Side>>>);

/// The longest a line's cases are counted.
const COUNTED_FOR: Duration = Duration::from_secs(2);

/// Counts `cases` and says the line, on a thread of its own.
pub(crate) fn say(cases: Vec<Case>, heap: bool, sides_ns: u64) {
    let count = move || {
        let (began, mut reads) = (Instant::now(), Reads { sides_ns, ..Reads::default() });
        for (compute, before) in &cases {
            if began.elapsed() > COUNTED_FOR {
                reads.left_out += 1;
                continue;
            }
            reads.late(compute.as_deref(), before.iter().map(Option::as_deref));
        }
        reads.met_in = began.elapsed();
        tracing::info!("{}", reads.line(heap));
    };
    if let Err(e) = std::thread::Builder::new().name("queue order".into()).spawn(count) {
        tracing::warn!(error = %e, "VICTORY_QUEUE_ORDER: no thread to count on: a line is left out");
    }
}

/// The late compute segments of a line.
#[derive(Default)]
struct Reads {
    late: u64,
    open_writes: u64,
    late_not_read: u64,
    before: u64,
    open_reads: u64,
    before_not_read: u64,
    /// Sure, may, other.
    pairs: [u64; 3],
    left_out: u64,
    sides_ns: u64,
    met_in: Duration,
    resources: HashMap<String, u64>,
    programs: HashMap<String, u64>,
}

impl Reads {
    /// A compute segment that touches `compute` went behind the graphics
    /// segments `before`, which it could have run beside.
    fn late<'a>(&mut self, compute: Option<&Side>, before: impl Iterator<Item = Option<&'a Side>>) {
        self.late += 1;
        let Some(compute) = compute else {
            self.late_not_read += 1;
            return;
        };
        self.open_writes += u64::from(compute.open_writes);
        self.late_not_read += u64::from(compute.not_read);
        for side in before {
            self.before += 1;
            let Some(side) = side else {
                self.before_not_read += 1;
                continue;
            };
            self.open_reads += u64::from(side.open_reads);
            self.before_not_read += u64::from(side.not_read);
            // Each pair of programs once a segment, a resource once for the pair.
            let mut met: HashSet<(usize, &str, &str, String)> = HashSet::new();
            for (c, ca, cw) in &compute.touches {
                for (g, ga, gw) in &side.touches {
                    if *ca == Access::Read && *ga == Access::Read {
                        continue;
                    }
                    // (`memory`: Metal memory of its own each, no meeting for the GPU.)
                    let Some((how, ..)) = meet(*cw, *gw).filter(|m| m.0 != "memory") else { continue };
                    let kind = match (ca, ga) {
                        (Access::Written, Access::Read) => 0,
                        // (Opened for unordered access by the graphics one: it may read it.)
                        (Access::MayWrite, Access::Read) | (Access::Written | Access::MayWrite, Access::MayWrite) => 1,
                        _ => 2,
                    };
                    met.insert((kind, &**c, &**g, format!("{how}:{}", cw.named())));
                }
            }
            let mut pairs: HashSet<(usize, &str, &str)> = HashSet::new();
            for (kind, c, g, resource) in met {
                pairs.insert((kind, c, g));
                if kind != 2 {
                    *self.resources.entry(resource).or_default() += 1;
                }
            }
            for (kind, c, g) in pairs {
                self.pairs[kind] += 1;
                if kind != 2 {
                    *self.programs.entry(format!("{c}<{g}:{}", ["sure", "may"][kind])).or_default() += 1;
                }
            }
        }
    }

    fn line(&self, heap: bool) -> String {
        let top = |all: &HashMap<String, u64>| {
            let mut all: Vec<_> = all.iter().collect();
            all.sort_unstable_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
            let said: Vec<String> = all.iter().take(12).map(|(name, n)| format!("{name} x{n}")).collect();
            if said.is_empty() { "-".to_owned() } else { said.join("; ") }
        };
        format!(
            "queue order reads (5 s; heap resources {}; 0 pairs prove nothing where writes or reads are open): late compute segments={} open writes={} not read={}; gfx segments before them={} open reads={} not read={}; \
             pairs sure={} may={} other={}; left out={} sides ms={:.1} met in {:.1} ms; resources: {}; programs: {}",
            if heap { "listed" } else { "NOT listed" },
            self.late,
            self.open_writes,
            self.late_not_read,
            self.before,
            self.open_reads,
            self.before_not_read,
            self.pairs[0],
            self.pairs[1],
            self.pairs[2],
            self.left_out,
            self.sides_ns as f64 / 1e6,
            self.met_in.as_secs_f64() * 1e3,
            top(&self.resources),
            top(&self.programs),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::frame_seam::tests::{piece, place};
    use super::super::light_sets::Domain::{self, Texture};
    use super::*;
    use Access::{MayWrite, Read, Written};

    fn log(segments: &[&[(&str, &[(Domain, Access, u64, u64)])]]) -> Log {
        let mut log = Log::default();
        log.places = [1, 2, 3, 4, 5, 6].map(|r| (r, place(r))).into();
        for segment in segments {
            log.pieces.extend(segment.iter().map(|(name, touches)| piece(name, touches, [false; 2])));
            log.cuts.push(log.pieces.len());
        }
        log
    }

    #[test]
    fn a_reader_before_a_late_writer_is_named() {
        let gfx = sides(
            Some(&log(&[
                &[("draw aaaa", &[(Texture, Read, 4, 1)]), ("draw aaaa", &[(Texture, Read, 4, 1)])],
                &[("draw bbbb", &[(Texture, Read, 5, 1)]), ("pass", &[(Texture, Written, 3, 1)])],
            ])),
            2,
        );
        let compute = sides(Some(&log(&[&[("cccc", &[(Texture, Written, 4, 1), (Texture, MayWrite, 5, 1), (Texture, Read, 3, 1)])]])), 1);
        let mut reads = Reads::default();
        reads.late(Some(&compute[0]), gfx.iter().map(|s| Some(&**s)));
        assert_eq!((reads.late, reads.before, reads.pairs), (1, 2, [1, 1, 1]));
        assert_eq!(
            reads.line(true),
            "queue order reads (5 s; heap resources listed; 0 pairs prove nothing where writes or reads are open): late compute segments=1 open writes=0 not read=0; gfx segments before them=2 open reads=0 not read=0; \
             pairs sure=1 may=1 other=1; left out=0 sides ms=0.0 met in 0.0 ms; resources: same:0x4:64x32:f70 x1; same:0x5:64x32:f70 x1; programs: cccc<draw-aaaa:sure x1; cccc<draw-bbbb:may x1"
        );
    }

    /// What a graphics program opened for unordered access it may have read.
    #[test]
    fn one_opened_for_unordered_access_may_be_a_reader() {
        // (4 and 6: a program's touches of 4 and 5 by the same access become one, from 4 on.)
        let gfx = sides(Some(&log(&[&[("draw aaaa", &[(Texture, MayWrite, 4, 1), (Texture, MayWrite, 6, 1), (Texture, Written, 3, 1)])]])), 1);
        let compute = sides(Some(&log(&[&[("cccc", &[(Texture, Written, 4, 1)]), ("dddd", &[(Texture, MayWrite, 6, 1)]), ("eeee", &[(Texture, Written, 3, 1)])]])), 1);
        let mut reads = Reads::default();
        reads.late(Some(&compute[0]), gfx.iter().map(|s| Some(&**s)));
        assert_eq!(reads.pairs, [0, 2, 1]);
        assert_eq!((reads.resources.len(), reads.programs.len()), (2, 2));
        // One no longer kept, and a late one with nothing known, are told.
        reads.late(Some(&compute[0]), [None].into_iter());
        reads.late(None, [None].into_iter());
        assert_eq!((reads.late, reads.late_not_read, reads.before, reads.before_not_read), (3, 1, 2, 1));
    }

    /// What was not read, or not known, says so and is no silent 0.
    #[test]
    fn what_is_not_known_is_told() {
        let mut lacks = log(&[&[]]);
        lacks.lacks = true;
        assert!(sides(Some(&lacks), 1)[0].not_read);
        assert!(sides(Some(&log(&[&[]])), 2).iter().all(|s| s.not_read), "other cuts than segments");
        assert!(sides(None, 1).iter().all(|s| !s.not_read && s.touches.is_empty()));
        let mut by_heap = log(&[&[("cccc", &[])]]);
        by_heap.pieces[0].dispatch.stop(HEAP_WRITE.to_owned());
        let side = &sides(Some(&by_heap), 1)[0];
        assert!(side.open_writes && side.open_reads, "it may be read through too");
        let mut written = log(&[&[("cccc", &[])]]);
        written.pieces[0].dispatch.stop("run: no load, texture Written".to_owned());
        let side = &sides(Some(&written), 1)[0];
        assert!(side.open_writes && !side.open_reads);
        // A program that reads title memory by address.
        let mut by_address = log(&[&[("draw aaaa", &[])]]);
        by_address.pieces[0].memory = [true, false];
        let side = &sides(Some(&by_address), 1)[0];
        assert!(side.open_reads && !side.open_writes);
    }
}
