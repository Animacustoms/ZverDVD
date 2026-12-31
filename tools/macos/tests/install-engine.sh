#!/bin/bash
# tools/macos/install-engine.sh with made-up engines and a made-up toolkit: a first install, a stopped and a damaged download,
# an engine that does not start or never ends its start, an update, and the refusals; and that the engine and the Wine folder
# which are there stay as they are whenever something goes wrong. Usage: tools/macos/tests/install-engine.sh
# Touches nothing outside a temporary folder of its own; no network (file:// addresses) and no Wine.
set -uo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
tmp=$(cd "$(mktemp -d)" && pwd -P)
# (`hdiutil create` has its image attached meanwhile, and now and then leaves it so: whatever of this folder's is still attached goes.)
images() { /usr/bin/hdiutil info | awk -v ours="$tmp/" '/^image-path/ { it = index($0, ours) } it && /^\/dev\/disk/ { print $1; it = 0 }'; }
trap 'for disk in $(images); do /usr/bin/hdiutil detach -quiet -force "$disk"; done; rm -rf "${tmp:?}"' EXIT
fail() { echo "FAIL install-engine: $*"; [ ! -f "$tmp/log" ] || sed 's/^/    /' "$tmp/log"; exit 1; }
export HOME=$tmp/home TMPDIR=$tmp/t
mkdir "$TMPDIR"
in=$tmp/in/redist/lib
mkdir -p "$HOME" "$in/wine/aarch64-unix" "$in/wine/aarch64-windows" "$in/external/CrossArchitecture.framework" "$in/external/D3DMetal.framework/Versions/A/Resources" "$tmp/outer" "$tmp/bin"
# (A program of macOS's, for arm64 and x86_64, stands in for the converter; for the old toolkit, a file that is neither.)
make_dmg() { hdiutil create -quiet -ov -srcfolder "$tmp/in" -volname inner "$tmp/outer/Evaluation environment.dmg" && hdiutil create -quiet -srcfolder "$tmp/outer" -volname outer "$1" || fail "hdiutil"; }
echo so > "$in/wine/aarch64-unix/libcrossarchitecture.so"; echo dll > "$in/wine/aarch64-windows/libcrossarchitecture.dll"
echo apple > "$in/wine/aarch64-unix/ntdll.so"
lib=$in/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib
echo x > "$lib"; old=$tmp/Game_Porting_Toolkit_4.0_beta_3.dmg; make_dmg "$old"
cp /usr/bin/true "$lib"; dmg=$tmp/Game_Porting_Toolkit_4.0_beta_4.dmg; make_dmg "$dmg"
# This Mac as the test wants it: an ARM64 one with macOS 27; the game is not looked for among what really runs.
printf '#!/bin/sh\necho 27.1\n' > "$tmp/bin/sw_vers"; printf '#!/bin/sh\nexit ${GAME_RUNS:-1}\n' > "$tmp/bin/pgrep"
# (A stop in the middle of the last step; a server that does not say how long the engine is.)
printf '#!/bin/sh\n[ -z "${STOP_AT_MV:-}" ] || kill -TERM $PPID\nexec /bin/mv "$@"\n' > "$tmp/bin/mv"
printf '#!/bin/sh\n[ -z "${NO_SIZE:-}" ] || case " $* " in *" -fsSLI "*) exit 22 ;; esac\n' > "$tmp/bin/curl"
# (A connection that is lost halfway: DROP=once, always.)
cat >> "$tmp/bin/curl" <<'C'
case " ${DROP:-} $* " in *" -C - "*)
    if [ "${DROP:-}" = always ] || { [ "${DROP:-}" = once ] && [ ! -e "$DROPPED" ]; }; then
        : > "$DROPPED"; head -c 200 "$SOURCE" > "$PART"; printf 000; exit 18
    fi ;;
