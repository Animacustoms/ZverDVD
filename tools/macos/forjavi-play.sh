#!/bin/sh
# Plays with a ZverDVD profile (native Metal).
# Usage: tools/macos/forjavi-play.sh zverdvd|zverdvd_eco '<Windows path of the game executable>' [series-s|series-x]
#   the profile: zverdvd (tools/macos/profile-zverdvd.txt: a flat list, a switch a line), or zverdvd_eco for Macs
#   with 16 GB and chips that are not a Max: the same list with the few lines of profile-zverdvd_eco.txt over it
#   the console: the third argument, else VICTORY_CONSOLE, else series-s
# Run from the repository root after the build and bridge steps of docs/USAGE.md. It builds nothing itself unless
# ZV_REBUILD=1, and does not start a stale build unless ZV_ALLOW_STALE=1 (see "What runs is what was built" below).
# Any switch you set yourself before running this wins over the profile's (set to nothing counts as set): the
# output size (VICTORY_OUTPUT and VICTORY_UI_SIZE, 1280x720 for 720p), a pad's switches, anything else.
# The log is runs/<date>_<time>_<profile>[_<tag>].log, and runs/<profile>.log links to the newest one.
#   FORJA_LOG_DIR=<folder> writes the logs there instead of runs/; FORJA_TAG=<word> names the run in the file name.
# It begins with what was run: the commit, when victory.exe and the Metal bridge were built, the switches given
# from outside; the game then prints every VICTORY_ variable it was started with ("switch         NAME=value").
# It does not start without a Wine and Apple's shader converter in it (exit 4; VICTORY_MSC_LIB names another).
# ZV_TRANSLATE_AHEAD=1 (off by default): before the game starts, the shaders in its folder are translated into the cache
# the game reads, unless that was done for this build and these switches already. The game's first minutes then
# translate only what this cannot foresee (Metal's own building of pipelines is not done here). Ctrl-C, or a file
# $ZV_TRANSLATE_SKIP made meanwhile, skips the rest: the game starts, and what was translated stays. ZV_TRANSLATE_JOBS=<n>:
# its threads (4 on a Mac with 16 GB or less, else all cores). ZV_TRANSLATE_STALL=<s>: it is given up when no shader was
# finished for so long (900). It is not begun with less than 4 GB free on the disk, and stops at less than 1.
# VICTORY_CHECKED_PROGRAMS=1 (a line of the profile's list, where it is one; 0 or empty from outside: off): the shader programs of
#   tools/macos/checked-programs.txt are translated with VICTORY_DECIDED_SELECTS, VICTORY_GUARDED_WORK and
#   VICTORY_JOINT_GUARDS, each unless it is set from outside or by the profile.
# A Wine that dies before the game's window is started once more, once (at the end of this file); dead twice in a row: exit 6.
#   FORJAVI_RETRY=0: it is not. FORJAVI_NO_WINDOW=<s>: after so long without a window that is said once (300); nothing is closed.
# FORJAVI_DRY_RUN=1 prints the game's environment and command and starts nothing. WINE, WINEPREFIX and
# FORJAVI_BRIDGE (the bridge's folder in target/, metal-forja) are taken from outside too.
# FORJAVI_WINE=arm64 runs the game in the ARM64 Wine (docs/macos.md), rosetta in the one under Rosetta 2. Unset: in the first on
#   macOS 27 and newer where ./setup.sh has built it, unless WINE or WINEPREFIX names a Wine or its folder; else in the second.
#   Its Wine folder is target/wineprefix-arm64, or FORJAVI_ARM64_PREFIX: WINEPREFIX is not taken for it.
# In a ready-made engine (target/engine/engine.json, and no .git beside it: tools/macos/install-engine.sh) what would run is
#   compared with the sha256 written there, not with git: not started (exit 3) unless it is the same, ZV_ALLOW_STALE or not.
# FORJAVI_STUCK_EXIT=1 warns, here and in the log, when a Wine process, ours or another program's, never finished exiting: macOS then
#   frees no GPU memory until the Mac is restarted (tools/macos/stuck-exit.sh). =stop does not start then (exit 5).
set -e
R=$(cd "$(dirname "$0")/../.." && pwd)
profile=${1:-zverdvd}; exe=$2
[ -n "$exe" ] || { sed -n 3,33p "$0"; exit 2; }
case "$profile" in
    zverdvd|zverdvd_eco) ;;
    recomendado|balanceado|baja|ultra-calidad)
        echo "forjavi-play: profile \"$profile\" is gone: the profiles are zverdvd and zverdvd_eco (the output size and a pad's switches are set from outside: see the head of this script)" >&2; exit 2 ;;
    *) echo "forjavi-play: unknown profile: $profile (the profiles are zverdvd and zverdvd_eco)" >&2; exit 2 ;;
esac
console=${3:-${VICTORY_CONSOLE:-series-s}}
case "$console" in series-s|series-x) ;; *) echo "unknown console: $console (series-s or series-x)"; exit 2 ;; esac
# A ready-made engine's own description of itself; empty in a checkout, whatever lies in its target folder.
engine="$R/target/engine/engine.json"
[ -f "$engine" ] && [ ! -e "$R/.git" ] || engine=
mend="run ./setup.sh in $R"
[ -z "$engine" ] || mend="install the engine again (ZverDVD, Setup)"
# "max:<value>" (two lines of zverdvd/speed.txt): the value on a Max or an Ultra chip; on any other the switch is as if it had not been
# given, and the profile's line counts. (ZverDVD does the same with that list before it shows it: PlayNow.swift, `speed`.)
case "$(sysctl -n machdep.cpu.brand_string 2>/dev/null)" in "Apple M"*" Max"|"Apple M"*" Ultra") max_chip=1 ;; *) max_chip= ;; esac
for name in VICTORY_THREAD_CLASS VICTORY_HEAP_SYNC_PRIORITY; do
    eval "value=\${$name-}"
    case "$value" in max:*) if [ -n "$max_chip" ]; then export "$name=${value#max:}"; else unset "$name"; fi ;; esac
