#!/bin/sh
# What forjavi-play.sh and victory.sh make of a ready-made engine (target/engine/engine.json): in a folder without the file
# all is as before; with it and what it vouches for a start, without git and Cargo; with a file that differs none; and in a
# checkout (.git) the file changes nothing. Usage: tools/macos/tests/engine-json.sh
# Dry runs only, of stand-ins in a temporary folder of its own, which stays (it is small, and is named at the end): nothing
# is built and no game starts.
set -u
unset $(env | sed -n 's/^\(VICTORY_[A-Z0-9_]*\)=.*/\1/p') WINE WINEPREFIX FORJAVI_WINE FORJAVI_EXE FORJAVI_BRIDGE ZV_ALLOW_STALE ZV_REBUILD
R=$(cd "$(dirname "$0")/../../.." && pwd)
t=$(mktemp -d "${TMPDIR:-/tmp}/forjavi-engine-test.XXXXXX") && t=$(cd "$t" && pwd -P) || exit 1
exe=target/x86_64-pc-windows-gnullvm/release/victory.exe
dll=target/metal-forja/x86_64-windows/victory_metal.dll
so=target/metal-forja/x86_64-unix/victory_metal.so
# (A stand-in for the native one: what tells it is a section of this name.)
native=target/arm64ec-pc-windows-msvc/release/victory.exe
native() { mkdir -p "$1/$(dirname "$native")"; echo "MZ .a64xrm" > "$1/$native"; }
msc=target/wine-cx/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib
# `parts <folder>`: the scripts and stand-ins for what an engine holds.
parts() {
    mkdir -p "$1/tools/macos/pads" "$1/target/engine" "$1/target/wine-cx/bin"
    cp "$R"/tools/macos/*.sh "$R"/tools/macos/profile-*.txt "$1/tools/macos/"; cp "$R"/tools/macos/pads/* "$1/tools/macos/pads/"
    for f in "$exe" "$dll" "$so" "$msc"; do mkdir -p "$1/$(dirname "$f")"; echo "$f" > "$1/$f"; done
    printf '#!/bin/sh\n' > "$1/target/wine-cx/bin/wine"; chmod +x "$1/target/wine-cx/bin/wine"
}
# `describe <folder> <build> <files...>`: its engine.json, with the files as they are now.
describe() {
    d=$1; b=$2; shift 2; list=
    for f in "$@"; do list="$list${list:+, }{\"path\": \"$f\", \"sha256\": \"$(shasum -a 256 < "$d/$f" | cut -d' ' -f1)\"}"; done
    printf '{"format": 1, "version": "9.8.7", "commit": "0123abcd", "wine": "rosetta", "build": "%s", "files": [%s]}\n' "$b" "$list" > "$d/target/engine/engine.json"
}
fails=0
# `run <name> <folder> <expected exit> <text wanted> <text not wanted> [VAR=value ...]`
run() {
    name=$1; in=$2; want=$3; has=$4; hasnt=$5; shift 5
    out=$(cd "$in" && env FORJAVI_DRY_RUN=1 "$@" sh tools/macos/forjavi-play.sh zverdvd 'Z:\none.exe' 2>&1); got=$?
    if [ "$got" -ne "$want" ] || ! printf '%s' "$out" | grep -qF -- "$has" || { [ -n "$hasnt" ] && printf '%s' "$out" | grep -qF -- "$hasnt"; }; then
        echo "FAIL $name: exit $got (wanted $want), wanted \"$has\"${hasnt:+, not \"$hasnt\"}:"; printf '%s\n' "$out" | grep -v '^VICTORY_' | sed 's/^/    /'
        fails=$((fails + 1))
    else
        echo "ok   $name"
    fi
}
# 1. No engine.json: the way through git and Cargo, as ever. (This folder is no checkout, so Cargo has nothing to say and the
# dry run ends there; what matters is that nothing speaks of an engine.)
e="$t/engine"; parts "$e"
out=$(cd "$e" && FORJAVI_DRY_RUN=1 sh tools/macos/forjavi-play.sh zverdvd 'Z:\none.exe' 2>&1)
if printf '%s' "$out" | grep -qF "forjavi-play: built victory.exe" && ! printf '%s' "$out" | grep -qF "forjavi-play: engine"; then echo "ok   no engine.json: as ever"; else
    echo "FAIL no engine.json: as ever"; printf '%s\n' "$out" | sed 's/^/    /'; fails=$((fails + 1)); fi
# 2. It is there, and all is as it says: a start, with no git and no Cargo.toml to ask Cargo of.
# Whoever plays has no developer tools: these are stand-ins of macOS then, which ask to install them. None may be called.
mkdir "$t/tools"
for f in git lipo python3 clang cc otool strip xcrun cargo; do printf '#!/bin/sh\necho "$0 $*" >> "%s/called"\nexit 1\n' "$t" > "$t/tools/$f"; chmod +x "$t/tools/$f"; done
path=$PATH; PATH="$t/tools:$PATH"
describe "$e" x86_64 "$exe" "$dll" "$so"
run "an engine as it was made" "$e" 0 "engine 9.8.7, commit 0123abcd, victory.exe x86_64: 3 files" "NOT STARTED"
run "the command names its victory.exe" "$e" 0 "$e/$exe" ""
run "nothing to rebuild" "$e" 3 "ready-made engine, without the sources" "" ZV_REBUILD=1
# The same in the ARM64 Wine, with both programs; the converter's stand-in is a program of macOS's, of both kinds.
if [ "$(sw_vers -productVersion | cut -d. -f1)" -ge 27 ]; then
    a=target/wine-arm64; aso=target/metal-arm64/aarch64-unix/victory_metal.so; adll=target/metal-arm64/x86_64-windows/victory_metal.dll
    mkdir -p "$e/$a/bin" "$e/$a/lib/wine/aarch64-unix" "$e/$a/$(dirname "${msc#target/wine-cx/}")" "$e/$(dirname "$aso")" "$e/$(dirname "$adll")" "$t/pfx"
    cp "$e/target/wine-cx/bin/wine" "$e/$a/bin/wine"; cp /usr/bin/true "$e/$a/${msc#target/wine-cx/}"; echo so > "$e/$aso"; echo dll > "$e/$adll"
    echo '@="libcrossarchitecture.dll"' > "$t/pfx/system.reg"
    # `inarm <name> <exit> <text wanted> <text not wanted> [VAR=value ...]`
    inarm() { n1=$1; n2=$2; n3=$3; n4=$4; shift 4
        run "$n1" "$e" "$n2" "$n3" "$n4" FORJAVI_WINE=arm64 FORJAVI_ARM64_PREFIX="$t/pfx" VICTORY_MSC_LIB="$e/$a/${msc#target/wine-cx/}" "$@"; }
    native "$e"; describe "$e" arm64ec,x86_64 "$native" "$exe" "$adll" "$aso"
    inarm "the ARM64 Wine: the native one" 0 "victory.exe native: 4 files" "NOT STARTED"
    inarm "... and it is the one started" 0 "$e/$native" ""
    inarm "... with the wide unpacking" 0 "VICTORY_BCPACK_FAST=wide" ""
    inarm "... unless another is asked for" 0 "VICTORY_BCPACK_FAST=1" "VICTORY_BCPACK_FAST=wide" VICTORY_BCPACK_FAST=1
    inarm "a thinner crowd: the native one" 0 "$e/$native" "$e/$exe" VICTORY_CROWD_DENSITY=0.7
    inarm "... with the wide unpacking" 0 "VICTORY_BCPACK_FAST=wide" "" VICTORY_TRAFFIC_DENSITY=0.5
    inarm "the title's own crowd: the native one" 0 "$e/$native" "" VICTORY_CROWD_DENSITY=1 VICTORY_TRAFFIC_DENSITY=100%
    inarm "the mouse: the native one" 0 "$e/$native" "$e/$exe" VICTORY_MOUSE=direct
    inarm "... with the wide unpacking" 0 "VICTORY_BCPACK_FAST=wide" "" VICTORY_MOUSE=direct
    inarm "the mouse and the keyboard: the native one" 0 "$e/$native" "$e/$exe" VICTORY_MOUSE=full
    inarm "no mouse: the native one" 0 "$e/$native" "$e/$exe" VICTORY_MOUSE=0
    inarm "the native one asked for" 0 "$e/$native" "$e/$exe" VICTORY_MOUSE=full FORJAVI_EXE=native
    inarm "the x86-64 one asked for" 0 "$e/$exe" "$e/$native" VICTORY_MOUSE=full FORJAVI_EXE=x86_64
    inarm "... with the list's unpacking" 0 "VICTORY_BCPACK_FAST=1" "VICTORY_BCPACK_FAST=wide" FORJAVI_EXE=x86_64
    out=$(cd "$e" && env FORJAVI_DRY_RUN=1 FORJAVI_WINE=arm64 FORJAVI_ARM64_PREFIX="$t/pfx" VICTORY_MSC_LIB="$e/$a/${msc#target/wine-cx/}" sh tools/macos/forjavi-play.sh zverdvd_eco 'Z:\none.exe' 2>&1)
    if printf '%s' "$out" | grep -qF "$e/$native"; then echo "ok   zverdvd_eco: the native one"; else echo "FAIL zverdvd_eco: the native one"; fails=$((fails + 1)); fi
    describe "$e" arm64ec,x86_64 "$exe" "$adll" "$aso"
    inarm "a native one nobody vouches for" 3 "does not vouch for $native" ""
    cp "$e/$exe" "$e/$native"
    inarm "an x86-64 one in the native one's place" 4 "is the x86-64 one, not the native one" ""
    native "$e"; describe "$e" x86_64 "$exe" "$adll" "$aso"
    inarm "an engine for the other Wine" 3 "has no native victory.exe" ""
fi
if [ -e "$t/called" ]; then echo "FAIL developer tools were asked for:"; sed 's/^/    /' "$t/called"; fails=$((fails + 1)); else echo "ok   no developer tool is asked for"; fi
PATH=$path
describe "$e" arm64ec,x86_64 "$exe" "$dll" "$so"
run "an engine for the ARM64 Wine under Rosetta" "$e" 3 "for the ARM64 Wine only" ""
cp "$e/$exe" "$t/exe.kept"; echo "MZ .a64xrm" > "$e/$exe"; describe "$e" x86_64 "$exe" "$dll" "$so"
run "ARM64 code under Rosetta" "$e" 4 "is the native one (ARM64 code, for the ARM64 Wine alone)" ""
cp "$t/exe.kept" "$e/$exe"
describe "$e" mips "$exe" "$dll" "$so"
run "a kind this script does not know" "$e" 3 "does not know" ""
describe "$e" x86_64 "$exe" "$dll"
run "a bridge nobody vouches for" "$e" 3 "does not vouch for $so" ""
# 3. A file differs, or is not there: no start, whatever is allowed.
for f in "$exe" "$dll" "$so"; do
    describe "$e" x86_64 "$exe" "$dll" "$so"; cp "$e/$f" "$t/kept"; echo more >> "$e/$f"
    run "another $(basename "$f")" "$e" 3 "is not what it was made as ($f differs)" "" ZV_ALLOW_STALE=1
    cp "$t/kept" "$e/$f"
done
: > "$e/target/passing"; describe "$e" x86_64 "$exe" "$dll" "$so" target/passing; mv "$e/target/passing" "$t/passed"
run "a file is not there" "$e" 3 "lacks a file (target/passing)" ""
describe "$e" x86_64 "$exe" "$dll" "$so"; sed -i '' -E 's/("sha256": ")[0-9a-f]{64}/\1/' "$e/target/engine/engine.json"
run "a file with an empty sha256" "$e" 3 "has no sha256 for $exe" ""
echo '{' > "$e/target/engine/engine.json"
run "an engine.json cut short" "$e" 3 "cannot be read" ""
# 5. Which Wine, where nobody said it: by the macOS version and by what was built; and where the saved games of the other are.
w="$t/which"; parts "$w"; rm -r "$w/target/wine-cx"; mkdir "$t/mac"
printf '#!/bin/sh\necho "${OS:-27.3}"\n' > "$t/mac/sw_vers"; chmod +x "$t/mac/sw_vers"
built() { mkdir -p "$w/target/$1/bin" "$w/target/$1/$(dirname "${msc#target/wine-cx/}")"; printf '#!/bin/sh\n' > "$w/target/$1/bin/wine"; chmod +x "$w/target/$1/bin/wine"; cp /usr/bin/true "$w/target/$1/${msc#target/wine-cx/}"; }
# `which <name> <text wanted> <text not wanted> [VAR=value ...]` (HOME: no Wine behind the link in Library/Caches either.)
which() {
    name=$1; has=$2; hasnt=$3; shift 3
    out=$(cd "$w" && env HOME="$t" PATH="$t/mac:$PATH" FORJAVI_DRY_RUN=1 "$@" sh tools/macos/forjavi-play.sh zverdvd 'Z:\none.exe' 2>&1)
    if ! printf '%s' "$out" | grep -qF -- "$has" || { [ -n "$hasnt" ] && printf '%s' "$out" | grep -qF -- "$hasnt"; }; then
        echo "FAIL $name: wanted \"$has\"${hasnt:+, not \"$hasnt\"}:"; printf '%s\n' "$out" | grep '^forjavi-play' | sed 's/^/    /'; fails=$((fails + 1))
    else echo "ok   $name"; fi
}
arm="forjavi-play: in the ARM64 Wine"
# (All that one needs is there, so nothing is refused: its line in the verdict says that it was chosen.)
rosetta="forjavi-play: Wine $w/target/wine-cx/bin/wine;"
built wine-cx
which "macOS 27, the ARM64 one was not built" "forjavi-play: in the Wine under Rosetta 2: on macOS 27" "$arm" A=1
which "macOS 26: nothing said" "$rosetta" "in the Wine under" OS=26.2
built wine-arm64; mkdir "$w/target/wine-arm64/lib/wine" "$w/target/wine-arm64/lib/wine/aarch64-unix"
# (Such a build is not finished: the other Wine goes on meanwhile, and only who asks for this one is told what it lacks.)
which "macOS 27, both, no Wine folder yet" "$rosetta" "$arm" A=1
which "and why is said" "the ARM64 one is built, but its Wine folder" "builds the ARM64 one" A=1
which "macOS 27, both, no Wine folder yet, the ARM64 one asked for" "there is no Wine folder at $w/target/wineprefix-arm64 yet" "" FORJAVI_WINE=arm64
mkdir "$w/target/wineprefix-arm64"; echo '@="libcrossarchitecture.dll"' > "$w/target/wineprefix-arm64/system.reg"
which "macOS 27, both" "$arm" "no saved games" A=1
which "the ARM64 Wine wants the native victory.exe" "the native victory.exe for the ARM64 Wine is missing (target/arm64ec-pc-windows-msvc)" "" A=1
which "the x86-64 one there, asked for" "forjavi-play: NOT STARTED" "the native victory.exe for" FORJAVI_EXE=x86_64
which "the native one under Rosetta" "runs in the ARM64 Wine alone" "" FORJAVI_WINE=rosetta FORJAVI_EXE=native
which "under Rosetta the native one is not asked for" "$rosetta" "the native victory.exe" FORJAVI_WINE=rosetta
which "macOS 26, both" "$rosetta" "$arm" OS=26.2
which "macOS 27, the other one asked for" "$rosetta" "$arm" FORJAVI_WINE=rosetta
which "macOS 27, a Wine folder named" "$rosetta" "$arm" WINEPREFIX="$t/w"
which "macOS 26, the ARM64 one asked for" "needs macOS 27, this is 26" "" OS=26.2 FORJAVI_WINE=arm64
old="$w/target/wineprefix-play/drive_c/users/crossover/AppData/Local/victory/data"; mkdir -p "$old/1/saves/u"; echo s > "$old/1/saves/u/a"
which "saves of the other Wine" "VICTORY_DATA_DIR='Z:$(printf '%s' "$old" | tr '/' '\\')'" "" A=1
which "saves, and a data folder named" "$arm" "no saved games" VICTORY_DATA_DIR='Z:\x'
mkdir -p "$w/target/wineprefix-arm64/drive_c/users/crossover/AppData/Local/victory/data/1/saves/u"; echo s > "$w/target/wineprefix-arm64/drive_c/users/crossover/AppData/Local/victory/data/1/saves/u/a"
which "saves in both: the earlier ones are still named" "There are earlier ones too" "no saved games" A=1
which "saves in both, and how to use them" "VICTORY_DATA_DIR='Z:$(printf '%s' "$old" | tr '/' '\\')'" "" A=1
which "saves in both, and a data folder named" "$arm" "earlier ones" VICTORY_DATA_DIR='Z:\x'
mv "$w/target/wine-cx" "$t/wine-cx.gone"
which "only the ARM64 one, a Wine folder named" "leave out WINEPREFIX and FORJAVI_WINE" "$arm" WINEPREFIX="$t/w"
# (Only a program /usr/bin/file calls arm64 will do; the folder's own name has "arm64" in it.)
mv "$w/target/wine-arm64/${msc#target/wine-cx/}" "$t/converter.gone"
which "no converter at all" "no shader converter for arm64" "" VICTORY_MSC_LIB="$w/target/wine-arm64/${msc#target/wine-cx/}"
# 4. With .git: a checkout is judged by git, whatever the engine's file says.
c="$t/checkout"
git clone -q --no-checkout "$R" "$c" && git -C "$c" checkout -q "$(git -C "$R" rev-parse HEAD)" || exit 1
parts "$c"; describe "$c" x86_64 "$exe" "$dll" "$so"
# `stamps <commit>`: both built now (after every source file), from that commit.
stamps() {
    printf 'commit=%s\ntree=clean\n' "$1" > "$c/$exe.stamp"; cp "$c/$exe.stamp" "$c/target/metal-forja/build.stamp"
    touch -t 209901010001 "$c/$exe.stamp" "$c/target/metal-forja/build.stamp"
}
stamps 0000000000000000000000000000000000000000
run "a checkout with that file: stale is stale" "$c" 3 "was built from commit 0000000" "forjavi-play: engine"
stamps "$(git -C "$c" rev-parse HEAD)"; echo more >> "$c/$exe"; touch -t 209901010000 "$c/$exe"
run "a checkout with that file: built from HEAD runs" "$c" 0 "forjavi-play: built victory.exe" "is not what it was made as"
echo "(left: $t)"
[ "$fails" -eq 0 ] && echo "PASS engine-json" || { echo "$fails failed"; exit 1; }
