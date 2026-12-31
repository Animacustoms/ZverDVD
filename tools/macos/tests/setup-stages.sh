#!/bin/bash
# setup.sh --app with stand-ins for all it calls: stopped, killed or failing at every stage it leaves the Wine under Rosetta's
# parts, the x86_64 victory.exe and the saves as they were, the ARM64 Wine is not taken for ready before all of it is, and the
# next setup gets to its end. The same of an update where the ARM64 Wine is ready: all that it runs stays as it was until the last
# step. Killed at every move of that step, it is brought to its end by setup-place.sh alone; and where a move fails, all that was
# moved goes back. All that takes a place was tried before. Then the words it ends with, --check,
# and the Wine under Rosetta 2 with nothing here before. Usage: tools/macos/tests/setup-stages.sh
# Touches nothing outside a temporary folder of its own (its HOME too): no network, nothing is built and no Wine runs.
set -uo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
tmp=$(cd "$(mktemp -d)" && pwd -P)
trap 'rm -rf "${tmp:?}"' EXIT
c=$tmp/checkout
fails=0
no() { echo "FAIL $*"; sed 's/^/    /' "$tmp/log" | tail -15; fails=$((fails + 1)); }
case $c in /*/checkout) ;; *) echo "no temporary folder"; exit 1 ;; esac

mkdir -p "$tmp/bin"
stand() { cat > "$1"; chmod +x "$1"; }
# `reach <stage>`: what every stand-in begins with: here a test may stop, kill or fail the setup.
stand "$tmp/bin/reach" <<'S'
#!/bin/bash
[ "${AT:-}" = "$1" ] || exit 0
case $HOW in
    fail) exit 1 ;;
    # A server that takes the connection and never answers; and one that is slow, but not dead (what comes lies where cargo has it).
    silent) exec /usr/bin/curl -q -sS --noproxy '*' "http://127.0.0.1:$(cat "$HOLE")/" ;;
    slow) for i in 1 2 3 4 5 6 7 8; do sleep 1; mkdir -p "$HOME/.cargo/registry"; head -c 20000 /dev/zero > "$HOME/.cargo/registry/$i"; done ;;
    stop) kill -TERM -- "-$(cat "$GROUP")"; sleep 5 ;;
    kill) kill -KILL -- "-$(cat "$GROUP")"; sleep 5 ;;
esac
S
# The moves of the last step, counted (PLACED): the test may kill the setup before any of them.
stand "$tmp/bin/mv" <<'S'
#!/bin/bash
if [ -n "${ZV_PLACING:-}" ] && [ -n "${PLACED:-}" ]; then
    echo >> "$PLACED"; reach "move-$(wc -l < "$PLACED" | tr -d ' ')" || exit 1
fi
exec /bin/mv "$@"
S
stand "$tmp/bin/sw_vers" <<< $'#!/bin/sh\necho ${MACOS:-27.3}'
stand "$tmp/bin/arch" <<< $'#!/bin/sh\nexit ${NO_ROSETTA:-0}'
stand "$tmp/bin/pgrep" <<< $'#!/bin/sh\n[ -n "${GAME:-}" ]'
stand "$tmp/bin/xcode-select" <<< $'#!/bin/sh\nexit ${NO_TOOLS:-0}'
stand "$tmp/bin/xcrun" <<< $'#!/bin/sh\n[ -z "${LICENCE:-}" ] || { echo "You have not agreed to the Xcode license agreements" >&2; exit 69; }\ncase $1 in --show-sdk-version) echo ${SDK:-27.0} ;; esac'
stand "$tmp/bin/df" <<< $'#!/bin/sh\necho head; echo "disk 1 1 $((${FREE:-100} * 1048576)) 1% /"'
stand "$tmp/bin/brew" <<< $'#!/bin/sh\ncase $1 in --prefix) echo "$BREW_AT" ;; list) [ -e "$BREW_AT/$3" ] ;; install) shift; reach brew || exit 1; for f; do : > "$BREW_AT/$f"; done ;; esac'
stand "$tmp/bin/rustup" <<< $'#!/bin/sh\nreach rust'
stand "$tmp/bin/cargo" <<< $'#!/bin/sh\nreach fetch'
# (The toolkit has an image in it, and that one Apple's files.)
stand "$tmp/bin/hdiutil" <<'S'
#!/bin/bash
[ "$1" != verify ] || exit ${BAD:-0}
[ "$1" = attach ] || exit 0
[ -z "${NOT_NOW:-}" ] || exit 1
to=''; while [ $# -gt 1 ]; do [ "$1" != -mountpoint ] || to=$2; shift; done
case ${1##*/} in Evaluation*) cp -R "$APPLE/." "$to" ;; *) : > "$to/Evaluation x.dmg" ;; esac
S
stand "$tmp/bin/ditto" <<< $'#!/bin/bash\nreach apple || exit 1\nmkdir -p "$(dirname "$2")"; exec /usr/bin/ditto "$@"'
export APPLE=$tmp/apple BREW_AT=$tmp/brew HOME=$tmp/home GROUP=$tmp/group
export PATH=$tmp/bin:/usr/bin:/bin:/usr/sbin:/sbin
unset WINE WINEPREFIX FORJAVI_WINE FORJAVI_EXE VICTORY_LLVM_MINGW CARGO_TARGET_DIR GPTK_DMG AT HOW PLACED ZV_PLACING ZV_WINE_TO
export GEN=new
r=$APPLE/redist/lib
mkdir -p "$r/external/D3DMetal.framework/Versions/A/Resources" "$r/external/CrossArchitecture.framework" "$r/wine/aarch64-unix" "$r/wine/aarch64-windows"
cp /usr/bin/true "$r/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib"
echo a > "$r/wine/aarch64-unix/libcrossarchitecture.so"; echo a > "$r/wine/aarch64-windows/libcrossarchitecture.dll"
kit=$tmp/Game_Porting_Toolkit_4.0_beta_4.dmg; : > "$kit"