done
# The switches given from outside, for the log, before the profile is added.
given=$(env | grep '^VICTORY_' | sort | tr '\n' ' ')
# Their names, for the menu over the game (docs/macos.md, VICTORY_MENU): these win over what was chosen in it, the profile's
# lines do not. The launcher names them itself: what a mode of its sets was not given by the player.
[ -n "${VICTORY_GIVEN+x}" ] || export VICTORY_GIVEN="$(env | sed -n 's/^\(VICTORY_[A-Z0-9_]*\)=.*/\1/p' | sort | tr '\n' ' ')"
# The log's text with the home folder as "~", as a Mac path and as Wine's name for it (Z:\Users\<name>\..): it holds the
# account's name, and logs are attached to bug reports. The game does the same with its own lines (victory-core's
# logging.rs). Only what is printed: the paths things are opened by stay whole, and so does a dry run's output.
# (tools/macos/tests/tilde.sh)
tilde() {
    case "$HOME" in /*[!/]*/*[!/]*) ;; *) cat; return 0 ;; esac
    tilde_home=$(printf '%s' "$HOME" | sed -E -e 's/[].[*^$+?(){}|#\\]/\\&/g' -e 's,/+$,,' -e 's,/+,[\\/]+,g')
    LC_ALL=C sed -E "s#(Z:)?$tilde_home([^A-Za-z0-9_-]|\$)#~\\2#g"
}
# Sets a variable unless it is set already.
d() { eval "[ -n \"\${$1+x}\" ]" || export "$1=$2"; }
# The profile: one flat list, a switch a line with its value written out, and no instrument in it (a switch that only
# logs, counts or checks: tools/macos/zverdvd's tests look for any). zverdvd_eco is a second, short list read before
# it, so that its lines win. A switch set from outside wins over either. The first run after a change of build
# translates every shader again (minutes of stutter): see docs/USAGE.md.
list="$R/tools/macos/profile-zverdvd.txt"
# `take <list>`: sets every line of it that is not set yet.
take() {
    [ -r "$1" ] || { echo "forjavi-play: the profile's list is not there: $1" >&2; exit 2; }
    while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in ''|'#'*) continue ;; esac
        name=${line%%=*}
        case "$name" in
            ''|*[!A-Z0-9_]*|"$line") echo "forjavi-play: $1: not NAME=value: $line" >&2; exit 2 ;;
            # - The world's plane shown, with the subtitles drawn over it, is the Series S profile's: these two lines
            #   are not for series-x.
            VICTORY_PRESENT_PLANE|VICTORY_PRESENT_COMPOSITE) [ "$console" = series-s ] || continue ;;
        esac
        d "$name" "${line#*=}"
    done < "$1"
}
# What ./setup.sh had made and was putting in its place when it was cut off is put there first. (3: the game is running; the wait
# for the run before is further down. 4: it could not be, and what was here before is whole again: the run goes on with that.)
if [ -z "$engine" ] && [ "${FORJAVI_DRY_RUN:-0}" != 1 ] && [ -f "$R/target/setup-place" ]; then
    placed=0; sh "$R/tools/macos/setup-place.sh" || placed=$?
    case $placed in
        0|3|4) ;;
        75) echo "forjavi-play: NOT STARTED: a build is putting what it made in its place and has not come to an end: wait for it, or stop it (ZverDVD: Build for ARM, Cancel), and start again" >&2; exit 4 ;;
        *) echo "forjavi-play: NOT STARTED: what ./setup.sh built could not be put in its place (see above)" >&2; exit 4 ;;
    esac
fi
# Which Wine, where nobody said it. (A ready-made engine is told by the launcher.) WINE and WINEPREFIX have always meant the Wine
# under Rosetta 2 here: whoever names one of them goes on with that.
if [ -z "${FORJAVI_WINE:-}${WINE:-}${WINEPREFIX:-}$engine" ]; then
    major=$(sw_vers -productVersion 2>/dev/null | cut -d. -f1)
    if [ "${major:-0}" -lt 27 ]; then :
    # (Its Wine folder is what ./setup.sh puts in place last: one without it is not finished, and the other goes on meanwhile.)
    elif [ -x "$R/target/wine-arm64/bin/wine" ] && { grep -qs 'libcrossarchitecture\.dll' "$R/target/wineprefix-arm64/system.reg" || [ ! -x "$R/target/wine-cx/bin/wine" ]; }; then
        FORJAVI_WINE=arm64
        echo "forjavi-play: in the ARM64 Wine (FORJAVI_WINE=rosetta: in the one under Rosetta 2, if it was built)" >&2
    elif [ -x "$R/target/wine-cx/bin/wine" ]; then
        if [ -x "$R/target/wine-arm64/bin/wine" ]; then
            echo "forjavi-play: in the Wine under Rosetta 2: the ARM64 one is built, but its Wine folder (target/wineprefix-arm64) is not ready: ./setup.sh makes it" >&2
        else
            echo "forjavi-play: in the Wine under Rosetta 2: on macOS 27 and newer ./setup.sh builds the ARM64 one, which is made for it" >&2
        fi
    fi
fi
# FORJAVI_WINE=arm64 (rosetta: nothing here is touched): an ARM64 Wine, in which Apple's
# CrossArchitecture runs the game's x86-64 code inside the process, with the bridge built for it. The one switch sets what
# the two ways differ in; what is set from outside wins here too, but for WINEPREFIX (see below). target/wine-arm64 is a folder laid out as target/wine-cx
# is, whose bin/wine starts the signed loader with 4 KiB pages. The Wine folder is another one: two Wines must not take
# turns in one. Ends (exit 4) before anything is started if a part cannot work.
arm=
case "${FORJAVI_WINE:-rosetta}" in
    rosetta) ;;
    arm64)
        arm=1
        no() { echo "forjavi-play: NOT STARTED: FORJAVI_WINE=arm64: $1 (FORJAVI_WINE=rosetta: the Wine under Rosetta 2)" >&2; exit 4; }
        major=$(sw_vers -productVersion 2>/dev/null | cut -d. -f1)
        [ "${major:-0}" -ge 27 ] || no "Apple's translator in it needs macOS 27, this is ${major:-unknown}"
        [ -n "${WINE:-}" ] || export WINE="$R/target/wine-arm64/bin/wine"
        [ -x "$WINE" ] || no "no ARM64 Wine at $WINE: $mend"
        arm_root=$(cd "$(dirname "$WINE")/.." && pwd)
        [ -d "$arm_root/lib/wine/aarch64-unix" ] || no "the Wine at $WINE is not an ARM64 one (it has no lib/wine/aarch64-unix)"
        # (victory.sh asks for it as well, but only after the wait for the run before, and into the log.)
        [ -d "$arm_root/lib/external/D3DMetal.framework" ] || no "no D3DMetal.framework in $arm_root/lib/external"
        # The launcher and other scripts always set WINEPREFIX, to the other Wine's folder. This Wine must not open it (a
        # Wine of another version changes the folder for itself), so its own folder has a name of its own.
        other_prefix=${WINEPREFIX:-$R/target/wineprefix-play}
        export WINEPREFIX="${FORJAVI_ARM64_PREFIX:-$R/target/wineprefix-arm64}"
        # A folder another Wine made is refused, not changed. Its registry tells: only a folder made for this one names
        # Apple's translator, without which no x86-64 program starts in it.
        [ -r "$WINEPREFIX/system.reg" ] || no "there is no Wine folder at $WINEPREFIX yet: ./setup.sh makes target/wineprefix-arm64, docs/macos.md says how to make another"
        grep -q 'libcrossarchitecture\.dll' "$WINEPREFIX/system.reg" || no "the Wine folder $WINEPREFIX was made by another Wine: it is left as it is, name one of this Wine's with FORJAVI_ARM64_PREFIX"
        d FORJAVI_BRIDGE metal-arm64
        # (Not `lipo`: on a Mac without the developer tools it is a stand-in that asks to install them. Of a file that is not
        # there `file` tells the name, and "arm64" may be in that.)
        for_arm() { [ -f "$1" ] || return 1; case "$(/usr/bin/file -b "$1")" in *arm64*) return 0 ;; esac; return 1; }
        # The converter within D3DMetal is for arm64 too since the Game Porting Toolkit 4.0 beta 4. An older one is for x86_64
        # alone: with it no new shader would be drawn. Then the one of Apple's Metal Shader Converter, a package of its own.
        msc="$arm_root/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib"
        for_arm "$msc" || msc=/usr/local/lib/libmetalirconverter.dylib
        d VICTORY_MSC_LIB "$msc"
        for_arm "$VICTORY_MSC_LIB" ||
            no "no shader converter for arm64 at \"$VICTORY_MSC_LIB\": it comes with Apple's Game Porting Toolkit 4.0 beta 4 and newer: put its .dmg into Downloads and $mend"
        # Saved games are in the Wine folder unless VICTORY_DATA_DIR names a place. Those of the other Wine are not found by
        # themselves then, and the game begins anew: said at every start while they are there, for the game soon saves here too, and
        # who then heard no more of the old ones would think them gone. Nothing is copied or changed.
        saved() { find "$1"/drive_c/users/*/AppData/Local/victory/data/*/saves -type f ! -name '.*' 2>/dev/null | head -1; }
        if [ -z "${VICTORY_DATA_DIR+x}" ] && [ "$other_prefix" != "$WINEPREFIX" ]; then
            earlier=$(saved "$other_prefix")
            [ -z "$earlier" ] || {
                earlier="${earlier%%/victory/data/*}/victory/data"
                if [ -z "$(saved "$WINEPREFIX")" ]; then
                    echo "forjavi-play: this Wine has a folder of its own, and no saved games are in it: the game will start from its beginning."
                else
                    echo "forjavi-play: this run uses the saved games in this Wine's own folder. There are earlier ones too, untouched."
                fi
                echo "forjavi-play: the earlier ones are in $earlier: to play on with them, where they are, stop this run and add"
                # (Not echo: this shell's reads "\t" in a path as a tab.)
                printf "forjavi-play:   VICTORY_DATA_DIR='%s'\n" "Z:$(printf '%s' "$earlier" | tr '/' '\\')"
            } >&2
        fi
        # Wine's memcpy costs a crossing there each time (docs/macos.md); the other is on by itself in the arm64 bridge,
        # and said here so that the log names it.
        d VICTORY_OWN_COPY 1
        d VICTORY_METAL_BARRIER_SPLIT 1 ;;
    *) echo "forjavi-play: FORJAVI_WINE=$FORJAVI_WINE: unknown (arm64, rosetta)" >&2; exit 2 ;;
