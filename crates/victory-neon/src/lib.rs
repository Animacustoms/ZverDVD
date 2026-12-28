//! mac: BLAKE3's NEON code for the native ARM64 build of the program (ARM64EC); see `build.rs`. Nothing for another
//! target. Not used as things stand, and outside the workspace: measured, it is slower in that build than the
//! portable code (`.cargo/config.toml`, at the target's flags; the root `Cargo.toml` says why it is kept out). To use
//! it, a crate that has `blake3` among its own would name this one too in that build (`use victory_neon as _;`), so
//! that what it links has the function, and the target would be given the blake3 crate's switch.
//!
//! The hash must be the same to the bit whichever code makes it: the shader cache, the pipelines' archive and the
//! stored textures are keyed by it, and a key that differed would be a cache made anew, or two builds that do not read
//! each other's. The test here holds the build it runs in to answers made by the portable code.

#[cfg(test)]
mod tests {
    /// BLAKE3 of the bytes `0, 1, .. 250, 0, 1, ..` (the pattern of BLAKE3's own test vectors) of each length: from the
    /// blake3 crate 1.8.7 on aarch64-apple-darwin, 27 December 2026, and 14 of them from an implementation of our own
    /// written from the specification. The lengths stand around the ends of a block (64), a chunk (1024) and of 2, 3, 4
    /// and 8 chunks, where the code for several chunks at once takes over and hands back.
    const KNOWN: [(usize, &str); 32] = [
        (0, "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"),
        (1, "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213"),
        (2, "7b7015bb92cf0b318037702a6cdd81dee41224f734684c2c122cd6359cb1ee63"),
        (3, "e1be4d7a8ab5560aa4199eea339849ba8e293d55ca0a81006726d184519e647f"),
        (63, "e9bc37a594daad83be9470df7f7b3798297c3d834ce80ba85d6e207627b7db7b"),
        (64, "4eed7141ea4a5cd4b788606bd23f46e212af9cacebacdc7d1f4c6dc7f2511b98"),
        (65, "de1e5fa0be70df6d2be8fffd0e99ceaa8eb6e8c93a63f2d8d1c30ecb6b263dee"),
        (127, "d81293fda863f008c09e92fc382a81f5a0b4a1251cba1634016a0f86a6bd640d"),
        (128, "f17e570564b26578c33bb7f44643f539624b05df1a76c81f30acd548c44b45ef"),
        (129, "683aaae9f3c5ba37eaaf072aed0f9e30bac0865137bae68b1fde4ca2aebdcb12"),
        (1023, "10108970eeda3eb932baac1428c7a2163b0e924c9a9e25b35bba72b28f70bd11"),
        (1024, "42214739f095a406f3fc83deb889744ac00df831c10daa55189b5d121c855af7"),
        (1025, "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444"),
        (2047, "58830fbf51a4423c573b164471690570e544cfe793bead46225664796b4b1467"),
        (2048, "e776b6028c7cd22a4d0ba182a8bf62205d2ef576467e838ed6f2529b85fba24a"),
        (2049, "5f4d72f40d7a5f82b15ca2b2e44b1de3c2ef86c426c95c1af0b6879522563030"),
        (3071, "38955dc63aa8e2f7af9e3abf3be7435d91814bb0a511df7f0dd465dfcc6d7275"),
        (3072, "b98cb0ff3623be03326b373de6b9095218513e64f1ee2edd2525c7ad1e5cffd2"),
        (3073, "7124b49501012f81cc7f11ca069ec9226cecb8a2c850cfe644e327d22d3e1cd3"),
        (4095, "0cdbdde4d038f0509412a5d1c3b1fb767d5e8c8a0eb2aae963fd36d1f544791a"),
        (4096, "015094013f57a5277b59d8475c0501042c0b642e531b0a1c8f58d2163229e969"),
        (4097, "9b4052b38f1c5fc8b1f9ff7ac7b27cd242487b3d890d15c96a1c25b8aa0fb995"),
        (5120, "9cadc15fed8b5d854562b26a9536d9707cadeda9b143978f319ab34230535833"),
        (6144, "3e2e5b74e048f3add6d21faab3f83aa44d3b2278afb83b80b3c35164ebeca205"),
        (7168, "61da957ec2499a95d6b8023e2b0e604ec7f6b50e80a9678b89d2628e99ada77a"),
        (8192, "aae792484c8efe4f19e2ca7d371d8c467ffb10748d8a5a1ae579948f718a2a63"),
        (8193, "bab6c09cb8ce8cf459261398d2e7aef35700bf488116ceb94a36d0f5f1b7bc3b"),
        (16384, "f875d6646de28985646f34ee13be9a576fd515f76b5b0a26bb324735041ddde4"),
        (31744, "62b6960e1a44bcc1eb1a611a8d6235b6b4b78f32e7abc4fb4c6cdcce94895c47"),
        (65536, "68d647e619a930e7b1082f74f334b0c65a315725569bdc123f0ee11881717bfe"),
        (102400, "bc3e3d41a1146b069abffad3c0d44860cf664390afce4d9661f7902e7943e085"),
        (1048577, "2f053cd7472cf0cd2f9adaf45c1180255b91b9a865404a63671a0ee5f792ed33"),
    ];

    /// Where the target is given the blake3 crate's switch for its NEON code (it is not now: `.cargo/config.toml` says
    /// what was measured), the hash is made by that code: were the switch lost (flags given
    /// in the environment take the place of those of `.cargo/config.toml`), the hash would be as right and slower, and
    /// nothing else would say so.
    #[cfg(all(target_arch = "arm64ec", blake3_neon))]
    #[test]
    fn the_native_build_hashes_with_neon() {
        assert_eq!(format!("{:?}", blake3::platform::Platform::detect()), "NEON");
    }

    fn bytes(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// Whichever code this build hashes with (NEON in the native ARM64 build), the answers are the known ones.
    #[test]
    fn the_hash_is_the_known_one_at_every_length() {
        for (len, known) in KNOWN {
            assert_eq!(blake3::hash(&bytes(len)).to_hex().as_str(), known, "{len} bytes");
        }
    }

    /// And fed in pieces, as the stored textures' key is made: pieces of 1, 63, 1024 and 4097 bytes.
    #[test]
    fn the_hash_in_pieces_is_the_same() {
        for (len, known) in KNOWN {
            let all = bytes(len);
            for piece in [1usize, 63, 1024, 4097] {
                let mut hasher = blake3::Hasher::new();
                all.chunks(piece).for_each(|part| _ = hasher.update(part));
                assert_eq!(hasher.finalize().to_hex().as_str(), known, "{len} bytes by {piece}");
            }
        }
    }
}
