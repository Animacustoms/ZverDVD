//! Places in the title's code known by where they are, how long they are and a hash of what is there, so that the code
//! itself is not stored here (docs/asset-policy.md). What a switch needs of the bytes it reads from the image it runs
//! with, once they are known.

/// A stretch of the title's code.
#[derive(Clone, Copy, Debug)]
pub struct Code {
    /// Its offset in the image.
    pub at: usize,
    pub len: usize,
    /// The first 16 digits of the BLAKE3 of its bytes.
    pub hash: &'static str,
}

impl Code {
    /// Whether `found` is that code: every byte of it, no more and no fewer.
    pub fn is(&self, found: &[u8]) -> bool {
        self.hash.len() == 16 && found.len() == self.len && blake3::hash(found).to_hex().starts_with(self.hash)
    }

    /// Whether the image at `base` has that code at its place.
    ///
    /// # Safety
    /// The image is mapped, the place is inside it, and nobody writes it.
    pub unsafe fn is_in(&self, base: usize) -> bool {
        // SAFETY: the caller's promise.
        self.is(unsafe { std::slice::from_raw_parts((base + self.at) as *const u8, self.len) })
    }

    /// Its bytes in the image at `base`, if they are that code: what a hook of its first instructions moves aside.
    ///
    /// # Safety
    /// As [`Code::is_in`].
    pub unsafe fn bytes_in(&self, base: usize) -> Option<Vec<u8>> {
        // SAFETY: the caller's promise.
        let found = unsafe { std::slice::from_raw_parts((base + self.at) as *const u8, self.len) }.to_vec();
        self.is(&found).then_some(found)
    }

    /// Whether `function` begins with that code.
    pub fn begins(&self, function: &[u8]) -> bool {
        function.get(..self.len).is_some_and(|found| self.is(found))
    }

    /// Tests: what a test's own `bytes` at `at` are known by.
    #[cfg(test)]
    pub(crate) fn of(at: usize, bytes: &[u8]) -> Code {
        Code { at, len: bytes.len(), hash: Box::leak(blake3::hash(bytes).to_hex()[..16].to_owned().into_boxed_str()) }
    }

    /// Tests: `bytes` are that code, and with any one of them another, one left out or one more they are not.
    #[cfg(test)]
    pub(crate) fn is_only(&self, bytes: &[u8]) {
        assert!(self.is(bytes), "{:#x}: other bytes", self.at);
        for i in 0..bytes.len() {
            let mut other = bytes.to_vec();
            other[i] ^= 1;
            assert!(!self.is(&other), "{:#x}: byte {i} is not looked at", self.at);
        }
        assert!(!self.is(&bytes[1..]) && !self.is(&bytes[..bytes.len() - 1]) && !self.is(&[bytes, &[0xcc]].concat()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes of our own, and what is refused in their place.
    #[test]
    fn other_bytes_are_refused() {
        let ours: Vec<u8> = (0..31).collect();
        let code = Code::of(0, &ours);
        let hash = code.hash;
        code.is_only(&ours);
        assert!(!code.is(&[]) && !code.is(&[0xcc; 31]));
        // SAFETY: memory of this test's.
        assert!(unsafe { code.is_in(ours.as_ptr() as usize) });
        // A hash that says less than 16 digits names nothing.
        assert!(!Code { hash: "", ..code }.is(&ours) && !Code { hash: &hash[..15], ..code }.is(&ours));
    }

    /// The bytes moved aside are the image's own, and only the known ones; a function that begins with them is known,
    /// one that is shorter or begins otherwise is not.
    #[test]
    fn the_bytes_are_given_only_if_they_are_the_known_ones() {
        let image: Vec<u8> = (0..64u8).map(|b| b.wrapping_mul(29) ^ 0x5a).collect();
        let base = image.as_ptr() as usize;
        let code = Code::of(20, &image[20..37]);
        // SAFETY: memory of this test's, here and below.
        assert_eq!(unsafe { code.bytes_in(base) }.as_deref(), Some(&image[20..37]));
        assert!(code.begins(&image[20..]) && code.begins(&image[20..37]));
        assert!(!code.begins(&image[20..36]) && !code.begins(&image[21..]) && !code.begins(&[]));
        for i in 20..37 {
            let mut other = image.clone();
            other[i] ^= 0x80;
            assert_eq!(unsafe { code.bytes_in(other.as_ptr() as usize) }, None, "byte {i}");
            assert!(!code.begins(&other[20..]), "byte {i}");
        }
        // One more or one less at the same place.
        for len in [16, 18] {
            assert_eq!(unsafe { Code { len, ..code }.bytes_in(base) }, None);
        }
    }
}