old='target/x86_64-pc-windows-gnullvm/release'
# A checkout that is played from under Rosetta 2, whose sources are newer than its victory.exe (NEW=1: that has none).
checkout() {
    rm -rf "${tmp:?}/home" "${c:?}" "${tmp:?}/brew"
    mkdir -p "$c/tools/macos" "$c/crates" "$c/apps" "$c/.cargo" "$HOME" "$BREW_AT/opt/rustup/bin"
    cp "$repo/setup.sh" "$c/"; cp "$repo/tools/macos/setup-place.sh" "$c/tools/macos/"; echo x > "$c/victory.example.toml"; echo 'channel = "1"' > "$c/rust-toolchain.toml"
    : > "$c/Cargo.toml"; : > "$c/Cargo.lock"; : > "$c/tools/macos/gnullvm-cc.sh"
    if [ -z "${NEW:-}" ]; then
        mkdir -p "$c/$old" "$c/target/wine-cx/bin" "$c/target/wineprefix-play/drive_c" "$c/target/metal-forja"
        for f in "$old/victory.exe" "$old/victory-unpack-host" "$old/victory.exe.stamp" target/wine-cx/bin/wine target/wineprefix-play/system.reg target/wineprefix-play/drive_c/save target/metal-forja/victory_metal.so target/dxc-d3dmetal; do echo "old $f" > "$c/$f"; done
        chmod +x "$c/target/dxc-d3dmetal"
        mkdir -p "$c/target/wine-cx/lib/external/D3DMetal.framework"
        stand "$c/target/wine-cx/bin/wineserver" <<< $'#!/bin/sh\nexit 0'
        stand "$c/target/wine-cx/bin/wine" <<'S'
#!/bin/sh
# (Never in the player's folder.)
case $WINEPREFIX in *.new) ;; *) exit 1 ;; esac
case $1 in
    wineboot) reach rosetta-boot && mkdir -p "$WINEPREFIX" ;;
    */bridge-check.exe) reach rosetta-loads && [ "$(cat "$WINEDLLPATH/x86_64-unix/victory_metal.so")" = $GEN ] && echo "bridge: loaded, with its unix library" ;;