esac
# What zverdvd_eco sets otherwise: before the rules below and the list, so that it wins over both.
if [ "$profile" = zverdvd_eco ]; then
    # - Its render size for the 1280x720 output: half of it, 640x360 (its list names a size, made for 1664x936).
    #   Its interface is of that size too (the list's is for 1664x936). And at 640x360, not at a size from outside, the light's
    #   points are off: there they make a fine lattice flicker more than it does without them (docs/macos.md, VICTORY_AMBIENT_POINTS).
    if [ "${VICTORY_OUTPUT:-}" = 1280x720 ]; then
        d VICTORY_FFX_SCALE 0.5
        d VICTORY_UI_SIZE 1280x720
        case "$VICTORY_FFX_SCALE" in 0.5|640x360) d VICTORY_AMBIENT_POINTS 0 ;; esac
    fi
    take "$R/tools/macos/profile-zverdvd_eco.txt"
fi
# Which victory.exe. In the ARM64 Wine the native one (ARM64EC: this program's own code is the Mac's, only the game's is
# translated), under Rosetta 2 the x86-64 one. That one runs in the ARM64 Wine too, all of it translated, but only when asked
# for: FORJAVI_EXE=native or x86_64 says it outright. The native one does not run under Rosetta 2. Chosen here, before the
# list, over which the native one has a line of its own. The launcher shows what this comes to (ScriptProfile.swift,
# `lines(of:exe:)`, and HowItRuns.swift; tests compare them with this).
exe_given=${FORJAVI_EXE:-}
case "$exe_given" in
    '')
        FORJAVI_EXE=x86_64
        [ -z "$arm" ] || FORJAVI_EXE=native ;;
    native) [ -n "$arm" ] || { echo "forjavi-play: NOT STARTED: FORJAVI_EXE=native: that victory.exe is ARM64 code and runs in the ARM64 Wine alone, on macOS 27 and newer (FORJAVI_WINE=arm64); leave FORJAVI_EXE out for the one that runs under Rosetta 2" >&2; exit 4; } ;;
    x86_64) ;;
    *) echo "forjavi-play: FORJAVI_EXE=$FORJAVI_EXE: unknown (native, x86_64)" >&2; exit 2 ;;
esac
export FORJAVI_EXE
# (For the log; ZverDVD puts it into the performance test's report: HowItRuns.swift, `parts`.)
runs_as="forjavi-play: runs as: victory.exe $FORJAVI_EXE, Wine ${arm:+arm64}"; [ -n "$arm" ] || runs_as="${runs_as}rosetta"
# - The native one unpacks the title's textures with HybridMac's decoder, which is written for the Mac's own processor (the
#   owner's decision of 27 December 2026). The x86-64 one goes by the list, in either Wine.
[ "$FORJAVI_EXE" != native ] || d VICTORY_BCPACK_FAST wide
mem=$(sysctl -n hw.memsize 2>/dev/null || echo 0)
# Rules, not lines of the list: what depends on this Mac or on another switch.
# - 24 GB or less: the 2 finest mip levels of large sampled textures are left out (the world's textures otherwise
#   fill the GPU working set); above, as the list says. Before the list, so that it wins over the list's line.
[ "$mem" -le 0 ] || [ "$mem" -gt 25769803776 ] || d VICTORY_METAL_TEX_MIP_DROP 2
take "$list"
# - 32 GB or less: empty Metal heaps go back once the device holds more than 45% of the Mac's memory. (LC_ALL=C: in
#   a locale with a decimal comma awk wrote "14,4", which the bridge's atof read as 14.)
if [ "$mem" -gt 0 ] && [ "$mem" -le 34359738368 ]; then
    d VICTORY_METAL_BUDGET_GB "$(LC_ALL=C awk -v m="$mem" 'BEGIN{printf "%.1f", m/1073741824*0.45}')"
fi
# - Without the recording threads (VICTORY_RECORD_THREADS unset or empty) the title's own compute queues are not
#   run beside them: VICTORY_TITLE_ASYNC_COMPUTE=0.
[ -n "${VICTORY_RECORD_THREADS:-}" ] || d VICTORY_TITLE_ASYNC_COMPUTE 0
# - 48 GB or more: runs may slow down partway until the limit of wired memory is raised (needs root, so only said).
[ "$mem" -lt 51539607552 ] || [ "$(sysctl -n vm.global_user_wire_limit 2>/dev/null || echo 0)" -ge 68719476736 ] ||
    echo "forjavi-play: on 48 GB and more a run may slow down partway: sudo sysctl vm.global_user_wire_limit=68719476736 before it (till the next restart)" >&2
