#!/bin/bash
# Packs the ready-made engine that ZverDVD's Setup installs (tools/macos/install-engine.sh), for whoever publishes it:
#   tools/macos/package-engine.sh --wine arm64|rosetta --version <x.y.z> --from <built checkout>
#       --wine-from <Wine folder> --wine-source <folder or archive> --apple <a toolkit's redist/lib> --out <folder>
# --from: a checkout with victory.exe (with the ARM64 Wine both, the native one and the x86-64 one: forjavi-play.sh says when
#   which runs), victory-unpack-host beside each (tools/macos/victory.sh puts it there) and the bridge in its
#   target folder, built from its own commit with nothing uncommitted (ZV_REBUILD=1 leaves the stamps that say so). --wine-from: the Wine as it runs here.
# --wine-source: what that Wine was built from: for arm64 the git tree whose first commit is Wine as published and each later one
#   a change; for rosetta the folder with crossover-sources-*.tar.gz. --apple is only compared with: nothing of it goes in.
#   (The folder with external/, or external/ itself.)
# --program <file>: the title's program. --check-shaders <command>: looks for the words of the title's shaders in the folders and files
#   it is given, and ends with 0 only if it did look and found none (ours is not in the repository). These too are
#   only compared with: our own source must not hold their bytes (tools/macos/check-sources.py).
# --loader-source <folder>: for arm64, the sources of the signed loader (the two archives named below, from its project's GitHub).
# --start4k <start4k.c>, --deps <folder>: more sources to go along (the ARM64 Wine's starter; the archives of its libraries).
# Makes in --out, one Wine an archive, so that a player downloads only the one for their Mac:
#   ZverDVD-engine-<version>-<wine>.tar.xz and .sha256, and ZverDVD-engine-<version>-<wine>-sources.tar.xz and .sha256: Wine's and
#   its libraries' sources with our changes (LGPL-2.1-or-later: they have to be offered beside it) and ours (GPL).
# Everything is copied first, never changed where it is. The copy loses the debug data and this Mac's paths; then
# tools/macos/check-engine.py looks through every file, tools/macos/check-bridge.sh has its Wine load the Metal bridge, and nothing is packed if one of Apple's or Microsoft's, a player's or
# this Mac's name is left. It sends nothing anywhere. After WinMac's tools/macos/package-engine.sh (GPL-3.0-or-later).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
wine='' version='' from='' winefrom='' source='' apple='' out='' start4k='' deps='' program='' shadercheck='' loadersource=''
while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || { sed -n '2,5p' "$0" >&2; exit 2; }
    case $1 in
        --wine) wine=$2 ;; --version) version=$2 ;; --from) from=$2 ;; --wine-from) winefrom=$2 ;;
        --wine-source) source=$2 ;; --apple) apple=$2 ;; --out) out=$2 ;; --start4k) start4k=$2 ;; --deps) deps=$2 ;;
        --program) program=$2 ;; --check-shaders) shadercheck=$2 ;; --loader-source) loadersource=$2 ;;
        *) sed -n '2,5p' "$0" >&2; exit 2 ;;
    esac
    shift 2
done
fail() { echo "package-engine: $*" >&2; exit 1; }
for v in wine version from winefrom source apple out; do [ -n "${!v}" ] || { sed -n '2,5p' "$0" >&2; exit 2; }; done
case $wine in
    arm64) folder=wine-arm64 bridge=metal-arm64 half=aarch64-unix win=aarch64-windows builds="arm64ec x86_64" ;;
    rosetta) folder=wine-cx bridge=metal-forja half=x86_64-unix win=x86_64-windows builds=x86_64 ;;
    *) fail "--wine: arm64 or rosetta" ;;
