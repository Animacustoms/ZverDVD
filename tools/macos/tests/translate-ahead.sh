#!/bin/sh
# Tests ZV_TRANSLATE_AHEAD=1 of tools/macos/forjavi-play.sh with a stand-in Wine: nothing is built and no game starts.
# Usage: tools/macos/tests/translate-ahead.sh
set -u
unset $(env | sed -n 's/^\(\(VICTORY\|ZV\|FORJA\)_[A-Z0-9_]*\)=.*/\1/p') WINE WINEPREFIX 2>/dev/null
R=$(cd "$(dirname "$0")/../../.." && pwd)
t=$(mktemp -d "${TMPDIR:-/tmp}/translate-ahead-test.XXXXXX")
trap 'rm -rf "$t"' EXIT
git clone -q --no-checkout "$R" "$t/repo" && git -C "$t/repo" checkout -q "$(git -C "$R" rev-parse HEAD)" || exit 1
c="$t/repo"
for f in forjavi-play.sh victory.sh profile-zverdvd.txt profile-zverdvd_eco.txt checked-programs.txt; do cp "$R/tools/macos/$f" "$c/tools/macos/$f"; done
msc=lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib
mkdir -p "$t/wine/bin" "$t/wine/$(dirname "$msc")" "$t/bin" "$t/logs"
: > "$t/wine/$msc"
# (Another's run or test on this Mac is not waited for here.)
# (After a translation it finds as many times a live one as $t/alive has lines.)
cat > "$t/bin/pgrep" <<PGREP
#!/bin/sh
case "\$2" in 'victory\.exe run ') [ -e "$t/other" ] && echo 4343; exit ;; esac
[ -s "$t/alive" ] && grep -q '^translate' "$t/calls" || exit 1
sed -i '' 1d "$t/alive"; echo "seen alive" >> "$t/order"; echo 4242
PGREP
printf '#!/bin/sh\necho "server %s" >> "%s"\n' '$1' "$t/order" > "$t/wine/bin/wineserver"
# The disk's free megabytes: $t/free, a number a call, the last one for all after it.
cat > "$t/bin/df" <<DF
#!/bin/sh
n=\$(head -1 "$t/free"); [ "\$(wc -l < "$t/free")" -le 1 ] || sed -i '' 1d "$t/free"
printf 'Filesystem 1M-blocks Used Available\n/dev/x 1 1 %s\n' "\$n"
DF
# The clock: with $t/sleep there, an hour has gone since the third asking.
cat > "$t/bin/date" <<DATE
#!/bin/sh
[ -e "$t/sleep" ] && [ "\$1" = +%s ] || exec /bin/date "\$@"
echo x >> "$t/sleep"
if [ "\$(wc -l < "$t/sleep")" -gt 3 ]; then echo \$((\$(/bin/date +%s) + 3600)); else /bin/date +%s; fi
DATE
echo 50000 > "$t/free"
chmod +x "$t/bin/date" "$t/bin/pgrep" "$t/bin/df" "$t/wine/bin/wineserver"
# The stand-in: `translate` fills the cache and says so as victory.exe does, slowly if asked, or fails; `run` is noted.
cat > "$t/wine/bin/wine" <<WINE
#!/bin/sh
shift
echo "\$@" >> "$t/calls"; echo "wine \$1" >> "$t/order"
[ "\$1" = translate ] || exit 0
echo \$\$ > "$t/pid"
env | grep '^VICTORY_' | sort > "$t/env.translate"
k=1
while [ \$k -le \${FAKE_STEPS:-1} ]; do
    echo "Z:\\\\game\\\\shaders.bin: \$((k * 10)) of 1000 containers (\$k%), \$k s; all files so far: 0 cached" >&2
    k=\$((k + 1)); sleep 0.3