# VICTORY_CHECKED_PROGRAMS=1: the three switches get the list of the file beside the profile, 16 KB each. Called where the
# game's environment is made up for good (a dry run shows the one switch, as the launcher does). `checked` is for the log.
checked=
checked_programs() {
    case "$(printf '%s' "${VICTORY_CHECKED_PROGRAMS:-}" | tr -d ' \t')" in
        ''|0) return 0 ;;
        1) ;;
        *) echo "forjavi-play: VICTORY_CHECKED_PROGRAMS=$VICTORY_CHECKED_PROGRAMS: unknown (1, or 0)" >&2; return 2 ;;
    esac
    hashes="$R/tools/macos/checked-programs.txt"
    [ -s "$hashes" ] || { echo "forjavi-play: NOT STARTED: VICTORY_CHECKED_PROGRAMS=1, and its list is not there: $hashes" >&2; return 2; }
    # (One hash of 16 digits a line; a single other line and the game would take none of them.)
    ! LC_ALL=C grep -qvE '^[0-9a-f]{16}$' "$hashes" || { echo "forjavi-play: NOT STARTED: not a list of hashes, one a line: $hashes" >&2; return 2; }
    programs=$(paste -s -d, - < "$hashes")
    own=
    for name in VICTORY_DECIDED_SELECTS VICTORY_GUARDED_WORK VICTORY_JOINT_GUARDS; do
        eval "[ -z \"\${$name+x}\" ]" || own="$own $name"
        d "$name" "$programs"
    done
    checked="forjavi-play: VICTORY_CHECKED_PROGRAMS=1: $(wc -l < "$hashes" | tr -d ' ') programs for VICTORY_DECIDED_SELECTS, VICTORY_GUARDED_WORK and VICTORY_JOINT_GUARDS${own:+; set by themselves:$own}"
}
# The console the game is told (its --console below), in the environment for the log.
export VICTORY_CONSOLE="$console"
B=${FORJAVI_BRIDGE:-metal-forja}
cd "$R"
# Paths of this checkout's build (not the profile's).
d VICTORY_METAL_DLL "Z:$(echo "$R" | tr '/' '\\')\\target\\$B\\x86_64-windows\\victory_metal.dll"
export WINEDLLPATH="$R/target/$B:${WINEDLLPATH:-}"
# The Wine that will run, chosen as tools/macos/victory.sh chooses it: WINE (a relative one is from the repository root),
# else this checkout's own, else the one behind the link in ~/Library/Caches/victory-macos.
wine=${WINE:-}
case "$wine" in ''|/*) ;; *) wine="$R/$wine" ;; esac
if [ -z "$wine" ]; then
    wine="$R/target/wine-cx/bin/wine"
    [ -x "$wine" ] || wine="$HOME/Library/Caches/victory-macos/target/wine-cx/bin/wine"
fi
# Apple's shader converter: the one of that Wine. (It was looked for in this checkout alone: runs from a checkout that
# has no Wine of its own went without it on 23 December, and every shader not in the cache yet was not drawn.)
msc_given=${VICTORY_MSC_LIB+x}
d VICTORY_MSC_LIB "$(dirname "$(dirname "$wine")")/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib"
# Ends (exit 4) if the Wine or the converter is not there. In one line each: ZverDVD shows the last one.
installed() {
    [ -x "$wine" ] || {
        # (Asked for by its folder, or by name, where only the other was built.)
        [ -n "$arm" ] || [ ! -x "$R/target/wine-arm64/bin/wine" ] || mend="run ./setup.sh --wine rosetta in $R, or leave out WINEPREFIX and FORJAVI_WINE for the ARM64 Wine that is there"
        echo "forjavi-play: NOT STARTED: no Wine at $wine: $mend" >&2; exit 4; }
    # (Named by WINE alone it would get the other Wine's bridge and folder.)
    [ -n "$arm" ] || [ ! -d "$(dirname "$wine")/../lib/wine/aarch64-unix" ] || {
        echo "forjavi-play: NOT STARTED: the Wine at $wine is an ARM64 one, and this start is set up for the one under Rosetta 2: add FORJAVI_WINE=arm64, or name another in WINE" >&2; exit 4; }
    [ "${VICTORY_GPU:-}" = metal ] && [ ! -f "$VICTORY_MSC_LIB" ] || return 0
    if [ -n "$msc_given" ]; then
        echo "forjavi-play: NOT STARTED: Apple's shader converter is not at the place VICTORY_MSC_LIB names: \"$VICTORY_MSC_LIB\": correct it, or leave it unset for the one of the Wine that runs" >&2
    else
        echo "forjavi-play: NOT STARTED: Apple's shader converter is missing: $VICTORY_MSC_LIB: without it new shaders would not be drawn. It comes with Apple's Game Porting Toolkit: put its .dmg into Downloads and $mend" >&2
    fi
    exit 4
}

# What runs is what was built (mac). Nothing is built here unless ZV_REBUILD=1: then victory.exe (through
# tools/macos/victory.sh, FORJAVI_BUILD_ONLY=1, as a run builds it) and the Metal bridge, before the log begins; each
# build leaves a stamp beside what it built (the commit and whether its sources were clean). victory.exe or the
# bridge built before the last change to its sources, or from sources with uncommitted changes, is not started (exit
# 3) unless ZV_ALLOW_STALE=1; then the log begins with a WARNING block. One built without a stamp (by hand) is stale if a
# file of its sources was written after it. FORJAVI_DRY_RUN=1 prints the same verdict and ends as a run would.
# `exe_of <native|x86_64>`: where that victory.exe is, in a checkout and in an engine.
exe_of() { case "$1" in native) echo "$R/target/arm64ec-pc-windows-msvc/release/victory.exe" ;; *) echo "$R/target/x86_64-pc-windows-gnullvm/release/victory.exe" ;; esac; }
exe_built=$(exe_of "$FORJAVI_EXE")
# Whether a victory.exe is the native one: it has a section of that name, and nothing else says so (`file` calls both x86-64).
is_native() { head -c 4096 "$1" 2>/dev/null | LC_ALL=C grep -q -a '\.a64xrm'; }
# The file itself is looked at too, whatever folder it lies in: ARM64 code in the Wine under Rosetta 2 would only crash.
right_exe() {
    [ -e "$exe_built" ] || return 0
    if is_native "$exe_built"; then kind=native; else kind=x86_64; fi
    [ "$kind" = "$FORJAVI_EXE" ] || {
        if [ "$kind" = native ]; then has="is the native one (ARM64 code, for the ARM64 Wine alone)"; else has="is the x86-64 one, not the native one"; fi
        if [ -n "$engine" ]; then how=$mend; else how="build it anew (ZV_REBUILD=1)"; fi
        echo "forjavi-play: NOT STARTED: the victory.exe in ${exe_built%/*} $has: $how" >&2; exit 4; }
}
dll_built="$R/target/$B/x86_64-windows/victory_metal.dll"
so_built="$R/target/$B/x86_64-unix/victory_metal.so"
[ -z "$arm" ] || so_built="$R/target/$B/aarch64-unix/victory_metal.so"
exe_stamp="$exe_built.stamp"
so_stamp="$R/target/$B/build.stamp"
built() { [ -e "$1" ] && stat -f '%Sm' -t '%Y-%m-%d %H:%M:%S' "$1" || echo MISSING; }
g() { git -C "$R" "$@"; }
# `with_sources exe|bridge <command>...`: the command with the sources of victory.exe or of the bridge appended (examples
# are not part of victory.exe).
with_sources() {
    k=$1; shift
    case "$k" in
        exe)
            if [ "$FORJAVI_EXE" = native ]; then set -- "$@" .cargo/config.toml 'tools/macos/arm64ec-*'; fi
            "$@" crates apps Cargo.toml Cargo.lock ':(exclude,glob)crates/*/examples/**' ;;
        *) "$@" 'tools/macos/metal-bridge*.sh' tools/macos/gnullvm-cc.sh ;; # (metal-bridge.sh and the parts it calls)
    esac
}
# "clean", or "dirty:" and the changed and untracked files among the paths given.
tree_state() {
    t=$(g status --porcelain --untracked-files=all -- "$@" 2>/dev/null | cut -c4- | head -12 | tr '\n' ' ')
    if [ -z "$t" ]; then echo clean; else echo "dirty: $t"; fi
}
problems=; notes=
problem() { problems="${problems}forjavi-play:   $1
"; }
# `judge exe|bridge <built file> <stamp> <name>`: sets `line` (for the log) and adds to `problems`.
judge() {
    k=$1; a=$2; s=$3; n=$4
    if [ ! -e "$a" ]; then
        line="$n MISSING"
        if [ "$k" = exe ] && [ "$FORJAVI_EXE" = native ]; then problem "the native $n for the ARM64 Wine is missing (target/arm64ec-pc-windows-msvc): ./setup.sh gets what builds it, then ZV_REBUILD=1 builds it"
        else problem "$n is missing: build it (ZV_REBUILD=1)"; fi
        return 0
    fi
    at=$(built "$a")
    if [ -f "$s" ] && [ ! "$a" -nt "$s" ]; then
        sc=$(sed -n 's/^commit=//p' "$s"); st=$(sed -n 's/^tree=//p' "$s")
        short=$(g rev-parse --short "$sc" 2>/dev/null) || short=$sc
        line="$n $at, from $short, sources $st"
        if ! g cat-file -e "$sc^{commit}" 2>/dev/null; then
            problem "$n was built from commit $sc, which this checkout does not have"
        elif ! with_sources "$k" g diff --quiet "$sc" HEAD --; then
            problem "$n was built from $short; its sources changed since: $(with_sources "$k" g diff --name-only "$sc" HEAD -- | head -6 | tr '\n' ' ')"
        fi
        case "$st" in dirty*) problem "$n was built from sources with uncommitted changes ($st)" ;; esac
    else
        line="$n $at, no stamp (not built with ZV_REBUILD=1: the sources it was built from are unknown)"
        # Commits come after builds here (build, check, commit), so a commit's time says nothing; a source file
        # written after the build (an edit, a checkout) does.
        newer=$(with_sources "$k" g ls-files -- | while IFS= read -r f; do [ ! "$R/$f" -nt "$a" ] || echo "$f"; done | head -6 | tr '\n' ' ')
        [ -z "$newer" ] || problem "$n ($at) is older than these of its sources: $newer"
    fi
}
# `stamp exe|bridge <file> <commit> <tree state>`: written after a build that succeeded.
stamp() { printf 'commit=%s\ntree=%s\nbuilt=%s\n' "$3" "$4" "$(date '+%Y-%m-%d %H:%M:%S')" > "$2"; }
# With the ARM64 Wine both victory.exe are built: the native one runs, the x86-64 one is there to be asked for. FORJAVI_EXE from
# outside: that one alone.
rebuild() {
    head=$(g rev-parse HEAD)
    chosen=$FORJAVI_EXE
    if [ -n "$arm" ] && [ -z "$exe_given" ]; then kinds="x86_64 native"; else kinds=$chosen; fi
    for FORJAVI_EXE in $kinds; do
        st=$(with_sources exe tree_state)
        echo "forjavi-play: ZV_REBUILD=1: building victory.exe, $FORJAVI_EXE (sources $st)" >&2
        FORJAVI_BUILD_ONLY=1 tools/macos/victory.sh || { echo "forjavi-play: the build of victory.exe ($FORJAVI_EXE) failed: not started" >&2; exit 1; }
        stamp exe "$(exe_of "$FORJAVI_EXE").stamp" "$head" "$st"
    done
    FORJAVI_EXE=$chosen
    st=$(with_sources bridge tree_state)
    echo "forjavi-play: ZV_REBUILD=1: building the Metal bridge in target/$B (sources $st)" >&2
    env ${arm:+VICTORY_BRIDGE_ARCH=arm64} sh tools/macos/metal-bridge.sh "target/$B" tools/macos/gnullvm-cc.sh || { echo "forjavi-play: the build of the bridge failed: not started" >&2; exit 1; }
    stamp bridge "$so_stamp" "$head" "$st"
}
# The longest step of the title's clamped timers, as victory-loader's time_step.rs takes VICTORY_TIME_STEP_MAX: unset,
# empty, or 1/15 s or less, the title's own 1/15 s (no default sets it since 12 December 2026; it was 0.25 before);
# over 1/15 up to 2, the nearest step the title holds (of two as near, the shorter); anything else is refused.
time_step() {
    [ -n "${VICTORY_TIME_STEP_MAX+x}" ] || { echo "the title's own 1/15 s (VICTORY_TIME_STEP_MAX unset)"; return 0; }
    LC_ALL=C awk -v v="$VICTORY_TIME_STEP_MAX" -v own="the title's own 1/15 s" 'BEGIN {
        s = v; gsub(/^[ \t]+|[ \t]+$/, "", s)
        if (s == "") { print own " (VICTORY_TIME_STEP_MAX empty)"; exit }
        if (s !~ /^[+-]?([0-9]+[.]?[0-9]*|[.][0-9]+)([eE][+-]?[0-9]+)?$/) { print own " (VICTORY_TIME_STEP_MAX=" v " is refused: not a number)"; exit }
        x = s + 0
        if (x <= 0.0666667) { print own " (VICTORY_TIME_STEP_MAX=" v " is not longer than it)"; exit }
        if (x > 2) { print own " (VICTORY_TIME_STEP_MAX=" v " is refused: over 2 s)"; exit }
        n = split("0.1 0.125 0.2 0.25 0.3333333 0.5 0.75 1 2", c, " "); b = c[1]
        for (i = 2; i <= n; i++) if ((c[i] - x) ^ 2 < (b - x) ^ 2) b = c[i]
        print "up to " (b == 0.3333333 ? "1/3" : b) " s (VICTORY_TIME_STEP_MAX=" v ")"
    }'
}
# `verdict` for a ready-made engine. engine.json: version, commit; wine (rosetta, arm64), the Wine it was packed with; build
# (x86_64, or arm64ec,x86_64 with the ARM64 Wine), which victory.exe it has; files, a list of path and sha256, victory.exe and both halves of the bridge among
# them. A file that is another one than the engine came with is not started: it is damaged, or put there by someone.
engine_verdict() {
    of() { /usr/bin/plutil -extract "$1" raw -o - "$engine" 2>/dev/null; }
    refuse() { echo "forjavi-play: NOT STARTED: the engine in $R $1: install it again (ZverDVD, Setup)" >&2; exit 3; }
    [ "${ZV_REBUILD:-0}" != 1 ] || { echo "forjavi-play: NOT STARTED: ZV_REBUILD=1: this is a ready-made engine, without the sources" >&2; exit 3; }
    [ "$(of format)" = 1 ] || refuse "cannot be read (engine.json)"
    version=$(of version) && [ -n "$version" ] || refuse "does not say its version"
    build=$(of build) || build=
    case "$build" in
        x86_64) [ "$FORJAVI_EXE" != native ] || refuse "has no native victory.exe, which the ARM64 Wine wants" ;;
        arm64ec,x86_64) [ -n "$arm" ] || refuse "is for the ARM64 Wine only (FORJAVI_WINE=arm64)" ;;
        *) refuse "is of a kind this script does not know (build \"$build\")" ;;
    esac
    listed=" "; i=0; n=$(of files) || n=0
    case "$n" in ''|*[!0-9]*) n=0 ;; esac
    while [ "$i" -lt "$n" ]; do
        f=$(of "files.$i.path") || f=
        [ -n "$f" ] && [ -f "$R/$f" ] || refuse "lacks a file (${f:-$i})"
        sum=$(of "files.$i.sha256") || sum=
        case "$sum" in *[!0-9a-f]*) sum= ;; esac
        [ ${#sum} -eq 64 ] || refuse "has no sha256 for $f"
        [ "$(shasum -a 256 < "$R/$f" | cut -d' ' -f1)" = "$sum" ] || refuse "is not what it was made as ($f differs)"
        listed="$listed$f "; i=$((i + 1))
    done
    for f in "$exe_built" "$dll_built" "$so_built"; do
        case "$listed" in *" ${f#"$R"/} "*) ;; *) refuse "does not vouch for ${f#"$R"/}" ;; esac
    done
    warning=
    header="forjavi-play: engine $version, commit $(of commit), victory.exe $FORJAVI_EXE: $n files are those it was made with
$runs_as
forjavi-play: Wine $wine; shader converter $VICTORY_MSC_LIB
forjavi-play: time step: $(time_step)
"
}
# Sets `warning` and `header` (the log's first lines) or ends: exit 3 if what would run is stale and ZV_ALLOW_STALE is not 1.
verdict() {
    right_exe
    if [ -n "$engine" ]; then engine_verdict; return 0; fi
    judge exe "$exe_built" "$exe_stamp" victory.exe; exe_line=$line
    judge bridge "$so_built" "$so_stamp" victory_metal.so; so_line=$line
    tree=$(with_sources exe tree_state); btree=$(with_sources bridge tree_state)
    commit=$(g rev-parse --short HEAD 2>/dev/null) || commit=unknown
    [ "$tree$btree" = cleanclean ] || commit="$commit with uncommitted changes"
    if [ -n "$problems" ] && [ "${ZV_ALLOW_STALE:-0}" != 1 ]; then
        printf 'forjavi-play: NOT STARTED: what would run is not what HEAD builds:\n%s' "$problems" >&2
        echo "forjavi-play: build it (ZV_REBUILD=1), or run it anyway (ZV_ALLOW_STALE=1; the log then says so)" >&2
        exit 3
    fi
    warning=
    [ -z "$problems" ] || warning="forjavi-play: ==================== WARNING: STALE BUILD (ZV_ALLOW_STALE=1) ====================
${problems}forjavi-play: ================================================================================
"
    header="forjavi-play: commit $commit
forjavi-play: sources of victory.exe: $tree; of the bridge: $btree
forjavi-play: built $exe_line ($FORJAVI_EXE)
$runs_as
forjavi-play: built victory_metal.dll $(built "$dll_built"), $so_line
forjavi-play: Wine $wine; shader converter $VICTORY_MSC_LIB
forjavi-play: time step: $(time_step)
"
}

# The screen effects that are off in this run, a line each: they change the shaders. As the game takes them (victory-hle's
# settings/choices.rs): a variable given for the start, then the menu's choice (menu.ini in the data folder), then the profile.
ahead_effects() {
    ini=
    case "$(printf '%s' "${VICTORY_MENU:-}" | tr -d ' \t')/$(printf '%s' "${VICTORY_RUSH:-}" | tr -d ' \t')" in
        0/*) ;;
        */|*/0)
            if [ -n "${VICTORY_DATA_DIR:-}" ]; then ini="$(ahead_unix "$VICTORY_DATA_DIR")/menu.ini"
            else for ini in "${WINEPREFIX:-$R/target/wineprefix-play}"/drive_c/users/*/AppData/Local/victory/data/menu.ini; do [ ! -f "$ini" ] || break; done; fi ;;
    esac
    for effect in depth_of_field:DOF vignette:VIGNETTE dark_edges:DARK_EDGES heat_haze:HEAT_HAZE; do
        name=VICTORY_POSTFX_${effect#*:}
        eval "value=\${$name-}; is_set=\${$name+x}"
        value=$(printf '%s' "$value" | tr -d ' \t')
        case "$is_set $VICTORY_GIVEN " in
            x*" $name "*) ;;
            *)
                chosen=
                [ ! -r "$ini" ] || chosen=$(sed -n "s/^[[:space:]]*${effect%%:*}[[:space:]]*=[[:space:]]*\([^[:space:]]*\)[[:space:]]*\$/\1/p" "$ini" | tail -1)
                case "$chosen" in 0|1) value=$chosen ;; esac ;;
        esac
        [ "$value" != 0 ] || echo "without ${effect%%:*}"
    done
}

# ZV_TRANSLATE_AHEAD=1. A note in target/translate-ahead/, named by what it was made for (victory.exe, the game's file with
# its size and time, the prefix, every VICTORY_ switch but those of the start itself and what the menu over the game is told,
# and the screen effects as that menu has them), says how the last translation for it went: the folder the
# translations lie in (there is nothing to do while the mark of the same name is in it: a cache that was emptied, and filled a little by the game since, has none), "failed" (it ended with an error, or stood
# still, or the Mac did: it is tried once more) or "gave up" (twice in a row: not tried again, so that no start waits for
# it; the file removed, it is).
ahead_key() {
    {
        shasum -a 256 < "$exe_built" 2>/dev/null
        printf '%s\n' "$exe" "$(stat -f '%z %m' "$(ahead_unix "$exe")" 2>/dev/null)" "${WINEPREFIX:-$R/target/wineprefix-play}"
        env | grep '^VICTORY_' | grep -Ev '^VICTORY_(CPU_LOAD|APP|APP_NAME|QOS|PADS|GIVEN|LANG|MODE_NAME|POSTFX_(DOF|VIGNETTE|DARK_EDGES|HEAT_HAZE))=' | LC_ALL=C sort
        ahead_effects
    } | shasum -a 256 | cut -d' ' -f1
}
ahead_state() {
    f=$(cat "$R/target/translate-ahead/$(ahead_key)" 2>/dev/null) || f=
    if [ "$f" = "gave up" ]; then
        echo "nothing to do: it did not end for this build and these switches before; the game translates as it goes (to try again remove $R/target/translate-ahead/$(ahead_key))"
    elif [ -n "$f" ] && [ -e "$f/translated-ahead-$(ahead_key)" ]; then
        echo "nothing to do: the shaders were translated for this build and these switches"
    else
        echo "the shaders are translated first"
    fi
}
# The folder a path of Wine's names here ("Z:\\..." or "C:\\..." of the prefix); empty for another drive.
ahead_unix() {
    u=$(printf '%s' "$1" | tr '\\' /)
    case "$u" in
        [Zz]:*) printf '%s' "${u#??}" ;;
        [Cc]:*) printf '%s' "${WINEPREFIX:-$R/target/wineprefix-play}/drive_c${u#??}" ;;
        /*) printf '%s' "$u" ;;
    esac
}
# MB free where the translations go (VICTORY_CACHE_DIR, else the prefix); empty if that is not known.
ahead_free() {
    p=$(ahead_unix "${VICTORY_CACHE_DIR:-}")
    p=${p:-${WINEPREFIX:-$R/target/wineprefix-play}}
    while [ ! -d "$p" ] && [ "$p" != / ] && [ "$p" != . ]; do p=$(dirname "$p"); done
    df -m "$p" 2>/dev/null | awk 'NR == 2 { print $4 }'
}
# Its end is waited for (10 s, then it is killed): it shares the cache and the Wine server with the game.
ahead_end() {
    kill "$ahead_pid" 2>/dev/null || return 0
    n=0
    while kill -0 "$ahead_pid" 2>/dev/null; do
        [ "$n" -lt 50 ] || { kill -9 "$ahead_pid" 2>/dev/null; break; }
        sleep 0.2; n=$((n + 1))
    done
}
# Whether the game was started again since this script began: a start leaves its number in target/play.last before it ends
# the Wine server (and a translation with it), so this is known before its own processes are there. Or a game runs (one
# of another copy of this repository).
later_start() {
    last_start=$(cat "$R/target/play.last" 2>/dev/null) || last_start=
    [ "${last_start:-$$}" != "$$" ] || pgrep -f 'victory\.exe run ' > /dev/null 2>&1
}
# A translation cut short by something other than itself: its note is as it was before.
ahead_undo() { if [ "$before" = failed ]; then echo failed > "$note"; else rm -f "$note"; fi; }
translate_ahead() {
    [ "${ZV_TRANSLATE_AHEAD:-0}" = 1 ] || return 0
    case "$(ahead_state)" in nothing*) echo "forjavi-play: translate ahead: $(ahead_state)" | tilde >> "$log"; return 0 ;; esac
    free=$(ahead_free)
    if [ -n "$free" ] && [ "$free" -lt 4096 ]; then
        echo "forjavi-play: translate ahead: not begun: $free MB free on the disk, 4096 wanted; the game translates as it goes" | tee -a "$log"
        return 0
    fi
    skip=${ZV_TRANSLATE_SKIP:-$R/target/translate-ahead.skip}
    rm -f "$skip"
    jobs=${ZV_TRANSLATE_JOBS:-}
    # (Each thread holds a program's whole translation in memory.)
    [ -n "$jobs" ] || [ "$mem" -le 0 ] || [ "$mem" -gt 17179869184 ] || jobs=4
    case "${ZV_TRANSLATE_STALL:-}" in ''|*[!0-9]*) stall=900 ;; *) stall=$ZV_TRANSLATE_STALL ;; esac
    case "$exe" in *\\*) game=${exe%\\*} ;; *) game=$(dirname "$exe") ;; esac
    said="${log%.log}.ahead.txt"
    key=$(ahead_key); note="$R/target/translate-ahead/$key"; before=$(cat "$note" 2>/dev/null) || before=
    mkdir -p "$R/target/translate-ahead"
    # (Written before it begins: a Mac that hangs in it leaves this.)
    if [ "$before" = failed ]; then echo "gave up" > "$note"; else echo failed > "$note"; fi
    skipped=; stopped=; began=$(date +%s)
    echo "forjavi-play: translating the shaders before the first start: Ctrl-C skips it"
    # (Neither the bundle, the load meter nor the pads are for this; a line of progress every 2 s.)
    VICTORY_APP=0 VICTORY_CPU_LOAD=0 VICTORY_PADS=0 VICTORY_REPORT_EVERY=2 tools/macos/victory.sh translate --cache ${jobs:+--jobs "$jobs"} "$game" < /dev/null > "$said" 2>&1 &
    ahead_pid=$!
    # A Ctrl-C goes to the commands below too (`sleep`, `sed`): one that dies of it must not end this script, nor must a
    # second Ctrl-C.
    set +e
    trap 'skipped=1' INT
    trap 'ahead_end; ahead_undo; exit 143' TERM HUP
    was=; moved=$began; last=$began; told=0
    while kill -0 "$ahead_pid" 2>/dev/null; do
        [ ! -e "$skip" ] || skipped=1
        [ -z "$skipped" ] || { ahead_end; break; }
        now=$(sed -n 's/^.*: \([0-9]* of [0-9]* containers ([0-9]*%)\).*$/\1/p' "$said" | tail -1)
        at=$(date +%s); at=${at:-$last}
        # (The clock goes on while the Mac sleeps: a gap between two rounds is not the translator's.)
        [ $((at - last)) -le 30 ] || moved=$((moved + at - last))
        last=$at
        if [ -n "$now" ] && [ "$now" != "$was" ]; then was=$now; moved=$at; told=0; echo "forjavi-play: shaders: $now"; fi
        still=$((at - moved))
        if [ "$still" -ge "$stall" ]; then stopped="stood still for $still s"; ahead_end; break; fi
        if [ $((still / 60)) -gt "$told" ]; then told=$((still / 60)); echo "forjavi-play: shaders: no further for $told min, still at work"; fi
        free=$(ahead_free)
        if [ -n "$free" ] && [ "$free" -lt 1024 ]; then stopped="the disk is nearly full ($free MB free)"; ahead_end; break; fi
        # (Waited for by `wait`, which a signal ends at once: a Stop does not wait for the second to go by.)
        sleep 1 > /dev/null 2>&1 &
        wait $! 2>/dev/null
    done
    wait "$ahead_pid" 2>/dev/null; ended=$?
    other=; ! later_start || other=1
    rm -f "$skip"
    took=$(($(date +%s) - began))
    all=$(sed -n 's/^containers  *//p' "$said" | tr -d '\r' | tail -1)
    failed=
    if [ -n "$other" ] && [ "$ended" -ne 0 ]; then
        verdict="cut short after $took s by another start"
        ahead_undo
    elif [ -n "$skipped" ]; then
        verdict="skipped after $took s; the game translates the rest as it goes"
        ahead_undo
    elif [ -n "$stopped" ]; then
        verdict="STOPPED after $took s: $stopped, see $said; the game translates the rest as it goes"
        case "$stopped" in stood*) ;; *) ahead_undo ;; esac
    elif [ "$ended" -ne 0 ]; then
        failed="exit $ended"
    elif grep -q 'shader cache entry not written' "$said"; then
        failed="translations could not be written"
    else
        # (Such a pass is short, and the files may be there the next time: it does not count.)
        case "$all" in ''|0\ *) failed="no shaders found"; ahead_undo ;; esac
    fi
    if [ -n "$failed" ]; then
        verdict="FAILED after $took s ($failed, see $said); the game translates as it goes"
    elif [ "$ended" -eq 0 ] && [ -z "$skipped$stopped" ]; then
        unread=$(sed -n 's/^not read  *\([0-9]*\) .*/\1/p' "$said" | tail -1)
        left=$(sed -n 's/^left out  *\([0-9]*\) .*/\1/p' "$said" | tail -1)
        verdict="done in $took s: $all${left:+, $left left out}${unread:+; $unread files of the game could not be read}"
        folder=$(ahead_unix "$(sed -n 's/^cache  *\(.*\) ([0-9]* MB).*$/\1/p' "$said" | tail -1)")
        if [ -n "$folder" ]; then : > "$folder/translated-ahead-$key"; printf '%s\n' "$folder" > "$note"; else rm -f "$note"; fi
    fi
    echo "forjavi-play: translate ahead: $verdict"
    echo "forjavi-play: translate ahead: $verdict" | tilde >> "$log"
    trap - INT TERM HUP
    set -e
    # Minutes have gone. The later start has the way, and its game is left alone; else as before a start: a run may still
    # be ending, and the pads' switches do not reach a wineserver that is up.
    [ -n "$other" ] || { clear_way; ! later_start || other=1; }
    if [ -n "$other" ]; then echo "forjavi-play: NOT STARTED: the game was started again meanwhile" | tee -a "$log" >&2; exit 1; fi
}