esac
[ -f "$program" ] && [ -x "$shadercheck" ] || fail "--program and --check-shaders: the title's program, and what compares our sources with its shaders"
# The loader's: MetalSharp Wine's tag v16.0 (d7ab99021954bc5ba182f3b1f366b06aa4139c8f) and the Wine it names (src/wine).
loader_sums='62a3cf32f0f823a1dfcfc9caecf9d52da7fa314a4d81d57fbe7d540328fbb64c  metalsharp-wine-v16.0-d7ab9902.tar.gz
8a2933f4affdc645fff314b96114a0161e6fc2a021fbdd894063228e5f0f1640  metalsharp-wine-src-wine-00e93fb8.tar.gz'
[ "$wine" != arm64 ] || (cd "$loadersource" 2>/dev/null && printf '%s\n' "$loader_sums" | shasum -a 256 -c - >/dev/null 2>&1) || fail "--loader-source: not the sources of the signed loader"
[[ $version =~ ^[0-9]+(\.[0-9]+)+$ ]] || fail "--version: numbers and points"
for v in from winefrom source apple; do [ -d "${!v}" ] || fail "no folder ${!v}"; printf -v $v %s "$(cd "${!v}" && pwd -P)"; done
external=$apple/external; [ -d "$external" ] || external=$apple
[ -d "$external/D3DMetal.framework" ] || fail "$apple is no redist/lib of a toolkit (no D3DMetal.framework)"
if [ $wine = arm64 ]; then [ -d "$external/CrossArchitecture.framework" ] || fail "$apple is too old a toolkit: no CrossArchitecture.framework to compare with"; fi
name=ZverDVD-engine-$version-$wine
mkdir -p "$out"; out=$(cd "$out" && pwd -P)
for f in "$out/$name.tar.xz" "$out/$name-sources.tar.xz"; do [ ! -e "$f" ] || fail "$f is there already: move it aside first"; done
[ "$(df -Pk "$out" | awk 'NR == 2 {print int($4 / 1048576)}')" -ge 10 ] || fail "less than 10 GB free in $out"

# 1. What is packed is what this commit builds.
target=$from/target
# `at <build>`: the folder of that victory.exe, in the checkout and in the engine.
at() { case $1 in arm64ec) echo target/arm64ec-pc-windows-msvc/release ;; x86_64) echo target/x86_64-pc-windows-gnullvm/release ;; esac; }
programs=()
for b in $builds; do programs+=("$(at "$b")/victory.exe" "$(at "$b")/victory-unpack-host"); done
dll=target/$bridge/x86_64-windows/victory_metal.dll
so=target/$bridge/$half/victory_metal.so
# (The ARM64 Wine looks for the stub in its own folder too: without that copy it loads the bridge without its Mac side.)
bridges=("$dll" "$so"); [ $wine = rosetta ] || bridges+=("target/$bridge/$win/victory_metal.dll")
for f in "${programs[@]}" "${bridges[@]}"; do [ -f "$from/$f" ] || fail "no $from/$f: build it first (ZV_REBUILD=1)"; done
for b in $builds; do
    is=$(python3 -I "$here/check-engine.py" "$from/$(at "$b")/victory.exe" --kind) || true
    [ "$is" = "$b" ] || fail "$from/$(at "$b")/victory.exe is ${is:-no program for Windows}, not $b"
done
commit=$(git -C "$from" rev-parse HEAD) || fail "$from is no checkout"
[ -z "$(git -C "$from" status --porcelain --untracked-files=no)" ] || fail "$from has uncommitted changes"
built() { # built <what> <stamp> <sources...>
    local what=$1 stamp=$2 of; shift 2
    [ -f "$stamp" ] || fail "$what has no stamp: what it was built from is unknown (build it with ZV_REBUILD=1)"
    of=$(sed -n 's/^commit=//p' "$stamp")
    [ "$(sed -n 's/^tree=//p' "$stamp")" = clean ] || fail "$what was built from uncommitted sources"
    git -C "$from" cat-file -e "$of^{commit}" 2>/dev/null && git -C "$from" diff --quiet "$of" HEAD -- "$@" || fail "$what was built from other sources than $commit has"
}
for b in $builds; do
    if [ "$b" = arm64ec ]; then more=(.cargo/config.toml 'tools/macos/arm64ec-*'); else more=(); fi
    built "victory.exe ($b)" "$from/$(at "$b")/victory.exe.stamp" ${more[@]+"${more[@]}"} crates apps Cargo.toml Cargo.lock ':(exclude,glob)crates/*/examples/**'
