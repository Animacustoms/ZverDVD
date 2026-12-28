#!/bin/sh
# Tests tools/macos/pads/pads.sh (VICTORY_PADS) with stand-ins for its two tools: no pad, no Wine and no game.
# Usage: tools/macos/tests/pads.sh
set -u
unset VICTORY_PADS VICTORY_HOST_PADS SDL_JOYSTICK_MFI SDL_GAMECONTROLLERCONFIG
R=$(cd "$(dirname "$0")/../../.." && pwd)
t=$(mktemp -d "${TMPDIR:-/tmp}/forjavi-pads-test.XXXXXX")
trap 'rm -rf "$t"' EXIT
fails=0
# `tool <name> <what it prints>`: a stand-in for one of the tools.
tool() { printf '#!/bin/sh\necho "%s $*" >> "%s/calls"\ncat "%s/%s.says"\n' "$1" "$t" "$t" "$1" > "$t/$1"; chmod +x "$t/$1"; printf '%b' "$2" > "$t/$1.says"; }
# `run <name> <the text it must have> [VAR=value ...]`: as victory.sh does, and then what Wine would be given.
run() {
    name=$1; has=$2; shift 2
    : > "$t/calls"
    out=$(env "$@" PADS_DIR="$R/tools/macos/pads" PADS_OUT="$t" PADS_WAIT=0 sh -c '
        set -e
        . "$PADS_DIR/pads.sh"
        if pads_on; then pads_prepare; pads_watch 4242; wait; fi
        echo "mfi=${SDL_JOYSTICK_MFI-unset} map=$(printf %s "${SDL_GAMECONTROLLERCONFIG-unset}" | cut -c1-20)"' 2>&1)
    got=$?
    out="$out
$(cat "$t/calls")"
    if [ "$got" -ne 0 ] || ! printf '%s' "$out" | grep -qF -- "$has"; then
        echo "FAIL $name: exit $got, wanted \"$has\":"; printf '%s\n' "$out" | sed 's/^/    /'; fails=$((fails + 1))
    else
        echo "ok   $name"
    fi
}
# `never <name> <text>`: the run before did not say this.
never() { if printf '%s' "$out" | grep -qF -- "$2"; then echo "FAIL $1: has \"$2\""; fails=$((fails + 1)); else echo "ok   $1"; fi; }
pad='pad 3537:1022 USB 03000000373500002210000000010000 GameSir G7 Pro\n'
tool pads "${pad}gamecontroller 0\n"
tool pad-wake 'woken 3537:109c\n'
run "off without the switch" "mfi=unset map=unset"
never "and no tool is asked" "pads "; never "nor the bus" "pad-wake "
run "an unattended run wins over it" "mfi=unset map=unset" VICTORY_PADS=1 VICTORY_HOST_PADS=0
never "and asks no tool" "pad-wake "
run "an unknown value is off, and said" "VICTORY_PADS=2: unknown" VICTORY_PADS=2
never "and asks no tool then" "pad-wake "
run "a pad the framework does not show comes from IOHID" "mfi=0 map=03000000373500002210" VICTORY_PADS=1
run "the protocol is begun, and said" "pads: began the Xbox protocol with 3537:109c" VICTORY_PADS=1
run "the watch has the game's process" "pad-wake --watch 4242" VICTORY_PADS=1
tool pads ''
run "none now: as at the last run with one" "mfi=0" VICTORY_PADS=1
tool pads "${pad}gamecontroller 1\n"
run "a pad the framework shows stays its" "mfi=unset" VICTORY_PADS=1
tool pads ''
run "none now, and the last was the framework's" "mfi=unset" VICTORY_PADS=1
run "hid without looking" "mfi=0" VICTORY_PADS=hid
run "mfi without looking" "mfi=unset" VICTORY_PADS=mfi
rm -f "$t/pad-wake"
run "without libusb it goes on, and says so" "brew install libusb" VICTORY_PADS=1
rm -f "$t/pads"
run "with neither tool the game starts all the same" "mfi=unset" VICTORY_PADS=1
[ "$fails" -eq 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