installed

# FORJAVI_DRY_RUN=1: nothing is built, stopped, waited for, logged or started; the verdict on what would run is printed,
# then tools/macos/victory.sh prints the environment and the command the game would get.
if [ "${FORJAVI_DRY_RUN:-0}" = 1 ]; then
    if [ "${ZV_REBUILD:-0}" = 1 ] && [ -z "$engine" ]; then
        echo "forjavi-play: dry run: ZV_REBUILD=1 would build victory.exe and the bridge first"
    else
        verdict
        printf '%s%s' "$warning" "$header"
    fi
    [ "${ZV_TRANSLATE_AHEAD:-0}" != 1 ] || echo "forjavi-play: dry run: ZV_TRANSLATE_AHEAD=1: $(checked_programs; ahead_state)"
    # (In a shell of its own: the lists stay out of what is printed below.)
    (checked_programs && { [ -z "$checked" ] || echo "$checked"; }) || exit 2
    [ "${VICTORY_CPU_LOAD:-0}" != 1 ] || echo "forjavi-play: dry run: VICTORY_CPU_LOAD=1 would start tools/macos/cpu-load.py beside the game (nice 19)"
    case "${FORJAVI_STUCK_EXIT:-0}" in 1|stop) echo "forjavi-play: dry run: FORJAVI_STUCK_EXIT=$FORJAVI_STUCK_EXIT would look for a Wine process that never finished exiting" ;; esac
    export FORJAVI_NO_BUILD=1
    exec tools/macos/victory.sh run --execute "$exe" --console "$console"