esac
S
        find "$c/target" -exec touch -t 202601010000 {} +
    fi
    # A Wine folder the player put aside themselves, by a name that setup-place.sh has for its own.
    mkdir -p "$c/target/wineprefix-arm64.old"; echo aside > "$c/target/wineprefix-arm64.old/save"; echo libcrossarchitecture.dll > "$c/target/wineprefix-arm64.old/system.reg"
    echo source > "$c/crates/lib.rs"
    stand "$c/tools/macos/build-deps.sh" <<< $'#!/bin/sh\nif [ "${3:-}" = --fetch ]; then reach deps-fetch; else reach deps; fi'
    stand "$c/tools/macos/get-llvm-mingw.sh" <<< $'#!/bin/sh\nreach mingw || exit 3'
    stand "$c/tools/macos/dxc-d3dmetal.sh" <<< $'#!/bin/sh\necho half > "$1"; reach helper || exit 1\necho new > "$1"; chmod +x "$1"'
    stand "$c/tools/macos/metal-bridge.sh" <<< $'#!/bin/sh\nu=aarch64-unix; [ "$VICTORY_BRIDGE_ARCH" = arm64 ] || u=x86_64-unix\nmkdir -p "$1/$u" "$1/x86_64-windows"; reach "bridge-$VICTORY_BRIDGE_ARCH" || exit 1\necho $GEN > "$1/$u/victory_metal.so"; echo $GEN > "$1/x86_64-windows/victory_metal.dll"'
    stand "$c/tools/macos/check-bridge.sh" <<< $'#!/bin/sh\n[ "$1" = --build ] && reach check && echo x > "$2"'
    stand "$c/tools/macos/build-wine-arm64.sh" <<'S'
#!/bin/bash
case ${1:-} in --stamp) echo "stamp $GEN"; exit ;; --fetch) reach wine-fetch; exit ;; esac
reach wine || exit 1
w=target/${ZV_WINE_TO:-wine-arm64}; mkdir -p $w/bin; echo "stamp $GEN" > $w/.victory-patches
[ "$w" = target/wine-arm64 ] || [ ! -d target/wine-arm64/lib ] || cp -R target/wine-arm64/lib $w/
cat > $w/bin/wine <<'W'
#!/bin/sh
mkdir -p "$WINEPREFIX"
case $1 in
    wineboot) echo empty > "$WINEPREFIX/system.reg"; reach wineboot ;;
    reg) reach reg && echo libcrossarchitecture.dll >> "$WINEPREFIX/system.reg" ;;
    */bridge-check.exe) reach loads && [ "$(cat "$WINEDLLPATH/aarch64-unix/victory_metal.so")" = $GEN ] && echo "bridge: loaded, with its unix library" ;;