esac
# (No answer: from the start of the engine itself; and, for a server that takes the connection and never answers, not waited for so long.)
case "${DROP:-} $* " in "silent "*" -C - "*) : > "$DROPPED"; printf 000; exit 28 ;; esac
[ "${DROP:-}" != quick ] || { n=$#; while [ $n -gt 0 ]; do a=$1; shift; [ "$a" != 20 ] || a=1; set -- "$@" "$a"; n=$((n - 1)); done; }
exec /usr/bin/curl "$@"
C
# An image that is not mounted the first times (as many as $BUSY has lines), or never (NOT_NOW): then it is attached all the same, mounted
# nowhere, beside the same image open elsewhere and another's; what is asked to be detached is written down.
export BUSY=$tmp/busy DETACHED=$tmp/detached
cat > "$tmp/bin/hdiutil" <<'C'
#!/bin/sh
if [ -n "${NOT_NOW:-}" ]; then
    case $1 in
        attach) echo busy >&2; exit 1 ;;
        detach) for d; do :; done; case $d in /dev/*) echo "$d" >> "$DETACHED"; exit 0 ;; esac ;;
        info) line='==============================================='
            printf 'framework : 1\n%s\nimage-path      : %s\nwriteable : FALSE\n/dev/disk91\tGUID_partition_scheme\t\n/dev/disk91s1\tApple_APFS\t\n' $line "$NOT_NOW"
            printf '%s\nimage-path      : %s\n/dev/disk92\tGUID_partition_scheme\t\n/dev/disk92s1\tApple_APFS\t/Volumes/a b\n' $line "$NOT_NOW"
            printf '%s\nimage-path      : %s.other\n/dev/disk93\tGUID_partition_scheme\t\n' $line "$NOT_NOW"
            exit 0 ;;
    esac
fi
if [ "$1" = attach ] && [ -s "$BUSY" ]; then sed -i '' 1d "$BUSY"; echo busy >&2; exit 1; fi
exec /usr/bin/hdiutil "$@"
C
chmod +x "$tmp/bin/"*; export PATH=$tmp/bin:$PATH
# (The player's own settings of curl are not read: with these nothing would be downloaded.)
mkdir "$tmp/curl"; echo 'max-filesize = 1' > "$tmp/curl/.curlrc"; export CURL_HOME=$tmp/curl

to=$tmp/data/engine folder=$tmp/data/wine
engine() { # engine <mark> <version> <wine>
    local d=$tmp/made/$1/engine
    mkdir -p "$d/target/engine" "$d/target/wine-arm64/bin" "$d/tools/macos" "$tmp/www"
    # Stands in for Wine: makes the folder's registry; and for the start: the mark says how it goes.
    printf '#!/bin/sh\nmkdir -p "$WINEPREFIX"\n[ "$1" != reg ] || echo libcrossarchitecture.dll >> "$WINEPREFIX/system.reg"\ncase $1 in *bridge-check.exe) [ %s != dark ] || { echo "bridge: loaded without its unix library"; exit 1; }; echo "bridge: loaded, with its unix library" ;; esac\n' "$1" > "$d/target/wine-arm64/bin/wine"
    printf '#!/bin/sh\nexit 0\n' > "$d/target/wine-arm64/bin/wineserver"
    mkdir -p "$d/target/wine-arm64/lib/wine/aarch64-unix"; echo wine > "$d/target/wine-arm64/lib/wine/aarch64-unix/ntdll.so"
    printf '#!/bin/sh\ncase %s in broken) echo no; exit 1 ;; mute) exit 0 ;; hung) exec sleep 600 ;; esac\necho "victory 0.1.0"\n' "$1" > "$d/tools/macos/victory.sh"
    echo "$1" > "$d/mark"; printf '#!/bin/sh\n[ %s != refused ] || { echo "forjavi-play: NOT STARTED: no"; exit 3; }\n' "$1" > "$d/tools/macos/forjavi-play.sh"
    printf '{"format": 1, "version": "%s", "wine": "%s", "build": "x86_64", "files": []}\n' "$2" "$3" > "$d/target/engine/engine.json"
    chmod +x "$d/target/wine-arm64/bin/"* "$d/tools/macos/victory.sh"
    tar -C "$tmp/made/$1" -cJf "$tmp/$1.tar.xz" engine && (cd "$tmp" && shasum -a 256 "$1.tar.xz" > "$1.tar.xz.sha256") || fail "tar"
}
engine one 9.8.7 arm64; engine two 9.8.7 arm64; engine broken 9.8.7 arm64; engine mute 9.8.7 arm64; engine hung 9.8.7 arm64; engine refused 9.8.7 arm64; engine dark 9.8.7 arm64; engine other 1.2.3 arm64; engine cx 9.8.7 rosetta
run() { "$repo/tools/macos/install-engine.sh" --to "$to" --version 9.8.7 --wine-folder "$folder" --dmg "${DMG:-$dmg}" "$@" > "$tmp/log" 2>&1; }
# `refused <word> <arguments...>`: ends with that word for the app, and leaves no work folder and no image behind.
refused() {
    local word=$1; shift
    ! run "$@" || fail "$word: it was accepted ($*)"
    grep -qx "ERROR $word" "$tmp/log" || fail "wanted ERROR $word ($*)"
    clean
}
clean() { [ -z "$(find "$tmp/data" -maxdepth 1 -name '*.new.*')" ] || fail "a work folder was left";  ! mount | grep -F "$tmp" >/dev/null || fail "an image is still mounted"
    [ -z "$(ls "$TMPDIR")" ] || fail "left in the temporary folder: $(ls "$TMPDIR")"; }
mark() { cat "$to/mark"; }

look() { "$repo/tools/macos/install-engine.sh" --look "$@"; }
[ "$(look "$dmg")" = "TOOLKIT ok 4.0 beta 4" ] || fail "look: $(look "$dmg")"
[ "$(look "$old")" = "TOOLKIT old 4.0 beta 3" ] || fail "look, old: $(look "$old")"
[ "$(look "$old" --wine rosetta)" = "TOOLKIT ok 4.0 beta 3" ] || fail "look, old, under Rosetta: $(look "$old" --wine rosetta)"
printf '1\n2\n3\n' > "$BUSY"; [ "$(look "$dmg")" = "TOOLKIT ok 4.0 beta 4" ] && [ ! -s "$BUSY" ] || fail "look, mounted at the fourth try only"
[ "$(NOT_NOW=$dmg look "$dmg" 2>/dev/null)" = "TOOLKIT busy 4.0 beta 4" ] || fail "look, whole and never mounted: $(NOT_NOW=$dmg look "$dmg")"
[ "$(sort -u "$DETACHED")" = /dev/disk91 ] || fail "another's disk was detached, or ours was not: $(cat "$DETACHED")"
echo half > "$tmp/half.dmg"; look "$tmp/half.dmg" | grep -q '^TOOLKIT broken' || fail "look, broken"

refused address                                    # no address in here
NOT_NOW=$dmg refused image --archive "$tmp/one.tar.xz"
refused start --archive "$tmp/broken.tar.xz"
[ ! -e "$to" ] && [ ! -e "$folder" ] || fail "a first engine that does not start left something"
run --archive "$tmp/one.tar.xz" || fail "first install"
[ "$(mark)" = one ] && [ -f "$to/target/wine-arm64/lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib" ] || fail "parts are missing"
[ -f "$to/target/wine-arm64/lib/wine/aarch64-unix/libcrossarchitecture.so" ] && [ -f "$to/target/wine-arm64/lib/wine/aarch64-windows/libcrossarchitecture.dll" ] || fail "Apple's translator is missing"
[ "$(cat "$to/target/wine-arm64/lib/wine/aarch64-unix/ntdll.so")" = wine ] || fail "a file of Wine's was replaced by one of the toolkit's"
grep -q libcrossarchitecture "$folder/system.reg" || fail "no Wine folder"
[ "$(grep -c '^STEP [1-5] 5 ' "$tmp/log")" = 5 ] && grep -qx 'READY 9.8.7 arm64' "$tmp/log" || fail "not said to the app"
clean
echo saved > "$folder/a-saved-game"

refused start --archive "$tmp/broken.tar.xz"
refused start --archive "$tmp/mute.tar.xz"
refused start --archive "$tmp/refused.tar.xz"
refused start --archive "$tmp/dark.tar.xz"          # it starts, and its Wine does not load the bridge
grep -q 'Metal bridge does not load' "$tmp/log" || fail "the bridge is not named"
ZV_TRIAL_LIMIT=3 refused start --archive "$tmp/hung.tar.xz"
refused version --archive "$tmp/other.tar.xz"
refused version --archive "$tmp/cx.tar.xz"
DMG=$old refused toolkit_old --archive "$tmp/two.tar.xz"
DMG=$tmp/half.dmg refused toolkit --archive "$tmp/two.tar.xz"
DMG=$tmp/none.dmg refused toolkit --archive "$tmp/two.tar.xz"
GAME_RUNS=0 refused running --archive "$tmp/two.tar.xz"
[ "$(mark)" = one ] || fail "a refusal changed the engine"
# Stopped while it tries the new engine: the script ends by the signal, and all is as it was.
"$repo/tools/macos/install-engine.sh" --to "$to" --version 9.8.7 --wine-folder "$folder" --dmg "$dmg" --archive "$tmp/hung.tar.xz" > "$tmp/log" 2>&1 & pid=$!
n=0; until grep -q '^STEP 5 ' "$tmp/log" || [ $n -ge 300 ]; do sleep 0.2; n=$((n + 1)); done
sleep 1; kill -TERM $pid; rc=0; wait $pid || rc=$?
[ $rc = 143 ] && [ "$(mark)" = one ] || fail "stopped at the start: exit $rc"
clean
run --wine-folder "$to/wine" --archive "$tmp/two.tar.xz"; [ $? = 2 ] || fail "a Wine folder within the engine was accepted"
run --archive "$tmp/two.tar.xz" || fail "an update"
[ "$(mark)" = two ] && [ "$(cat "$to.previous/mark")" = one ] || fail "the update, or the one before it kept"
STOP_AT_MV=1 run --archive "$tmp/one.tar.xz" && [ "$(mark)" = one ] && [ "$(cat "$to.previous/mark")" = two ] || fail "a second update, told to stop in its last step"
clean
# A Mac that went off between the last two moves: the engine is set aside, and none is in its place.
/bin/mv "$to" "$to.gone"; refused start --archive "$tmp/broken.tar.xz"
[ "$(mark)" = two ] || fail "the engine set aside was not put back"
run --archive "$tmp/one.tar.xz" && [ "$(mark)" = one ] || fail "after that"
[ "$(cat "$folder/a-saved-game")" = saved ] || fail "the Wine folder was touched"

# The download: gone on with where it was, checked, and not trusted twice when it is damaged.
name=ZverDVD-engine-9.8.7-arm64.tar.xz cache=$HOME/Library/Caches/ZverDVD/engine
part() { echo "$cache/$name.$(cut -c1-16 "$tmp/www/$name.sha256").part"; }
cp "$tmp/two.tar.xz" "$tmp/www/$name"; (cd "$tmp/www" && shasum -a 256 "$name" > "$name.sha256")
refused missing --from "file://$tmp/nowhere"        # neither, and then the .sha256 alone
mkdir "$tmp/half"; cp "$tmp/www/$name.sha256" "$tmp/half/"; refused missing --from "file://$tmp/half"
[ "$(mark)" = one ] || fail "an engine that is not there changed the one that is"
rm -rf "${cache:?}"
mkdir -p "$cache"; head -c 100 "$tmp/www/$name" > "$(part)"; echo other > "$cache/$name.0123456789abcdef.part"
run --from "file://$tmp/www" && [ "$(mark)" = two ] && [ ! -e "$cache" ] || fail "a download gone on with, beside a part of another"
# More is here than there is, and the server does not say how much there is: from the beginning, by itself.
mkdir -p "$cache"; { cat "$tmp/www/$name"; echo more; } > "$(part)"
NO_SIZE=1 run --from "file://$tmp/www" && [ "$(mark)" = two ] || fail "a part that cannot be gone on with"
export PART SOURCE=$tmp/www/$name DROPPED=$tmp/dropped; PART=$(part)
DROP=once run --from "file://$tmp/www" && [ "$(mark)" = two ] && [ -e "$DROPPED" ] && [ ! -e "$cache" ] || fail "a connection lost once"
DROP=always refused network --from "file://$tmp/www"
[ "$(stat -f %z "$PART")" = 200 ] && [ ! -e "$cache/$name.damaged" ] || fail "what had come before the connection was lost is not kept"
rm -rf "${cache:?}"
refused network --from "https://127.0.0.1:9"        # no one answers
refused network --from "http://127.0.0.1:9"
grep -qi 'protocol' "$tmp/log" || fail "an address without https was tried"
DROP=silent refused silent --from "file://$tmp/www"
python3 -I -c 'import socket
s = socket.create_server(("127.0.0.1", 0)); print(s.getsockname()[1], flush=True); held = []
while True: held.append(s.accept())' > "$tmp/hole" & hole=$!
for i in 1 2 3 4 5 6 7 8 9 10; do [ -s "$tmp/hole" ] && break; sleep 0.5; done
[ -s "$tmp/hole" ] || fail "the silent server did not start"
DROP=quick refused silent --from "https://127.0.0.1:$(cat "$tmp/hole")"
kill $hole; wait $hole 2>/dev/null
rm -rf "${cache:?}"
cp "$tmp/one.tar.xz" "$tmp/www/$name"; (cd "$tmp/www" && shasum -a 256 "$name" > "$name.sha256"); echo more >> "$tmp/www/$name"
refused checksum --from "file://$tmp/www"
cp "$tmp/one.tar.xz" "$tmp/www/$name"
run --from "file://$tmp/www" && [ "$(mark)" = one ] || fail "after a damaged download"

# Never over a folder that is no engine, or a checkout.
to=$tmp/data/mine; mkdir "$to"; echo mine > "$to/file"
refused folder --archive "$tmp/one.tar.xz"
mkdir -p "$to/target/engine" "$to/.git"; echo '{}' > "$to/target/engine/engine.json"
refused folder --archive "$tmp/one.tar.xz"
[ "$(cat "$to/file")" = mine ] || fail "a folder of someone's was touched"
echo "PASS install-engine"
