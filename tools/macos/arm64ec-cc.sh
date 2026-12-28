#!/bin/sh
# C compiler for `arm64ec-pc-windows-msvc` on macOS, for the C sources of dependencies (mimalloc, libdeflate): llvm-mingw's
# `arm64ec-w64-mingw32-clang`. VICTORY_LLVM_MINGW names its folder; else target/llvm-mingw.
# From the WinMac port (0bdc68f, dartersfloss, GPL-3.0-or-later, tools/macos/arm64ec-cc.sh), with this port's names.
set -e
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
if [ -n "${VICTORY_LLVM_MINGW:-}" ] && [ -x "$VICTORY_LLVM_MINGW/bin/arm64ec-w64-mingw32-clang" ]; then
    BIN="$VICTORY_LLVM_MINGW/bin"
elif [ -x "$ROOT/target/llvm-mingw/bin/arm64ec-w64-mingw32-clang" ]; then
    BIN="$ROOT/target/llvm-mingw/bin"
else
    echo "arm64ec-cc: no llvm-mingw (VICTORY_LLVM_MINGW, or target/llvm-mingw)" >&2
    exit 1
fi
# libmimalloc-sys wraps static.c in mimalloc-static.cc on *-windows-msvc only because MSVC has no C11 <stdatomic.h>.
# Under clang it is compiled as C11, as for gnullvm, so that no C++ runtime of MinGW's is asked for.
is_mimalloc=0
is_libdeflate=0
is_cpp=0
for a in "$@"; do
    case "$a" in
        *mimalloc-static.cc) is_mimalloc=1 ;;
        */libdeflate/lib/*.c|libdeflate/lib/*.c) is_libdeflate=1 ;;
        -std=c++*|*.cc|*.cpp|*.cxx) is_cpp=1 ;;
    esac
done
for a in "$@"; do
    case "$a" in
        --target=arm64ec-pc-windows-msvc) ;;
        -g) set -- "$@" -gcodeview ;;
        -std=c++*) [ "$is_mimalloc" = 1 ] || set -- "$@" "$a" ;;
        *) set -- "$@" "$a" ;;
    esac
    shift
done
# libdeflate (ours, by victory-formats) knows ARM64EC by Microsoft's compiler alone ("Way too many things are broken in
# ARM64EC to pretend that it is x86_64", its common_defs.h, and then plain C). This compiler says __x86_64__ as well, and
# the library then takes x86 headers that do not compile here. So that name is taken away for its files. With
# -DVICTORY_LIBDEFLATE_NEON among the arguments (.cargo/config.toml gives it by CFLAGS_arm64ec_pc_windows_msvc) the
# name of the processor the code is really for is given too, and the library takes its ARM64 code with NEON; without
# it, plain C, as the library itself would choose under Microsoft's compiler (to compare speeds with: an empty
# CFLAGS_arm64ec_pc_windows_msvc in the environment). The choice goes by that variable because cargo builds the library
# again when it changes, which it does not for a change in this script. Nothing of the library is changed.
if [ "$is_libdeflate" = 1 ]; then
    set -- -U__x86_64__ -U__x86_64 -U__amd64__ -U__amd64 "$@"
    case " $* " in *" -DVICTORY_LIBDEFLATE_NEON "*|*" -DVICTORY_LIBDEFLATE_NEON=1 "*) set -- -D__aarch64__=1 "$@" ;; esac
fi

if [ "$is_mimalloc" = 1 ]; then
    exec "$BIN/arm64ec-w64-mingw32-clang" -Qunused-arguments -x c -std=c11 "$@"
elif [ "$is_cpp" = 1 ]; then
    exec "$BIN/arm64ec-w64-mingw32-clang++" -Qunused-arguments "$@"
else
    exec "$BIN/arm64ec-w64-mingw32-clang" -Qunused-arguments "$@"
fi
