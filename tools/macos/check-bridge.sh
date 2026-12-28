#!/bin/bash
# Whether the Wine of a ready-made engine loads the Metal bridge that lies in it. An engine without a file of the bridge starts,
# says its version, passes a dry run, and shows no picture: the first 0.6.0 was given away like that.
#   tools/macos/check-bridge.sh --build <file.exe>
#       makes the program that asks (the same question victory.exe asks: crates/victory-gpu/src/metal/bridge.rs, Bridge::load).
#   tools/macos/check-bridge.sh <engine folder> --apple-from <a Wine that has Apple's files> [--program <file.exe>]
#       asks, in a copy of the engine and a Wine folder of its own, both removed afterwards; exit 0: the bridge is loaded.
#       --program: for an engine that has no target/engine/bridge-check.exe.
# For package-engine.sh, which packs no engine that fails here. install-engine.sh asks the same on the player's Mac, by itself.
# No game is started, nothing of the player's is opened.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
fail() { echo "check-bridge: $*" >&2; exit 1; }
usage() { sed -n '4,8p' "$0" >&2; exit 2; }
if [ "${1:-}" = --build ]; then
    [ $# = 2 ] || usage
    "$here/gnullvm-cc.sh" -O2 -s -o "$2" -x c - <<'C'
#include <stdio.h>
#include <windows.h>
typedef LONG(WINAPI *Query)(HANDLE, const void *, int, void *, SIZE_T, SIZE_T *);
int main(int count, char **words)
{
    HMODULE module = count == 2 ? LoadLibraryA(words[1]) : NULL;
    if (!module) {
        printf("bridge: the library did not load (error %lu)\n", GetLastError());
        return 1;
    }
    /* Wine's MemoryWineUnixFuncs: the unix side of a module, if it has one. */
    Query query = (Query)(void *)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryVirtualMemory");
    unsigned long long functions = 0;
    LONG status = query ? query((HANDLE)-1, module, 1000, &functions, sizeof functions, NULL) : -1;
    if (status || !functions) {
        printf("bridge: loaded without its unix library (status 0x%08lx)\n", (unsigned long)status);
        return 1;
    }
    printf("bridge: loaded, with its unix library\n");
    return 0;
}
C
    exit
fi
[ $# -ge 3 ] || usage
engine=$(cd "$1" && pwd -P); shift
apple='' program=''
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || usage
    case $1 in --apple-from) apple=$2 ;; --program) program=$2 ;; *) usage ;; esac
    shift 2
done
wine=$(/usr/bin/plutil -extract wine raw -o - "$engine/target/engine/engine.json") || fail "$engine is no engine"
case $wine in
    arm64) folder=wine-arm64 bridge=metal-arm64 ;;
    rosetta) folder=wine-cx bridge=metal-forja ;;
    *) fail "an engine for an unknown Wine: $wine" ;;
esac
[ -d "$apple/lib/external/D3DMetal.framework/" ] || fail "--apple-from: no Apple's files in $apple"

work=$(mktemp -d "$(dirname "$engine")/.bridge.XXXXXX")
server='' pfx=$work/wine-folder
cleanup() {
    [ -z "$server" ] || WINEPREFIX=$pfx "$server" -k 2>/dev/null || true
    [ -z "$server" ] || WINEPREFIX=$pfx "$server" -w 2>/dev/null || true
    rm -rf "${work:?}"
}
trap cleanup EXIT
trap 'exit 143' TERM INT HUP
# `limited <seconds> <command...>`: exit 124 if it does not end in time.
limited() {
    local left=$1 rc=0 child; shift
    "$@" & child=$!
    while kill -0 "$child" 2>/dev/null; do
        [ "$left" -gt 0 ] || { kill "$child" 2>/dev/null; sleep 2; kill -9 "$child" 2>/dev/null; return 124; }
        left=$((left - 1)); sleep 1
    done
    wait "$child" || rc=$?
    return $rc
}
# (Clones where the disk can: it takes no space.)
cp -cR "$engine" "$work/engine" 2>/dev/null || { rm -rf "${work:?}/engine"; cp -R "$engine" "$work/engine"; }
e=$work/engine w=$work/engine/target/$folder
# Apple's files alone are added, and by name, as install-engine.sh adds them: a file of Wine's or ours that is missing stays missing.
mkdir -p "$w/lib/external"; ditto "$apple/lib/external/" "$w/lib/external/"
if [ "$wine" = arm64 ]; then
    for f in lib/wine/aarch64-unix/libcrossarchitecture.so lib/wine/aarch64-windows/libcrossarchitecture.dll; do cp "$apple/$f" "$w/$f"; done
fi
if [ -n "$program" ]; then mkdir -p "$e/target/engine"; cp "$program" "$e/target/engine/bridge-check.exe"; fi
[ -f "$e/target/engine/bridge-check.exe" ] || fail "the engine has no target/engine/bridge-check.exe"
# (Without winemac.drv Wine has nothing to draw with: no window "The Wine configuration is being updated" comes up over whatever
# is on the screen.)
export WINEPREFIX=$pfx WINEDEBUG=-all ZV_NEW_PREFIX=1 WINEDLLOVERRIDES=winemac.drv=
server=$w/bin/wineserver
limited 300 "$w/bin/wine" wineboot --init || fail "Wine could not make its folder"
[ "$wine" != arm64 ] || limited 120 "$w/bin/wine" reg add 'HKLM\Software\Microsoft\Wow64\amd64' /ve /d libcrossarchitecture.dll /f || fail "Wine's folder could not be set up"
rc=0
WINEDLLPATH=$e/target/$bridge limited 120 "$w/bin/wine" "$e/target/engine/bridge-check.exe" "Z:$(printf %s "$e/target/$bridge/x86_64-windows/victory_metal.dll" | tr / '\\')" > "$work/said" || rc=$?
cat "$work/said"
[ "$rc" = 0 ] && grep -q '^bridge: loaded, with its unix library' "$work/said" || fail "this engine would show no picture: its Wine does not load the Metal bridge (exit $rc)"
echo "check-bridge: the Metal bridge is loaded"
