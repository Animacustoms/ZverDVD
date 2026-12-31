//! mac (`VICTORY_SHAPES_LEAN=1`, `super::inline::lean`): the number of a
//! shape by its hash, without the shape: whoever asks compares with the
//! table of all shapes ([`super::shared`]), which has each once.
//!
//! Open addressing, one place after another; a place is one word: the upper
//! half of the hash and the number plus one (0: empty). Nothing is ever
//! taken out. A longer table is made from the words alone.

/// Places of the first table (4 MiB): no longer one is made below 393,216
/// shapes (a drive of 40 minutes had 157,114).
const FIRST: usize = 1 << 19;

pub(super) struct ShapeIndex {
    places: Vec<u64>,
    used: usize,
}

/// Where the search for a place's word begins, in a table of `len` places (a power of two).
fn begin(word: u64, len: usize) -> usize {
    (word >> 32) as usize & (len - 1)
}

impl ShapeIndex {
    pub(super) const fn new() -> Self {
        Self { places: Vec::new(), used: 0 }
    }

    pub(super) fn len(&self) -> usize {
        self.used
    }

    pub(super) fn bytes(&self) -> usize {
        self.places.capacity() * size_of::<u64>()
    }

    /// The number put in with `hash` that `is` the one.
    pub(super) fn find(&self, hash: u64, is: impl Fn(u32) -> bool) -> Option<u32> {
        let len = self.places.len();
        if len == 0 {
            return None;
        }
        let mut at = begin(hash, len);
        // (A quarter of the places at least is empty: it ends.)
        loop {
            let word = self.places[at];
            if word == 0 {
                return None;
            }
            let number = word as u32 - 1;
            if word >> 32 == hash >> 32 && is(number) {
                return Some(number);
            }
            at = (at + 1) & (len - 1);
        }
    }

    /// `number` (below `u32::MAX`) is found by `hash` from now on; it is not there yet.
    pub(super) fn insert(&mut self, hash: u64, number: u32) {
        if self.used >= self.places.len() / 4 * 3 {
            let longer = vec![0; (self.places.len() * 2).max(FIRST)];
            let old = std::mem::replace(&mut self.places, longer);
            old.into_iter().filter(|&word| word != 0).for_each(|word| self.put(word));
        }
        self.put(hash >> 32 << 32 | u64::from(number + 1));
        self.used += 1;
    }

    fn put(&mut self, word: u64) {
        let len = self.places.len();
        let mut at = begin(word, len);
        while self.places[at] != 0 {
            at = (at + 1) & (len - 1);
        }
        self.places[at] = word;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// splitmix64: another hash for every number.
    fn hash(number: u32) -> u64 {
        let mut z = u64::from(number).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    #[test]
    fn every_number_is_found_also_past_the_first_table() {
        const ALL: u32 = 400_000;
        let mut index = ShapeIndex::new();
        assert_eq!((index.find(hash(0), |_| true), index.len(), index.bytes()), (None, 0, 0));
        for number in 0..ALL {
            assert_eq!(index.find(hash(number), |n| n == number), None);
            index.insert(hash(number), number);
            if number == 393_215 {
                assert_eq!(index.bytes(), FIRST * 8, "not longer yet");
            }
        }
        assert_eq!((index.len(), index.bytes()), (ALL as usize, FIRST * 16));
        assert!((0..ALL).all(|number| index.find(hash(number), |n| n == number) == Some(number)));
        assert!((ALL..2 * ALL).all(|number| index.find(hash(number), |n| n == number).is_none()));
    }

    /// Shapes of one hash are told apart by who asks, at the table's end too.
    #[test]
    fn numbers_of_one_hash_are_told_apart() {
        for hash in [0, u64::MAX, 7 << 32] {
            let mut index = ShapeIndex::new();
            (0..100).for_each(|number| index.insert(hash, number));
            assert!((0..100).all(|number| index.find(hash, |n| n == number) == Some(number)));
            assert_eq!(index.find(hash, |_| false), None);
            // The lower half of the hash is not kept: it is for the one who asks to compare.
            assert_eq!(index.find(hash ^ 1, |n| n == 5), Some(5));
        }
    }
}
