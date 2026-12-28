#!/bin/sh
# Builds VIctory for Windows (gnullvm) on macOS and runs its tests under Wine.
# Usage: tools/macos/test-wine.sh [cargo test arguments]
# WINE names the wine binary. Cargo splits the runner on spaces, so the
# runner is a wrapper script in a temporary folder without spaces.
# The tests get this checkout's Metal bridge if it is built (see below);
# VICTORY_TEST_BRIDGE=0 leaves it out.
set -e
wine_base="$PWD"
cd "$(dirname "$0")/../.."
ROOT="$PWD"
# Homebrew's rustup is keg-only, so another cargo, such as Homebrew's rust,
# can come first on PATH. That one has no gnullvm standard library, and the
# first build below fails. victory.sh puts rustup first in the same way.
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
# Unset, WINE is this checkout's own Wine (setup.sh builds it into
# target/wine-cx), else the one behind the space-free link in the cache
# folder (a checkout of its own that ran setup, such as a worktree's main
# checkout), else a wine on PATH. The link names whichever checkout ran
# setup last, so this checkout's own comes first.
if [ -z "${WINE:-}" ]; then
    wine_base="$ROOT"
    for wine in "$ROOT/target/wine-cx/bin/wine" "$HOME/Library/Caches/victory-macos/target/wine-cx/bin/wine"; do
        [ -x "$wine" ] && { WINE="$wine"; break; }
    done
fi
WINE="${WINE:-$(command -v wine || true)}"
case "$WINE" in
    ''|/*) ;;
    *) WINE="$wine_base/$WINE" ;;
esac
[ -x "$WINE" ] || { echo "set WINE to a wine binary" >&2; exit 1; }
TARGET=x86_64-pc-windows-gnullvm
mkdir -p target/macos
# A wrapper rather than a symlink: some Wine builds find their loader next
# to the path they were started from.
RUNNER_DIR="$(mktemp -d /tmp/victory-wine.XXXXXX)"
LINK="$RUNNER_DIR/wine"
trap 'rm -f "$LINK" && rmdir "$RUNNER_DIR" || true' EXIT
export WINE
printf '#!/bin/sh\nexec "$WINE" "$@"\n' > "$LINK"
chmod +x "$LINK"
export WINEPREFIX="${WINEPREFIX:-$ROOT/target/wineprefix}"
export WINEDEBUG="${WINEDEBUG:--all}"
# A new prefix would wait on hidden Mono and Gecko install prompts, and the
# tests need neither. Wine's crash dialog is turned off for the same reason.
export WINEDLLOVERRIDES="mscoree,mshtml=;winedbg.exe=d${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUNNER="$LINK"
cargo build --quiet --manifest-path tests/fixtures/hle-probe/Cargo.toml \
    --target-dir target/fixtures --target "$TARGET"
VICTORY_HLE_PROBE="Z:$(printf '%s' "$ROOT" | tr / '\\')\\target\\fixtures\\$TARGET\\debug\\hle_probe.dll"
export VICTORY_HLE_PROBE
# Tests must not inherit the game launchers' defaults: VICTORY_NULL_PAGE=1
# (a launcher default since 28 Nov) and VICTORY_POINTER_PAGES change what the
# memory tests expect, and memory::tests fail under them.
unset VICTORY_NULL_PAGE VICTORY_POINTER_PAGES
# The Metal bridge (tools/macos/metal-bridge.sh): without it the tests that need
# it say SKIPPED, and the others go by Wine's own D3D12. Set here if none of its variables is, from the folder forjavi-play.sh
# builds it into (metal-arm64 for an ARM64 Wine), with Apple's shader converter
# from that Wine. One older than its source is not taken: a bridge that does not
# fit the program is not loaded, and the tests would then pass without it.
wine_root="$(dirname "$(dirname "$WINE")")"
if [ -d "$wine_root/lib/wine/aarch64-unix" ]; then
    bridge="$ROOT/target/metal-arm64"; so="$bridge/aarch64-unix/victory_metal.so"
    converter=/usr/local/lib/libmetalirconverter.dylib
else
    bridge="$ROOT/target/metal-forja"; so="$bridge/x86_64-unix/victory_metal.so"
    converter="$wine_root/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib"
fi
if [ "${VICTORY_TEST_BRIDGE:-1}" = 0 ]; then
    echo "test-wine: VICTORY_TEST_BRIDGE=0: no Metal bridge from here" >&2
elif [ -n "${VICTORY_GPU:-}${VICTORY_METAL_DLL:-}" ]; then
    echo "test-wine: the Metal bridge is as VICTORY_GPU and VICTORY_METAL_DLL say" >&2
elif [ ! -f "$so" ] || [ ! -f "$bridge/x86_64-windows/victory_metal.dll" ]; then
    echo "test-wine: NO Metal bridge in $bridge: the tests that need it are skipped (README.md, Build)" >&2
elif [ -n "$(find tools/macos -name 'metal-bridge*.sh' -newer "$so")" ]; then
    echo "test-wine: the Metal bridge in $bridge is older than its source: not used, the tests that need it are skipped; build it again (README.md, Build)" >&2
elif [ ! -f "${VICTORY_MSC_LIB:-$converter}" ]; then
    echo "test-wine: no shader converter at ${VICTORY_MSC_LIB:-$converter}: the Metal bridge is not used, the tests that need it are skipped" >&2
else
    export VICTORY_GPU=metal VICTORY_MSC_LIB="${VICTORY_MSC_LIB:-$converter}"
    export WINEDLLPATH="$bridge${WINEDLLPATH:+:$WINEDLLPATH}"
    VICTORY_METAL_DLL="Z:$(printf '%s' "$bridge" | tr / '\\')\\x86_64-windows\\victory_metal.dll"
    export VICTORY_METAL_DLL
    echo "test-wine: with the Metal bridge in $bridge" >&2
fi
cargo test --target "$TARGET" "$@"