done
built "the bridge" "$target/$bridge/build.stamp" 'tools/macos/metal-bridge*.sh' tools/macos/gnullvm-cc.sh
[ -x "$winefrom/bin/wine" ] && [ -x "$winefrom/bin/wineserver" ] && [ -d "$winefrom/lib/wine/$half" ] || fail "no Wine of that kind in $winefrom"
# And that Wine is the one the source given makes.
if [ $wine = arm64 ]; then
    of=$(sed -nE 's/.*исходники ([0-9a-f]{7,40}).*/\1/p' "$winefrom/ISTOCHNIK" 2>/dev/null || true)
    [ -n "$of" ] && [ "$(git -C "$source" rev-parse "$of^{commit}" 2>/dev/null)" = "$(git -C "$source" rev-parse HEAD)" ] || fail "$winefrom was built from ${of:-an unknown commit}, not from what $source has now"
else
    [ -s "$winefrom/.victory-patches" ] && [ "$(cat "$winefrom/.victory-patches")" = "$(env -u VICTORY_WINE_XBOX_BLE zsh "$from/tools/macos/build-crossover-wine.sh" --stamp)" ] || fail "$winefrom was built with other patches than $from has"
fi

work=$(mktemp -d "$out/.package.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
e=$work/engine
mkdir -p "$e/tools/macos/zverdvd" "$e/target/engine" "$e/target/$folder/bin" "$e/target/$folder/lib/wine"

# 2. The scripts and lists a start reads, as the commit has them, by name.
echo "collecting"
for f in forjavi-play.sh victory.sh game-app.sh stuck-exit.sh cpu-load.py profile-zverdvd.txt profile-zverdvd_eco.txt checked-programs.txt zverdvd/flags.json zverdvd/play-now.txt zverdvd/quality.txt zverdvd/speed.txt zverdvd/about.json; do
    git -C "$from" show "HEAD:tools/macos/$f" > "$e/tools/macos/$f" || fail "the commit has no tools/macos/$f"
done
mkdir "$e/tools/macos/pads"
for f in $(git -C "$from" ls-tree --name-only HEAD tools/macos/pads/); do git -C "$from" show "HEAD:$f" > "$e/$f"; done
chmod +x "$e"/tools/macos/*.sh
for f in LICENSE NOTICE.txt; do git -C "$from" show "HEAD:$f" > "$e/$f"; done
for f in "${programs[@]}" "${bridges[@]}"; do mkdir -p "$e/$(dirname "$f")"; cp "$from/$f" "$e/$f"; done
# What asks whether Wine loads the bridge, here and on the player's Mac (install-engine.sh).
ask=target/engine/bridge-check.exe
"$here/check-bridge.sh" --build "$e/$ask" || fail "the program that asks for the bridge was not made"

# 3. Wine, without what only builds programs, and without what comes from Apple's toolkit.
w=$e/target/$folder
cp "$winefrom/bin/wineserver" "$w/bin/"
# (Left out while it is copied, so nothing has to be deleted afterwards. install-engine.sh puts the player's own there.)
python3 -I "$here/check-engine.py" "$winefrom/lib/wine" --list-apple > "$work/apples" || fail "Apple's files could not be told"
echo "left out, Apple's: $(tr '\n' ' ' < "$work/apples")"
if [ $wine = arm64 ]; then skip='x86_64-*'; else skip='aarch64-*'; fi
rsync -a --exclude-from="$work/apples" --exclude="$skip" --exclude='*.a' --exclude='wine.unsigned' "$winefrom/lib/wine/" "$w/lib/wine/"
rsync -a --exclude=man "$winefrom/share/" "$w/share/"
if [ $wine = arm64 ]; then
    mkdir "$w/lib/aarch64"; cp "$winefrom"/lib/aarch64/*.dylib "$w/lib/aarch64/"
    cp "$winefrom/bin/start4k" "$w/bin/"
    # The start of the ARM64 Wine (docs/macos.md): the signed loader, with 4 KiB pages.
    git -C "$from" show HEAD:tools/macos/wine-arm64.sh > "$w/bin/wine" || fail "the commit has no tools/macos/wine-arm64.sh"
    chmod +x "$w/bin/wine"
else
    cp "$winefrom/bin/wine" "$w/bin/"; cp "$winefrom"/lib/*.dylib "$w/lib/"
fi

# Before a file is stripped and signed anew, for after it nothing but its name says that it is Apple's.
python3 -I "$here/check-engine.py" "$e" --only-apple --apple "$apple" || fail "a file of Apple's was about to go in"

# 4. The debug data and this Mac's paths go; the libraries find each other wherever the folder is.
echo "cleaning the copy"
strip=$(command -v llvm-strip || echo "$(brew --prefix 2>/dev/null)/opt/llvm/bin/llvm-strip")
[ -x "$strip" ] || fail "no llvm-strip: brew install llvm"
# (Only of the Wine under Rosetta, 600 MB of it: whether the ARM64 one's files, of two kinds of code in one, stand it is not known.)
[ $wine = arm64 ] || find "$w/lib/wine/$win" -type f \( -name '*.dll' -o -name '*.exe' -o -name '*.drv' -o -name '*.sys' -o -name '*.ocx' -o -name '*.cpl' -o -name '*.acm' \) -print0 | xargs -0 -n 20 -P 4 "$strip" --strip-debug
find "$w/lib" -name '*.dylib' -type f -print0 | while IFS= read -r -d '' lib; do
    install_name_tool -id "@rpath/${lib##*/}" "$lib" 2>/dev/null
    { otool -L "$lib" | awk 'NR > 1 {print $1}' | grep "^$HOME/" || true; } | while IFS= read -r ref; do
        install_name_tool -change "$ref" "@loader_path/${ref##*/}" "$lib" 2>/dev/null
    done
