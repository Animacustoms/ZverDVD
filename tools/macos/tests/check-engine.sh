#!/bin/bash
# tools/macos/check-engine.py with made-up files: an engine that may be given away passes, and each thing that may not be in one
# is refused by its name. Usage: tools/macos/tests/check-engine.sh
# Touches nothing outside a temporary folder of its own; no Wine, no network.
set -uo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
tmp=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "${tmp:?}"' EXIT
fail() { echo "FAIL check-engine: $*"; cat "$tmp/log"; exit 1; }
apple=$tmp/apple/external/D3DMetal.framework; mkdir -p "$apple"; echo "a file of the toolkit" > "$apple/other"
: > "$tmp/log"
windows() { python3 -I -c 'import sys; open(sys.argv[1], "wb").write(b"MZ".ljust(0x40, b"\0") + sys.argv[2].encode().ljust(32, b"\0") + sys.argv[3].encode(sys.argv[4]))' "$@"; }
# `program <file> x86_64|arm64ec|short`: the least of a program for Windows that says which kind it is. short: an old load configuration.
program() { python3 -I - "$@" <<'P'
import sys
kind, d = sys.argv[2], bytearray(0x600)
def put(at, size, value): d[at:at + size] = value.to_bytes(size, 'little')
d[0:2] = b'MZ'; put(0x3c, 4, 0x80); d[0x80:0x84] = b'PE\0\0'
put(0x84, 2, 0x8664); put(0x86, 2, 1); put(0x94, 2, 240); put(0x98, 2, 0x20b); put(0x98 + 108, 4, 16)
put(0x98 + 112 + 80, 4, 0x1000)                                              # the load configuration's place
t = 0x98 + 240; put(t + 8, 4, 0x200); put(t + 12, 4, 0x1000); put(t + 16, 4, 0x200); put(t + 20, 4, 0x400)
put(0x400, 4, 0x70 if kind == 'short' else 0x140)
if kind != 'x86_64': put(0x400 + 0xc8, 8, 0x140001000)
open(sys.argv[1], 'wb').write(d)
P
}
engine() { # a new one, as it should be
    n=$((${n:-0} + 1)); e=$tmp/$n/engine lib=$tmp/$n/engine/target/wine-cx/lib/wine/x86_64-windows fonts=$tmp/$n/engine/target/wine-cx/share/wine/fonts
    mkdir -p "$lib" "$e/target/wine-cx/share/wine/fonts" "$e/target/x/release" "$e/tools/macos"
    windows "$lib/ntdll.dll" "Wine builtin DLL" "" utf-8; program "$e/target/x/release/victory.exe" x86_64
    mkdir -p "$e/target/engine" "$e/target/wine-cx/share/wine/winmd"; echo '{"build": "x86_64"}' > "$e/target/engine/engine.json"
    windows "$fonts/coure.fon" "" "Huw D M Davies" utf-8; windows "$e/target/wine-cx/share/wine/winmd/windows.ui.winmd" "" "" utf-8
    ln -s ntdll.dll "$lib/link.dll"; echo "echo hello" > "$e/tools/macos/run.sh"
}
check() { python3 -I "$repo/tools/macos/check-engine.py" "$e" --apple "$tmp/apple" --home /Users/somebody --user somebody > "$tmp/log" 2>&1; }
# `refused <file> <words>`: is refused for that, and for nothing else; the next one starts anew.
refused() {
    ! check || fail "$1 was let through"
    grep -qF "REFUSED $1: " "$tmp/log" && grep -qF "$2" "$tmp/log" && [ "$(grep -c '^REFUSED' "$tmp/log")" = 1 ] || fail "wanted $1: $2"
    engine
}
engine; check || fail "a good one was refused"
w=target/wine-cx/lib/wine/x86_64-windows
windows "$lib/d3d12.dll" "Wine builtin DLL" /Library/Caches/com.apple.xbs/Sources utf-8; refused $w/d3d12.dll "built by Apple"
echo x > "$e/target/libmetalirconverter.dylib"; refused target/libmetalirconverter.dylib "a name of Apple's toolkit"
cp "$apple/other" "$e/target/renamed"; refused target/renamed "the same bytes"
cp /usr/bin/true "$e/target/tool"; refused target/tool "signed by Apple"
windows "$lib/msvcp140.dll" "" "" utf-8; refused $w/msvcp140.dll "neither Wine's nor ours"
f=target/wine-cx/share/wine/fonts
windows "$fonts/vgasys.fon" "" "Microsoft" utf-8; refused $f/vgasys.fon "a font that does not say"
echo "arial" > "$fonts/arial.ttf"; refused $f/arial.ttf "a font that does not say"
windows "$e/target/wine-cx/share/wine/winmd/windows.winmd" "" "" utf-8; refused target/wine-cx/share/wine/winmd/windows.winmd "neither Wine's nor ours"
x=target/x/release/victory.exe
n64=target/arm64ec-pc-windows-msvc/release/victory.exe
both() { mkdir -p "$e/$(dirname "$n64")"; program "$e/$n64" arm64ec; echo '{"build": "arm64ec,x86_64"}' > "$e/target/engine/engine.json"; }
# (Two refusals, both right: with it there, the x86-64 one that engine.json names is missing.)
program "$e/$x" arm64ec; ! check || fail "a native one in the x86-64 one's folder was let through"
grep -qF "REFUSED $x: is arm64ec, and lies where x86_64 does" "$tmp/log" || fail "wanted the x86-64 one's folder named"; engine
both; check || fail "an engine with both was refused"
both; program "$e/$n64" x86_64; ! check || fail "an x86-64 one in the native one's folder was let through"
grep -qF "REFUSED $n64: is x86_64, and lies where arm64ec does" "$tmp/log" || fail "wanted the native one's folder named"; engine
both; echo '{"build": "x86_64"}' > "$e/target/engine/engine.json"; refused $n64 "is arm64ec, and engine.json says x86_64"
echo '{"build": "arm64ec,x86_64"}' > "$e/target/engine/engine.json"; refused target/engine/engine.json "names a victory.exe that is not there (arm64ec)"
program "$e/$x" short; check || fail "a program with an older load configuration was refused"; engine
printf 'D:\\a\\src\\vctools\\crt\\x.c' >> "$e/$x"; refused $x "Microsoft's C library"
windows "$lib/a.dll" "Wine builtin DLL" /Users/somebody/src utf-8; refused $w/a.dll "names this Mac"
windows "$lib/a.dll" "Wine builtin DLL" 'Z:\Users\somebody\src' utf-16-le; refused $w/a.dll "names this Mac"
echo "in /home/somebody/x" > "$e/tools/macos/note"; refused tools/macos/note "names this Mac"
echo '{}' > "$e/settings.json"; refused settings.json "a player's"
mkdir "$e/saves"; refused saves "a player's"
echo x > "$e/target/system.reg"; refused target/system.reg "a player's"
ln -s /usr/lib "$e/target/out"; refused target/out "leads out"
ln -s nowhere "$e/target/gone"; refused target/gone "a link to nothing"
windows "$lib/d3d11.dll" "Wine builtin DLL" /Library/Caches/com.apple.xbs utf-8
[ "$(python3 -I "$repo/tools/macos/check-engine.py" "$lib" --list-apple)" = /d3d11.dll ] || fail "the list of Apple's files"
# Files as they came: Apple's alone are refused, wherever they lie; after a new signature it would not be seen.
only() { python3 -I "$repo/tools/macos/check-engine.py" "$e" --only-apple --apple "$tmp/apple" --home /Users/somebody --user somebody > "$tmp/log" 2>&1; }
engine; echo '{}' > "$e/settings.json"; only || fail "something else than a file of Apple's was refused"
mkdir -p "$e/target/wine-cx/lib"; cp /usr/bin/true "$e/target/wine-cx/lib/libthing.dylib"; ! only || fail "a signed file of Apple's was let through"
grep -q '^REFUSED target/wine-cx/lib/libthing.dylib: signed by Apple' "$tmp/log" || fail "not said which"
# This Mac's paths alone, for the sources: in a file, a name, a link, and in an archive within.
s=$tmp/sources
paths() { python3 -I "$repo/tools/macos/check-engine.py" "$s" --only-paths --home /Users/somebody --user somebody > "$tmp/log" 2>&1; }
sources() { [ ! -e "$s" ] || mv "$s" "$tmp/old-sources-$((k = ${k:-0} + 1))"; mkdir -p "$s/a" "$tmp/in"; echo '{}' > "$s/settings.json"; echo "somebody else" > "$s/a/b"; }
named() { ! paths || fail "let through: $1"; grep -q "^REFUSED $1" "$tmp/log" || fail "not said of $1: $(cat "$tmp/log")"; sources; }
sources; echo clean > "$tmp/in/x"; echo > "$tmp/in/z.gz"; tar -C "$tmp" --uname root --gname wheel -cJf "$s/in.tar.xz" in; paths || fail "clean sources were refused: $(cat "$tmp/log")"
grep -q '^not looked into: in.tar.xz, in/z.gz in it' "$tmp/log" || fail "an archive within an archive was passed over in silence"
printf 'x\0/Users/somebody' > "$s/a/c.pyc"; named a/c.pyc
printf '\\\0s\0o\0m\0e\0b\0o\0d\0y\0\\\0' > "$s/a/wide"; named a/wide
mkdir -p "$s/a/somebody/x"; named a/somebody/x
ln -s /Users/somebody/x "$s/a/l"; named a/l
echo /Users/somebody/src > "$tmp/in/y"; tar -C "$tmp" --uname root --gname wheel -czf "$s/in.tar.gz" in; named "in.tar.gz, in/y in it"
mv "$tmp/in/y" "$tmp/y"; tar -C "$tmp" --uname somebody --gname staff -czf "$s/in.tar.gz" in; named "in.tar.gz, in in it"
: > "$s/x.zip"; named x.zip
echo "PASS check-engine"