done
[ -z "\${FAKE_LATER:-}" ] || echo 4344 > "$c/target/play.last"
[ "\${FAKE_FAIL:-0}" = 0 ] || exit 7
[ -z "\${FAKE_HANG:-}" ] || exec sleep "\$FAKE_HANG"
[ -z "\${FAKE_DEAF:-}" ] || { trap '' TERM; k=0; while [ \$k -lt 15 ]; do sleep 0.2; k=\$((k + 1)); done; }
[ -z "\${FAKE_SAYS:-}" ] || echo "\$FAKE_SAYS"
mkdir -p "$t/cache/v1"; : > "$t/cache/v1/one"
printf '%s\n' 'cache        Z:$(printf %s "$t/cache/v1" | tr / '\\') (12 MB)'
echo "containers   \${FAKE_FOUND:-1000} in 3.0 s: 0 already cached, \${FAKE_FOUND:-1000} translated, 0 refused"
WINE
chmod +x "$t/wine/bin/wine"
exe="$c/target/x86_64-pc-windows-gnullvm/release/victory.exe"
so="$c/target/metal-forja/x86_64-unix/victory_metal.so"
mkdir -p "$(dirname "$exe")" "$(dirname "$so")" "$c/target/metal-forja/x86_64-windows"
echo one > "$exe"; : > "$so"; : > "$c/target/metal-forja/x86_64-windows/victory_metal.dll"
fails=0
play() {
    : > "$t/calls"; : > "$t/order"
    (cd "$c" && env PATH="$t/bin:$PATH" WINE="$t/wine/bin/wine" WINEPREFIX="$t/prefix" FORJA_LOG_DIR="$t/logs" ZV_ALLOW_STALE=1 "$@" \
        sh tools/macos/forjavi-play.sh zverdvd "${title:-Z:\game dir\title.exe}") > "$t/out" 2>&1
}
# `check <name> <what the calls are> <text the output or the log must have>`
check() {
    calls=$(cut -d' ' -f1 "$t/calls" | tr '\n' ' ')
    if [ "$calls" = "$2" ] && cat "$t/out" "$c/runs/zverdvd.log" | grep -qF -- "$3"; then echo "ok   $1"
    else echo "FAIL $1: calls \"$calls\" (wanted \"$2\"), wanted \"$3\":"; sed 's/^/    /' "$t/out"; fails=$((fails + 1)); fi
}
play; check "without the switch the game starts alone" "run " "ForjaVI (zverdvd)"
play ZV_TRANSLATE_AHEAD=1; check "translated first, then the game" "translate run " "done in "
grep -qF 'translate --cache' "$t/calls" && grep -qF 'Z:\game dir' "$t/calls" && ! grep -q 'translate.*title.exe' "$t/calls" ||
    { echo "FAIL its folder and arguments: $(head -1 "$t/calls")"; fails=$((fails + 1)); }
grep -q '^VICTORY_GPU=metal' "$t/env.translate" && grep -q '^VICTORY_METAL_NOBOUNDS_ALL=1' "$t/env.translate" ||
    { echo "FAIL the profile's switches do not reach it"; fails=$((fails + 1)); }