done
# The folders things were built in are compiled into them, and Wine needs its own: it works out where its libraries are from how
# its bin and lib folders lie to each other. So only the front, this Mac's home folder, is replaced, at the same length.
# The signed loader is left alone: it is someone else's signature, and it works by it.
python3 -I - "$e" "$HOME" <<'P'
import os, subprocess, sys
top, home = sys.argv[1], sys.argv[2].rstrip('/')
other = '/zverdvd'.ljust(len(home), '_')[:len(home)]
pairs = [(a.encode(c), b.encode(c)) for a, b in ((home, other), (home.replace('/', '\\'), other.replace('/', '\\'))) for c in ('utf-8', 'utf-16-le')]
assert all(len(a) == len(b) for a, b in pairs)
for folder, folders, names in os.walk(top):
    folders[:] = [f for f in folders if f != 'wine.app']
    for name in names:
        path = os.path.join(folder, name)
        if os.path.islink(path):
            continue
        with open(path, 'rb') as f:
            data = f.read()
        mach = data[:4] in (b'\xcf\xfa\xed\xfe', b'\xca\xfe\xba\xbe')
        if mach:
            subprocess.run(['strip', '-S', path], check=True, stderr=subprocess.DEVNULL)
            with open(path, 'rb') as f:
                data = f.read()
        new = data
        for a, b in pairs:
            new = new.replace(a, b)
        if new != data:
            mode = os.stat(path).st_mode
            with open(path, 'wb') as f:
                f.write(new)
            os.chmod(path, mode)
        if mach:
            subprocess.run(['codesign', '-f', '-s', '-', path], check=True, stderr=subprocess.DEVNULL)
P
if [ $wine = arm64 ]; then
    app=lib/wine/aarch64-unix/wine.app
    diff -r "$winefrom/$app" "$w/$app" >/dev/null && codesign --verify --strict "$w/$app" || fail "the signed loader is not as it came"
fi

