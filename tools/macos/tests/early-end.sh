#!/bin/sh
# Tests what tools/macos/forjavi-play.sh does with a Wine that dies before the game's window, with a stand-in Wine:
# nothing is built and no game starts. Usage: tools/macos/tests/early-end.sh
set -u
unset $(env | sed -n 's/^\(\(VICTORY\|ZV\|FORJA\|FORJAVI\)_[A-Z0-9_]*\)=.*/\1/p') WINE WINEPREFIX 2>/dev/null
R=$(cd "$(dirname "$0")/../../.." && pwd)
t=$(mktemp -d "${TMPDIR:-/tmp}/early-end-test.XXXXXX")
trap 'rm -rf "$t"' EXIT
git clone -q --no-checkout "$R" "$t/repo" && git -C "$t/repo" checkout -q "$(git -C "$R" rev-parse HEAD)" || exit 1
c="$t/repo"
for f in forjavi-play.sh victory.sh profile-zverdvd.txt profile-zverdvd_eco.txt checked-programs.txt; do cp "$R/tools/macos/$f" "$c/tools/macos/$f"; done
msc=lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib
mkdir -p "$t/wine/bin" "$t/wine/$(dirname "$msc")" "$t/bin" "$t/logs"; : > "$t/wine/$msc"
# (Another's run on this Mac is not waited for here.)
printf '#!/bin/sh\nexit 1\n' > "$t/bin/pgrep"
printf '#!/bin/sh\necho server >> "%s"\n' "$t/server" > "$t/wine/bin/wineserver"
# The stand-in: start number n does what the n-th word of $FAKE says, the last word for all after it.
cat > "$t/wine/bin/wine" <<WINE
#!/bin/sh
echo x >> "$t/calls"; n=\$(wc -l < "$t/calls" | tr -d ' ')
set -- \$FAKE; [ \$n -le \$# ] || n=\$#; shift \$((n - 1))
window='2026-12-28T18:42:52Z  INFO x: VICTORY_WINDOW_CLIENT=1: title window sized by what it shows width=1664'
case "\$1" in
    dies) kill -KILL \$\$ ;;
    refuses) echo "not this build"; exit 3 ;;
    plays) echo "\$window"; sleep 2; exit 0 ;;
    falls) echo "\$window"; sleep 2; kill -KILL \$\$ ;;
    fault) echo "VIctory: unhandled exception 0xc0000005 at x"; kill -KILL \$\$ ;;
    late) sleep 4; echo "\$window"; sleep 2; exit 0 ;;
    lost) echo "err:x: did not get the desktop window, pid \$\$"; exec sleep 100 ;;
    helper) echo "err:x: did not get the desktop window, pid 1"; sleep 24; echo "\$window"; sleep 2; exit 0 ;;
    again) echo "x: got the desktop window after 3 tries"; echo "\$window"; sleep 2; exit 0 ;;
    later) echo 4344 > "$c/target/play.last"; kill -KILL \$\$ ;;
    hangs) exec sleep 100 ;;
esac
WINE
chmod +x "$t/bin/pgrep" "$t/wine/bin/wine" "$t/wine/bin/wineserver"
exe="$c/target/x86_64-pc-windows-gnullvm/release/victory.exe"; so="$c/target/metal-forja/x86_64-unix/victory_metal.so"
mkdir -p "$(dirname "$exe")" "$(dirname "$so")" "$c/target/metal-forja/x86_64-windows"
echo one > "$exe"; : > "$so"; : > "$c/target/metal-forja/x86_64-windows/victory_metal.dll"
fails=0
play() {
    : > "$t/calls"
    cd "$c" && exec env PATH="$t/bin:$PATH" WINE="$t/wine/bin/wine" WINEPREFIX="$t/prefix" FORJA_LOG_DIR="$t/logs" ZV_ALLOW_STALE=1 "$@" \
        sh tools/macos/forjavi-play.sh zverdvd 'Z:\game dir\title.exe'
}
# `check <name> <exit> <starts> <text the output and the log must have, or - and a text they must not have> [VAR=value ...]`
check() {
    name=$1; want=$2; starts=$3; text=$4; shift 4
    (play "$@") > "$t/out" 2>&1; judge $?
}
judge() {
    n=$(wc -l < "$t/calls" | tr -d ' '); ok=1
    [ "$1" -eq "$want" ] && [ "$n" -eq "$starts" ] || ok=
    case "$text" in
        -*) ! cat "$t/out" "$c/runs/zverdvd.log" | grep -qF -- "${text#-}" || ok= ;;
        *) grep -qF -- "$text" "$t/out" && grep -qF -- "$text" "$c/runs/zverdvd.log" || ok= ;;
    esac
    if [ -n "$ok" ]; then echo "ok   $name"; else
        echo "FAIL $name: exit $1 (wanted $want), starts $n (wanted $starts), text \"$text\""; sed 's/^/    /' "$t/out" | tail -8; fails=$((fails + 1)); fi
}
once="started once more"
check "dies, then plays: started once more" 0 2 "$once" FAKE="dies plays"
check "dies twice: ends, and says so" 6 2 "NOT STARTED: Wine ended before the game's window twice in a row" FAKE="dies"
check "plays: one start" 0 1 "-$once" FAKE="plays"
check "falls after its window: one start" 137 1 "-$once" FAKE="falls plays"
check "refuses with a code of its own: one start" 3 1 "-$once" FAKE="refuses plays"
check "the game's own fault before the window: one start" 137 1 "-$once" FAKE="fault plays"
check "a later start has the way: one start" 137 1 "-$once" FAKE="later plays"
check "Wine without its desktop window: ended and started once more" 0 2 "$once" FAKE="lost plays"
check "a helper of Wine without it: the game goes on" 0 1 "-$once" FAKE="helper plays"
check "the desktop window after some tries is a success" 0 1 "-$once" FAKE="again plays"
check "no window for long: said, not ended" 0 1 "no window for 2 s: still waiting" FAKE="late plays" FORJAVI_NO_WINDOW=2
check "and that it came after all" 0 1 "the game's window is there" FAKE="late plays" FORJAVI_NO_WINDOW=2
check "FORJAVI_RETRY=0: one start" 137 1 "-$once" FAKE="dies plays" FORJAVI_RETRY=0
# Stopped before the window, as the launcher does it: no second start, and nothing is left running.
name="stopped before the window: no second start"; want=143; starts=1; text="-$once"
(play FAKE="hangs plays") > "$t/out" 2>&1 &
p=$!; n=0
while [ "$(wc -l < "$t/calls" 2>/dev/null | tr -d ' ')" != 1 ] && [ $n -lt 100 ]; do sleep 0.2; n=$((n + 1)); done
kill "$p"; wait "$p"; judge $?
[ "$fails" -eq 0 ] && echo "early-end: ok" || { echo "early-end: $fails failed"; exit 1; }