play ZV_TRANSLATE_AHEAD=1; check "a second time there is nothing to do" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1 VICTORY_CPU_LOAD=0 VICTORY_QOS=app VICTORY_PADS=0; check "nor with a switch of the start itself" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1 VICTORY_GIVEN=VICTORY_HDR VICTORY_LANG=uk VICTORY_MODE_NAME=Speed; check "nor with what the menu is told" "run " "nothing to do"
# The menu over the game: its screen effects change the shaders, its other rows do not; what is given wins over it.
data="$t/prefix/drive_c/users/me/AppData/Local/victory/data"; mkdir -p "$data" "$t/data"
echo 'mouse_speed = 2' > "$data/menu.ini"
play ZV_TRANSLATE_AHEAD=1; check "the menu: a row that changes no shader" "run " "nothing to do"
echo 'depth_of_field = 1' >> "$data/menu.ini"
play ZV_TRANSLATE_AHEAD=1; check "the menu: an effect as it is without it" "run " "nothing to do"
printf 'mouse_speed = 2\r\ndepth_of_field = 0\r\n' > "$data/menu.ini"
play ZV_TRANSLATE_AHEAD=1; check "the menu: an effect off: again" "translate run " "done in "
play ZV_TRANSLATE_AHEAD=1; check "and then there is nothing to do with it" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1 VICTORY_POSTFX_DOF=1; check "the menu: a variable given wins over it" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1 VICTORY_POSTFX_DOF=0 VICTORY_MENU=1 VICTORY_GIVEN=; check "the menu: another switch: again" "translate run " "done in "
play ZV_TRANSLATE_AHEAD=1 VICTORY_POSTFX_DOF=1 VICTORY_MENU=1 VICTORY_GIVEN=; check "the menu: it wins over what was not given" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1 VICTORY_MENU=0; check "without the menu: again" "translate run " "done in "
rm "$data/menu.ini"
play ZV_TRANSLATE_AHEAD=1 VICTORY_MENU=0; check "without the menu its file says nothing" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1; check "the choice was taken back" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1 "VICTORY_DATA_DIR=Z:$t/data"; check "a data folder of its own" "translate run " "done in "
echo 'heat_haze = 0' > "$t/data/menu.ini"
play ZV_TRANSLATE_AHEAD=1 "VICTORY_DATA_DIR=Z:$t/data"; check "a data folder of its own, with a choice in it: again" "translate run " "done in "
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=1; check "another switch: again" "translate run " "done in "
echo two > "$exe"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=1; check "another build: again" "translate run " "done in "
rm -r "$t/cache"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=1; check "the cache was emptied: again" "translate run " "done in "
rm -r "$t/cache"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=1 FAKE_FAIL=1; check "it fails: the game starts" "translate run " "FAILED after"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=1 ZV_TRANSLATE_JOBS=3; check "after a failure: again" "translate run " "done in "
grep -qF -- '--jobs 3' "$t/calls" || { echo "FAIL its threads: $(head -1 "$t/calls")"; fails=$((fails + 1)); }
rm -r "$t/cache"
( sleep 3; : > "$t/skip" ) &
play ZV_TRANSLATE_AHEAD=1 FAKE_STEPS=100 "ZV_TRANSLATE_SKIP=$t/skip"; check "skipped by the file: the game starts" "translate run " "skipped after"
grep -q 'shaders: [0-9]* of 1000 containers' "$t/out" || { echo "FAIL no progress shown"; fails=$((fails + 1)); }
[ ! -e "$t/skip" ] || { echo "FAIL the file is still there"; fails=$((fails + 1)); }
play ZV_TRANSLATE_AHEAD=1; check "after a skip: again" "translate run " "done in "
# A cache emptied and filled a little by the game since.
rm -r "$t/cache"; mkdir -p "$t/cache/v1"; : > "$t/cache/v1/by-the-game"
play ZV_TRANSLATE_AHEAD=1; check "the cache was emptied and the game wrote into it: again" "translate run " "done in "
play ZV_TRANSLATE_AHEAD=1; check "and then there is nothing to do" "run " "nothing to do"
# Two sets of switches in turn, each translated once.
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=5; check "a second set of switches" "translate run " "done in "
play ZV_TRANSLATE_AHEAD=1; check "back to the first: nothing to do" "run " "nothing to do"
# The game's file: another size.
title="Z:$(printf %s "$t/title.exe" | tr / '\\')"; echo 1 > "$t/title.exe"
play ZV_TRANSLATE_AHEAD=1; check "the game's own file" "translate run " "done in "
play ZV_TRANSLATE_AHEAD=1; check "the same file: nothing to do" "run " "nothing to do"
echo 1.1 > "$t/title.exe"
play ZV_TRANSLATE_AHEAD=1; check "the game was updated: again" "translate run " "done in "
title=
# What ends well and is not done.
for case in "FAKE_FOUND=0|no shaders found" "FAKE_SAYS=WARN shader cache entry not written error=full|could not be written"; do
    play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=6 "${case%%|*}"; check "not done: ${case##*|}" "translate run " "${case##*|}"