fi

checked_programs || exit 2
# The run before must be gone, not only told to go: a victory.exe still unloading keeps its GPU memory counted, and a
# game started beside it ran into the accelerator's limit and froze macOS (10 December). Its wineserver is told to
# end, then both are waited for (3 minutes at most; then nothing is started). The prefix and the Wine are the ones
# tools/macos/victory.sh will use (WINEPREFIX; `wine` above).
# (With VICTORY_APP=1 the server is the one of the bundle's copy of Wine, by the bundle's own path as it was seen with
# the real Wine on 21 December: target/<name>.app/Contents/MacOS/../../bin/wineserver; or target/wine-app-<n>/bin/wineserver.
# Only a bundle in a target folder: the server of another application made of Wine, CrossOver's own among them, is not
# waited for, as it never was.)
alive() { pgrep -f 'victory\.exe run |wine-cx/.*bin/wineserver|wine-arm64/.*bin/wineserver|wine-app-[0-9]+/bin/wineserver|/target/[^/]*\.app/.*bin/wineserver'"${arm:+|^$arm_root/bin/wineserver}" 2>/dev/null | tr '\n' ' '; }
clear_way() {
    WINEPREFIX="${WINEPREFIX:-$R/target/wineprefix-play}" "$(dirname "$wine")/wineserver" -k 2>/dev/null || true
    waited=0
    while old=$(alive); [ -n "$old" ]; do
        [ "$waited" -lt 180 ] || { echo "forjavi-play: an earlier victory.exe or wineserver is still there after ${waited} s (pid $old): not starting beside it. End it (kill $old), or wait, and run this again." >&2; exit 1; }
        [ "$waited" -gt 0 ] || echo "forjavi-play: waiting for the run before to end (pid $old)..." >&2
        sleep 1; waited=$((waited + 1))
    done
}
{ echo $$ > "$R/target/play.last"; } 2>/dev/null || true # (`later_start`)
clear_way

