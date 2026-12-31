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
# as an x86_64 program (that one runs there only when asked for), for the other Wine
# the second way alone. --wine rosetta builds that Wine on macOS 27 too; it is never taken
# instead of the other by itself. Run setup again at any
# time: finished steps are skipped. For the ARM64 Wine what is made is put in its place by the last step alone
# (tools/macos/setup-place.sh): until then forjavi-play.sh and ZverDVD go on with what was here, the Wine under Rosetta or an
# ARM64 one from before an update, and a setup that was stopped at any point has changed neither. The first run took 18 minutes on an M1 Max that had the Homebrew tools; a slower Mac or their download takes longer.
#
# For ZverDVD's button (the first argument, before --wine; a setup.sh without them ends with its usage and does nothing):
#   ./setup.sh --check     prints what this Mac lacks for it, "CHECK <what> <word> ...", and changes nothing
#   ./setup.sh --app       says "STEP <n> 6 <text>" as it goes and, before exit 1, "ERROR <word>"; at the end "READY".
#                          With --aside a folder in the way that setup did not make is renamed first, and nothing removed.
set -eu
ROOT="${0:A:h}"
cd "$ROOT"
APP= CHECK= ASIDE=
case "${1-}" in
  --app) APP=1; shift; if [[ ${1-} == --aside ]]; then ASIDE=1; shift; fi ;;
  --check) CHECK=1; shift ;;
esac
# (An application is not given the PATH of a Terminal.)
if [[ -n $APP$CHECK ]]; then path+=(/opt/homebrew/bin); export NONINTERACTIVE=1 HOMEBREW_NO_ENV_HINTS=1; fi
say() { if [[ -n $APP ]]; then print -r -- "==> $*"; else print -P "%F{cyan}==>%f $*"; fi; }
step() { [[ -z $APP ]] || print -r -- "STEP $1 6 $2"; }
# `die <word> <what is wrong, and what to do>`: the word is for ZverDVD, which has its own text for each.
told=
die() {
  told=1
  if [[ -n $APP ]]; then print -r -- "ERROR $1"; shift; print -r -- "error: $*"; else shift; print -P "%F{red}error:%f $*" >&2; fi
  exit 1
}