esac
W
printf '#!/bin/sh\nexit 0\n' > $w/bin/wineserver; chmod +x $w/bin/*
S
    stand "$c/tools/macos/victory.sh" <<'S'
#!/bin/bash
if [ "${1:-}" = --version ]; then
    if [ -z "${WINEPREFIX:-}" ]; then echo "victory 1"; exit; fi
    # (For the ARM64 Wine: what is tried is what was built, in a Wine folder that is not the player's.)
    case $WINE in */wine-cx/*) reach rosetta-version || exit 1 ;; *) reach "version-$FORJAVI_EXE" || exit 1 ;; esac
    if [ "$FORJAVI_EXE" = native ]; then t=arm64ec-pc-windows-msvc; else t=x86_64-pc-windows-gnullvm; fi
    { [ "${WINEPREFIX%.new}" != "$WINEPREFIX" ] && [ "$(cat "$CARGO_TARGET_DIR/$t/release/victory.exe")" = $GEN ]; } || exit 1
    echo "victory 1"; exit
fi
if [ "${FORJAVI_EXE:-}" = native ]; then t=arm64ec-pc-windows-msvc; else t=x86_64-pc-windows-gnullvm; fi
d=${CARGO_TARGET_DIR:-target}/$t/release; mkdir -p "$d"; rm -f "$d/victory-unpack-host"
reach "$FORJAVI_EXE" || exit 1
echo $GEN > "$d/victory.exe"; [ -n "${NO_HOST:-}" ] || echo $GEN > "$d/victory-unpack-host"
S
    stand "$c/tools/macos/build-crossover-wine.sh" <<'S'
#!/bin/bash
[ "${1:-}" != --stamp ] || { echo stamp; exit; }
[ "${1:-}" != --fetch ] || { reach crossover-fetch; exit; }
mkdir -p target/wine-cx/bin; echo stamp > target/wine-cx/.victory-patches; printf '#!/bin/sh\necho "bridge: loaded, with its unix library"\n' > target/wine-cx/bin/wine; chmod +x target/wine-cx/bin/wine
S
}
# In a group of its own, as ZverDVD starts it; nothing to read, as there.
run() {
    /usr/bin/perl -e 'setpgrp(0, 0); open(my $f, ">", $ENV{GROUP}); print $f $$; close $f; exec @ARGV' "$c/setup.sh" "$@" < /dev/null > "$tmp/log" 2>&1
    rc=$?
}
app() { GPTK_DMG="$kit" run --app --wine arm64; }
# What the run under Rosetta 2 uses. (The helper for Apple's shader compiler may be the new one, but never half of one.)
kept() { (cd "$c" && find "$old" target/wine-cx target/wineprefix-play target/metal-forja -type f 2>/dev/null | LC_ALL=C sort | xargs shasum -a 256); }
# The same of the ARM64 Wine that is ready.
played() { (cd "$c" && find "$old" target/arm64ec-pc-windows-msvc target/wine-arm64 target/wineprefix-arm64 target/metal-arm64 target/metal-forja -type f 2>/dev/null | LC_ALL=C sort | xargs shasum -a 256); }
# (As forjavi-play.sh and ZverDVD see it.)
ready() { [ -x "$c/target/wine-arm64/bin/wine" ] && grep -qs libcrossarchitecture "$c/target/wineprefix-arm64/system.reg"; }
aside() { [ "$(cat "$c/target/wineprefix-arm64.old/save" 2>/dev/null)" = aside ] && [ ! -e "$c/target/wineprefix-arm64/save" -o "$(cat "$c/target/wineprefix-arm64/save" 2>/dev/null)" = save ]; }
# (What is left beside, but for that one.)
beside() { find "$c/target" -name '*.old' ! -path "$c/target/wineprefix-arm64.old" "$@"; }
whole() {
    local rosetta=''; [ ! -d "$c/target/wine-cx" ] || rosetta=$c/target/metal-forja/x86_64-unix/victory_metal.so
    ready && [ "$(cat ${rosetta:+"$rosetta"} "$c/target/arm64ec-pc-windows-msvc/release/victory.exe" "$c/target/metal-arm64/aarch64-unix/victory_metal.so" "$c/$old/victory.exe" "$c/$old/victory-unpack-host" | sort -u)" = "$GEN" ] &&
        [ "$(cat "$c/target/wine-arm64/.victory-patches")" = "stamp $GEN" ] && [ ! -e "$c/target/setup-place" ] && [ ! -e "$c/target/setup-place.done" ] &&
        aside && [ -z "$(beside -o -name '*.new')" ] && [ ! -e "$c/target/setup-build" ] && [ ! -e "$HOME/Library/Caches/victory-macos/setup.lock" ]
}
# (The first start of all that takes a place, in either Wine.)
tries="wineboot reg version-native version-x86_64 check loads rosetta-version rosetta-loads"
stages="wine-fetch deps-fetch mingw brew rust fetch deps wine apple helper x86_64 native bridge-arm64 bridge-x86_64 $tries"
for how in fail stop kill; do
    for stage in $stages; do
        checkout; before=$(kept)
        AT=$stage HOW=$how app
        name="$how at $stage"
        [ "$rc" != 0 ] || no "$name: it went on"
        [ "$before" = "$(kept)" ] || no "$name: what was here is changed"
        ! ready || no "$name: the ARM64 Wine is taken for ready"
        case $(cat "$c/target/dxc-d3dmetal") in old*|new) ;; *) no "$name: half a helper" ;; esac
        [ "$how" != fail ] || [ "$(grep -c '^ERROR ' "$tmp/log")" = 1 ] || no "$name: not one word for ZverDVD"
        app
        if [ "$rc" = 0 ] && grep -qx READY "$tmp/log" && whole; then echo "ok   $name, and again"; else no "$name: the next setup did not end well ($rc)"; fi
        [ "$(cat "$c/target/wineprefix-play/drive_c/save")" = "old target/wineprefix-play/drive_c/save" ] || no "$name: the save"
    done
done
NEW=1 checkout; app; { [ "$rc" = 0 ] && whole; } && echo "ok   with nothing here before" || no "with nothing here before ($rc)"
app; { [ "$rc" = 0 ] && whole; } && echo "ok   once more, all there" || no "once more ($rc)"

# An update: the ARM64 Wine is ready and played with, saves in its folder; Wine, both victory.exe and the bridge are to be new.
ready_one() {
    GEN=new; rm -rf "${c:?}" "${tmp:?}/home" "${tmp:?}/brew"
    if [ ! -d "$tmp/was" ]; then
        checkout; app; whole || no "before the updates"
        echo save > "$c/target/wineprefix-arm64/save"
        mkdir "$tmp/was"; mv "$c" "$HOME" "$BREW_AT" "$tmp/was/"
    fi
    cp -cRp "$tmp/was/checkout" "$tmp/was/home" "$tmp/was/brew" "$tmp/"
    find "$c/target" -type f -exec touch -t 202601010000 {} +
    GEN=newer; touch "$c/crates/lib.rs" "$c/tools/macos/metal-bridge.sh"
}
saved() { [ "$(cat "$c/target/wineprefix-arm64/save")" = save ]; }
for how in fail stop kill; do
    for stage in wine-fetch fetch wine helper native x86_64 bridge-arm64 bridge-x86_64 $tries; do
        ready_one; before=$(played)
        AT=$stage HOW=$how app
        name="an update, $how at $stage"
        [ "$rc" != 0 ] || no "$name: it went on"
        { [ "$before" = "$(played)" ] && ready; } || no "$name: what is played with is changed"
        app
        if [ "$rc" = 0 ] && whole && saved; then echo "ok   $name, and again"; else no "$name: the next setup did not end well ($rc)"; fi
    done
done
# Every move of the last step, of an update and of a first setup.
for first in ready_one checkout; do
    n=1
    while :; do
        GEN=new; $first
        : > "$tmp/moves"; PLACED=$tmp/moves AT=move-$n HOW=kill app
        [ "$rc" != 0 ] || break
        name="$first, killed at move $n"
        [ -f "$c/target/setup-place" ] || no "$name: nothing says what is to be done"
        (cd / && sh "$c/tools/macos/setup-place.sh") > "$tmp/log" 2>&1 || no "$name: setup-place.sh"
        rm -rf "$c/target/setup-build" "$c/target/wineprefix-arm64.new" "$HOME/Library/Caches/victory-macos/setup.lock"
        if whole && { [ "$first" = checkout ] || saved; }; then echo "ok   $name, and put in its place"; else no "$name: not all is in its place"; fi
        n=$((n + 1)); [ "$n" -lt 40 ] || break
    done
    [ "$n" -gt 4 ] && [ "$n" -lt 40 ] || no "$first: $n moves"
done
# The same moves, but each fails: what was here is whole again, nothing is left to be done, and the next setup gets to its end. (The
# last one only says that all is in its place: where it fails nothing goes back, and the next one says it.)
for first in ready_one checkout; do
    n=1 kept_note=0
    while :; do
        GEN=new; $first; before=$(played)
        : > "$tmp/moves"; PLACED=$tmp/moves AT=move-$n HOW=fail app
        [ "$rc" != 0 ] || break
        name="$first, move $n fails"
        grep -qx "ERROR build" "$tmp/log" || no "$name: not one word for ZverDVD"
        if [ -f "$c/target/setup-place" ]; then kept_note=$((kept_note + 1))
        else
            # (Of a first setup what is new may stay where nothing was: it is not taken for ready.)
            if [ "$first" = ready_one ]; then [ "$before" = "$(played)" ]; else [ -z "$(LC_ALL=C comm -23 <(echo "$before" | LC_ALL=C sort) <(played | LC_ALL=C sort))" ] && ! ready; fi || no "$name: what was here is not back"
            { aside && [ -z "$(beside)" ]; } || no "$name: something is left beside, or the player's own folder is gone"
        fi
        app; if [ "$rc" = 0 ] && whole && { [ "$first" = checkout ] || saved; }; then echo "ok   $name, and again"; else no "$name: the next setup did not end well ($rc)"; fi
        n=$((n + 1)); [ "$n" -lt 40 ] || break
    done
    { [ "$n" -gt 4 ] && [ "$n" -lt 40 ] && [ "$kept_note" = 1 ]; } || no "$first: $n moves that fail, $kept_note without a way back"
done
ready_one; before=$(played); cp -R "$c/target/wine-arm64" "$c/target/wine-arm64.new"; echo x > "$c/target/wine-arm64.new/x"
printf 'wine-arm64.new wine-arm64\n- metal-arm64\nlost.new lost\n' > "$c/target/setup-place"
sh "$c/tools/macos/setup-place.sh" 2> "$tmp/log"; { [ $? = 4 ] && [ "$before" = "$(played)" ] && [ ! -e "$c/target/setup-place" ] && [ -e "$c/target/wine-arm64.new/x" ]; } && echo "ok   something to be placed is gone: all goes back" || no "something to be placed is gone"
ready_one; before=$(played); mkdir "$c/target/wine-arm64.new"; echo "wine-arm64.new wine-arm64" > "$c/target/setup-place"
/usr/bin/lockf -k "$c/target/setup-place.lock" /bin/sleep 6 & other=$!; sleep 1
ZV_PLACING_LIMIT=1 sh "$c/tools/macos/setup-place.sh" 2> "$tmp/log"
{ [ $? = 75 ] && [ "$before" = "$(played)" ] && [ -f "$c/target/setup-place" ]; } && echo "ok   another one is at it and does not end: not waited for" || no "another one is at it and does not end"
wait $other
# Apple's files alone are missing: they are added beside the Wine that is there, not in it.
missing=target/wine-arm64/lib/wine/aarch64-windows/libcrossarchitecture.dll
ready_one; GEN=new; rm "$c/$missing"; before=$(played); AT=apple HOW=kill app
{ [ "$rc" != 0 ] && [ "$before" = "$(played)" ]; } || no "Apple's files are missing: the Wine that is played with is changed"
app; { [ "$rc" = 0 ] && whole && saved && [ -s "$c/$missing" ]; } && echo "ok   Apple's files are missing" || no "Apple's files are missing ($rc)"
GEN=new; checkout; AT=rosetta-boot HOW=fail app; { [ "$rc" = 0 ] && whole; } && echo "ok   a Wine under Rosetta 2 that does not start is no hindrance" || no "a Wine under Rosetta 2 that does not start ($rc)"
ready_one; before=$(played); echo "wine-arm64.new wine-arm64" > "$c/target/setup-place"
GAME=1 sh "$c/tools/macos/setup-place.sh"; [ $? = 3 ] && [ "$before" = "$(played)" ] && [ -f "$c/target/setup-place" ] && echo "ok   the game runs: nothing is moved" || no "the game runs"
ready_one; rm -rf "${c:?}/target/wine-arm64"; app; { [ "$rc" = 0 ] && whole && saved; } && echo "ok   the Wine is gone, its folder with the saves is not" || no "the Wine is gone ($rc)"
ready_one; mkdir "$c/target/wineprefix-arm64.new"; echo "wineprefix-arm64.new wineprefix-arm64" > "$c/target/setup-place"
sh "$c/tools/macos/setup-place.sh" && saved && echo "ok   no Wine folder takes the place of another" || no "a Wine folder was replaced"
ready_one; NO_HOST=1 app; [ "$rc" = 0 ] && [ ! -e "$c/$old/victory-unpack-host" ] && echo "ok   no old helper beside a new victory.exe" || no "an old helper ($rc)"
ready_one; run --check --wine arm64; grep -qx "CHECK space 9 100" "$tmp/log" && grep -qx "CHECK toolkit there" "$tmp/log" && echo "ok   --check of an update" || no "--check of an update"
GEN=new
NEW=1 checkout; GPTK_DMG="$kit" run --app --wine rosetta
{ [ "$rc" = 0 ] && grep -qx READY "$tmp/log" && [ -s "$c/$old/victory.exe" ] && [ -s "$c/target/metal-forja/x86_64-unix/victory_metal.so" ] && [ -d "$c/target/wine-cx/lib/external/D3DMetal.framework" ]; } && echo "ok   under Rosetta 2, the bridge too" || no "under Rosetta 2 ($rc)"

word() { # word <word> <VAR=value ...>
    local want=$1; shift
    checkout; before=$(kept)
    export "$@"; app; for v; do unset "${v%%=*}"; done
    [ "$rc" = 1 ] && grep -qx "ERROR $want" "$tmp/log" && [ "$before" = "$(kept)" ] && echo "ok   $want ($*)" || no "$want ($*): exit $rc"
}
word macos MACOS=26.4; word rosetta NO_ROSETTA=1; word tools NO_TOOLS=2; word licence LICENCE=1; word tools_old SDK=15.5
word space FREE=19; word running GAME=1; word network AT=wine-fetch HOW=fail; word network AT=mingw HOW=fail; word network AT=fetch HOW=fail
word image NOT_NOW=1; word toolkit NOT_NOW=1 BAD=1
word brew_tools AT=brew HOW=fail; word build AT=wine HOW=fail; word start AT=version-native HOW=fail; word start AT=loads HOW=fail
checkout; run --app --wine arm64; grep -qx "ERROR toolkit" "$tmp/log" && echo "ok   no toolkit" || no "no toolkit"
mkdir -p "$HOME/Library/Caches/victory-macos/setup.lock"
/bin/bash -c 'sleep 60; :' setup.sh & other=$!
echo $other > "$HOME/Library/Caches/victory-macos/setup.lock/pid"
app; { grep -qx "ERROR busy" "$tmp/log" && [ -e "$HOME/Library/Caches/victory-macos/setup.lock" ]; } && echo "ok   another one runs" || no "another one runs"
kill $other; wait $other 2>/dev/null
app; { [ "$rc" = 0 ] && whole; } && echo "ok   a lock left behind" || no "a lock left behind ($rc)"
checkout; mkdir -p "$c/target/wineprefix-arm64"; echo another > "$c/target/wineprefix-arm64/system.reg"
app; grep -qx "ERROR foreign" "$tmp/log" && [ "$(cat "$c/target/wineprefix-arm64/system.reg")" = another ] && echo "ok   a folder in the way" || no "a folder in the way"
GPTK_DMG="$kit" run --app --aside --wine arm64
{ [ "$rc" = 0 ] && whole && [ "$(cat "$c"/target/wineprefix-arm64.aside-*/system.reg)" = another ]; } && echo "ok   put aside, not removed" || no "put aside ($rc)"
checkout; before=$(find "$tmp/checkout" "$HOME" | sort); run --check --wine arm64
{ [ "$rc" = 0 ] && [ "$(tail -1 "$tmp/log")" = "CHECK end" ] && grep -qx "CHECK space 20 100" "$tmp/log" && [ "$before" = "$(find "$tmp/checkout" "$HOME" | sort)" ]; } && echo "ok   --check changes nothing" || no "--check ($rc)"
# No answer from the network at any step that uses it: setup ends by itself, says so, leaves nothing running, and the next one gets to its
# end. A real server on this Mac's own address, which never answers. What is slow, but comes, is waited for.
export HOLE=$tmp/hole
python3 -I -c 'import socket
s = socket.create_server(("127.0.0.1", 0)); print(s.getsockname()[1], flush=True); held = []
while True: held.append(s.accept())' > "$HOLE" & hole=$!
for i in 1 2 3 4 5 6 7 8 9 10; do [ -s "$HOLE" ] && break; sleep 0.5; done
[ -s "$HOLE" ] || no "the silent server did not start"
left() { pgrep -f "http://127.0.0.1:$(cat "$HOLE")/" 2>/dev/null; }
# (The Mac's own pgrep: the stand-in tells of the game alone.)
pgrep() { /usr/bin/pgrep "$@"; }
export ZV_SILENCE=3
for at in wine-fetch deps-fetch mingw brew rust fetch; do
    word silent AT=$at HOW=silent
    [ -z "$(left)" ] || no "silent at $at: what was waiting still runs"
done
checkout; AT=fetch HOW=silent app; app; { [ "$rc" = 0 ] && whole; } && echo "ok   and again, with an answer" || no "after a silent network ($rc)"
checkout; AT=fetch HOW=slow app; { [ "$rc" = 0 ] && whole; } && echo "ok   slow, but not silent" || no "slow, but not silent ($rc)"
for at in deps-fetch crossover-fetch fetch; do
    NEW=1 checkout; AT=$at HOW=silent GPTK_DMG="$kit" run --app --wine rosetta
    { [ "$rc" = 1 ] && grep -qx "ERROR silent" "$tmp/log" && [ -z "$(left)" ]; } && echo "ok   silent at $at under Rosetta 2" || no "silent at $at under Rosetta 2 ($rc)"
done
unset ZV_SILENCE; kill $hole; wait $hole 2>/dev/null
[ "$fails" = 0 ] && echo "setup-stages: all well" || { echo "setup-stages: $fails FAILED"; exit 1; }
