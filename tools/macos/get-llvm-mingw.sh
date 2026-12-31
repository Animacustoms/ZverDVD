#!/bin/sh
# llvm-mingw into target/llvm-mingw: the compiler, linker and libraries the native (ARM64EC) victory.exe is built with
# (tools/macos/arm64ec-cc.sh, arm64ec-mingw-link.sh). One version, by its sha256, from its project's GitHub releases:
# 125 MB to load, about 570 MB unpacked: without the folders for other processors, which nothing here uses. Nothing is done where that version is already. Nothing of Microsoft's is in it.
#   tools/macos/get-llvm-mingw.sh
set -eu
version=20261202
name=llvm-mingw-$version-ucrt-macos-universal
sum=cbf33e0d169989c45f250c01e22f6db85471def1c53474a9b408419de2f2e4fa
url=https://github.com/mstorsjo/llvm-mingw/releases/download/$version/$name.tar.xz
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
to="$ROOT/target/llvm-mingw"
# (Exit 3: it could not be loaded; 4: something else is in its place.)
fail() { echo "get-llvm-mingw: $*" >&2; exit "${code:-1}"; }
[ "$(cat "$to/.victory-sum" 2>/dev/null)" != "$sum" ] || exit 0
# (One of another version that this script unpacked is taken away for the new one, once that is here.)
[ ! -e "$to" ] && [ ! -L "$to" ] || [ -f "$to/.victory-sum" ] || code=4 fail "$to is there and is not llvm-mingw $version as this script unpacks it: move it aside (or name yours in VICTORY_LLVM_MINGW)"
mkdir -p "$ROOT/target"
work=$(mktemp -d "$ROOT/target/.llvm-mingw.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
echo "loading llvm-mingw $version (125 MB)"
/usr/bin/curl -q -fL --proto '=https' --proto-redir '=https' --retry 3 --connect-timeout 30 --max-filesize 200000000 -o "$work/a.tar.xz" "$url" || code=3 fail "$url could not be loaded"
[ "$(shasum -a 256 < "$work/a.tar.xz" | cut -d' ' -f1)" = "$sum" ] || code=3 fail "what came from $url is not the file it should be (another sha256)"
mkdir "$work/in"
# (aarch64-w64-mingw32 has the libraries for ARM64EC, and its headers are a link into generic-w64-mingw32.)
/usr/bin/tar -xJf "$work/a.tar.xz" -C "$work/in" "$name/LICENSE.TXT" "$name/bin" "$name/lib" "$name/aarch64-w64-mingw32" "$name/generic-w64-mingw32" || fail "the archive could not be unpacked: is the disk full?"
[ -x "$work/in/$name/bin/arm64ec-w64-mingw32-clang" ] && [ -x "$work/in/$name/bin/lld-link" ] && [ -f "$work/in/$name/aarch64-w64-mingw32/lib/crt2.o" ] || fail "no compiler for arm64ec in the archive"
echo "$sum" > "$work/in/$name/.victory-sum"
[ ! -e "$to" ] || mv "$to" "$work/before"
mv "$work/in/$name" "$to"