# 5. The sources that have to be offered with it.
echo "collecting the sources"
s=$work/$name-sources
mkdir -p "$s/wine" "$s/libraries"
mkdir "$s/zverdvd"
git -C "$from" archive --format=tar "$commit" | tar -xf - -C "$s/zverdvd"
if [ $wine = arm64 ]; then
    [ -z "$(git -C "$source" status --porcelain)" ] || fail "$source has changes that are not committed: they would be missing from its sources"
    first=$(git -C "$source" rev-list --max-parents=0 HEAD)
    mkdir "$s/wine/source" "$s/wine/changes"
    git -C "$source" archive --format=tar HEAD | tar -xf - -C "$s/wine/source"
    n=0
    for c in $(git -C "$source" rev-list --reverse "$first..HEAD"); do
        n=$((n + 1))
        # (The words and the change; who made the commit on this Mac is nobody's business.)
        { git -C "$source" log -1 --format='%B' "$c" | sed -E '/^(Co-Authored-By|Claude-Session):/d'; echo ---; git -C "$source" diff "$c^" "$c"; } > "$s/wine/changes/$(printf %02d $n).patch"
    done
    [ "$n" -gt 0 ] || fail "$source has no change over Wine as published: is it the right tree?"
    kind="Wine $(sed 's/^Wine version //' "$source/VERSION") with $n changes: wine/source is the whole of what it was built from, wine/changes each change by itself.
Its start program, target/$folder/lib/wine/aarch64-unix/wine.app, is not built from that: it is Wine's own loader as MetalSharp
Wine 16.0 has it, signed by that project and unchanged, for macOS gives Apple's translator only to a loader so signed. It is under
the LGPL, version 2.1 or later, as Wine is. From https://github.com/metalsharp/MetalSharp-Wine/releases/tag/v16.0; wine/loader has
the sources that tag names for it: their Wine (12.0-rc1 with their changes) and their build scripts (AGPL-3.0)"
    # (The commit's, unless another is named.)
    if [ -n "$start4k" ]; then cp "$start4k" "$s/wine/start4k.c"; else git -C "$from" show HEAD:tools/macos/start4k.c > "$s/wine/start4k.c"; fi || fail "--start4k: the source of bin/start4k has to go along"
    mkdir "$s/wine/loader"; for f in $(printf '%s\n' "$loader_sums" | awk '{print $2}'); do cp "$loadersource/$f" "$s/wine/loader/"; done
    licence=$source/COPYING.LIB
else
    tar=$(ls "$source"/crossover-sources-*.tar.gz 2>/dev/null | head -1)
    [ -f "$tar" ] || fail "no crossover-sources-*.tar.gz in $source"
    cp -c "$tar" "$s/wine/" 2>/dev/null || cp "$tar" "$s/wine/"
    kind="CodeWeavers' CrossOver Wine, $(basename "$tar"), with the changes in zverdvd/tools/macos/patches, built by zverdvd/tools/macos/build-crossover-wine.sh"
    licence=$work/COPYING.LIB
    tar -xOf "$tar" sources/wine/COPYING.LIB > "$licence" || fail "no COPYING.LIB in $tar"
fi
[ -d "$deps" ] || fail "--deps: the folder with the archives of the libraries beside Wine"
# (Each library that is in the engine, by the name of its archive.)
if [ $wine = arm64 ]; then libs="freetype SDL2"; else libs="freetype SDL2 gmp nettle gnutls"; fi
for l in $libs; do
    found=
    for f in "$deps/$l"-*.tar.*; do [ ! -f "$f" ] || { cp "$f" "$s/libraries/"; found=1; }; done
    [ -n "$found" ] || fail "no source of $l in $deps"
done
cp "$licence" "$e/WINE-LICENSE.txt"
# (What mingw-w64 asks of whoever gives away a program built with it: that its notices go along.)
git -C "$from" show HEAD:tools/macos/licences/MinGW-w64-runtime.txt > "$e/MINGW-W64-LICENSE.txt" || fail "the commit has no notices of mingw-w64's"
# (And the Rust packages' licences ask the same.)
git -C "$from" show HEAD:tools/macos/licences/Rust-packages.txt > "$e/RUST-LICENSES.txt" || fail "the commit has no licences of the Rust packages"
cat > "$e/SOURCES.txt" <<T
ZverDVD's engine $version ($wine), built from commit $commit. ZverDVD is under the GPL, version 3 or later (LICENSE);
whose work is in it beside our own is in NOTICE.txt. Start-up code and libraries of mingw-w64 are in its programs for Windows:
their notices are in MINGW-W64-LICENSE.txt. The Rust packages in them, and their licences: RUST-LICENSES.txt.

