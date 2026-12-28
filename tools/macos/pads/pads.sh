# VICTORY_PADS=1 (off by default): game pads the Mac or Wine does not see. For tools/macos/victory.sh, which reads this
# file; docs/macos.md, "Game controllers". From larp-macos 7ee22266 (tools/macos/env.sh and larp.sh, GPL-3.0-or-later).
#
# - A USB pad that speaks only the Xbox protocol (GameSir G7 Pro) has no driver on the Mac. The protocol is begun with
#   it (pad-wake.c), and it comes back as an ordinary HID pad; again each time it is plugged in while the game runs.
#   Needs libusb (`brew install libusb`); without it such a pad stays unseen, and the rest works.
# - Wine's SDL leaves a pad to Apple's GameController framework where that says it supports it. For a pad the framework
#   then does not show, SDL is told to take pads from IOHID itself (SDL_JOYSTICK_MFI=0), which is done only where the
#   Mac has a HID pad and the framework shows no controller.
# VICTORY_PADS=hid or mfi says how SDL takes them without looking. VICTORY_HOST_PADS=0 (the unattended runs) wins: then
# nothing of this is done.
#
# PADS_DIR: this directory; PADS_OUT: where the two tools are built. Both are set by the caller.

pads_on() {
    [ "${VICTORY_HOST_PADS:-1}" != 0 ] || return 1
    case "${VICTORY_PADS:-0}" in
        1|hid|mfi) return 0 ;;
        0) return 1 ;;
        *) echo "VICTORY_PADS=$VICTORY_PADS: unknown (1, hid or mfi), off" >&2; return 1 ;;
    esac
}

# Builds the two tools where they are older than their sources.
pads_build() {
    mkdir -p "$PADS_OUT"
    if [ ! -x "$PADS_OUT/pads" ] || [ "$PADS_DIR/pads.m" -nt "$PADS_OUT/pads" ]; then
        /usr/bin/clang -fobjc-arc -O2 -framework IOKit -framework GameController -framework Foundation \
            -o "$PADS_OUT/pads" "$PADS_DIR/pads.m" || rm -f "$PADS_OUT/pads"
    fi
    if [ ! -x "$PADS_OUT/pad-wake" ] || [ "$PADS_DIR/pad-wake.c" -nt "$PADS_OUT/pad-wake" ]; then
        rm -f "$PADS_OUT/pad-wake"
        for usb in "${LIBUSB_PREFIX:-}" /opt/homebrew/opt/libusb /usr/local/opt/libusb; do
            [ -n "$usb" ] && [ -f "$usb/include/libusb-1.0/libusb.h" ] || continue
            /usr/bin/clang -O2 -I"$usb/include/libusb-1.0" -L"$usb/lib" -Wl,-rpath,"$usb/lib" -lusb-1.0 \
                -o "$PADS_OUT/pad-wake" "$PADS_DIR/pad-wake.c" || rm -f "$PADS_OUT/pad-wake"
            break
        done
    fi
}

# Decides how Wine's SDL is to take the pads and exports it; says what it found and chose.
pads_prepare() {
    [ -x "$PADS_OUT/pads" ] || echo "pads: no ${PADS_OUT##*/}/pads in target: the Mac's pads are not looked at" >&2
    if [ -x "$PADS_OUT/pad-wake" ]; then
        # One that answers by changing its mode is back on the bus a second or two later.
        woken=$("$PADS_OUT/pad-wake" 2>/dev/null || true)
        if [ -n "$woken" ]; then
            printf '%s\n' "$woken" | sed 's/^woken /pads: began the Xbox protocol with /' >&2
            tries=0
            while [ "$tries" -lt 8 ] && ! "$PADS_OUT/pads" 2>/dev/null | grep -q '^pad '; do
                sleep "${PADS_WAIT:-0.5}"
                tries=$((tries + 1))
            done
        fi
    else
        echo "pads: no pad-wake (it needs libusb: brew install libusb): a pad in its Xbox mode stays unseen" >&2
    fi
    found=$("$PADS_OUT/pads" 2>/dev/null || true)
    [ -z "$found" ] || printf '%s\n' "$found" >&2
    # Wine's SDL is told only once. With no pad on the Mac now, the way of the last run that had one is taken, so that
    # the same pad plugged in while the game runs is found.
    route="$PADS_OUT/route"
    case "$VICTORY_PADS" in
        hid) SDL_JOYSTICK_MFI=0 ;;
        mfi) ;;
        *)
            if [ -n "${SDL_JOYSTICK_MFI:-}" ]; then
                :
            elif printf '%s\n' "$found" | grep -q '^pad '; then
                if printf '%s\n' "$found" | grep -q '^gamecontroller 0$'; then
                    SDL_JOYSTICK_MFI=0
                    echo hid > "$route" || true
                else
                    echo mfi > "$route" || true
                fi
            elif [ "$(cat "$route" 2>/dev/null)" = hid ]; then
                SDL_JOYSTICK_MFI=0
                echo "pads: none on the Mac now; as at the last run with one:" >&2
            fi ;;
    esac
    if [ "${SDL_JOYSTICK_MFI:-}" = 0 ]; then
        export SDL_JOYSTICK_MFI
        echo "pads: taken from IOHID by SDL (SDL_JOYSTICK_MFI=0)" >&2
    else
        echo "pads: left to the GameController framework where it supports them" >&2
    fi
    if [ -z "${SDL_GAMECONTROLLERCONFIG:-}" ]; then
        SDL_GAMECONTROLLERCONFIG=$(grep -v '^#' "$PADS_DIR/pads.txt" | grep , || true)
        export SDL_GAMECONTROLLERCONFIG
    fi
}

# Stays beside process $1 (the game's, once this shell has become it) for pads plugged in while it lives.
pads_watch() {
    [ -x "$PADS_OUT/pad-wake" ] || return 0
    (trap '' HUP; exec "$PADS_OUT/pad-wake" --watch "$1") >&2 &
}