# FORJAVI_STUCK_EXIT=1|stop (off by default): one that is neither running nor gone (`alive` does not see it: such a process
# has no command line any more, and no folder, so one of another program's Wine is named too: it holds the GPU memory the same).
stuck_line=
case "${FORJAVI_STUCK_EXIT:-0}" in 1|stop)
    if stuck=$(tools/macos/stuck-exit.sh); then
        stuck_line="forjavi-play: WARNING: a Wine process, ours or another program's, never finished exiting (pid $stuck): until the Mac is restarted macOS frees no GPU memory of ended processes, and this run has less of it"
        echo "$stuck_line" >&2
        [ "$FORJAVI_STUCK_EXIT" != stop ] || { echo "forjavi-play: NOT STARTED (FORJAVI_STUCK_EXIT=stop): restart the Mac first" >&2; exit 5; }
    fi ;;
esac

[ "${ZV_REBUILD:-0}" != 1 ] || [ -n "$engine" ] || rebuild
verdict
export FORJAVI_NO_BUILD=1
dir=${FORJA_LOG_DIR:-$R/runs}
mkdir -p "$dir" "$R/runs"
stamp=$(date '+%Y%m%d_%H%M%S')
log="$dir/${stamp}_$profile${FORJA_TAG:+_$FORJA_TAG}.log"
{
    printf '%s' "$warning"
    echo "forjavi-play: started $(date '+%Y-%m-%d %H:%M:%S %z') profile=$profile tag=${FORJA_TAG:-none} log=$log"
    printf '%s' "$header"
    [ "$waited" -eq 0 ] || echo "forjavi-play: waited $waited s for the run before to end"
    [ -z "$stuck_line" ] || echo "$stuck_line"
    [ -z "$checked" ] || echo "$checked"
    printf '%s\n' "forjavi-play: switches given from outside: ${given:-none}"
} | tilde > "$log"
# runs/<profile>.log names the newest log. An older launcher wrote the log itself there: such a file is kept beside it.
latest="$R/runs/$profile.log"
if [ -e "$latest" ] && [ ! -L "$latest" ]; then mv "$latest" "$R/runs/$profile-before-$stamp.log"; fi
ln -sfn "$log" "$latest"
echo "ForjaVI ($profile). Log: $log"
translate_ahead
# VICTORY_CPU_LOAD=1: a line a minute on the Mac's cores (the game, Wine, MTLCompilerService, everything else) into
# <log without .log>.cpu.txt and a summary at the end of the log, by tools/macos/cpu-load.py at nice 19 beside the game;
# it ends with the game. Off by default.
if [ "${VICTORY_CPU_LOAD:-0}" = 1 ]; then
    nice -n 19 python3 tools/macos/cpu-load.py "$log" $$ < /dev/null > /dev/null 2>> "$log" &
