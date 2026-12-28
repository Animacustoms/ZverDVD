//! mac: BLAKE3's own NEON file, built for the native ARM64 build of the program (`arm64ec-pc-windows-msvc`) alone.
//!
//! The blake3 crate's build script goes by the first word of the target's name: `arm64ec` is neither `x86_64` nor
//! `aarch64` to it, so it builds no fast code at all and the hash is the portable one (0.70 GiB/s on an M1 Max, where
//! the x86-64 build under Apple's translator makes 0.93). `.cargo/config.toml` gives that target `--cfg blake3_neon`,
//! which is the crate's own switch for its NEON path, and this builds the function that path calls
//! (`blake3_hash_many_neon`) from the crate's own C (`c/`, copied from blake3 1.8.7, CC0-1.0).
//!
//! `_M_ARM64EC` is what the C looks at to know the target (its `blake3_impl.h`); llvm-mingw's clang says `__arm64ec__`
//! only. Nothing is built for any other target, and nothing here is in the x86-64 build.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(blake3_neon)");
    println!("cargo::rerun-if-changed=c");
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("arm64ec") {
        return;
    }
    cc::Build::new().file("c/blake3_neon.c").define("_M_ARM64EC", "1").opt_level(3).warnings(false).compile("victory_blake3_neon");
}