Wine (target/$folder) is under the LGPL, version 2.1 or later (WINE-LICENSE.txt). It is $kind.
The libraries beside it: $libs. FreeType is used under the FreeType Licence: portions of this software are copyright
The FreeType Project (www.freetype.org). All rights reserved.
All these sources are in $name-sources.tar.xz, offered at the same place as this engine. You may put a Wine and libraries of
your own in place of these.

Apple's files are not in here. tools/macos/install-engine.sh takes them from the player's own Game Porting Toolkit.
T
cp "$e/SOURCES.txt" "$e/LICENSE" "$e/NOTICE.txt" "$e/MINGW-W64-LICENSE.txt" "$e/RUST-LICENSES.txt" "$s/"

# 6. What it is, for the installer and for each start.
python3 -I - "$e" "$version" "$commit" "$wine" "${builds// /,}" "$s/zverdvd" "${programs[@]}" "${bridges[@]}" "$ask" <<'P'
import hashlib, json, os, sys
top, version, commit, wine, build, sources, *files = sys.argv[1:]
knows = [word for word, source in (('hdr', 'crates/victory-gpu/src/hdr.rs'), ('mouse', 'crates/victory-hle/src/full/mod.rs'))
         if os.path.exists(os.path.join(sources, source))]
listed = [{'path': f, 'sha256': hashlib.sha256(open(os.path.join(top, f), 'rb').read()).hexdigest()} for f in files]
with open(os.path.join(top, 'target/engine/engine.json'), 'w') as f:
    json.dump({'format': 1, 'version': version, 'commit': commit, 'wine': wine, 'build': build, 'knows': knows, 'files': listed}, f, indent=1)
    f.write('\n')
P

# 7. Every file is looked through; then both are packed, and what was packed is looked through again.
python3 -I "$here/check-engine.py" "$e" --apple "$apple"
ours=("$s/zverdvd")
for f in "$s/wine/changes" "$s/wine/start4k.c"; do [ ! -e "$f" ] || ours+=("$f"); done
python3 -I "$here/check-sources.py" "${ours[@]}" --program "$program" || fail "our sources may not be given away like this"
CHECK_SOURCES=$here/check-sources.py "$shadercheck" "${ours[@]}" || fail "words of the title's shaders are in our sources, or it was not looked for"
python3 -I "$here/check-engine.py" "$s" --only-paths || fail "this Mac's paths are in the sources"
echo "packing"
pack() { # pack <folder in work> <name>
    tar -C "$work" --no-mac-metadata --uid 0 --gid 0 --uname root --gname wheel -cJf "$work/$2.tar.xz" --options xz:compression-level=6,xz:threads=0 "$1"
    (cd "$work" && shasum -a 256 "$2.tar.xz" > "$2.tar.xz.sha256")
}
pack engine "$name"
pack "$name-sources" "$name-sources"
mkdir "$work/again" && tar -xf "$work/$name.tar.xz" -C "$work/again"
python3 -I "$here/check-engine.py" "$work/again/engine" --apple "$apple"
# What was packed is started: a file of the bridge that is missing is seen by nothing else before the game shows no picture.
"$here/check-bridge.sh" "$work/again/engine" --apple-from "$winefrom" || fail "the engine as packed does not load the Metal bridge"
# (The archives as they are given away: what is packed in them, and the names of whoever packed it.)
mkdir "$work/packed" && ln "$work/$name.tar.xz" "$work/$name-sources.tar.xz" "$work/packed/"
python3 -I "$here/check-engine.py" "$work/packed" --only-paths || fail "this Mac's paths are in what was packed"
for f in "$name" "$name-sources"; do mv "$work/$f.tar.xz" "$work/$f.tar.xz.sha256" "$out/"; done
echo "to download: $(du -h "$out/$name.tar.xz" | cut -f1); installed, without Apple's files: $(du -sh "$e" | cut -f1); its sources: $(du -h "$out/$name-sources.tar.xz" | cut -f1)"
echo "in $out: $name.tar.xz, $name-sources.tar.xz, each with its .sha256. Nothing was sent anywhere."
