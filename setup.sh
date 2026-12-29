#!/bin/zsh
# One-step setup of VIctory for macOS on an Apple Silicon Mac.
#
#   ./setup.sh [--wine arm64|rosetta]
#
# It installs the tools it needs with Homebrew, builds a Wine, adds Apple's
# D3DMetal from the Game Porting Toolkit in your Downloads folder, and builds
# VIctory. The Wine: on macOS 27 and newer an ARM64 one, from Wine's own source
# (build-wine-arm64.sh), with Apple's translator from the same toolkit; on macOS
# 15 to 26 an x86_64 one from CodeWeavers' CrossOver source, which runs under
# Rosetta 2. For the ARM64 Wine VIctory is built twice, as ARM64 code itself and
# as an x86_64 program (playing with the mouse still runs that one there), for the other Wine
# the second way alone. --wine rosetta builds that Wine on macOS 27 too; it is never taken
# instead of the other by itself. Run setup again at any
# time: finished steps are skipped. The first run took 18 minutes on an M1 Max that had the Homebrew tools; a slower Mac or their download takes longer.
set -eu
ROOT="${0:A:h}"
cd "$ROOT"
say() { print -P "%F{cyan}==>%f $*"; }
die() { print -P "%F{red}error:%f $*" >&2; exit 1; }

# 1. The Mac itself, and which Wine it gets.
[[ $(uname -m) == arm64 ]] || die "this needs an Apple Silicon Mac (M1 or newer)"
MACOS=${$(sw_vers -productVersion)%%.*}
(( MACOS >= 15 )) || die "this needs macOS 15 Sequoia or newer"
case "${1-}" in
  '') if (( MACOS >= 27 )); then KIND=arm64; else KIND=rosetta; fi ;;
  --wine) KIND="${2-}" ;;
  --wine=*) KIND="${1#--wine=}" ;;
  *) KIND= ;;
esac
[[ $KIND == (arm64|rosetta) ]] || die "usage: ./setup.sh [--wine arm64|rosetta]"
[[ $KIND == rosetta ]] || (( MACOS >= 27 )) || die "the ARM64 Wine needs macOS 27 or newer: Apple's translator in it does. Run ./setup.sh without --wine arm64"
if [[ $KIND == arm64 ]]; then FOLDER=wine-arm64; else FOLDER=wine-cx; fi
# (The game does without Rosetta in the ARM64 Wine. Building does not: Apple's
# shader compiler is asked by an x86_64 program, dxc-d3dmetal.sh.)
arch -x86_64 /usr/bin/true 2> /dev/null || die "Rosetta 2 is missing. Install it with: softwareupdate --install-rosetta"
xcode-select -p > /dev/null 2>&1 || die "the Xcode command line tools are missing. Install them with: xcode-select --install"
command -v brew > /dev/null || die "Homebrew is missing. Install it from https://brew.sh and run ./setup.sh again"
# The first run builds Wine and needs about 15 GB, with the ARM64 one 2 more for
# the second victory.exe and its compiler. Later runs reuse that build,
# so only check the space before Wine exists.
if [[ ! -x $ROOT/target/$FOLDER/bin/wine ]]; then
  free_gb=$(( $(df -Pk "$ROOT" | awk 'NR == 2 { print $4 }') / 1024 / 1024 ))
  if [[ $KIND == arm64 ]]; then need_gb=17; else need_gb=15; fi
  (( free_gb >= need_gb )) || die "the first setup needs about ${need_gb} GB free and this disk has ${free_gb} GB. Free some space and run ./setup.sh again"
fi

