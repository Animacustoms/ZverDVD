#!/bin/sh
# Puts in its place what ./setup.sh has made beside it, once all of it is made and was started. target/setup-place says what
# goes where, a line each: "<from> <to>", or "- <what goes away>", all within target/. It is written whole by setup.sh, and goes
# itself at the end. Whatever cut this off (a kill, a Mac that went off), the next one goes on: setup.sh, forjavi-play.sh and
# ZverDVD each run it before they look at what is there. Without that file it does nothing.
# What was there before stays beside it as <to>.old until every line is in its place; if one cannot be put there, all of it goes
# back. The file's new name, setup-place.done, is the point from which there is no way back: only the .old ones are left to go.
# Exit 3: the game is running, and nothing was moved. 4: a line could not be put in its place, and what was here is back in its own.
# 75: another one has been at it for longer than ZV_PLACING_LIMIT seconds (30). 1: neither forth nor back, and the file stays.
# Usage: tools/macos/setup-place.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/../../target" 2>/dev/null || exit 0
[ -f setup-place ] || [ -f setup-place.done ] || exit 0
# One at a time. (macOS lets go of this lock however its holder ends; but one that stands still, with its setup, does not end.)
if [ -z "${ZV_PLACING:-}" ] && [ -x /usr/bin/lockf ]; then
    ZV_PLACING=1 exec /usr/bin/lockf -k -t "${ZV_PLACING_LIMIT:-30}" setup-place.lock /bin/sh "$here/setup-place.sh"
fi

place() {
    while read -r from to; do
        [ -n "$to" ] || continue
        # (A Wine folder that is there is the player's, saves and all: none ever takes its place.)
        case "$to" in wineprefix*) [ ! -e "$to" ] || continue ;; esac
        if [ "$from" = - ] || [ -e "$from" ]; then
            [ ! -e "$to" ] || { rm -rf "./${to:?}.old" && mv "$to" "$to.old"; } || return 1
            [ "$from" = - ] || { mkdir -p "$(dirname "$to")" && mv "$from" "$to"; } || return 1
        # (What is no more at `from` is in its place already, or nowhere.)
        elif [ ! -e "$to" ]; then
            echo "setup-place: $from is not there any more" >&2; return 1
        fi
    done < setup-place
}
# (A Wine folder has no .old of ours, for none is ever replaced: one of that name is the player's own, with saves in it perhaps, and
# is neither put anywhere nor removed.)
ours() { case "$1" in ''|wineprefix*) return 1 ;; esac; }
# (What came to a place where nothing was stays: nothing needs it gone, and the next setup uses it.)
back() {
    all=0
    while read -r from to; do
        { ours "$to" && [ -e "$to.old" ]; } || continue
        if [ "$from" != - ] && [ -e "$to" ] && [ ! -e "$from" ]; then { mkdir -p "$(dirname "$from")" && mv "$to" "$from"; } || all=1; fi
        [ -e "$to" ] || mv "$to.old" "$to" || all=1
    done < setup-place
    return $all
}
clear_old() {
    while read -r from to; do ! ours "$to" || rm -rf "./${to:?}.old" || true; done < setup-place.done
    rm -f setup-place.done
}

[ ! -f setup-place.done ] || clear_old
[ -f setup-place ] || exit 0
! pgrep -f 'victory\.exe (run|translate) ' > /dev/null || exit 3
if place; then
    mv setup-place setup-place.done
    clear_old
elif back; then
    rm -f setup-place
    echo "setup-place: what ./setup.sh built could not be put in its place; what was here before is back in its own" >&2
    exit 4
else
    echo "setup-place: what ./setup.sh built could not be put in its place, nor what was here before back (see above)" >&2
    exit 1
fi