# A program that is new on this Mac may get no answer from the network, and no error either: a network filter (Little Snitch, LuLu)
# holds it back until its own window is answered. cargo stood so for over eight minutes and did not end (31 December 2026). So what
# downloads is run by `patient <folder ...> -- <command ...>` (a folder's name may be a pattern; those of this checkout by their names in
# it), which ends it when for SILENCE seconds nothing came into those folders
# and it and what it started did no work either (what waits for the network takes hardly any of the processor's time). Then `silent`
# is set. Seconds are counted, not read from the clock: ZverDVD stops all of this while the game runs.
SILENCE=${ZV_SILENCE:-240}
silent= waiting=
# The program and all it started: their numbers, or with `cpu` the hundredths of a second they took.
family() {
  LC_ALL=C ps -axo pid=,ppid=,time= | LC_ALL=C awk -v top="$1" -v cpu="${2-}" '
    { up[$1] = $2; n = split($3, t, ":"); s = 0; for (i = 1; i <= n; i++) s = s * 60 + t[i]; took[$1] = s }
    END { for (p in up) { q = p; for (i = 0; i < 64 && q != top && q in up; i++) q = up[q]
                          if (q == top) { if (cpu == "") print p; else sum += took[p] } }
          if (cpu != "") printf "%d\n", sum * 100 }'
}
end_family() {
  local -a all; all=(${(f)"$(family $1)"})
  (( ${#all} )) || return 0
  kill -TERM $all 2> /dev/null || true
  sleep 1
  kill -KILL $all 2> /dev/null || true
}
patient() {
  # (zsh gives what it starts beside itself a lower priority otherwise.)
  setopt local_options no_bg_nice
  local -a into; local rc=0 idle=0 tick=0 every=10 size= cpu= now= took= pid=
  while [[ $1 != -- ]]; do into+=("$1"); shift; done; shift
  (( every * 4 <= SILENCE )) || every=1
  arrived() {
    local one; local -a there
    for one in $into; do there+=(${~one}(N)); done
    if (( ${#there} )); then du -sk $there 2> /dev/null | awk '{ n += $1 } END { print n + 0 }'; else print 0; fi
  }
  silent=
  "$@" <&0 &
  pid=$! waiting=$!
  while kill -0 $pid 2> /dev/null; do
    # (Most have nothing to load and end at once.)
    if (( ++tick <= 20 )); then sleep 0.05; continue; fi
    if [[ -z $size ]]; then size=$(arrived) cpu=$(family $pid cpu); fi
    sleep 1
    (( ++idle, tick % every == 0 )) || continue
    now=$(arrived) took=$(family $pid cpu)
    if (( now != size || took >= cpu + 100 || took <= cpu - 100 )); then size=$now cpu=$took idle=0
    elif (( idle >= SILENCE )); then silent=1; end_family $pid; break; fi
  done
  wait $pid || rc=$?
  waiting=
  return $rc
}
# What a download that failed ends setup with.
lost() {
  [[ -z $silent ]] || die silent "the network does not answer: nothing came for $(( SILENCE / 60 )) minutes. If this Mac has a network filter (Little Snitch, LuLu, or one of a company's), allow what setup starts (curl, brew, rustup, cargo) to connect. Then run ./setup.sh again: what is here already is not loaded again"
  die network "$1"
}

# 1. The Mac itself, and which Wine it gets.
[[ $(uname -m) == arm64 ]] || die mac "this needs an Apple Silicon Mac (M1 or newer)"
MACOS=${$(sw_vers -productVersion)%%.*}
(( MACOS >= 15 )) || die macos "this needs macOS 15 Sequoia or newer"
case "${1-}" in
  '') if (( MACOS >= 27 )); then KIND=arm64; else KIND=rosetta; fi ;;
  --wine) KIND="${2-}" ;;
  --wine=*) KIND="${1#--wine=}" ;;
  *) KIND= ;;
esac
[[ $KIND == (arm64|rosetta) ]] || die usage "usage: ./setup.sh [--wine arm64|rosetta]"
[[ $KIND == rosetta ]] || (( MACOS >= 27 )) || die macos "the ARM64 Wine needs macOS 27 or newer: Apple's translator in it does. Run ./setup.sh without --wine arm64"
if [[ $KIND == arm64 ]]; then FOLDER=wine-arm64; else FOLDER=wine-cx; fi
# (The game does without Rosetta in the ARM64 Wine. Building does not: Apple's
# shader compiler is asked by an x86_64 program, dxc-d3dmetal.sh.)
has_rosetta() { arch -x86_64 /usr/bin/true 2> /dev/null; }
# What Apple's tools are like: ok; missing; for the ARM64 Wine also licence (Xcode's, not agreed to yet: nothing compiles until
# it is) and old (what is built there is for macOS 26 and newer: a Mac that got a new macOS may have the tools of the last).
apples_tools() {
  local said
  xcode-select -p > /dev/null 2>&1 || { print missing; return; }
  [[ $KIND == arm64 ]] || { print ok; return; }
  if ! said=$(xcrun clang --version 2>&1); then
    if [[ ${said:l} == *license* ]]; then print licence; else print missing; fi
    return
  fi
  said=$(xcrun --show-sdk-version 2> /dev/null) || said=0
  if [[ ${said%%.*} == <26-> ]]; then print ok; else print old; fi
}
game_runs() { pgrep -f 'victory\.exe (run|translate) ' > /dev/null; }
# What the ARM64 Wine's own folder must name: Apple's translator, without which no x86-64 program starts in it.
PREFIX_DIR="$ROOT/target/wineprefix-arm64"
of_this_wine() { grep -qs 'libcrossarchitecture\.dll' "$1/system.reg"; }
# The folders in the way that setup did not make, or an older one not to its end.
foreign() {
  [[ $KIND == arm64 ]] || return 0
  [[ ! -e $ROOT/target/wine-arm64 || -f $ROOT/target/wine-arm64/.victory-patches ]] || print -r -- "$ROOT/target/wine-arm64"
  [[ ! -e $PREFIX_DIR ]] || of_this_wine "$PREFIX_DIR" || print -r -- "$PREFIX_DIR"
}
# A victory.exe that is here is played with until all is done. If a source is newer than it (that is how
# forjavi-play.sh judges one without a stamp too), it is built anew elsewhere, and takes its place at the end.
X86=x86_64-pc-windows-gnullvm
NATIVE=arm64ec-pc-windows-msvc
STAGE="$ROOT/target/setup-build"
program_state() {
  local exe="$ROOT/target/$1/release/victory.exe" from=(crates apps .cargo Cargo.toml Cargo.lock rust-toolchain.toml)
  [[ -f $exe ]] || { print none; return; }
  [[ $1 != $NATIVE ]] || from+=(tools/macos/arm64ec-*(N))
  [[ -z "$(find $from -type f -newer "$exe" -print 2> /dev/null | head -1)" ]] && print fresh || print older
}
# (3: the game is running, and nothing was moved. 4: it could not be done, and what was here before is back.)
put_in_place() {
  local rc=0
  sh "$ROOT/tools/macos/setup-place.sh" || rc=$?
  [[ $rc != 75 ]] || die busy "another setup is putting what it made in its place and has not come to an end: wait for it, or stop it, and run ./setup.sh again"
  [[ $rc == (0|3|4) ]] || die build "what was built could not be put in its place (see above): run ./setup.sh again"
  return $rc
}
# (What a setup that was killed in its last step left to be done. A game that runs is told of below; what could not be placed is
# built or placed anew.)
[[ -n $CHECK ]] || put_in_place || true
# Where the ARM64 Wine's folder is there (the player's saves may be in it), nothing the ARM64 Wine runs is touched before the end.
UPDATE=
[[ $KIND != arm64 ]] || ! of_this_wine "$PREFIX_DIR" || UPDATE=1
wine_is_current() { [[ -x $1/bin/wine && "$(cat "$1/.victory-patches" 2> /dev/null)" == "$(tools/macos/build-wine-arm64.sh --stamp)" ]]; }
# What Apple's toolkit brings (step 2).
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
# The first run builds Wine and needs about 15 GB, with the ARM64 one 2 more for
# the second victory.exe and its compiler, and some 3 (not measured) for each that is built beside
# the one that is here, Wine among them.
free_gb=$(( $(df -Pk "$ROOT" | awk 'NR == 2 { print $4 }') / 1024 / 1024 )) need_gb=0
if [[ ! -x $ROOT/target/$FOLDER/bin/wine ]]; then
  if [[ $KIND == rosetta ]]; then need_gb=15; else need_gb=17; fi
elif [[ -n $UPDATE ]] && ! wine_is_current "$ROOT/target/wine-arm64"; then
  need_gb=3
fi
if [[ $KIND == arm64 ]]; then
  for one in $X86 $NATIVE; do [[ $(program_state $one) != older ]] || (( need_gb += 3 )); done
fi
if [[ -n $CHECK ]]; then
  has_rosetta && print "CHECK rosetta ok" || print "CHECK rosetta missing"
  print "CHECK tools $(apples_tools)"
  command -v brew > /dev/null && print "CHECK brew ok" || print "CHECK brew missing"
  print "CHECK space $need_gb $free_gb"
  # (Apple's files are in the Wine already, and no toolkit is asked for.)
  has_apples "$ROOT/target/$FOLDER" && print "CHECK toolkit there" || print "CHECK toolkit needed"
  [[ -z "$(foreign)" ]] && print "CHECK place ok" || print "CHECK place foreign"
  game_runs && print "CHECK game running" || print "CHECK game none"
  print "CHECK end"
  exit 0
fi
has_rosetta || die rosetta "Rosetta 2 is missing. Install it with: softwareupdate --install-rosetta"
case $(apples_tools) in
  missing) die tools "the Xcode command line tools are missing. Install them with: xcode-select --install" ;;
  licence) die licence "Xcode's licence has not been agreed to on this Mac, and its compiler does nothing until it is. Open Xcode once, or run: sudo xcodebuild -license" ;;
  old) die tools_old "the Xcode command line tools are too old: the ARM64 Wine is built with those for macOS 26 or newer. Update them in System Settings, General, Software Update" ;;
