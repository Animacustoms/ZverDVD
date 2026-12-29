//! Mac ([`Mac::mesh_pull_cull`] 3, and 4 which also counts;
//! `VICTORY_METAL_PULL_CULL=groups`): a mesh program's compute form writes
//! no vertices to the scratch ring for a thread group (a meshlet) that
//! cannot show.
//!
//! The form that culls triangle by triangle (1) writes every vertex as
//! without it: in the game it cost more than it gave. Here one test of the
//! whole group stands before the writing. A group cannot show where
//! - every vertex of it is beyond one and the same side of the clip volume
//!   in x or y (x < -w, x > w, y < -w, y > w): each of its triangles then
//!   lies wholly beyond that side and reaches no pixel, whatever the draw's
//!   state (what faces away, depth, blending, the viewport); or
//! - the title gave it no primitive, or culled every one.
//!
//! Depth is not looked at (a draw may clamp it), nor which way a triangle
//! faces. Every comparison fails for a NaN: such a vertex keeps its group. A
//! primitive with an index outside the group, whose vertex this group does
//! not know, keeps it too. (A primitive of a vertex no thread exports reads
//! what the ring held before, with this and without; so does another group's
//! that names a vertex of one left out: neither is a primitive of the
//! console's.)
//!
//! What the ring then holds of such a group: each primitive is the group's
//! first vertex thrice, as one the title culled is, and that vertex alone is
//! written, if its thread exports one; the draw's number of indices, and so
//! each primitive's number, is unchanged. A group that may show leaves what
//! the plain form leaves.
//!
//! For this the thread keeps what it exports (`pull_once`'s way, for the
//! vertex's channels too) to the program's one end, where every thread comes
//! once, whatever its way. There each host wave of 32 joins its lanes' word
//! of five bits, hands it to the others through the group's shared memory at
//! one barrier (none for a group of one wave), and the thread writes.
use super::*;

/// The word of a primitive that is culled.
const CULLED: u32 = 1 << 31;
/// The bits of a thread's word: beyond each of the four sides, and no
/// primitive of the title's.
const SIDES: u32 = 0xF;
const NO_PRIMITIVE: u32 = 0x10;
/// `Mac::mesh_pull_cull` of the form that counts too.
const COUNTED: u8 = 4;
/// The lanes of a host wave.
const WAVE: u32 = 32;

/// Of what a thread keeps ([`Held::words`]): its primitive, whether it
/// exported a vertex, then the channels.
const PRIMITIVE: usize = 0;
const EXPORTED: usize = 1;
const CHANNELS: usize = 2;

/// Which blocks have an export before them on some way: `sites` are the
/// blocks with one, `preds` a block's. In the others the thread still keeps
/// what it began with.
fn past<P: Iterator<Item = usize>>(sites: &[usize], count: usize, preds: impl Fn(usize) -> P) -> Vec<bool> {
    let mut past = vec![false; count];
    loop {
        let mut more = false;
        for b in 0..count {
            if !past[b] && preds(b).any(|q| past[q] || sites.contains(&q)) {
                past[b] = true;
                more = true;
            }
        }
        if !more {
            return past;
        }
    }
}

/// What a thread exports, on its way to the program's end.
#[derive(Debug)]
pub(super) struct Held {
    /// The channels kept, as [`Self::words`] from [`CHANNELS`] on: output
    /// element and channel, in order. Those the ring holds.
    channels: Vec<(usize, u8)>,
    /// Channels some export of the program stores.
    stored: Vec<bool>,
    /// At the program's start.
    initial: Vec<V>,
    /// In the block at hand.
    words: Vec<V>,
    /// By IR block: whether an export may be behind it at its start.
    past: Vec<bool>,
    /// By IR block: whether it has an export.
    site: Vec<bool>,
    /// By IR block: the words at its end, once it is lowered.
    out: Vec<Option<Vec<V>>>,
    /// Joins: the value, which word it is, its IR block.
    phis: Vec<(V, usize, usize)>,
    /// The ways out of the program: DXIL block, the words there.
    ends: Vec<(usize, Vec<V>)>,
    /// The program's one end.
    end: usize,
    /// The group's shared memory: a dword a host wave (none: one wave).
    memory: Option<V>,
}

