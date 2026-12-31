#!/bin/sh
# Tests what tools/macos/forjavi-play.sh says about what it would run (mac): the stamps ZV_REBUILD=1 leaves,
# stale builds (not started, exit 3), ZV_ALLOW_STALE=1 (a WARNING block), uncommitted sources (said in the header),
# builds without a stamp (judged by file times). Usage: tools/macos/test-launcher.sh
# Everything runs with FORJAVI_DRY_RUN=1 in a temporary clone of this checkout, with this checkout's launchers, a
# stand-in victory.exe, bridge and Wine: nothing is built and no game starts. The clone is removed at the end.
set -u
# (The switches of the shell this is run from are not the ones under test: they win over what the script works out.)
unset $(env | sed -n 's/^\(VICTORY_[A-Z0-9_]*\)=.*/\1/p') WINE WINEPREFIX FORJAVI_WINE FORJAVI_EXE
R=$(cd "$(dirname "$0")/../.." && pwd)
t=$(mktemp -d "${TMPDIR:-/tmp}/forjavi-launcher-test.XXXXXX")
trap 'rm -rf "$t"' EXIT
git clone -q --no-checkout "$R" "$t/repo" && git -C "$t/repo" checkout -q "$(git -C "$R" rev-parse HEAD)" || exit 1
c="$t/repo"
gc() { git -C "$c" -c user.name=test -c user.email=test@invalid "$@"; }
# (The launchers and the profile's list as they are here, committed or not; a file removed here is removed there.)
for f in forjavi-play.sh victory.sh profile-zverdvd.txt profile-zverdvd_eco.txt checked-programs.txt; do cp "$R/tools/macos/$f" "$c/tools/macos/$f"; done
mkdir -p "$c/tools/macos/pads"; cp "$R"/tools/macos/pads/* "$c/tools/macos/pads/"
[ -e "$R/tools/macos/play-main-mac.sh" ] || rm -f "$c/tools/macos/play-main-mac.sh"
gc add -A tools/macos
gc commit -qam "the launchers under test" --allow-empty || exit 1
mkdir -p "$t/wine/bin" "$t/wine/lib/external/D3DMetal.framework"
printf '#!/bin/sh\n' > "$t/wine/bin/wine"; chmod +x "$t/wine/bin/wine"
msc=lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib
mkdir -p "$t/wine/$(dirname "$msc")"; : > "$t/wine/$msc"
exe="$c/target/x86_64-pc-windows-gnullvm/release/victory.exe"
so="$c/target/metal-forja/x86_64-unix/victory_metal.so"
mkdir -p "$(dirname "$exe")" "$(dirname "$so")" "$c/target/metal-forja/x86_64-windows"
: > "$c/target/metal-forja/x86_64-windows/victory_metal.dll"
# `built <commit> <tree state>`: both built now (in the future, after every source file), with stamps.
built() {
    : > "$exe"; : > "$so"; touch -t 209901010000 "$exe" "$so"
    printf 'commit=%s\ntree=%s\nbuilt=test\n' "$1" "$2" > "$exe.stamp"
    cp "$exe.stamp" "$c/target/metal-forja/build.stamp"
    touch -t 209901010001 "$exe.stamp" "$c/target/metal-forja/build.stamp"
}
# (This Mac's chip, where a test names another: CHIP.)
mkdir "$t/bin"; cat > "$t/bin/sysctl" <<'S'
#!/bin/sh
[ "$*" != "-n machdep.cpu.brand_string" ] || [ -z "${CHIP:-}" ] || { echo "$CHIP"; exit; }
exec /usr/sbin/sysctl "$@"
S
chmod +x "$t/bin/sysctl"; export PATH="$t/bin:$PATH"
fails=0
# `run <name> <expected exit> <text the output must have> [<text it must not have>] [VAR=value ...]`
run() {
    name=$1; want=$2; has=$3; hasnt=$4; shift 4
    out=$(cd "$c" && env WINE="$t/wine/bin/wine" FORJAVI_DRY_RUN=1 "$@" sh tools/macos/forjavi-play.sh "${PROFILE:-zverdvd}" X 2>&1)
    got=$?
    if [ "$got" -ne "$want" ] || ! printf '%s' "$out" | grep -qF -- "$has" || { [ -n "$hasnt" ] && printf '%s' "$out" | grep -qF -- "$hasnt"; }; then
        echo "FAIL $name: exit $got (wanted $want), wanted \"$has\"${hasnt:+, not \"$hasnt\"}:"
        printf '%s\n' "$out" | grep -v '^VICTORY_\|^WINE\|^ROSETTA\|^DXC\|^/\|^Z:\|^run$\|^--' | sed 's/^/    /'
        fails=$((fails + 1))
    else
        echo "ok   $name"
    fi
}
head=$(gc rev-parse HEAD)
built "$head" clean
run "built from HEAD, clean" 0 "sources of victory.exe: clean; of the bridge: clean" "WARNING"
run "how it runs is said for the launcher" 0 "forjavi-play: runs as: victory.exe x86_64, Wine rosetta" "Wine arm64"
# What a setup left to be put in its place, with a stand-in for what does it. (No dry run, for that one moves nothing: the script ends there.)
: > "$c/target/setup-place"
printf '#!/bin/sh\nexit ${PLACED:-0}\n' > "$c/tools/macos/setup-place.sh"
run "a build that does not end holds the place: not waited for, and said" 4 "forjavi-play: NOT STARTED: a build is putting what it made in its place" "" FORJAVI_DRY_RUN=0 PLACED=75
run "neither forth nor back: not started" 4 "forjavi-play: NOT STARTED: what ./setup.sh built could not be put in its place" "" FORJAVI_DRY_RUN=0 PLACED=1
rm "$c/target/setup-place"; gc checkout -q -- tools/macos/setup-place.sh
# The time step: no default sets it (the title's own 1/15 s); a value given from outside is passed and said.
run "time step unset: the title's own, not passed" 0 "time step: the title's own 1/15 s (VICTORY_TIME_STEP_MAX unset)" "VICTORY_TIME_STEP_MAX="
run "time step 0.25 given: passed and said" 0 "time step: up to 0.25 s (VICTORY_TIME_STEP_MAX=0.25)" "the title's own" VICTORY_TIME_STEP_MAX=0.25
run "time step 0.033 given: the title's own, said" 0 "time step: the title's own 1/15 s (VICTORY_TIME_STEP_MAX=0.033 is not longer than it)" "" VICTORY_TIME_STEP_MAX=0.033
run "time step 0.3: the nearest the title holds" 0 "time step: up to 1/3 s (VICTORY_TIME_STEP_MAX=0.3)" "" VICTORY_TIME_STEP_MAX=0.3
# The checked shader programs: off by the profile's line, on by 1 from outside; the lists are not printed.
n=$(wc -l < "$c/tools/macos/checked-programs.txt" | tr -d ' ')
on="VICTORY_CHECKED_PROGRAMS=1: $n programs for VICTORY_DECIDED_SELECTS, VICTORY_GUARDED_WORK and VICTORY_JOINT_GUARDS"
run "the checked programs, as the profile says" 0 "VICTORY_CHECKED_PROGRAMS=0" "programs for"
run "the checked programs on by 1" 0 "$on" "VICTORY_GUARDED_WORK=" VICTORY_CHECKED_PROGRAMS=1
PROFILE=zverdvd_eco run "the checked programs in zverdvd_eco too" 0 "$on" "set by themselves" VICTORY_CHECKED_PROGRAMS=1
run "the checked programs off by 0" 0 "VICTORY_CHECKED_PROGRAMS=0" "programs for" VICTORY_CHECKED_PROGRAMS=0
run "the checked programs off by nothing" 0 "VICTORY_CLASS_BITS=1" "programs for" VICTORY_CHECKED_PROGRAMS=
run "one of the three given: it stays, and is said" 0 "set by themselves: VICTORY_JOINT_GUARDS" "" VICTORY_CHECKED_PROGRAMS=1 VICTORY_JOINT_GUARDS=0
run "the checked programs: another word is refused" 2 "VICTORY_CHECKED_PROGRAMS=2: unknown (1, or 0)" "" VICTORY_CHECKED_PROGRAMS=2
echo "not a hash" >> "$c/tools/macos/checked-programs.txt"
run "the checked programs: a line that is no hash" 2 "NOT STARTED: not a list of hashes" "" VICTORY_CHECKED_PROGRAMS=1
sed -i '' '$d' "$c/tools/macos/checked-programs.txt"
mkdir -p "$c/crates/victory-gpu/examples"; : > "$c/crates/victory-gpu/examples/local_tool.rs"
run "an untracked example is not a source of victory.exe" 0 "sources of victory.exe: clean" "uncommitted"
echo "// edit" >> "$c/crates/victory-gpu/src/lib.rs"
run "uncommitted edit: said, still started" 0 "dirty: crates/victory-gpu/src/lib.rs" "NOT STARTED"
: > "$c/crates/victory-gpu/src/new_module.rs"
run "an untracked source file counts" 0 "crates/victory-gpu/src/new_module.rs" "NOT STARTED"
gc add crates/victory-gpu/src/lib.rs crates/victory-gpu/src/new_module.rs && gc commit -qm "a change after the build"
run "sources changed since the build: not started" 3 "its sources changed since: crates/victory-gpu/src/lib.rs" ""
run "ZV_ALLOW_STALE=1: started, with a WARNING block" 0 "WARNING: STALE BUILD" "NOT STARTED" ZV_ALLOW_STALE=1
built "$(gc rev-parse HEAD)" "dirty: crates/victory-gpu/src/lib.rs"
run "built from uncommitted sources: not started" 3 "built from sources with uncommitted changes" ""
built "$(gc rev-parse HEAD)" clean
echo "x" >> "$c/tools/macos/metal-bridge.sh"; gc commit -qam "a bridge change"
run "the bridge's sources changed: not started" 3 "victory_metal.so was built from" "victory.exe was built from"
built "$(gc rev-parse HEAD)" clean
rm -f "$exe.stamp" "$c/target/metal-forja/build.stamp"
run "no stamp, built after every source file: started" 0 "no stamp" "NOT STARTED"
touch -t 200001010000 "$exe"
run "no stamp, a source file newer: not started" 3 "victory.exe (2000-01-01 00:00:00) is older than these of its sources" ""
rm -f "$so"
run "no bridge: not started" 3 "victory_metal.so is missing" ""
run "ZV_REBUILD=1 in a dry run: says it would build" 0 "ZV_REBUILD=1 would build" "NOT STARTED" ZV_REBUILD=1
# The second profile: its own lines win over the main list's and over the script's rule by memory; a switch set from
# outside wins over its lines; the main profile has none of them.
built "$(gc rev-parse HEAD)" clean
PROFILE=zverdvd_eco
run "zverdvd_eco: its line in place of the main list's" 0 "VICTORY_KEPT_MIPS_MB=320" "VICTORY_KEPT_MIPS_MB=1024"
run "zverdvd_eco: the main list under it" 0 "VICTORY_MIPS_ON_CARD=1" "NOT STARTED"
run "zverdvd_eco: a switch from outside wins" 0 "VICTORY_LOD_SCALE=0.9" "VICTORY_LOD_SCALE=0.7" VICTORY_LOD_SCALE=0.9
run "zverdvd_eco: the size drawn" 0 "VICTORY_FFX_SCALE=1024x576" ""
for one in VICTORY_OUTPUT=1664x936 VICTORY_UI_SIZE=1664x936 VICTORY_PRESENT_SCALE=screen VICTORY_PRESENT_FIT=1; do
    run "zverdvd_eco: $one" 0 "$one" "=1920x1080"
done
run "the fastest mode: its size over zverdvd_eco's" 0 "VICTORY_FFX_SCALE=896x504" "VICTORY_FFX_SCALE=1024x576" VICTORY_FFX_SCALE=896x504
run "the fastest mode: the output of zverdvd_eco" 0 "VICTORY_OUTPUT=1664x936" "VICTORY_FFX_SCALE=0.5" VICTORY_FFX_SCALE=896x504
# The fastest mode as someone gives its list in a Terminal: all that reaches the game on a Max chip and on another. Two lines are
# for a Max alone; elsewhere they are zverdvd_eco's, and nothing else differs. The unpacking helper is there on every chip.
speed_on() {
    (cd "$c" && env WINE="$t/wine/bin/wine" FORJAVI_DRY_RUN=1 "CHIP=$1" $(grep '^VICTORY_' "$R/tools/macos/zverdvd/speed.txt") sh tools/macos/forjavi-play.sh zverdvd_eco X 2>/dev/null) |
        grep '^VICTORY_' | grep -v '^VICTORY_GIVEN='
}
of() { printf '%s\n' "$1" | sed -nE 's/^(VICTORY_THREAD_CLASS|VICTORY_HEAP_SYNC_PRIORITY|VICTORY_DSTORAGE_UNPACK)=/&/p' | tr '\n' ' '; }
rest() { printf '%s\n' "$1" | grep -vE '^(VICTORY_THREAD_CLASS|VICTORY_HEAP_SYNC_PRIORITY)='; }
max=$(speed_on "Apple M1 Max")
for chip in "Apple M1 Max" "Apple M3 Ultra" "Apple M1" "Apple M4 Pro" "Apple A18 Pro"; do
    case $chip in *Max|*Ultra) want="VICTORY_DSTORAGE_UNPACK=arm VICTORY_HEAP_SYNC_PRIORITY=high VICTORY_THREAD_CLASS=submit=49,completion=49,xma=45 " ;;
        *) want="VICTORY_DSTORAGE_UNPACK=arm VICTORY_HEAP_SYNC_PRIORITY=0 VICTORY_THREAD_CLASS=0 " ;; esac
    got=$(speed_on "$chip")
    if [ "$(of "$got")" = "$want" ] && [ "$(rest "$got")" = "$(rest "$max")" ] && [ "$(printf '%s\n' "$got" | wc -l)" -gt 50 ] && ! printf '%s' "$got" | grep -q '=max:'; then echo "ok   the fastest mode on $chip"
    else echo "FAIL the fastest mode on $chip: $(of "$got")"; fails=$((fails + 1)); fi
done
PROFILE=zverdvd_eco
run "a value of one's own counts on any chip" 0 "VICTORY_THREAD_CLASS=submit=49" "VICTORY_THREAD_CLASS=0" "CHIP=Apple M1" VICTORY_THREAD_CLASS=submit=49
# What the lists ask to be drawn is a size the game takes: of the output's shape, and half of it or more (parse_ffx_scale); the
# width a multiple of 16 (WinMac saw coloured spots on water at the right edge with others). A
# refused one is only a line in the log, and the game draws at its own 2/3.
lists=$R/tools/macos
size_of() { sed -n "s/^$1=//p" "$2" | tail -1; }
for one in "zverdvd/play-now.txt zverdvd/play-now.txt" "profile-zverdvd_eco.txt profile-zverdvd_eco.txt" "zverdvd/speed.txt profile-zverdvd_eco.txt"; do
    set -- $one
    drawn=$(size_of VICTORY_FFX_SCALE "$lists/$1") shown=$(size_of VICTORY_OUTPUT "$lists/$2")
    if echo "$drawn $shown" | awk -F'[x ]' '{exit !(NF == 4 && $1 * $4 == $2 * $3 && $1 * 2 >= $3 && $1 <= $3 && $1 % 16 == 0 && $2 % 2 == 0)}'; then
        echo "ok   $1: the game takes $drawn of $shown"
    else echo "FAIL $1: the game does not take $drawn of $shown"; fails=$((fails + 1)); fi
done
run "zverdvd_eco: the recording threads as in the main list" 0 "VICTORY_THREAD_PRIORITY=record_fixed" "VICTORY_THREAD_PRIORITY=record_high"
run "zverdvd_eco: half of the crowd" 0 "VICTORY_CROWD_DENSITY=0.5" ""
run "zverdvd_eco: half of the traffic" 0 "VICTORY_TRAFFIC_DENSITY=0.5" ""
run "zverdvd_eco: half of the 720p output" 0 "VICTORY_FFX_SCALE=0.5" "VICTORY_FFX_SCALE=1024x576" VICTORY_OUTPUT=1280x720
run "zverdvd_eco: the interface of the 720p output" 0 "VICTORY_UI_SIZE=1280x720" "VICTORY_UI_SIZE=1664x936" VICTORY_OUTPUT=1280x720
run "zverdvd_eco: the light's points off at 640x360" 0 "VICTORY_AMBIENT_POINTS=0" "VICTORY_AMBIENT_POINTS=1" VICTORY_OUTPUT=1280x720
run "zverdvd_eco: and on where they are asked for" 0 "VICTORY_AMBIENT_POINTS=1" "VICTORY_AMBIENT_POINTS=0" VICTORY_OUTPUT=1280x720 VICTORY_AMBIENT_POINTS=1
run "zverdvd_eco: and at another size drawn" 0 "VICTORY_AMBIENT_POINTS=1" "VICTORY_AMBIENT_POINTS=0" VICTORY_OUTPUT=1280x720 VICTORY_FFX_SCALE=0.6
run "zverdvd_eco: and at its own output" 0 "VICTORY_AMBIENT_POINTS=1" "VICTORY_AMBIENT_POINTS=0"
run "zverdvd_eco: a share from outside wins at 720p" 0 "VICTORY_FFX_SCALE=0.6" "VICTORY_FFX_SCALE=0.5" VICTORY_OUTPUT=1280x720 VICTORY_FFX_SCALE=0.6
PROFILE=zverdvd
# The performance test's keys (ZverDVD's Benchmark.switches): the start screens' rule alone, no timed press beside it.
run "the test's keys take the place of the profile's" 0 "VICTORY_KEYS=menu:Enter:3:200" "20:Enter" VICTORY_KEYS=menu:Enter:3:200 VICTORY_RUSH=1
PROFILE=zverdvd_eco run "zverdvd_eco: the test's keys as well" 0 "VICTORY_KEYS=menu:Enter:3:200" "20:Enter" VICTORY_KEYS=menu:Enter:3:200 VICTORY_RUSH=1
PROFILE=zverdvd
run "zverdvd: rayon's threads reach the game" 0 "RAYON_NUM_THREADS=4" ""
run "zverdvd: the arena with the thread it needs" 0 "VICTORY_METAL_RESIDENCY_KEEP=250" "VICTORY_PAGER_ARENA=0"
for p in zverdvd zverdvd_eco; do PROFILE=$p run "$p: the unpacking helper on a small chip" 0 "VICTORY_DSTORAGE_UNPACK=arm" "VICTORY_DSTORAGE_UNPACK=0" "CHIP=Apple M1"; done
# The switches of the main list that Pro said 0 for until 27 December 2026: it takes them over now.
for key in VICTORY_METAL_PULL_ONCE VICTORY_METAL_STEP_PLACE VICTORY_SLOT_NULLS VICTORY_ARGS_PLAN VICTORY_FAULT_PRIORITY VICTORY_METAL_PULL_IN_TITLE; do
    PROFILE=zverdvd_eco run "zverdvd_eco: $key on" 0 "$key=1" "$key=0"
    PROFILE=zverdvd run "zverdvd: $key on" 0 "$key=1" "$key=0"
done
PROFILE=zverdvd_eco run "zverdvd_eco: the shop windows' guard" 0 "VICTORY_METAL_ALIAS_MOST=1" ""
PROFILE=zverdvd run "zverdvd: without it" 0 "VICTORY_METAL_ALIAS_SHARE=1" "VICTORY_METAL_ALIAS_MOST"
# The base of 27 December 2026 is one for all modes; the shaders' switches above all, so that they share one translation.
for one in VICTORY_SHADER_CLEAN_PASSES=449 VICTORY_NOFENCE=all VICTORY_METAL_BARRIER_LATE=1 VICTORY_EARLY_CONSTANTS=1 VICTORY_SHORT_FIRST=1; do
    for p in zverdvd zverdvd_eco; do PROFILE=$p run "$p: $one" 0 "$one" ""; done
done
for p in zverdvd zverdvd_eco; do PROFILE=$p run "$p: the bars write no depth" 0 "VICTORY_NO_DEPTH_WRITE=edc1cad8ffb79bc9" ""; done
PROFILE=zverdvd
run "zverdvd: nothing of zverdvd_eco's" 0 "VICTORY_KEPT_MIPS_MB=1024" "VICTORY_LOD_SCALE"
run "zverdvd: the title's own crowd" 0 "VICTORY_KEPT_MIPS_MB=1024" "VICTORY_CROWD_DENSITY"
run "zverdvd: the title's own traffic" 0 "VICTORY_KEPT_MIPS_MB=1024" "VICTORY_TRAFFIC_DENSITY"
# Two profiles: the four of before are refused with words that say so, before anything else is looked at.
for old in recomendado balanceado baja ultra-calidad; do
    PROFILE=$old run "the profile \"$old\" of before is refused" 2 "the profiles are zverdvd and zverdvd_eco" "forjavi-play: built"
done
PROFILE=nonesuch run "an unknown profile is refused" 2 "the profiles are zverdvd and zverdvd_eco" ""
# Apple's shader converter: the one of the Wine that runs, one named from outside before it, and no start without it.
# (sh, unlike bash, keeps a `PROFILE=… run` after the call.)
PROFILE=zverdvd
built "$(gc rev-parse HEAD)" clean
run "the converter of the Wine that runs" 0 "VICTORY_MSC_LIB=$t/wine/$msc" "NOT STARTED"
: > "$t/other.dylib"
run "a converter named from outside wins" 0 "VICTORY_MSC_LIB=$t/other.dylib" "NOT STARTED" "VICTORY_MSC_LIB=$t/other.dylib"
run "one named from outside that is not there" 4 "is not at the place VICTORY_MSC_LIB names: \"$t/none.dylib\"" "command" "VICTORY_MSC_LIB=$t/none.dylib"
rm "$t/wine/$msc"
run "no converter: not started, and what to do" 4 "put its .dmg into Downloads and run ./setup.sh" "command"
run "no Wine: not started, and what to do" 4 "NOT STARTED: no Wine at $t/none/bin/wine: run ./setup.sh" "command" "WINE=$t/none/bin/wine"
# (Without WINE: this checkout's own, else the one behind the link in ~/Library/Caches/victory-macos.)
fresh="$t/home/Library/Caches/victory-macos/target/wine-cx"
mkdir -p "$fresh/bin" "$fresh/$(dirname "$msc")"; cp "$t/wine/bin/wine" "$fresh/bin/wine"; : > "$fresh/$msc"
run "no Wine in the checkout: the linked one, with its converter" 0 "VICTORY_MSC_LIB=$fresh/$msc" "NOT STARTED" WINE= "HOME=$t/home" "RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}" "CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}"
own="$c/target/wine-cx"
mkdir -p "$own/bin" "$own/$(dirname "$msc")"; cp "$t/wine/bin/wine" "$own/bin/wine"; : > "$own/$msc"
run "the checkout's own Wine goes before the linked one" 0 "/repo/target/wine-cx/$msc" "NOT STARTED" WINE= "HOME=$t/home" "RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}" "CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}"
# FORJAVI_WINE=arm64: what it sets, that what is set from outside wins, and that it ends before a start that cannot work.
PROFILE=zverdvd
mkdir -p "$t/new" "$t/old" "$t/wine/lib/wine/aarch64-unix" "$c/target/metal-arm64/aarch64-unix" "$c/target/metal-arm64/x86_64-windows"
printf '#!/bin/sh\necho 27.0\n' > "$t/new/sw_vers"; printf '#!/bin/sh\necho 26.4\n' > "$t/old/sw_vers"
# (A converter with an arm64 half: any program of macOS's has one, and the script asks /usr/bin/file. An empty file has none.)
chmod +x "$t/new/sw_vers" "$t/old/sw_vers"
cp /usr/bin/true "$t/both.dylib"; : > "$t/wine/$msc"
arm_so="$c/target/metal-arm64/aarch64-unix/victory_metal.so"
: > "$c/target/metal-arm64/x86_64-windows/victory_metal.dll"; : > "$arm_so"; touch -t 209901010000 "$arm_so"
cp "$c/target/metal-forja/build.stamp" "$c/target/metal-arm64/build.stamp"; touch -t 209901010001 "$c/target/metal-arm64/build.stamp"
# (The native victory.exe: what tells it is a section of this name.)
native="$c/target/arm64ec-pc-windows-msvc/release/victory.exe"
mkdir -p "$(dirname "$native")"; echo "MZ .a64xrm" > "$native"; touch -t 209901010000 "$native"
cp "$exe.stamp" "$native.stamp"; touch -t 209901010001 "$native.stamp"
arm() { name=$1; want=$2; has=$3; hasnt=$4; shift 4; run "FORJAVI_WINE=arm64: $name" "$want" "$has" "$hasnt" FORJAVI_WINE=arm64 "PATH=$t/new:$PATH" "VICTORY_MSC_LIB=$t/both.dylib" "$@"; }
for f in "$c/target/wineprefix-arm64" "$t/arm-prefix"; do mkdir -p "$f"; echo '@="libcrossarchitecture.dll"' > "$f/system.reg"; done
mkdir -p "$t/old-prefix"; echo 'WINE REGISTRY Version 2' > "$t/old-prefix/system.reg"
arm "its bridge" 0 'metal-arm64\x86_64-windows\victory_metal.dll' "metal-forja"
arm "the native victory.exe" 0 "/repo/target/arm64ec-pc-windows-msvc/release/victory.exe" "NOT STARTED"
arm "copies of our own" 0 "VICTORY_OWN_COPY=1" "NOT STARTED"
arm "passes kept apart at a barrier" 0 "VICTORY_METAL_BARRIER_SPLIT=1" "NOT STARTED"
arm "a Wine folder of its own" 0 "/repo/target/wineprefix-arm64" "wineprefix-play"
arm "a switch from outside wins" 0 "VICTORY_OWN_COPY=0" "VICTORY_OWN_COPY=1" VICTORY_OWN_COPY=0
arm "the other Wine's folder from outside is not taken" 0 "/repo/target/wineprefix-arm64" "$t/prefix" "WINEPREFIX=$t/prefix"
arm "an empty one neither" 0 "/repo/target/wineprefix-arm64" "wineprefix-play" WINEPREFIX=
arm "a folder named for it" 0 "WINEPREFIX=$t/arm-prefix" "wineprefix-arm64" "WINEPREFIX=$t/prefix" "FORJAVI_ARM64_PREFIX=$t/arm-prefix"
arm "a converter without arm64: not started" 4 "no shader converter for arm64" "command" "VICTORY_MSC_LIB=$t/wine/$msc"
arm "macOS 26: not started" 4 "needs macOS 27, this is 26" "command" "PATH=$t/old:$PATH"
arm "no such Wine: not started" 4 "no ARM64 Wine at" "command" WINE=
arm "a folder another Wine made: not started" 4 "was made by another Wine" "command" "FORJAVI_ARM64_PREFIX=$t/old-prefix"
[ "$(cat "$t/old-prefix/system.reg")" = 'WINE REGISTRY Version 2' ] || { echo "FAIL the other Wine's folder was changed"; fails=$((fails + 1)); }
arm "no folder yet: not started" 4 "there is no Wine folder at $t/none yet" "command" "FORJAVI_ARM64_PREFIX=$t/none"
mv "$t/wine/lib/external/D3DMetal.framework" "$t/d3dm"
arm "no D3DMetal beside it: not started" 4 "no D3DMetal.framework in" "command"
mv "$t/d3dm" "$t/wine/lib/external/D3DMetal.framework"; rmdir "$t/wine/lib/wine/aarch64-unix"
arm "the other Wine by its name: not started" 4 "is not an ARM64 one" "command"
mkdir "$t/wine/lib/wine/aarch64-unix"
rm "$arm_so"
arm "no bridge for it: not started" 3 "victory_metal.so is missing" ""
run "an ARM64 Wine named by WINE alone: not started" 4 "is an ARM64 one, and this start is set up for" "command"
rmdir "$t/wine/lib/wine/aarch64-unix"
for w in "" rosetta; do
    run "FORJAVI_WINE=\"$w\": as without it" 0 'metal-forja\x86_64-windows\victory_metal.dll' "VICTORY_OWN_COPY" "FORJAVI_WINE=$w"
done
run "without FORJAVI_WINE: no switch of the other Wine" 0 "VICTORY_MSC_LIB=$t/wine/$msc" "VICTORY_METAL_BARRIER_SPLIT"
run "FORJAVI_WINE of another word is refused" 2 "FORJAVI_WINE=x86: unknown (arm64, rosetta)" "command" FORJAVI_WINE=x86
# The app that is given away (zverdvd/build.sh): nothing in it names this Mac's folders. Made-up apps, and the built one
# where there is one.
app_says() {
    name=$1; want=$2; dir=$3
    sh "$R/tools/macos/zverdvd/check-app.sh" "$dir" > "$t/app.log" 2>&1; got=$?
    if [ "$got" -eq "$want" ]; then echo "ok   $name"; else echo "FAIL $name: exit $got (wanted $want)"; sed 's/^/    /' "$t/app.log"; fails=$((fails + 1)); fi
}
mkdir -p "$t/clean.app/Contents/MacOS" "$t/home.app/Contents/MacOS" "$t/name.app/Contents/MacOS"
printf 'a\000/Users/\000b' > "$t/clean.app/Contents/MacOS/X"
printf 'a\000%s/x/main.swift\000b' "${HOME%/}" > "$t/home.app/Contents/MacOS/X"
printf 'a\000/Volumes/%s/x\000b' "$(id -un)" > "$t/name.app/Contents/MacOS/X"
app_says "an app without this Mac's paths" 0 "$t/clean.app"
app_says "an app with the home folder in it is refused" 1 "$t/home.app"
app_says "an app with the user's folder in it is refused" 1 "$t/name.app"
app_says "no app at all is refused" 1 "$t/none.app"
[ ! -d "$R/tools/macos/zverdvd/build/ZverDVD.app" ] || app_says "the app built here" 0 "$R/tools/macos/zverdvd/build/ZverDVD.app"
[ "$fails" -eq 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