esac
command -v brew > /dev/null || die brew "Homebrew is missing. Install it from https://brew.sh and run ./setup.sh again"
(( free_gb >= need_gb )) || die space "setup needs about ${need_gb} GB free and this disk has ${free_gb} GB. Free some space and run ./setup.sh again"
! game_runs || die running "the game is running: close it first"
if [[ -n "$(foreign)" ]]; then
  [[ -n $ASIDE ]] || die foreign "in the way, and not made by this script, or not to its end: $(foreign | tr '\n' ' '). Nothing was changed. Move it aside and run ./setup.sh again"
  foreign | while read -r there; do
    mv "$there" "$there.aside-$(date '+%Y%m%d-%H%M%S')" || die foreign "$there could not be renamed"
    say "renamed: ${there:t}"
  done
fi

# One setup at a time, for every checkout: they share the link in the cache folder (below).
ALIAS="$HOME/Library/Caches/victory-macos"
LOCK="$ALIAS/setup.lock"
locked= server= trial=
finish() {
  local ended=$?
  trap '' TERM INT HUP
  [[ -z $waiting ]] || end_family $waiting
  [[ -z $server ]] || WINEPREFIX="$trial" "$server" -k 2> /dev/null || true
  [[ -z $inner ]] || close_toolkit
  [[ -z $locked ]] || rm -rf "${LOCK:?}"
  # (A command that failed with no text of ours: its own words are above.)
  if [[ -n $APP && $ended != 0 && $ended != 143 && -z $told ]]; then print -r -- "ERROR build"; fi
}
dmg= outer= inner=
trap finish EXIT
trap 'exit 143' TERM INT HUP
mkdir -p "$ALIAS"
if ! mkdir "$LOCK" 2> /dev/null; then
  other=$(cat "$LOCK/pid" 2> /dev/null) || other=
  if [[ -n $other && "$(ps -o command= -p "$other" 2> /dev/null)" == *setup.sh* ]]; then die busy "another setup is running (pid $other)"; fi
  # (Left by one that was killed, or by a Mac that went off.)
  rm -rf "${LOCK:?}"; mkdir "$LOCK" 2> /dev/null || die busy "another setup has just begun"
fi
locked=1
print $$ > "$LOCK/pid"