done
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=6 "FAKE_SAYS=left out     2 programs (named above): the translator panicked on 1, 1 did not end within 120 s"
check "tried again, and two left out are said" "translate run " "2 left out"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=12 "FAKE_SAYS=not read     3 files or folders"; check "files not read are said" "translate run " "3 files of the game could not be read"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=12; check "and it is done all the same" "run " "nothing to do"
: > "$t/sleep"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=13 FAKE_STEPS=16; check "the Mac slept for an hour: it goes on" "translate run " "done in 36"
rm "$t/sleep"
# Another start ended this one's translation, twice: its game is left alone, and it is no failure of the translator's.
: > "$t/other"
for k in 1 2; do play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=14 FAKE_FAIL=1; check "another start meanwhile ($k)" "translate " "started again meanwhile"; done
[ "$(grep -c 'server -k' "$t/order")" = 1 ] || { echo "FAIL the other start's server was ended"; fails=$((fails + 1)); }
rm "$t/other"
# The same where the other has no process yet, only its number: after it ended this translation, and after a whole one.
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=14 FAKE_FAIL=1 FAKE_LATER=1; check "another start with no game yet" "translate " "started again meanwhile"
[ "$(grep -c 'server -k' "$t/order")" = 1 ] || { echo "FAIL the other start's server was ended"; fails=$((fails + 1)); }
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=16 FAKE_LATER=1; check "another start after a whole translation" "translate " "started again meanwhile"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=16; check "which was not in vain" "run " "nothing to do"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=14; check "and the next time it is translated" "translate run " "done in "
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=7 FAKE_FAIL=1; check "an error" "translate run " "FAILED after"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=7 FAKE_FAIL=1; check "an error again" "translate run " "FAILED after"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=7; check "not a third time" "run " "did not end for this build"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=8 FAKE_HANG=60 ZV_TRANSLATE_STALL=3; check "it stands still: the game starts" "translate run " "stood still for"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=8 FAKE_HANG=60 ZV_TRANSLATE_STALL=3; check "and once more" "translate run " "stood still for"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=8; check "and does not wait for it a third time" "run " "/repo/target/translate-ahead/"
# The Mac hangs in it, twice: this script and the translation are gone with no word (killed here).
hang() {
    : > "$t/calls"; rm -f "$t/pid"
    (cd "$c" && exec env PATH="$t/bin:$PATH" WINE="$t/wine/bin/wine" WINEPREFIX="$t/prefix" FORJA_LOG_DIR="$t/logs" ZV_ALLOW_STALE=1 ZV_TRANSLATE_AHEAD=1 \
        VICTORY_SHADER_X=15 FAKE_HANG=60 sh tools/macos/forjavi-play.sh zverdvd 'Z:\game dir\title.exe') > "$t/out" 2>&1 &
    p=$!; n=0
    while [ ! -s "$t/pid" ] && [ $n -lt 100 ]; do sleep 0.2; n=$((n + 1)); done
    sleep 0.5; kill "-$1" "$p"; wait "$p" 2>/dev/null; kill -9 "$(cat "$t/pid")" 2>/dev/null
}
hang TERM; hang HUP; hang KILL
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=15 FAKE_FAIL=1; check "closed twice, hung once: tried again" "translate run " "FAILED after"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=15; check "hung and failed: not a third time" "run " "did not end for this build"
# The disk.
echo 4000 > "$t/free"; play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=9; check "little room: not begun" "run " "not begun: 4000 MB free"
printf '%s\n' 5000 5000 900 > "$t/free"; play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=9 FAKE_HANG=60; check "the room goes: stopped" "translate run " "nearly full (900 MB free)"
echo 50000 > "$t/free"; play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=9; check "room again: again" "translate run " "done in "
# One that is alive after the translation is waited for, and the server is ended before the game starts.
printf '1\n2\n' > "$t/alive"
play ZV_TRANSLATE_AHEAD=1 VICTORY_SHADER_X=10; check "another start's processes are waited for" "translate run " "waiting for the run before"
[ "$(sort "$t/order" | uniq -c | tr -s ' ' | tr '\n' ';')" = " 2 seen alive; 2 server -k; 1 wine run; 1 wine translate;" ] && [ "$(tail -1 "$t/order")" = "wine run" ] ||
    { echo "FAIL the order: $(tr '\n' ';' < "$t/order")"; fails=$((fails + 1)); }
