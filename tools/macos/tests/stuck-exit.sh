#!/bin/sh
# tools/macos/stuck-exit.sh with a made-up ps: no Wine and no game, and no process is touched.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/stuck-exit.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
# The made-up ps gives the file named by the number of the call, or the last there is.
cat > "$tmp/ps" <<'P'
#!/bin/sh
n=$(($(cat "$STUCK_TMP/calls") + 1)); echo "$n" > "$STUCK_TMP/calls"
while [ ! -e "$STUCK_TMP/$n" ]; do n=$((n - 1)); done
cat "$STUCK_TMP/$n"
P
chmod +x "$tmp/ps"
export STUCK_TMP="$tmp" STUCK_EXIT_PS="$tmp/ps"
failed=0
# ask <what> <seconds> <expected output> <expected status>; the lists are in $tmp/1, $tmp/2 and so on.
ask() {
    echo 0 > "$tmp/calls"
    status=0; out=$("$here/stuck-exit.sh" "$2") || status=$?
    [ "$out" = "$3" ] && [ "$status" = "$4" ] || { echo "FAIL: $1: \"$out\", status $status; expected \"$3\", status $4"; failed=1; }
    rm -f "$tmp"/[0-9]*
}
printf '  1 Ss /sbin/launchd\n 50 R /x/bin/wine\n 51 S /x/bin/wineserver\n' > "$tmp/1"
ask "running ones are not exiting" 1 "" 1
printf ' 60 ?E (wine)\n 61 E (Safari)\n 62 Z (wine)\n' > "$tmp/1"
ask "one stuck, another program's and a zombie beside it" 1 "60" 0
printf ' 60 UE (wineserver)\n 63 ?Es (victory.exe)\n' > "$tmp/1"
ask "two stuck" 1 "60 63" 0
printf ' 60 ?E (wine)\n' > "$tmp/1"; printf ' 61 ?E (wine)\n' > "$tmp/2"
ask "one that finishes, and one that begins meanwhile" 2 "" 1
printf ' 60 ?E (wine)\n 61 ?E (wine)\n' > "$tmp/1"; printf ' 61 ?E (wine)\n' > "$tmp/2"
ask "one of two finishes" 2 "61" 0
printf ' 60 ?E (wine)\n' > "$tmp/1"
ask "no wait" 0 "60" 0
ask_status=0; "$here/stuck-exit.sh" soon 2>/dev/null || ask_status=$?
[ "$ask_status" = 2 ] || { echo "FAIL: a wait that is no number: status $ask_status"; failed=1; }
[ "$failed" = 0 ] && echo "stuck-exit: ok"
exit "$failed"
