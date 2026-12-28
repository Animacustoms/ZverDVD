#!/bin/bash
# The ARM64 Wine: its signed loader with 4 KiB pages, for Apple's translator.
# (bin/wine of target/wine-arm64, put there by build-wine-arm64.sh, and of the ready-made engine, by package-engine.sh.)
D=$(cd "$(dirname "$0")/.." && pwd)
case "${WINEPREFIX:-}" in /*) ;; *) echo "wine: WINEPREFIX must be a full path, not ${WINEPREFIX:-unset}" >&2; exit 5 ;; esac
if [ -f "$WINEPREFIX/system.reg" ] && [ -z "${ZV_NEW_PREFIX:-}" ] && ! grep -q "libcrossarchitecture\.dll" "$WINEPREFIX/system.reg"; then echo "wine: $WINEPREFIX was made by another Wine: left as it is" >&2; exit 5; fi
export WINELOADER=$D/lib/wine/aarch64-unix/wine.app/Contents/MacOS/wine WINESERVER=$D/bin/wineserver WINEMSYNC=${WINEMSYNC:-1}
export XTAJIT_FP_FASTPATH=${XTAJIT_FP_FASTPATH:-1} XTAJIT_IMPORT_THUNK_FIX=${XTAJIT_IMPORT_THUNK_FIX:-1}
export DYLD_FALLBACK_LIBRARY_PATH=$D/lib/aarch64
unset ROSETTA_ADVERTISE_AVX DYLD_INSERT_LIBRARIES
exec "$D/bin/start4k" "$WINELOADER" "$@"