: > "$t/alive"
# Ctrl-C twice, in a terminal: both go to every command there. The one translating does not end at once.
/usr/bin/python3 -I - "$c" "$t" <<'PY'
import os, pty, signal, sys, time
c, t = sys.argv[1:]
env = dict(os.environ, PATH=t + "/bin:" + os.environ["PATH"], WINE=t + "/wine/bin/wine", WINEPREFIX=t + "/prefix", FORJA_LOG_DIR=t + "/logs",
           ZV_ALLOW_STALE="1", ZV_TRANSLATE_AHEAD="1", VICTORY_SHADER_X="11", FAKE_DEAF="1")
open(t + "/calls", "w").close()
pid, fd = pty.fork()
if pid == 0:
    os.chdir(c)
    # (This test may have been started in the background: SIGINT is ignored there, and sh cannot trap what is ignored when it begins.)
    signal.signal(signal.SIGINT, signal.SIG_DFL)
    os.execvpe("sh", ["sh", "tools/macos/forjavi-play.sh", "zverdvd", "Z:\\game dir\\title.exe"], env)
out, begun, sent, last, ends = b"", None, 0, 0, time.time() + 40
os.set_blocking(fd, False)
while time.time() < ends:
    try:
        got = os.read(fd, 4096)
        if not got: break
        out += got
    except BlockingIOError: time.sleep(0.05)
    except OSError: break
    if begun is None and os.path.getsize(t + "/calls"): begun = time.time()
    # (Never closer together than a hand presses them, however busy the Mac is.)
    if begun and sent < 6 and time.time() > max(begun + 1, last + 0.3):
        os.write(fd, b"\x03"); sent, last = sent + 1, time.time()
open(t + "/out", "wb").write(out)
os.waitpid(pid, 0)
PY
check "Ctrl-C six times: the game starts" "translate run " "skipped after"
# Stopped (as the launcher's Stop does): neither goes on.
rm -r "$t/cache"; : > "$t/calls"
(cd "$c" && exec env PATH="$t/bin:$PATH" WINE="$t/wine/bin/wine" WINEPREFIX="$t/prefix" FORJA_LOG_DIR="$t/logs" ZV_ALLOW_STALE=1 ZV_TRANSLATE_AHEAD=1 \
    FAKE_STEPS=100 sh tools/macos/forjavi-play.sh zverdvd 'Z:\game dir\title.exe') > "$t/out" 2>&1 &
p=$!; n=0
while [ ! -s "$t/calls" ] && [ $n -lt 100 ]; do sleep 0.2; n=$((n + 1)); done
kill "$p"; wait "$p"; got=$?
sleep 0.5
if [ "$got" -eq 143 ] && [ "$(cut -d' ' -f1 "$t/calls")" = translate ] && ! /usr/bin/pgrep -f "$t/wine/bin/wine" > /dev/null; then echo "ok   stopped: the game does not start"
else echo "FAIL stopped: exit $got, calls $(cat "$t/calls")"; fails=$((fails + 1)); fi
[ "$fails" -eq 0 ] && echo "translate-ahead: ok" || { echo "translate-ahead: $fails failed"; exit 1; }
