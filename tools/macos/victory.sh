#!/bin/sh
# Builds VIctory for Windows and runs it on macOS under CrossOver Wine with
# Apple's D3DMetal. Arguments go to victory.exe, for example:
#   tools/macos/victory.sh config
#   tools/macos/victory.sh run --execute <path to the game's executable>
# WINE defaults to the Wine that tools/macos/build-crossover-wine.sh builds:
# this checkout's own (target/wine-cx), else the one behind the space-free
# link in ~/Library/Caches/victory-macos. Every checkout's setup points that
# link at its own target/, so it names whichever ran
# setup last; only the build needs it. Where only the ARM64 Wine was built
# (target/wine-arm64, build-wine-arm64.sh) it is that one, with its own folder.
# In an ARM64 Wine victory.exe is the native one (ARM64EC, target
# arm64ec-pc-windows-msvc), else the x86-64 one; FORJAVI_EXE=native|x86_64
# says it outright. The native one is built with llvm-mingw, which setup.sh
# puts into target/llvm-mingw.
# VICTORY_DIAGNOSTICS=1 builds with the diagnostics feature (debug logs,
# black-frame reports, frame capture and the other debugging switches).
set -e
# Resolve a caller-supplied relative path before entering the checkout.
case "${WINE:-}" in
    ''|/*) ;;
    *) WINE="$PWD/$WINE" ;;
esac
cd "$(dirname "$0")/../.."
ROOT="$PWD"
# A path as it is told: forjavi-play.sh sends what is said here to the log, which has "~" for the home folder.
told() { case "${HOME:+$1}" in "$HOME"/*) printf '%s\n' "~/${1#"$HOME"/}" ;; *) printf '%s\n' "$1" ;; esac; }
TARGET=x86_64-pc-windows-gnullvm
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
if [ -z "${WINE:-}" ]; then
    WINE="$ROOT/target/wine-cx/bin/wine"
    if [ ! -x "$WINE" ] && [ -x "$ROOT/target/wine-arm64/bin/wine" ]; then
        WINE="$ROOT/target/wine-arm64/bin/wine"
        # (Two Wines must not take turns in one folder.)
        WINEPREFIX="${WINEPREFIX:-${FORJAVI_ARM64_PREFIX:-$ROOT/target/wineprefix-arm64}}"
    fi
    [ -x "$WINE" ] || WINE="$HOME/Library/Caches/victory-macos/target/wine-cx/bin/wine"
fi
[ -x "$WINE" ] || { echo "no Wine at $(told "$WINE"): run ./setup.sh first" >&2; exit 1; }
arm_wine=
[ ! -d "$(dirname "$WINE")/../lib/wine/aarch64-unix" ] || arm_wine=1
case "${FORJAVI_EXE:-}" in
    '') [ -z "$arm_wine" ] || TARGET=arm64ec-pc-windows-msvc ;;
    x86_64) ;;
    native)
        [ -n "$arm_wine" ] || { echo "victory.sh: FORJAVI_EXE=native: that victory.exe is ARM64 code, and the Wine at $(told "$WINE") runs under Rosetta 2: it needs the ARM64 Wine (macOS 27 and newer)" >&2; exit 1; }
        TARGET=arm64ec-pc-windows-msvc ;;
    *) echo "victory.sh: FORJAVI_EXE=$FORJAVI_EXE: unknown (native, x86_64)" >&2; exit 2 ;;
esac
# (Said here: cargo would name a script of ours and a file, and not what to do.)
if [ "$TARGET" = arm64ec-pc-windows-msvc ] && [ "${FORJAVI_DRY_RUN:-0}" != 1 ] && [ "${FORJAVI_NO_BUILD:-0}" != 1 ] &&
    [ ! -x "${VICTORY_LLVM_MINGW:-$ROOT/target/llvm-mingw}/bin/arm64ec-w64-mingw32-clang" ]; then
    echo "victory.sh: the native victory.exe is built with llvm-mingw, which is not in $(told "${VICTORY_LLVM_MINGW:-$ROOT/target/llvm-mingw}"): run ./setup.sh, which gets it" >&2
    exit 1
fi
[ -d "$(dirname "$WINE")/../lib/external/D3DMetal.framework" ] || {
    echo "D3DMetal is missing: copy the redist/lib folder of Apple's evaluation environment over $(told "$(dirname "$WINE")")/../lib" >&2
    exit 1
}
# The 64-thread argument clamp is compiled at build time with the DXC that
# D3DMetal ships: CrossOver's own compiler refuses it, and without it the
# one-thread form runs instead. A VICTORY_HELPER_DXC already set wins.
DXC_LIB="$(dirname "$WINE")/../lib/external/D3DMetal.framework/Versions/A/Resources/libdxcompiler.dylib"
if [ -z "${VICTORY_HELPER_DXC:-}" ] && [ -f "$DXC_LIB" ]; then
    # A build product of this checkout, as its target/ holds them.
    helper="$ROOT/target/dxc-d3dmetal"
    mkdir -p "$ROOT/target"
    if [ "${FORJAVI_NO_BUILD:-0}" = 1 ]; then
        # FORJAVI_NO_BUILD=1 (forjavi-play.sh): nothing is built; the helper is used if it is there.
        [ -x "$helper" ] || { echo "victory.sh: no $(told "$helper"), and FORJAVI_NO_BUILD=1 builds nothing: running without it" >&2; helper=; }
    elif [ "${FORJAVI_DRY_RUN:-0}" = 1 ]; then
        # Not built in a dry run: named as a run would name it once built.
        [ -x "$helper" ] && [ ! tools/macos/dxc-d3dmetal.sh -nt "$helper" ] ||
            echo "victory.sh: dry run: $helper would be built first" >&2
    elif [ ! -x "$helper" ] || [ tools/macos/dxc-d3dmetal.sh -nt "$helper" ]; then
        sh tools/macos/dxc-d3dmetal.sh "$helper" || helper=
    fi
    if [ -n "$helper" ]; then
        export DXC_LIB VICTORY_HELPER_DXC="$helper"
    fi
fi
# FORJAVI_NO_BUILD=1: forjavi-play.sh runs what was built (it builds only with ZV_REBUILD=1, through
# FORJAVI_BUILD_ONLY=1 here, which builds as a run would and stops).
if [ "${FORJAVI_DRY_RUN:-0}" = 1 ] || [ "${FORJAVI_NO_BUILD:-0}" = 1 ]; then
    : # nothing is built in a dry run, nor with FORJAVI_NO_BUILD=1
elif [ "${VICTORY_DIAGNOSTICS:-0}" = 1 ]; then
    cargo build --quiet --release -p victory --features diagnostics --target "$TARGET"
else
    cargo build --quiet --release -p victory --target "$TARGET"
fi
# VICTORY_DSTORAGE_UNPACK: the helper that unpacks zlib streams as the Mac's own code is built with victory.exe and put
# beside it, where victory.exe looks for it. Built for Apple silicon whatever this shell runs as; if it does not build,
# there is none beside victory.exe (not an old one), and victory.exe unpacks by itself, saying so in its log.
if [ "${FORJAVI_DRY_RUN:-0}" != 1 ] && [ "${FORJAVI_NO_BUILD:-0}" != 1 ]; then
    unpack_dir=$(cargo metadata --format-version 1 --no-deps | /usr/bin/plutil -extract target_directory raw -o - -)
    rm -f "$unpack_dir/$TARGET/release/victory-unpack-host"
    if cargo build --quiet --release -p victory-unpack --bin victory-unpack-host --target aarch64-apple-darwin; then
        cp "$unpack_dir/aarch64-apple-darwin/release/victory-unpack-host" "$unpack_dir/$TARGET/release/victory-unpack-host"
    else
        echo "victory.sh: the unpacking helper (victory-unpack-host, aarch64-apple-darwin) did not build: VICTORY_DSTORAGE_UNPACK will do nothing" >&2
    fi
fi
# mac: VICTORY_PADS=1 (off by default): game pads the Mac or Wine does not see (tools/macos/pads/pads.sh).
PADS_DIR="$ROOT/tools/macos/pads"
PADS_OUT="$ROOT/target/pads"
. "$PADS_DIR/pads.sh"
if [ "${FORJAVI_DRY_RUN:-0}" != 1 ] && [ "${FORJAVI_NO_BUILD:-0}" != 1 ] && pads_on; then
    pads_build
fi
[ "${FORJAVI_BUILD_ONLY:-0}" != 1 ] || exit 0
if [ -f "$ROOT/target/engine/engine.json" ] && [ ! -e "$ROOT/.git" ]; then
    # A ready-made engine (tools/macos/install-engine.sh): no sources, and whoever plays has no Cargo to ask.
    target_dir="$ROOT/target"
else
# Ask Cargo where it built the executable, including any configured target directory.
metadata=$(cargo metadata --format-version 1 --no-deps)
target_dir=$(printf '%s\n' "$metadata" | /usr/bin/plutil -extract target_directory raw -o - -)
fi
export WINEPREFIX="${WINEPREFIX:-$ROOT/target/wineprefix-play}"
export WINEDEBUG="${WINEDEBUG:--all}"
export WINEDLLOVERRIDES="mscoree,mshtml=;winedbg.exe=d;d3d12,d3d12core,dxgi=b${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
# Rosetta tells the game about AVX and AVX2, which it may check for.
export ROSETTA_ADVERTISE_AVX="${ROSETTA_ADVERTISE_AVX:-1}"
# VICTORY_METAL=1: the native Metal bridge (docs/metal/). Builds the Mac-side
# dylib and injects it into Wine's process; victory.exe connects to it through
# the file VICTORY_METAL_BOX names.
# mac: VICTORY_APP=1 (off by default; from WinMac 781ee83 and its #508): Wine's loader runs from an application bundle of
# its own, target/<name>.app (tools/macos/game-app.sh makes it from a copy of Wine, target/wine-app-<n>, of APFS
# clones: the Wine installed is not changed, and its loader is not the one that runs (VICTORY_MSC_LIB and DXC_LIB
# still name libraries in it); the loader's own bundle identifier, so macOS's Metal cache stays; an Info.plist that says a
# game that supports Game Mode), so that macOS may turn Game Mode on while the game's window is full screen: a bare wine
# binary never gets it. VICTORY_APP_NAME names the bundle ("ZverDVD Game"). If the bundle cannot be made, the script
# says why and the game starts from Wine as ever. A dry run makes nothing and says what it would run.
loader=$WINE
case "${VICTORY_APP:-0}" in
    1)
        if [ "${FORJAVI_DRY_RUN:-0}" = 1 ]; then
            echo "# VICTORY_APP=1: the loader would be target/${VICTORY_APP_NAME:-ZverDVD Game}.app/Contents/MacOS/wine (tools/macos/game-app.sh)"
        elif in_app=$(sh "$ROOT/tools/macos/game-app.sh" "$WINE" "${VICTORY_APP_NAME:-ZverDVD Game}") && [ -x "$in_app" ]; then
            loader=$in_app
            echo "VICTORY_APP=1: Wine's loader runs from $(told "$in_app")" >&2
        else
            echo "VICTORY_APP=1: no application bundle (see above); the game starts from $(told "$WINE")" >&2
        fi ;;
    0) ;;
    *) echo "VICTORY_APP=$VICTORY_APP: unknown (1), off" >&2 ;;
esac
# ARM64 code in a Wine under Rosetta 2 would crash without a word of why. (The section is what tells the native one.)
if [ -z "$arm_wine" ] && head -c 4096 "$target_dir/$TARGET/release/victory.exe" 2>/dev/null | LC_ALL=C grep -q -a '\.a64xrm'; then
    echo "victory.sh: the victory.exe in $(told "$target_dir/$TARGET/release") is ARM64 code, and the Wine at $(told "$WINE") runs under Rosetta 2: not started" >&2
    exit 1
fi
set --  "$loader" "$target_dir/$TARGET/release/victory.exe" "$@"
if [ "${VICTORY_METAL:-0}" = 1 ]; then
    [ "${FORJAVI_DRY_RUN:-0}" = 1 ] || [ "${FORJAVI_NO_BUILD:-0}" = 1 ] ||
        cargo build --quiet --release -p victory-metal-host --target x86_64-apple-darwin
    export VICTORY_METAL_BOX="$target_dir/metal-box.txt"
    [ "${FORJAVI_DRY_RUN:-0}" = 1 ] || rm -f "$VICTORY_METAL_BOX" "${VICTORY_METAL_BOX%.txt}.claimed"
    set -- /usr/bin/env DYLD_INSERT_LIBRARIES="$target_dir/x86_64-apple-darwin/release/libvictory_metal_host.dylib" "$@"
fi
# mac: VICTORY_QOS=1 (off by default; idea from vodka-macos e64c6ae's placement and macbox e02ecac, 3b15bbc run.sh):
# Wine and the game start under taskpolicy with throughput and latency tier 0, the best, which their children
# (wineserver, the game) inherit; VICTORY_QOS=app adds the resource management given to applications (-a). Outermost,
# so that the env above, not taskpolicy (a protected binary, which drops DYLD_ variables), sets the bridge's library.
# Under Wine nothing pins threads to cores (vodka's SetThreadGroupAffinity has nothing to act on), so this is the
# level left; Game Mode needs a full-screen window and is not asked for.
case "${VICTORY_QOS:-0}" in
    1) set -- /usr/sbin/taskpolicy -t 0 -l 0 "$@" ;;
    app) set -- /usr/sbin/taskpolicy -a -t 0 -l 0 "$@" ;;
    0) ;;
    *) echo "VICTORY_QOS=$VICTORY_QOS: unknown (1 or app), off" >&2 ;;
esac
# FORJAVI_DRY_RUN=1: the game's environment (the VICTORY_ variables, then Wine's and the others this chain sets) and
# its command, one argument a line; nothing is started.
if [ "${FORJAVI_DRY_RUN:-0}" = 1 ]; then
    echo "# environment"
    env | grep '^VICTORY_' | LC_ALL=C sort
    env | grep -E '^(WINE[A-Z]*|WINMAC_TON_[A-Z_]*|ROSETTA_ADVERTISE_AVX|DXC_LIB|RAYON_NUM_THREADS)=' | LC_ALL=C sort
    echo "# command"
    for a in "$@"; do printf '%s\n' "$a"; done
    exit 0
fi
if pads_on; then
    pads_prepare
    # (This shell becomes Wine below and keeps its number.)
    pads_watch $$
fi
exec "$@"
