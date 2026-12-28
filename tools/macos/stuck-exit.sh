#!/bin/sh
# Wine processes, ours or another program's, that do not finish exiting: their numbers on one line, exit status 0; none: nothing, status 1.
# Usage: tools/macos/stuck-exit.sh [seconds a process may take to exit, 20 by default]
#
# After larp 7ee22266 (tools/macos/env.sh, larp_stuck_exit; docs/macos.md 7.6 there; GPL-3.0). A game ended while its GPU
# queue hung can stay in ps's state E ("trying to exit") for good. It holds no memory of its own, but from then on macOS
# frees none of the GPU memory of any process that ends, until the Mac is restarted: each later run leaves its gigabytes
# behind. A small process passes through that state in milliseconds, a game giving back tens of gigabytes in seconds;
# one still in it after the wait is taken for stuck. This only reads the list of processes and ends nothing (such a
# process cannot be ended).
#
# STUCK_EXIT_PS=<program> is asked instead of ps (tools/macos/tests/stuck-exit.sh).
set -u
wait=${1:-20}
case "$wait" in ''|*[!0-9]*) echo "stuck-exit: not a number of seconds: $wait" >&2; exit 2 ;; esac
# ps gives the name of a process in that state in brackets, without its folder: whose Wine it was is not known.
exiting() {
    "${STUCK_EXIT_PS:-ps}" -axo pid=,stat=,comm= 2>/dev/null |
        awk '$2 ~ /E/ && $3 ~ /^\(?(wine|victory|winedevice|explorer\.exe|services\.exe)/ { print $1 }'
}
seen=$(exiting)
waited=0
while [ -n "$seen" ] && [ "$waited" -lt "$wait" ]; do
    sleep 1; waited=$((waited + 1))
    now=$(exiting)
    # Only those that were there from the start: another one that begins to exit meanwhile has not had its time.
    left=
    for pid in $seen; do
        for p in $now; do [ "$p" != "$pid" ] || left="$left $pid"; done
    done
    seen=$left
done
# (Unquoted: the numbers on one line, one space between.)
[ -n "$seen" ] || exit 1
echo $seen
