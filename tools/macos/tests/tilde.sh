#!/bin/sh
# The home folder in the lines forjavi-play.sh writes into the log (its `tilde`): "~" in a Mac path and in Wine's name
# for it, and nobody else's folder touched. Then the Metal bridge's own `home_tilde`, compiled by itself. No game, no Wine.
cd "$(dirname "$0")/../../.." || exit 1
eval "$(sed -n '/^tilde() {/,/^}/p' tools/macos/forjavi-play.sh)"
fails=0
# is <home> <text> <expected>
is() {
    got=$(HOME=$1; printf '%s\n' "$2" | tilde)
    if [ "$got" = "$3" ]; then printf 'ok   %s\n' "$2"; else printf 'FAIL %s: %s (wanted %s)\n' "$2" "$got" "$3"; fails=$((fails + 1)); fi
}
h=/Users/ivan
is $h 'log=/Users/ivan/runs/a.log' 'log=~/runs/a.log'
is $h 'Wine /Users/ivan/w/bin/wine; shader converter /Users/ivan/w/c.dylib' 'Wine ~/w/bin/wine; shader converter ~/w/c.dylib'
is $h 'VICTORY_DATA_DIR=Z:\Users\ivan\tests\data VICTORY_KEYS=1' 'VICTORY_DATA_DIR=~\tests\data VICTORY_KEYS=1'
is $h 'set="Z:\\Users\\ivan\\game"' 'set="~\\game"'
is $h 'Z:/Users/ivan' '~'
is $h 'PATH=/opt/biz:/Users/ivan/bin' 'PATH=/opt/biz:~/bin'
is $h '/Users/ivan2/a /Users/ivan-old/a /Users/Shared/ivan' '/Users/ivan2/a /Users/ivan-old/a /Users/Shared/ivan'
is $h 'C:\users\crossover\a' 'C:\users\crossover\a'
is '/Volumes/My Disk/i.van+(x)#' 'a=/Volumes/My Disk/i.van+(x)#/b /Volumes/My Disk/iXvan+(x)#/b' 'a=~/b /Volumes/My Disk/iXvan+(x)#/b'
is /Users/ivan/ '/Users/ivan/a' '~/a'
is / '/Users/ivan/a' '/Users/ivan/a'
is /root '/root/a' '/root/a'
is '' '/Users/ivan/a' '/Users/ivan/a'
# The log's first lines go through it, and nothing prints them by echo, which takes a path's "\t" for a tab.
if grep -q '^} | tilde > "\$log"$' tools/macos/forjavi-play.sh && ! grep -q 'echo ".*\$given\|echo ".*{given' tools/macos/forjavi-play.sh; then
    echo "ok   the log's first lines"
else echo "FAIL the log's first lines are not filtered"; fails=$((fails + 1)); fi
# What victory.sh says of a path.
eval "$(grep '^told() {' tools/macos/victory.sh)"
says() {
    got=$(HOME=$1; told "$2")
    if [ "$got" = "$3" ]; then printf 'ok   victory.sh: %s\n' "$2"; else printf 'FAIL victory.sh: %s: %s (wanted %s)\n' "$2" "$got" "$3"; fails=$((fails + 1)); fi
}
says $h '/Users/ivan/a b/wine' '~/a b/wine'
says $h '/Users/ivan2/wine' '/Users/ivan2/wine'
says '' '/Users/ivan/wine' '/Users/ivan/wine'
t=$(mktemp -d "${TMPDIR:-/tmp}/tilde.XXXXXX")
trap 'rm -rf "$t"' EXIT
{
    printf '#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n'
    sed -n '/^\/\/ home folder: begin/,/^\/\/ home folder: end/p' tools/macos/metal-bridge.sh
    printf 'int main(int n, char **a) { (void)n; puts(home_tilde(a[1])); return 0; }\n'
} > "$t/part.c"
if cc -Wall -Werror -o "$t/part" "$t/part.c"; then
    bridge() {
        got=$(HOME=$1 "$t/part" "$2")
        if [ "$got" = "$3" ]; then printf 'ok   bridge: %s\n' "$2"; else printf 'FAIL bridge: %s: %s (wanted %s)\n' "$2" "$got" "$3"; fails=$((fails + 1)); fi
    }
    bridge $h '/Users/ivan/shots' '~/shots'
    bridge $h 'WINEPREFIX=/Users/ivan/p:/Users/ivan' 'WINEPREFIX=~/p:~'
    bridge $h/ '/Users/ivan/shots' '~/shots'
    bridge $h 'VICTORY_DATA_DIR=Z:\Users\ivan\d' 'VICTORY_DATA_DIR=~\d'
    bridge $h 'PATH=/opt/biz:/Users/ivan/bin' 'PATH=/opt/biz:~/bin'
    bridge $h '/Users/ivan2/a /Users/Shared' '/Users/ivan2/a /Users/Shared'
    bridge / '/Users/ivan' '/Users/ivan'
    bridge /root '/root/a' '/root/a'
    bridge '' '/Users/ivan' '/Users/ivan'
else echo "FAIL the bridge's part does not compile"; fails=$((fails + 1)); fi
[ "$fails" -eq 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