# 2. Apple's Game Porting Toolkit: the one thing setup cannot download. It is
# opened and looked through here, before the hour of building, and used in
# step 7.
# `mount_image <image> <folder>`: now and then macOS does not mount a good image, for some seconds where the Mac is at work. One that
# is whole by its own sums is tried for half a minute, and never called broken: 2, if macOS still does not. 1: the file is not whole.
# (As in tools/macos/install-engine.sh, which goes into the app alone.)
mount_image() {
  local pause disk
  for pause in 0 2 4 8 15; do
    sleep $pause
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$2" "$1" && return 0
    for disk in $(unmounted "$1"); do hdiutil detach -quiet "$disk" 2> /dev/null || true; done
    (( pause )) || hdiutil verify -quiet "$1" 2> /dev/null || return 1
  done
  return 2
}
# The disk of this very image, if it is attached and nothing of it is mounted. (One the player has open is mounted.)
unmounted() {
  hdiutil info 2> /dev/null | awk -v image="$1" '
        function done() { if (ours && disk != "" && !mounted) print disk; ours = mounted = 0; disk = "" }
        /^=====/ { done() }
        /^image-path/ { sub(/^image-path[ \t]*: /, ""); a = $0; b = image; sub(/^\/private/, "", a); sub(/^\/private/, "", b); ours = a == b }
        /^\/dev\/disk/ { n = split($0, f, "\t"); if (disk == "") { disk = f[1]; sub(/ .*/, "", disk) } if (n > 2 && f[3] ~ /^\//) mounted = 1 }
        END { done() }'
}
# Mounts $dmg and the Evaluation image in it (read only, at $inner), or ends
# saying what is wrong with it.
open_toolkit() {
  outer="$(mktemp -d)"; inner="$(mktemp -d)"
  local rc=0; mount_image "$dmg" "$outer" || rc=$?
  if (( rc )); then
    # An intact download that macOS would not mount is not fixed by
    # downloading it again: a sandboxed shell, such as an AI agent's, failed
    # with "Device not configured" while the disk-image service was not running.
    if (( rc == 2 )); then
      die image "macOS could not mount ${dmg:t}, though the file is intact. Run ./setup.sh again; if an AI agent or another sandboxed shell runs it and it fails again, run it from your own Terminal"
    fi
    die toolkit "could not open ${dmg:t}. It may be an incomplete download: delete it, download it again and run ./setup.sh again"
  fi
  eval_dmg=("$outer"/Evaluation*.dmg(N))
  (( ${#eval_dmg} )) || die toolkit "${dmg:t} has no Evaluation .dmg inside. Check that it is Apple's Game Porting Toolkit"
  mount_image "$eval_dmg[1]" "$inner" || rc=$?
  (( rc != 2 )) || die image "macOS could not mount ${eval_dmg[1]:t} inside ${dmg:t}, though it is intact. Run ./setup.sh again"
  (( rc == 0 )) || die toolkit "could not open ${eval_dmg[1]:t} inside ${dmg:t}"
  [[ -d $inner/redist/lib/external/D3DMetal.framework ]] \
    || die toolkit "${dmg:t} has no D3DMetal.framework where setup expects it (redist/lib/external). Download the newest Game Porting Toolkit and run ./setup.sh again"
  # Without it setup would end well and the game not start, sending the player back here.
  # (tools/macos/forjavi-play.sh does not start without it.)
  [[ -f $inner/redist/$CONVERTER ]] \
    || die toolkit_old "${dmg:t} has no shader converter (libmetalirconverter.dylib) in its D3DMetal.framework: version 4.0 beta 3 or newer is needed. Download it, move the older .dmg out of Downloads and run ./setup.sh again"
  has_apples "$inner/redist" \
    || die toolkit_old "${dmg:t} is too old for the ARM64 Wine: it has no translator or no shader converter for it. Version 4.0 beta 4 or newer is needed: download it, move the older .dmg out of Downloads and run ./setup.sh again"
}
close_toolkit() {
  hdiutil detach -quiet "$inner" 2> /dev/null || true
  hdiutil detach -quiet "$outer" 2> /dev/null || true
  rmdir "$inner" "$outer" 2> /dev/null || true
  inner= outer=
}
# (Both images are detached however setup ends, by `finish`: a failed run does
# not leave the toolkit mounted for the next one.)
step 1 "Looking at what is here"
if ! has_apples "$ROOT/target/$FOLDER"; then
  # (N) keeps zsh quiet when nothing matches, (om) puts the newest first.
  downloads=("$HOME"/Downloads/Game_Porting_Toolkit*.dmg(Nom))
  dmg="${GPTK_DMG:-${downloads[1]:-}}"
  if [[ -z $dmg || ! -f $dmg ]]; then
    [[ -z $APP ]] || die toolkit "there is no Game Porting Toolkit"
    print
    print -P "%F{yellow}One manual step comes first.%f Apple only gives D3DMetal to people who sign in, so you have to download it yourself:"
    print "  1. Open https://developer.apple.com/download/all/?q=game%20porting%20toolkit"
    print "  2. Sign in with any Apple account (a free one works) and download the newest Game Porting Toolkit .dmg (4.0 beta ${${KIND:#rosetta}:+4}${${KIND:#arm64}:+3} or newer)"
    print "  3. Leave it in your Downloads folder and run ./setup.sh again"
    print "Nothing new has been installed or built yet."
    exit 1
  fi
  say "looking into ${dmg:t}"
  open_toolkit
  close_toolkit
fi

# What the ARM64 Wine is made from, before anything is installed or built. If it
# is not to be had, setup ends here: another Wine is the player's to choose.
if [[ $KIND == arm64 ]]; then
  step 2 "Downloading"
  no_source="what the ARM64 Wine is made from could not be downloaded (see above). Nothing was installed or built, and what was here is as it was. Check the internet connection and run ./setup.sh again. If it stays so, tell us; the older Wine, under Rosetta 2, can be built meanwhile: ./setup.sh --wine rosetta"
  if ! wine_is_current "$ROOT/target/$FOLDER"; then
    say "getting the source of the ARM64 Wine"
    patient target/deps-src -- tools/macos/build-wine-arm64.sh --fetch || lost "$no_source"
  fi
  # (Its two libraries: nothing is loaded where they are built already.)
  patient target/deps-src -- tools/macos/build-deps.sh "$ROOT/target/deps-arm64" arm64 --fetch || lost "$no_source"
  # What the native victory.exe is built with.
  if [[ -z ${VICTORY_LLVM_MINGW:-} ]]; then
    # (It loads into a folder of its own in target/, which is not there yet.)
    mingw() { got=0; patient "target/.llvm-mingw.*" -- tools/macos/get-llvm-mingw.sh || got=$?; [[ -z $silent ]] || lost; }
    mingw
    if [[ $got == 4 && -n $ASIDE ]]; then
      mv "$ROOT/target/llvm-mingw" "$ROOT/target/llvm-mingw.aside-$(date '+%Y%m%d-%H%M%S')"
      mingw
    fi
    case $got in 0) word= ;; 3) word=network ;; 4) word=foreign ;; *) word=build ;; esac
    [[ -z $word ]] || die $word "llvm-mingw, which the native victory.exe is built with, is not there (see above). Nothing was installed or built. Run ./setup.sh again when that is mended"
  elif [[ ! -x $VICTORY_LLVM_MINGW/bin/arm64ec-w64-mingw32-clang ]]; then
    die tools "VICTORY_LLVM_MINGW=$VICTORY_LLVM_MINGW has no compiler for arm64ec (bin/arm64ec-w64-mingw32-clang). Leave it out and setup gets one"
  fi
fi

# 3. Tools from Homebrew.
step 3 "Getting the tools"
BREW="$(brew --prefix)"
wanted=(rustup llvm lld mingw-w64 bison flex pkgconf)
missing=()
for f in $wanted; do brew list --formula "$f" > /dev/null 2>&1 || missing+=("$f"); done
if (( ${#missing} )); then
  say "installing ${missing[*]} with Homebrew"
  # brew exits with an error when a post-install step fails, even if the
  # formula itself installed (rustup's can fail on a completion link it may
  # not write). Ask Homebrew what is installed instead of trusting the exit.
  patient "$HOME/Library/Caches/Homebrew" -- brew install "${missing[@]}" || true
  [[ -z $silent ]] || lost
  failed=()
  for f in $missing; do brew list --formula "$f" > /dev/null 2>&1 || failed+=("$f"); done
  (( ${#failed} == 0 )) || die brew_tools "Homebrew could not install ${failed[*]}. See its output above, fix that and run ./setup.sh again"
fi
export PATH="$BREW/opt/rustup/bin:$PATH"

# 4. Rust with the Windows target VIctory is built for on a Mac.
say "setting up Rust"
no_rust="Rust, or a part of it that VIctory uses, could not be downloaded (see above). Check the internet connection and run ./setup.sh again"
rust() { patient "${RUSTUP_HOME:-$HOME/.rustup}/downloads" "${RUSTUP_HOME:-$HOME/.rustup}/tmp" "${CARGO_HOME:-$HOME/.cargo}/registry" -- "$@"; }
rust rustup show active-toolchain > /dev/null 2>&1 || [[ -n $silent ]] || rust rustup toolchain install "$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" --profile minimal || lost "$no_rust"
[[ -z $silent ]] || lost
rust rustup target add x86_64-pc-windows-gnullvm > /dev/null || lost "$no_rust"
[[ $KIND == rosetta ]] || rust rustup target add arm64ec-pc-windows-msvc > /dev/null || lost "$no_rust"
# (All of it now, so that a lost connection is told as one, and not as a build that failed. Not --quiet: it hides that cargo gets no answer.)
rust cargo fetch --locked || lost "$no_rust"

# Wine's build breaks on paths with spaces, so the large build folders live
# under a space-free link in the cache folder. There is one link for every
# checkout, so it names whichever checkout ran setup last: the build goes
# through it, and tools/macos/victory.sh and
# test-wine.sh take this checkout's own target/wine-cx first.
mkdir -p "$ROOT/target"
ln -sfn "$ROOT/target" "$ALIAS/target"
WINE_DIR="$ALIAS/target/$FOLDER"
crossover() {
  patient target/crossover -- tools/macos/build-crossover-wine.sh --fetch || lost "$no_source"
  DEPS="$ALIAS/target/deps-x86" tools/macos/build-crossover-wine.sh
}

# 5. Libraries for Wine.
step 4 "Building Wine"
if [[ $KIND == arm64 ]]; then
  say "building the two libraries the ARM64 Wine needs (a few minutes the first time)"
  tools/macos/build-deps.sh "$ALIAS/target/deps-arm64" arm64
else
  no_source="what Wine is made from could not be downloaded (see above). Check the internet connection and run ./setup.sh again"
  patient target/deps-src -- tools/macos/build-deps.sh "$ALIAS/target/deps-x86" x86_64 --fetch || lost "$no_source"
  say "building the x86_64 libraries Wine needs (about 10 minutes the first time)"
  tools/macos/build-deps.sh "$ALIAS/target/deps-x86"
fi

# 6. Wine. The ARM64 one with the changes in tools/macos/patches-arm64, built
# anew when they change. CrossOver Wine with the patches in tools/macos/patches
# and SDL2 for controllers: older installs get their server, ntdll, HID bus and
# mmdevapi rebuilt.
NEW_WINE=
if [[ $KIND == arm64 ]]; then
  # (One that is played with stays as it is: the new one is made beside it. One that lacks some of Apple's files alone is
  # copied for that, as a clone where the disk can.)
  if [[ -n $UPDATE ]] && ! wine_is_current "$WINE_DIR"; then
    NEW_WINE=1; WINE_DIR+=.new
  else
    rm -rf "${WINE_DIR:?}.new"
    if [[ -n $UPDATE ]] && ! has_apples "$WINE_DIR"; then
      cp -cR "$WINE_DIR" "$WINE_DIR.new" 2> /dev/null || { rm -rf "${WINE_DIR:?}.new"; cp -R "$WINE_DIR" "$WINE_DIR.new"; } || die copy "copying Wine failed. Check the free space on this disk and run ./setup.sh again"
      NEW_WINE=1; WINE_DIR+=.new
    fi
  fi
  if wine_is_current "$WINE_DIR"; then
    say "Wine already built"
  else
    say "building the ARM64 Wine (a few minutes)"
    DEPS="$ALIAS/target/deps-arm64" ZV_WINE_TO="${WINE_DIR:t}" tools/macos/build-wine-arm64.sh
  fi
elif [[ -x $WINE_DIR/bin/wine && "$(cat "$WINE_DIR/.victory-patches" 2> /dev/null)" == "$(tools/macos/build-crossover-wine.sh --stamp)" ]]; then
  say "Wine already built"
elif [[ -x $WINE_DIR/bin/wine ]]; then
  say "rebuilding Wine's server, ntdll, HID bus and mmdevapi (a few minutes)"
  crossover
else
  say "building CrossOver Wine (about 30 minutes the first time)"
  crossover
fi

# 7. D3DMetal from Apple's Game Porting Toolkit (step 2 found it).
if has_apples "$WINE_DIR"; then
  say "D3DMetal already added"
else
  say "adding D3DMetal from ${dmg:t}"
  open_toolkit
  # Into the ARM64 Wine only these: the rest of redist/lib is for a Wine under
  # Rosetta, and must not take the place of this one's own files. Each by another
  # name until it is whole, for a half would pass for all of it the next time.
  if [[ $KIND == arm64 ]]; then parts=($TRANSLATOR lib/external); else parts=(lib); fi
  for part in $parts; do
    if [[ $KIND == arm64 ]]; then
      rm -rf "${WINE_DIR:?}/$part.new"
      ditto "$inner/redist/$part" "$WINE_DIR/$part.new" && rm -rf "${WINE_DIR:?}/$part" && mv "$WINE_DIR/$part.new" "$WINE_DIR/$part" && continue
    else
      ditto "$inner/redist/$part" "$WINE_DIR/$part" && continue
    fi
    # A half-copied framework would make the next run skip this step, so remove
    # it if the copy fails.
    rm -rf "${WINE_DIR:?}/lib/external/D3DMetal.framework"
    die copy "copying D3DMetal into Wine failed. Check the free space on this disk and run ./setup.sh again"
  done
  close_toolkit
fi

# 8. VIctory itself, and the Metal bridge, without which the game does not start.
step 5 "Building VIctory"
if [[ $KIND == arm64 ]]; then say "building VIctory twice, as an x86_64 program and as ARM64 code"; else say "building VIctory"; fi
[[ -f victory.toml ]] || cp victory.example.toml victory.toml
# victory.sh owns the single release build: it sets VICTORY_HELPER_DXC when
# D3DMetal's DXC is there, and a separate build here without it would make
# victory-gpu's build.rs see the variable appear and rebuild and relink
# victory a second time. --version starts VIctory under Wine without reading
# victory.toml, whose example game_dir does not exist yet, so a fresh setup
# does not fail here. Stderr stays visible, and captured stdout is printed on
# failure so diagnostics from either Cargo or a custom Wine wrapper are kept.
starts() {
  local version_out
  print "(A line about syswow64\\\\rundll32.exe failing to start is expected: this Wine has no 32-bit half, and the game needs none.)"
  version_out=$(tools/macos/victory.sh --version) && return
  [[ -n "$version_out" ]] && print -r -- "$version_out" >&2
  die start "VIctory failed to build or start under Wine. Run tools/macos/victory.sh --version to see why"
}
# What takes its place at the end, in this order: lines of setup-place.sh.
place=()
[[ -z $NEW_WINE ]] || place+=("wine-arm64.new wine-arm64")
# Where the victory.exe to be tried is: the new one, if there is a new one.
typeset -A tried=(native "$ROOT/target" x86_64 "$ROOT/target")
# `build_program <x86_64|native> <its folder in target/> <what it is>`: in the folder of this setup, unless it is there and of these sources.
build_program() {
  if [[ $(program_state $2) == fresh ]]; then say "built already: VIctory as $3"; return; fi
  CARGO_TARGET_DIR="$STAGE" FORJAVI_BUILD_ONLY=1 FORJAVI_EXE=$1 tools/macos/victory.sh || die build "VIctory failed to build as $3. Its output above says why"
  [[ -s $STAGE/$2/release/victory.exe ]] || die build "no victory.exe was built in $STAGE/$2/release"
  # (victory.sh goes on without the unpacking helper; an old one must not stay beside a new victory.exe.)
  if [[ -f $STAGE/$2/release/victory-unpack-host ]]; then place+=("setup-build/$2/release/victory-unpack-host $2/release/victory-unpack-host")
  else place+=("- $2/release/victory-unpack-host"); fi
  # (The stamp is of the one before.)
  place+=("- $2/release/victory.exe.stamp" "setup-build/$2/release/victory.exe $2/release/victory.exe")
  tried[$1]="$STAGE"
}
# `build_bridge <arm64|x86_64>`: the one for the ARM64 Wine, or for the one under Rosetta 2.
build_bridge() {
  local bridge=metal-forja half=x86_64-unix arch=$1
  [[ $arch == x86_64 ]] || bridge=metal-arm64 half=aarch64-unix
  local there="$ROOT/target/$bridge"
  # (What a setup that did not come to its end left of one is not taken for this one's.)
  rm -rf "${there:?}.new"
  [[ ! -f $there/$half/victory_metal.so || ! -f $there/x86_64-windows/victory_metal.dll
     || -n "$(find tools/macos/metal-bridge*.sh tools/macos/gnullvm-cc.sh -newer "$there/$half/victory_metal.so" -print)" ]] || return 0
  say "building the Metal bridge"
  VICTORY_BRIDGE_ARCH=$arch sh tools/macos/metal-bridge.sh "$there.new" tools/macos/gnullvm-cc.sh || die build "the Metal bridge failed to build. Its output above says why"
  place+=("$bridge.new $bridge")
}
# `loads_bridge <wine> <metal-arm64|metal-forja>`: whether that Wine loads the bridge, the new one if there is a new one: without a
# part of it VIctory starts and says its version, and the game shows no picture (the first 0.6.0). The program that asks opens no
# window. It is given the path as the game is; from within the bridge's folder too, for a path that program cannot spell.
loads_bridge() {
  local there="$ROOT/target/$2" ask="$STAGE/bridge-check.exe" said
  [[ ! -e $there.new ]] || there+=.new
  mkdir -p "$STAGE"
  tools/macos/check-bridge.sh --build "$ask" || die build "the program that tries the Metal bridge failed to build. Its output above says why"
  said=$(WINEDEBUG=-all WINEDLLPATH="$there" "$1" "$ask" "Z:$(print -rn -- "$there/x86_64-windows/victory_metal.dll" | tr / '\\')") \
    || said=$(cd "$there" && WINEDEBUG=-all WINEDLLPATH="$there" "$1" "$ask" 'x86_64-windows\victory_metal.dll') || true
  [[ $said == *"bridge: loaded, with its unix library"* ]] || die start "the Metal bridge was built and does not load: the game would show no picture (${said:-nothing was said})"
}
if [[ $KIND == rosetta ]]; then
  # (In place, as ever: what is played from under Rosetta 2 alone has no copy beside it.)
  FORJAVI_BUILD_ONLY=1 tools/macos/victory.sh || die build "VIctory failed to build. Its output above says why"
  build_bridge x86_64
  step 6 "First start"
  starts
  WINEPREFIX="${WINEPREFIX:-$ROOT/target/wineprefix-play}" loads_bridge "${WINE:-$ROOT/target/wine-cx/bin/wine}" metal-forja
else
  export WINE="$ROOT/target/wine-arm64${NEW_WINE:+.new}/bin/wine"
  # (The run that is here uses this one too: a new one takes its place whole.)
  helper="$ROOT/target/dxc-d3dmetal"
  if [[ ! -x $helper || tools/macos/dxc-d3dmetal.sh -nt $helper ]]; then
    sh tools/macos/dxc-d3dmetal.sh "$helper.new" && mv -f "$helper.new" "$helper" || die build "the program that asks Apple's shader compiler failed to build. Its output above says why"
  fi
  build_program native $NATIVE "ARM64 code"
  build_program x86_64 $X86 "an x86_64 program"
  build_bridge arm64
  # The Wine under Rosetta 2, where it is here, runs the same x86_64 victory.exe: its bridge has to be of the same sources, or
  # forjavi-play.sh would call that way out of date.
  ROSETTAS="$ROOT/target/wine-cx"
  [[ -x $ROSETTAS/bin/wine && -d $ROSETTAS/lib/external/D3DMetal.framework ]] || ROSETTAS=
  [[ -z $ROSETTAS ]] || build_bridge x86_64

  # 9. The first start of all that takes a place, in a Wine folder made for it: neither a Wine nor a victory.exe that may not work opens the player's. Where
  # there is none yet for the ARM64 Wine this one becomes it. That folder is always whole, and by it forjavi-play.sh and ZverDVD
  # know that the ARM64 Wine is ready.
  step 6 "First start"
  say "making a Wine folder"
  NEW_PREFIX="$PREFIX_DIR.new"
  rm -rf "${NEW_PREFIX:?}"
  export WINEPREFIX="$NEW_PREFIX" FORJAVI_NO_BUILD=1
  trial="$NEW_PREFIX" server="${WINE:h}/wineserver"
  WINEDEBUG=-all ZV_NEW_PREFIX=1 "$WINE" wineboot --init \
    && WINEDEBUG=-all ZV_NEW_PREFIX=1 "$WINE" reg add 'HKLM\Software\Microsoft\Wow64\amd64' /ve /d libcrossarchitecture.dll /f > /dev/null \
    && "$server" -w || die start "the ARM64 Wine could not make its folder"
  of_this_wine "$NEW_PREFIX" || die start "the ARM64 Wine's new folder does not name Apple's translator"
  # (The x86_64 one is what plays with the mouse here.)
  for one in native x86_64; do CARGO_TARGET_DIR="$tried[$one]" FORJAVI_EXE=$one starts; done
  loads_bridge "$WINE" metal-arm64
  # (Its server writes the folder's registry as it ends, and must be gone before the folder is renamed.)
  "$server" -k 2> /dev/null || true; "$server" -w || die start "Wine did not end"; server=
  # What is new for the Wine under Rosetta 2, in that Wine. If it cannot make a folder of its own, nobody plays in it, and that is
  # no reason against the ARM64 one.
  if [[ -n $ROSETTAS && ( $tried[x86_64] == $STAGE || -e $ROOT/target/metal-forja.new ) ]]; then
    say "trying the Wine under Rosetta 2 as well"
    trial="$STAGE/wineprefix-play.new"
    rm -rf "${trial:?}"; mkdir -p "$STAGE"
    export WINEPREFIX="$trial" WINE="$ROSETTAS/bin/wine" WINEDLLOVERRIDES=winemac.drv=
    server="$ROSETTAS/bin/wineserver"
    if WINEDEBUG=-all "$WINE" wineboot --init; then
      CARGO_TARGET_DIR="$tried[x86_64]" FORJAVI_EXE=x86_64 starts
      loads_bridge "$WINE" metal-forja
    else
      say "the Wine under Rosetta 2 does not start here: what is new for it was not tried"
    fi
    "$server" -k 2> /dev/null || true; "$server" -w || true; server=
  fi
  [[ -e $PREFIX_DIR ]] || place+=("wineprefix-arm64.new wineprefix-arm64")
fi

# 10. All of it into its place. From here on a stop has to wait; after a kill whoever comes next goes on with it.
if (( ${#place} )); then
  # (The game may have been started since, from a Terminal.)
  ! game_runs || die running "the game is running: close it first"
  trap '' TERM INT HUP
  print -rl -- $place > "$ROOT/target/setup-place.new"
  mv -f "$ROOT/target/setup-place.new" "$ROOT/target/setup-place"
  put_in_place || case $? in
    3) die running "the game is running: what was built takes its place at the next start" ;;
    *) die build "what was built could not be put in its place (see above); what was here before is as it was. Run ./setup.sh again" ;;
  esac
fi
# (The trial's folder, where the player has one; and what was built for this.)
[[ $KIND == rosetta ]] || rm -rf "${PREFIX_DIR:?}.new"
rm -rf "${STAGE:?}"

[[ -z $APP ]] || { print READY; exit 0; }
print
print -P "%F{green}Setup finished.%f"
print "Run it again after every update. Start"
print " your own copy of the game, its executable named as Wine sees it (Z: and the Mac path, with backslashes):"
print -r -- "  VICTORY_METAL_CACHE=\"\$HOME/zverdvd-cache\" tools/macos/forjavi-play.sh zverdvd 'Z:\\path\\to\\the\\game.exe'"
if (( MACOS >= 27 )) && [[ $KIND == rosetta && -x $ROOT/target/wine-arm64/bin/wine ]]; then print "(with FORJAVI_WINE=rosetta before it: the ARM64 Wine is here too, and is taken else)"; fi
if [[ $KIND == arm64 && -d $ROOT/target/wineprefix-play/drive_c ]]; then print "The ARM64 Wine has a folder of its own. If you have saved games in the one before, the start says where they are and how to play on with them."; fi
print "The first start translates shaders for several minutes. More in docs/USAGE.md."