# 2. Apple's Game Porting Toolkit: the one thing setup cannot download. It is
# opened and looked through here, before the hour of building, and used in
# step 7.
CONVERTER=lib/external/D3DMetal.framework/Versions/A/Resources/libmetalirconverter.dylib
# What the ARM64 Wine needs besides: the converter for arm64, and Apple's
# translator with its two halves within Wine (all since 4.0 beta 4).
TRANSLATOR=(lib/wine/aarch64-unix/libcrossarchitecture.so lib/wine/aarch64-windows/libcrossarchitecture.dll)
# Whether a folder laid out as redist/ is has all of Apple's that this Wine
# needs. (`file` tells the name of a file that is not there: so -f first.)
has_apples() {
  [[ -f $1/$CONVERTER ]] || return 1
  [[ $KIND == arm64 ]] || return 0
  [[ "$(/usr/bin/file -b "$1/$CONVERTER")" == *arm64* && -d $1/lib/external/CrossArchitecture.framework && -f $1/$TRANSLATOR[1] && -f $1/$TRANSLATOR[2] ]]
}
dmg= outer= inner=
# Mounts $dmg and the Evaluation image in it (read only, at $inner), or ends
# saying what is wrong with it.
open_toolkit() {
  outer="$(mktemp -d)"; inner="$(mktemp -d)"
  if ! hdiutil attach -quiet -nobrowse -readonly -mountpoint "$outer" "$dmg"; then
    # An intact download that macOS would not mount is not fixed by
    # downloading it again: a sandboxed shell, such as an AI agent's, failed
    # with "Device not configured" while the disk-image service was not running.
    if hdiutil verify -quiet "$dmg" 2> /dev/null; then
      die "macOS could not mount ${dmg:t}, though the file is intact. Run ./setup.sh again; if an AI agent or another sandboxed shell runs it and it fails again, run it from your own Terminal"
    fi
    die "could not open ${dmg:t}. It may be an incomplete download: delete it, download it again and run ./setup.sh again"
  fi
  eval_dmg=("$outer"/Evaluation*.dmg(N))
  (( ${#eval_dmg} )) || die "${dmg:t} has no Evaluation .dmg inside. Check that it is Apple's Game Porting Toolkit"
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$inner" "$eval_dmg[1]" \
    || die "could not open ${eval_dmg[1]:t} inside ${dmg:t}"
  [[ -d $inner/redist/lib/external/D3DMetal.framework ]] \
    || die "${dmg:t} has no D3DMetal.framework where setup expects it (redist/lib/external). Download the newest Game Porting Toolkit and run ./setup.sh again"
  # Without it setup would end well and the game not start, sending the player back here.
  # (tools/macos/forjavi-play.sh does not start without it.)
  [[ -f $inner/redist/$CONVERTER ]] \
    || die "${dmg:t} has no shader converter (libmetalirconverter.dylib) in its D3DMetal.framework: version 4.0 beta 3 or newer is needed. Download it, move the older .dmg out of Downloads and run ./setup.sh again"
  has_apples "$inner/redist" \
    || die "${dmg:t} is too old for the ARM64 Wine: it has no translator or no shader converter for it. Version 4.0 beta 4 or newer is needed: download it, move the older .dmg out of Downloads and run ./setup.sh again"
}
close_toolkit() {
  hdiutil detach -quiet "$inner" 2> /dev/null || true
  hdiutil detach -quiet "$outer" 2> /dev/null || true
  rmdir "$inner" "$outer" 2> /dev/null || true
}
# Around both, at the top level (in a function zsh runs an EXIT trap when the
# function returns): both images are detached however setup ends, so a failed
# run does not leave the toolkit mounted for the next one.
if ! has_apples "$ROOT/target/$FOLDER"; then
  # (N) keeps zsh quiet when nothing matches, (om) puts the newest first.
  downloads=("$HOME"/Downloads/Game_Porting_Toolkit*.dmg(Nom))
  dmg="${GPTK_DMG:-${downloads[1]:-}}"
  if [[ -z $dmg || ! -f $dmg ]]; then
    print
    print -P "%F{yellow}One manual step comes first.%f Apple only gives D3DMetal to people who sign in, so you have to download it yourself:"
    print "  1. Open https://developer.apple.com/download/all/?q=game%20porting%20toolkit"
    print "  2. Sign in with any Apple account (a free one works) and download the newest Game Porting Toolkit .dmg (4.0 beta ${${KIND:#rosetta}:+4}${${KIND:#arm64}:+3} or newer)"
    print "  3. Leave it in your Downloads folder and run ./setup.sh again"
    print "Nothing new has been installed or built yet."
    exit 1
  fi
  say "looking into ${dmg:t}"
  trap close_toolkit EXIT
  open_toolkit
  close_toolkit
  trap - EXIT
fi

# What the ARM64 Wine is made from, before anything is installed or built. If it
# is not to be had, setup ends here: another Wine is the player's to choose.
if [[ $KIND == arm64 ]]; then
  no_source="what the ARM64 Wine is made from could not be downloaded (see above). Nothing was installed or built, and what was here is as it was. Check the internet connection and run ./setup.sh again. If it stays so, tell us; the older Wine, under Rosetta 2, can be built meanwhile: ./setup.sh --wine rosetta"
  if [[ "$(cat "$ROOT/target/$FOLDER/.victory-patches" 2> /dev/null)" != "$(tools/macos/build-wine-arm64.sh --stamp)" ]]; then
    say "getting the source of the ARM64 Wine"
    tools/macos/build-wine-arm64.sh --fetch || die "$no_source"
  fi
  # (Its two libraries: nothing is loaded where they are built already.)
  tools/macos/build-deps.sh "$ROOT/target/deps-arm64" arm64 --fetch || die "$no_source"
  # What the native victory.exe is built with.
  if [[ -z ${VICTORY_LLVM_MINGW:-} ]]; then
    tools/macos/get-llvm-mingw.sh || die "llvm-mingw, which the native victory.exe is built with, is not there (see above). Nothing was installed or built. Run ./setup.sh again when that is mended"
  elif [[ ! -x $VICTORY_LLVM_MINGW/bin/arm64ec-w64-mingw32-clang ]]; then
    die "VICTORY_LLVM_MINGW=$VICTORY_LLVM_MINGW has no compiler for arm64ec (bin/arm64ec-w64-mingw32-clang). Leave it out and setup gets one"
  fi
fi

# 3. Tools from Homebrew.
BREW="$(brew --prefix)"
wanted=(rustup llvm lld mingw-w64 bison flex pkgconf)
missing=()
for f in $wanted; do brew list --formula "$f" > /dev/null 2>&1 || missing+=("$f"); done
if (( ${#missing} )); then
  say "installing ${missing[*]} with Homebrew"
  # brew exits with an error when a post-install step fails, even if the
  # formula itself installed (rustup's can fail on a completion link it may
  # not write). Ask Homebrew what is installed instead of trusting the exit.
  brew install "${missing[@]}" || true
  failed=()
  for f in $missing; do brew list --formula "$f" > /dev/null 2>&1 || failed+=("$f"); done
  (( ${#failed} == 0 )) || die "Homebrew could not install ${failed[*]}. See its output above, fix that and run ./setup.sh again"
fi
export PATH="$BREW/opt/rustup/bin:$PATH"

# 4. Rust with the Windows target VIctory is built for on a Mac.
say "setting up Rust"
rustup show active-toolchain > /dev/null 2>&1 || rustup toolchain install "$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" --profile minimal
rustup target add x86_64-pc-windows-gnullvm > /dev/null
[[ $KIND == rosetta ]] || rustup target add arm64ec-pc-windows-msvc > /dev/null

# Wine's build breaks on paths with spaces, so the large build folders live
# under a space-free link in the cache folder. There is one link for every
# checkout, so it names whichever checkout ran setup last: the build goes
# through it, and tools/macos/victory.sh and
# test-wine.sh take this checkout's own target/wine-cx first.
ALIAS="$HOME/Library/Caches/victory-macos"
mkdir -p "$ALIAS" "$ROOT/target"
ln -sfn "$ROOT/target" "$ALIAS/target"
WINE_DIR="$ALIAS/target/$FOLDER"

# 5. Libraries for Wine.
if [[ $KIND == arm64 ]]; then
  say "building the two libraries the ARM64 Wine needs (a few minutes the first time)"
  tools/macos/build-deps.sh "$ALIAS/target/deps-arm64" arm64
else
  say "building the x86_64 libraries Wine needs (about 10 minutes the first time)"
  tools/macos/build-deps.sh "$ALIAS/target/deps-x86"
fi

# 6. Wine. The ARM64 one with the changes in tools/macos/patches-arm64, built
# anew when they change. CrossOver Wine with the patches in tools/macos/patches
# and SDL2 for controllers: older installs get their server, ntdll, HID bus and
# mmdevapi rebuilt.
if [[ $KIND == arm64 ]]; then
  if [[ -x $WINE_DIR/bin/wine && "$(cat "$WINE_DIR/.victory-patches" 2> /dev/null)" == "$(tools/macos/build-wine-arm64.sh --stamp)" ]]; then
    say "Wine already built"
  else
    say "building the ARM64 Wine (a few minutes)"
    DEPS="$ALIAS/target/deps-arm64" tools/macos/build-wine-arm64.sh
  fi
elif [[ -x $WINE_DIR/bin/wine && "$(cat "$WINE_DIR/.victory-patches" 2> /dev/null)" == "$(tools/macos/build-crossover-wine.sh --stamp)" ]]; then
  say "Wine already built"
elif [[ -x $WINE_DIR/bin/wine ]]; then
  say "rebuilding Wine's server, ntdll, HID bus and mmdevapi (a few minutes)"
  DEPS="$ALIAS/target/deps-x86" tools/macos/build-crossover-wine.sh
else
  say "building CrossOver Wine (about 30 minutes the first time)"
  DEPS="$ALIAS/target/deps-x86" tools/macos/build-crossover-wine.sh
fi

# 7. D3DMetal from Apple's Game Porting Toolkit (step 2 found it).
if has_apples "$WINE_DIR"; then
  say "D3DMetal already added"
else
  say "adding D3DMetal from ${dmg:t}"
  trap close_toolkit EXIT
  open_toolkit
  # Into the ARM64 Wine only these: the rest of redist/lib is for a Wine under
  # Rosetta, and must not take the place of this one's own files.
  if [[ $KIND == arm64 ]]; then parts=(lib/external $TRANSLATOR); else parts=(lib); fi
  for part in $parts; do
    ditto "$inner/redist/$part" "$WINE_DIR/$part" && continue
    # A half-copied framework would make the next run skip this step, so remove
    # it if the copy fails.
    rm -rf "${WINE_DIR:?}/lib/external/D3DMetal.framework"
    die "copying D3DMetal into Wine failed. Check the free space on this disk and run ./setup.sh again"
  done
  close_toolkit
  trap - EXIT
fi

# The ARM64 Wine's own folder. It names Apple's translator, without which no
# x86-64 program starts in it; one that another Wine made is left as it is.
if [[ $KIND == arm64 ]]; then
  export WINE="$ROOT/target/wine-arm64/bin/wine" WINEPREFIX="$ROOT/target/wineprefix-arm64"
  if [[ ! -f $WINEPREFIX/system.reg ]]; then
    say "making the Wine folder"
    WINEDEBUG=-all ZV_NEW_PREFIX=1 "$WINE" wineboot --init \
      && WINEDEBUG=-all ZV_NEW_PREFIX=1 "$WINE" reg add 'HKLM\Software\Microsoft\Wow64\amd64' /ve /d libcrossarchitecture.dll /f > /dev/null \
      && "${WINE:h}/wineserver" -w || die "the ARM64 Wine could not make its folder, target/wineprefix-arm64. Move that folder aside, if it is there, and run ./setup.sh again"
  fi
  grep -q 'libcrossarchitecture\.dll' "$WINEPREFIX/system.reg" \
    || die "target/wineprefix-arm64 was made by another Wine, or not to its end. It is left as it is: move it aside and run ./setup.sh again"
fi

# 8. VIctory itself.
if [[ $KIND == arm64 ]]; then say "building VIctory twice, as an x86_64 program and as ARM64 code"; else say "building VIctory"; fi
[[ -f victory.toml ]] || cp victory.example.toml victory.toml
# victory.sh owns the single release build: it sets VICTORY_HELPER_DXC when
# D3DMetal's DXC is there, and a separate build here without it would make
# victory-gpu's build.rs see the variable appear and rebuild and relink
# victory a second time. --version starts VIctory under Wine without reading
# victory.toml, whose example game_dir does not exist yet, so a fresh setup
# does not fail here. Stderr stays visible, and captured stdout is printed on
# failure so diagnostics from either Cargo or a custom Wine wrapper are kept.
print "(A line about syswow64\\\\rundll32.exe failing to start is expected: this Wine has no 32-bit half, and the game needs none.)"
if [[ $KIND == arm64 ]]; then
  FORJAVI_BUILD_ONLY=1 FORJAVI_EXE=x86_64 tools/macos/victory.sh || die "VIctory failed to build as an x86_64 program. Its output above says why"
fi
version_out=$(tools/macos/victory.sh --version) || {
  [[ -n "$version_out" ]] && print -r -- "$version_out" >&2
  die "VIctory failed to build or start under Wine. Run tools/macos/victory.sh --version to see why"
}

print
print -P "%F{green}Setup finished.%f"
print "Build the Metal bridge (again after every update):"
if [[ $KIND == arm64 ]]; then
  print "  VICTORY_BRIDGE_ARCH=arm64 sh tools/macos/metal-bridge.sh target/metal-arm64 tools/macos/gnullvm-cc.sh"
else
  print "  sh tools/macos/metal-bridge.sh target/metal-forja tools/macos/gnullvm-cc.sh"
fi
print "and start your own copy of the game, its executable named as Wine sees it (Z: and the Mac path, with backslashes):"
print -r -- "  VICTORY_METAL_CACHE=\"\$HOME/zverdvd-cache\" tools/macos/forjavi-play.sh zverdvd 'Z:\\path\\to\\the\\game.exe'"
if (( MACOS >= 27 )) && [[ $KIND == rosetta && -x $ROOT/target/wine-arm64/bin/wine ]]; then print "(with FORJAVI_WINE=rosetta before it: the ARM64 Wine is here too, and is taken else)"; fi
if [[ $KIND == arm64 && -d $ROOT/target/wineprefix-play/drive_c ]]; then print "The ARM64 Wine has a folder of its own. If you have saved games in the one before, the start says where they are and how to play on with them."; fi
print "The first start translates shaders for several minutes. More in docs/USAGE.md."
