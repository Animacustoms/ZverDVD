#!/bin/sh
# The x86-64 routines the native ARM64 build keeps as bytes (tools/macos/x86-blobs.py): the generated files are what
# the assembly in the sources gives now. Whoever changes that assembly runs the script again. No game, no Wine; skipped
# without a clang that assembles for x86_64-w64-mingw32.
cd "$(dirname "$0")/../../.." || exit 1
if [ ! -x "${VICTORY_LLVM_MINGW:-target/llvm-mingw}/bin/x86_64-w64-mingw32-clang" ] && [ ! -x /opt/homebrew/opt/llvm/bin/clang ]; then
    echo "SKIPPED x86-blobs: no clang for x86_64-w64-mingw32"
    exit 0
fi
python3 tools/macos/x86-blobs.py --check