impl Held {
    /// The words at the end of IR block `q`; `None`: not lowered yet.
    fn at_end(&self, q: usize) -> Option<&Vec<V>> {
        if self.past[q] || self.site[q] { self.out[q].as_ref() } else { Some(&self.initial) }
    }
}

impl Lower<'_> {
    /// At the program's start: the thread keeps what it exports from here
    /// on. An error where the form cannot be had (the caller then takes the
    /// plain one, `pipeline::translate_pull`).
    pub(super) fn pull_groups_begin(&mut self) -> Result<(), Why> {
        let (p, block) = (self.x.p, &self.block);
        let count = p.blocks.len();
        let mut site = vec![false; count];
        for (s, e) in &self.exports {
            let kept = matches!(e.target, Target::Primitive | Target::Position(_) | Target::Param { .. });
            if kept && block[s.0].is_some() {
                site[s.0] = true;
            }
        }
        let sites: Vec<usize> = (0..count).filter(|&b| site[b]).collect();
        let past = past(&sites, count, |b| p.blocks[b].preds.iter().copied().filter(move |&q| block[q].is_some()));
        if block.iter().zip(&past).any(|(&d, &p)| p && d == Some(self.s.entry)) {
            return Err("mesh pull groups: a way back to the program's start");
        }
        let places = mesh::pull_places(&self.s.outputs, self.x.mac.pull_keep.as_ref()).0;
        let position = self.s.outputs.iter().position(|o| o.kind == 3 && o.row.is_some()).ok_or("mesh pull groups: no position")?;
        if places[position].is_none_or(|p| (p.first, p.cols, p.packed) != (0, 4, false)) {
            return Err("mesh pull groups: a position the ring does not hold whole");
        }
        let channels: Vec<(usize, u8)> = places
            .iter()
            .enumerate()
            .filter_map(|(id, p)| p.map(|p| (id, p)))
            .flat_map(|(id, p)| (p.first..p.first + p.cols).map(move |c| (id, c)))
            .collect();
        // (A channel no way has exported yet is read by nothing but the
        // position's test, which then does not count.)
        let i32t = self.s.t.i32;
        let mut initial = vec![self.s.m.i32(CULLED), self.s.m.bool(false)];
        for &(id, _) in &channels {
            initial.push(if id == position { self.s.m.i32(0) } else { self.s.m.undef(i32t) });
        }
        let waves = self.s.threads.expect("mesh")[0].div_ceil(WAVE);
        let memory = (waves > 1).then(|| {
            let array = self.s.m.array(waves, i32t);
            self.s.m.global("pull_groups", array, 3)
        });
        let end = self.s.m.new_block();
        self.s.wave_size = Some(WAVE);
        // (In the entry block, for the end.)
        self.pull_base();
        self.pull_groups = Some(Held {
            stored: vec![false; channels.len()],
            channels,
            words: initial.clone(),
            initial,
            past,
            site,
            out: vec![None; count],
            phis: Vec::new(),
            ends: Vec::new(),
            end,
            memory,
        });
        Ok(())
    }

    /// At the start of IR block `b`, after its values' joins: the words
    /// there, from its reachable predecessors `preds`.
    pub(super) fn pull_groups_enter(&mut self, b: usize, preds: &[usize]) {
        let Some(mut held) = self.pull_groups.take() else { return };
        held.words = if !held.past[b] {
            held.initial.clone()
        } else {
            let from: Option<Vec<Vec<V>>> = preds.iter().map(|&q| held.at_end(q).cloned()).collect();
            (0..held.initial.len())
                .map(|k| {
                    // One value on every way needs no join. (A way not
                    // lowered yet, a loop's, may bring another.)
                    if let Some(from) = &from
                        && from.iter().all(|w| w[k] == from[0][k])
                    {
                        return from[0][k];
                    }
                    let ty = self.s.m.type_of(held.initial[k]);
                    let phi = self.s.m.phi(self.cur, ty);
                    held.phis.push((phi, k, b));
                    phi
                })
                .collect()
        };
        self.pull_groups = Some(held);
    }

    /// Keeps `value` as word `k`, in the lanes of `guard`. `first`: no way
    /// here has exported a vertex, so the others' word is not read.
    fn pull_groups_keep(&mut self, k: usize, value: V, guard: Option<V>, first: bool) {
        let c = self.cur;
        let old = self.pull_groups.as_ref().expect("asked for").words[k];
        let new = match guard {
            Some(g) if !first => self.s.m.select(c, g, value, old),
            _ => value,
        };
        self.pull_groups.as_mut().expect("asked for").words[k] = new;
    }

    /// An export of the primitive `word`, in the lanes of `guard`.
    pub(super) fn pull_groups_primitive(&mut self, word: V, guard: Option<V>) {
        self.pull_groups_keep(PRIMITIVE, word, guard, false);
    }

    /// The stores of one export of the vertex (output element, channel, the
    /// bits), made in the current block for every lane; `guard`: the lanes
    /// that export.
    pub(super) fn pull_groups_vertex(&mut self, stores: &[(usize, u8, V)], guard: Option<V>) {
        if stores.is_empty() {
            return;
        }
        let held = self.pull_groups.as_mut().expect("asked for");
        let before = held.words[EXPORTED];
        let first = before == held.initial[EXPORTED];
        let mut kept = Vec::new();
        for &(id, col, x) in stores {
            if let Some(k) = held.channels.iter().position(|&c| c == (id, col)) {
                held.stored[k] = true;
                kept.push((CHANNELS + k, x, self.s.outputs[id].kind == 3));
            }
        }
        for (k, x, position) in kept {
            // (The position's word stays 0 in a lane that exports none: the
            // end's test reads it.)
            self.pull_groups_keep(k, x, guard, first && !position);
        }
        let now = match guard {
            None => self.s.m.bool(true),
            Some(g) if first => g,
            Some(g) => self.s.m.bin(self.cur, Bin::Or, before, g),
        };
        self.pull_groups.as_mut().expect("asked for").words[EXPORTED] = now;
    }

    /// At the end of IR block `b`, before its exit: keeps the words, for the
    /// blocks after it.
    pub(super) fn pull_groups_leave(&mut self, b: usize) {
        if let Some(held) = &mut self.pull_groups {
            held.out[b] = Some(held.words.clone());
        }
    }

    /// At the program's end in the current block: the way to the one end.
    pub(super) fn pull_groups_exit(&mut self) -> Option<Term> {
        let c = self.cur;
        let held = self.pull_groups.as_mut()?;
        held.ends.push((c, held.words.clone()));
        Some(Term::Br(held.end))
    }

    /// The block a lane the loop limit stops at the end of IR block `b`
    /// leaves through: to the one end too.
    pub(super) fn pull_groups_abort(&mut self) -> Option<usize> {
        self.pull_groups.as_ref()?;
        let a = self.s.m.new_block();
        let held = self.pull_groups.as_mut().expect("asked for");
        held.ends.push((a, held.words.clone()));
        let end = held.end;
        self.s.m.terminate(a, Term::Br(end));
        Some(a)
    }

    /// The words' joins and the program's end, once every block is made.
    pub(super) fn pull_groups_fill(&mut self) -> Result<(), Why> {
        let Some(held) = self.pull_groups.take() else { return Ok(()) };
        for &(phi, k, b) in &held.phis {
            let mut incoming = Vec::new();
            for &q in &self.x.p.blocks[b].preds {
                let Some(end) = self.tail[q] else { continue };
                let via = self.edges.get(&(q, b)).copied().unwrap_or(end);
                incoming.push((held.at_end(q).expect("every block is lowered")[k], via));
            }
            self.s.m.set_phi(phi, incoming);
        }
        // A program with no way out has no end.
        let Some((_, any)) = held.ends.first() else { return Ok(()) };
        let b = held.end;
        let words: Vec<V> = (0..any.len())
            .map(|k| {
                if held.ends.iter().all(|(_, w)| w[k] == any[k]) {
                    return any[k];
                }
                let ty = self.s.m.type_of(any[k]);
                let phi = self.s.m.phi(b, ty);
                self.s.m.set_phi(phi, held.ends.iter().map(|(from, w)| (w[k], *from)).collect());
                phi
            })
            .collect();
        self.cur = b;
        self.pull_groups_end(&held, &words)
    }

    /// The program's end, in the current block, which every thread comes to
    /// once: whether its group can show, and the thread's writes.
    fn pull_groups_end(&mut self, held: &Held, words: &[V]) -> Result<(), Why> {
        let b = self.cur;
        let threads = self.s.threads.expect("mesh")[0];
        let (ring, _, _, first) = self.pull_base();
        let thread = self.mesh_thread();
        let (zero, i32t) = (self.s.m.i32(0), self.s.t.i32);
        let (word, exported) = (words[PRIMITIVE], words[EXPORTED]);
        let culled = self.s.m.cmp(b, pred::SLT, word, zero);
        // The sides this thread's vertex is beyond; all of them for a thread
        // without one.
        let position = |l: &mut Self, col: u8| {
            let k = held.channels.iter().position(|&(id, c)| l.s.outputs[id].kind == 3 && c == col).expect("held whole");
            l.as_float(words[CHANNELS + k])
        };
        let w = position(self, 3);
        let minus_zero = self.s.m.f32(0x8000_0000);
        let minus_w = self.s.m.bin(b, Bin::Sub, minus_zero, w);
        let mut beyond = zero;
        for axis in 0..2u8 {
            let v = position(self, axis);
            for (side, (p, limit)) in (0..).zip([(pred::OLT, minus_w), (pred::OGT, w)]) {
                let out = self.s.m.cmp(b, p, v, limit);
                let bit = self.s.m.i32(1 << (2 * axis + side));
                let bit = self.s.m.select(b, out, bit, zero);
                beyond = self.s.m.bin(b, Bin::Or, beyond, bit);
            }
        }
        let sides = self.s.m.i32(SIDES);
        let sides_of_vertex = self.s.m.select(b, exported, beyond, sides);
        // The primitive's indices; one outside the group keeps the group (a
        // culled primitive's are read by nobody).
        let n = self.s.m.i32(threads);
        let mut local = [zero; 3];
        let mut stray = self.s.m.bool(false);
        for (k, slot) in (0..).zip(&mut local) {
            let (shift, mask) = (self.s.m.i32(10 * k), self.s.m.i32(0x1FF));
            let i = self.s.m.bin(b, Bin::LShr, word, shift);
            *slot = self.s.m.bin(b, Bin::And, i, mask);
            let outside = self.s.m.cmp(b, pred::IUGE, *slot, n);
            stray = self.s.m.bin(b, Bin::Or, stray, outside);
        }
        let beyond = self.s.m.select(b, stray, zero, sides_of_vertex);
        let none = self.s.m.i32(NO_PRIMITIVE);
        let without = self.s.m.bin(b, Bin::Or, sides_of_vertex, none);
        let mine = self.s.m.select(b, culled, without, beyond);
        // What holds for every lane of the wave, then of the group.
        self.s.flags |= flags::WAVE_OPS;
        let and = self.s.m.i8(0);
        let mut all = self.s.op(b, "waveActiveBit.i32", Attr::NoUnwind, i32t, 120, &[mine, and]);
        if let Some(memory) = held.memory {
            let five = self.s.m.i32(WAVE.trailing_zeros());
            let wave = self.s.m.bin(b, Bin::LShr, thread, five);
            let p = self.s.m.element(b, memory, wave);
            self.s.m.store(b, p, all);
            self.tgsm_barrier(b);
            for k in 0..threads.div_ceil(WAVE) {
                let k = self.s.m.i32(k);
                let p = self.s.m.element(b, memory, k);
                let theirs = self.s.m.load(b, p);
                all = if k == zero { theirs } else { self.s.m.bin(b, Bin::And, all, theirs) };
            }
        }
        let hidden = self.s.m.cmp(b, pred::NE, all, zero);
        // The primitive: the group's first vertex thrice, or its own.
        let drop = self.s.m.bin(b, Bin::Or, hidden, culled);
        let mut indices = [first; 3];
        for (slot, &i) in indices.iter_mut().zip(&local) {
            let i = self.s.m.select(b, drop, zero, i);
            *slot = self.s.m.bin(b, Bin::Add, first, i);
        }
        self.pull_indices(indices);
        // The vertex, if its thread exported one and the group may show, or
        // it is the group's first, which every primitive left out names.
        let yes = self.s.m.bool(true);
        let shows = self.s.m.bin(b, Bin::Xor, hidden, yes);
        let lead = self.s.m.cmp(b, pred::EQ, thread, zero);
        let write = self.s.m.bin(b, Bin::Or, shows, lead);
        let write = self.s.m.bin(b, Bin::And, write, exported);
        let stores: Vec<(usize, u8, V)> = (0..)
            .zip(&held.channels)
            .filter(|&(k, _)| held.stored[k])
            .map(|(k, &(id, col))| (id, col, words[CHANNELS + k]))
            .collect();
        let at = self.begin_guarded(Some(write));
        self.pull_vertex(&stores)?;
        self.end_guarded(at, &[]);
        if self.x.mac.mesh_pull_cull == COUNTED {
            // The group's first thread counts it, in the cells of the form
            // that counts triangles (`Lower::pull_cull_end`): with a
            // primitive and none left, with one, without.
            let b = self.cur;
            let record = self.s.root_srv_handle(PULL_RECORD);
            let at = self.s.m.i32(56);
            let cells = self.raw_dword(record, at);
            let bit = self.s.m.bin(b, Bin::And, all, none);
            let (with, without) = (self.s.m.cmp(b, pred::EQ, bit, zero), self.s.m.cmp(b, pred::NE, bit, zero));
            let gone = self.s.m.bin(b, Bin::And, with, hidden);
            for (cell, counted) in (3u32..).zip([gone, with, without]) {
                let counted = self.s.m.bin(self.cur, Bin::And, counted, lead);
                let at = self.begin_guarded(Some(counted));
                let c = self.cur;
                let (off, add, one, undef) = (self.s.m.i32(4 * cell), self.s.m.i32(0), self.s.m.i32(1), self.s.m.undef(i32t));
                let cell = self.s.m.bin(c, Bin::Add, cells, off);
                self.atomic_bin_op(c, &[ring, add, cell, undef, undef, one]);
                self.end_guarded(at, &[]);
            }
        }
        self.s.m.terminate(self.cur, Term::Ret);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::past;

    #[test]
    fn a_block_is_past_an_export_on_some_way() {
        let past_of = |count: usize, edges: &[(usize, usize)], sites: &[usize]| {
            past(sites, count, |b| edges.iter().filter(move |e| e.1 == b).map(|e| e.0))
        };
        assert_eq!(past_of(1, &[], &[0]), [false], "the export's own start is not");
        // Round an export, and after both ways meet.
        assert_eq!(past_of(4, &[(0, 1), (0, 2), (1, 2), (2, 3)], &[1]), [false, false, true, true]);
        // In a loop: at the loop's start again.
        assert_eq!(past_of(4, &[(0, 1), (1, 2), (2, 1), (1, 3)], &[2]), [false, true, true, true]);
    }
}
