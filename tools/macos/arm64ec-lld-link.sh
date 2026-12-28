#!/bin/sh
# Linker for `arm64ec-pc-windows-msvc` on macOS: LLVM's `lld-link` with Microsoft's ARM64EC CRT and Windows SDK import
# libraries, which tools/macos/fetch-arm64ec-sdk.sh keeps outside the repository.
# From the WinMac port (0bdc68f, dartersfloss, GPL-3.0-or-later, tools/macos/arm64ec-lld-link.sh), with this port's names.
set -e
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SDK_DIR="${VICTORY_ARM64EC_SDK:-$HOME/Library/Caches/zverdvd-arm64/arm64ec-sdk}"
if [ -n "${VICTORY_LLD_LINK:-}" ]; then
    LLD_LINK="$VICTORY_LLD_LINK"
elif [ -n "${VICTORY_LLVM_MINGW:-}" ] && [ -x "$VICTORY_LLVM_MINGW/bin/lld-link" ]; then
    LLD_LINK="$VICTORY_LLVM_MINGW/bin/lld-link"
elif [ -x "$ROOT/target/llvm-mingw/bin/lld-link" ]; then
    LLD_LINK="$ROOT/target/llvm-mingw/bin/lld-link"
elif [ -x /opt/homebrew/opt/lld/bin/lld-link ]; then
    LLD_LINK=/opt/homebrew/opt/lld/bin/lld-link
elif [ -x /opt/homebrew/bin/lld-link ]; then
    LLD_LINK=/opt/homebrew/bin/lld-link
else
    LLD_LINK=lld-link
fi
[ -d "$SDK_DIR/crt/lib/arm64ec" ] || {
    echo "arm64ec-lld-link: no ARM64EC libraries at $SDK_DIR: run tools/macos/fetch-arm64ec-sdk.sh first" >&2
    exit 1
}
exec "$LLD_LINK" \
    "/libpath:$SDK_DIR/crt/lib/arm64ec" \
    "/libpath:$SDK_DIR/sdk/lib/ucrt/arm64" \
    "/libpath:$SDK_DIR/sdk/lib/um/arm64" \
    "$@"