fi
# Wine can die before the game has a window (ZverDVD's issue 20: a lock of macOS's taken twice while Wine loads its own
# parts, now and then). Such a start is made once more, once, and the log says so; a second one like it ends here (exit 6,
# ZverDVD tells the player). Not made again: a start that got its window, however it ended after that; one stopped from
# here or by a later start; one that ended by itself with an ordinary exit code (what refuses a start says why); one the
# game itself fell in ("unhandled exception"). A start without a window for long is not touched: it is only said
# ("no window for ..."), once, and ZverDVD asks the player. FORJAVI_RETRY=0: none of this, this script becomes the game.
if [ "${FORJAVI_RETRY:-1}" = 0 ]; then
    exec tools/macos/victory.sh run --execute "$exe" --console "$console" >> "$log" 2>&1
fi
# (Seconds of this script's own rounds, not of the clock, which goes on while the Mac sleeps.)
case "${FORJAVI_NO_WINDOW:-}" in ''|*[!0-9]*) no_window=300 ;; *) no_window=$FORJAVI_NO_WINDOW ;; esac
# What the log has since this start began.
since() { tail -c "+$((from + 1))" "$log" 2>/dev/null | LC_ALL=C grep -aqE "$1"; }
# Whether the game's own process has given the desktop's window up ("..., pid <macOS's number>"). Wine's helpers say the same
# of themselves, and the game goes on beside them.
no_desktop() {
    for p in $(tail -c "+$((from + 1))" "$log" 2>/dev/null | LC_ALL=C sed -n 's/^.*did not get the desktop window.*pid \([0-9][0-9]*\).*$/\1/p'); do
        [ "$p" != "$game" ] || return 0
        ! ps -o command= -p "$p" 2>/dev/null | grep -q 'victory\.exe run ' || return 0
    done
    return 1
}
say() { echo "forjavi-play: $1"; echo "forjavi-play: $1" >> "$log"; }
set +e
stopped=; again=
trap 'stopped=1; [ -z "$game" ] || kill "$game" 2>/dev/null' INT TERM HUP
while :; do
    from=$(wc -c < "$log" | tr -d ' '); window=; none=; ended=; rounds=0
    tools/macos/victory.sh run --execute "$exe" --console "$console" >> "$log" 2>&1 <&0 &
    game=$!
    [ -z "$stopped" ] || kill "$game" 2>/dev/null
    while kill -0 "$game" 2>/dev/null; do
        if [ -z "$window" ]; then
            # ("window sized": the game's own window is made; the summary: it draws, whatever the switches.)
            if since 'title window sized|metal frame summary'; then
                window=1; [ "$rounds" -lt "$no_window" ] || say "the game's window is there"
                continue
            fi
            # (The Wine of this port says so when it has given the desktop's window up: without it there will be none.)
            if [ -z "$none" ] && no_desktop; then none=$rounds; fi
            if [ -n "$none" ] && [ $((rounds - none)) -ge 20 ]; then kill "$game" 2>/dev/null; none=ended; break; fi
            rounds=$((rounds + 1))
            [ "$rounds" -ne "$no_window" ] || say "no window for $no_window s: still waiting"
            sleep 1 > /dev/null 2>&1 &
            wait $! 2>/dev/null
        else
            wait "$game" 2>/dev/null; ended=$?
        fi
    done
    # (A signal ends `wait` too: the code is the game's only once the game is gone.)
    [ -n "$ended" ] || { wait "$game" 2>/dev/null; ended=$?; }
    game=
    # (A Stop ends Wine's server first and this script a moment later.)
    sleep 1
    [ -z "$stopped" ] && [ -z "$window" ] && { [ "$ended" -ge 128 ] || [ "$none" = ended ]; } || exit "$ended"
    ! since 'title window sized|metal frame summary|unhandled exception' && ! later_start || exit "$ended"
    if [ -n "$again" ]; then
        say "NOT STARTED: Wine ended before the game's window twice in a row (exit $ended)"
        exit 6
    fi
    again=1
    say "Wine ended before the game's window (exit $ended): started once more"
    clear_way
    [ -z "$stopped" ] && ! later_start || exit "$ended"
done
