#!/bin/zsh
# Builds the ARM64 Wine for macOS 27 and newer into target/wine-arm64: Wine 11.23 as WineHQ published it, with the changes in
# tools/macos/patches-arm64 (each names its author and licence). Apple's CrossArchitecture runs the x86-64 code in it.
#
#   DEPS=<prefix with arm64 FreeType and SDL2> tools/macos/build-wine-arm64.sh
#   tools/macos/build-wine-arm64.sh --fetch     only gets and checks what it is made from (exit 3: it is not to be had)
#   ZV_WINE_TO=<name> puts it into target/<name> instead: setup.sh makes a new one beside the one that is played with.
#   tools/macos/build-wine-arm64.sh --stamp     prints what setup.sh compares with target/wine-arm64/.victory-patches
#
# DEPS: as `tools/macos/build-deps.sh <prefix> arm64` builds it. What it does not add is Apple's: setup.sh takes D3DMetal and
# the translator from the player's own Game Porting Toolkit.
#
# One part is not built here: Wine's start program (wine.app). macOS gives Apple's translator only to a program that Apple
# allowed it by a signature and a profile, which nobody can make for themselves. MetalSharp Wine publishes one, signed and
# notarized: Wine's own loader, LGPL-2.1-or-later. Its six files (4 MB) are taken out of the release's archive (1.6 GB) by range
# requests (curl's; Python only reads the archive's list), some 10 MB in all, compared with the sums below, and left as they are. ZV_WINE_LOADER=<folder that has wine.app>
# takes them from there instead, compared all the same.
#
# After HybridMac's tools/macos/build-wine-arm64.sh (bobaknabe, GPL-3.0-or-later): the list of parts and the configure line;
# and WinMac's tools/macos/fetch-arm64-loader.sh (sahib453 and others, GPL-3.0-or-later): the start program out of the archive.
set -eu
VERSION=11.23
SOURCE="wine-$VERSION.tar.xz"
SOURCE_SUM=b3eeee8837383b3eefb65e5b95851a2568d1dc54702cb100207dd0082b1a227f
SOURCE_AT="https://dl.winehq.org/wine/source/11.x/$SOURCE"
LOADER_AT=https://github.com/metalsharp/MetalSharp-Wine/releases/download/v16.0/MetalSharp-Wine-16.0-arm64.zip
LOADER_IN=MetalSharp-Wine.app/Contents/lib/wine/aarch64-unix/wine.app/
LOADER_TEAM=TQK8H7V7RP
LOADER_SUMS='c704ccf29a81dce8a3e4cc061868a4e35d3610969d69c1a283abf62b50eaef0c  Contents/_CodeSignature/CodeResources
033cb4f242f1326191ab10522f0e1de3c545b42122b196cc77908d96a5f52dd5  Contents/embedded.provisionprofile
53bbeb823e08344351143e2a35d034ec75b131739fc97c9b0c162f4e4ffe8191  Contents/Info.plist
54c2fb2d1f40400f73ce79fe9da3dd37c59df0ecb1992c07078b377adc7a7a66  Contents/MacOS/wine
73de7669edbb7a26c54e6cec477d9d662976f3d9536437fc694b71095197e385  Contents/Resources/Assets.car
4dd2c490c2208c80fafe1143f62042e96794cbae3296ca44adb378999ad1861f  Contents/Resources/MetalSharp-Wine.icns'

HERE="${0:A:h}"
ROOT="${HERE:h:h}"
PATCHES=("$HERE"/patches-arm64/*.patch(N))
(( ${#PATCHES} )) || { echo "no changes in tools/macos/patches-arm64" >&2; exit 1; }
# (The number: one more whenever the parts or the configure line below change.)
stamp() { { cat "${PATCHES[@]}" "$HERE/start4k.c" "$HERE/wine-arm64.sh"; print -r -- "$SOURCE_SUM $LOADER_SUMS 1"; } | shasum -a 256 | cut -c1-64; }
case "${1-}" in
  --stamp) stamp; exit 0 ;;
  --fetch|'') ;;
  *) echo "usage: DEPS=<prefix> tools/macos/build-wine-arm64.sh [--fetch|--stamp]" >&2; exit 2 ;;
esac

# Wine's build splits what it is given at spaces: a link without any, as in build-crossover-wine.sh.
ALIAS="$HOME/Library/Caches/victory-macos"
mkdir -p "$ALIAS" "$ROOT/target"
ln -sfn "$ROOT/target" "$ALIAS/target"
GOT="$ALIAS/target/deps-src"
WORK="$ALIAS/target/wine-arm64-build"
DEST="$ALIAS/target/${ZV_WINE_TO:-wine-arm64}"
BREW="${HOMEBREW_PREFIX:-/opt/homebrew}"
mkdir -p "$GOT"

# ---- what it is made from ----
source_is_good() { [[ -f $GOT/$SOURCE ]] && echo "$SOURCE_SUM  $GOT/$SOURCE" | shasum -a 256 -c --quiet 2> /dev/null; }
# The published start program, unchanged: these six files and no other, a valid signature, and that project's.
loader_is_good() {
  [[ -x $1/Contents/MacOS/wine ]] || return 1
  [[ "$(cd "$1" && find . -type f -o -type l | wc -l | tr -d ' ')" == 6 ]] || return 1
  (cd "$1" && print -r -- "$LOADER_SUMS" | shasum -a 256 -c - > /dev/null 2>&1) || return 1
  codesign --verify --deep --strict "$1" 2> /dev/null || return 1
  codesign -dv "$1" 2>&1 | grep -x "TeamIdentifier=$LOADER_TEAM" > /dev/null
}
LOADER="$GOT/metalsharp-wine-16.0/wine.app"
if [[ -n ${ZV_WINE_LOADER:-} ]]; then
  LOADER="${ZV_WINE_LOADER:A}/wine.app"
  loader_is_good "$LOADER" || { echo "ZV_WINE_LOADER: $LOADER is not the published start program" >&2; exit 3; }
fi

if ! source_is_good; then
  echo "downloading $SOURCE (45 MB)"
  # (Under a name of its own until it is known to be the right one; what is left of a download cut off is written over.)
  curl -q -fL --proto '=https' --proto-redir '=https' --retry 5 --retry-all-errors --connect-timeout 20 -o "$GOT/$SOURCE.part" "$SOURCE_AT" ||
    { echo "$SOURCE could not be downloaded from $SOURCE_AT" >&2; exit 3; }
  mv -f "$GOT/$SOURCE.part" "$GOT/$SOURCE"
  source_is_good || { echo "$SOURCE from $SOURCE_AT is not the file this was made for (another SHA-256)" >&2; exit 3; }
fi

if ! loader_is_good "$LOADER"; then
  echo "downloading Wine's signed start program (some 10 MB out of MetalSharp Wine 16.0)"
  new="$(mktemp -d "$GOT/loader.XXXXXX")"
  trap 'rm -rf "${new:?}"' EXIT
  print -r -- "$LOADER_SUMS" | cut -c67- > "$new/names"
  python3 -I - "$LOADER_AT" "$LOADER_IN" "$new" <<'PY' || { echo "the start program could not be had from $LOADER_AT" >&2; exit 3; }
import io, os, subprocess, sys, zipfile
address, inside, out = sys.argv[1:4]
piece = os.path.join(out, 'piece')

class Remote(io.RawIOBase):
    """A file on a server, of which only what is read is loaded. By macOS's curl: a Python of its own (python.org's) may know no
    certificates, and Xcode's may not reach the server."""
    def __init__(self):
        self.at, self.size = 0, 1
        self.size = int(self.ask(0, 0)[1].rpartition('/')[2])
    def ask(self, first, last):
        n = last - first + 1
        # (--max-filesize: from a server that does not send parts all of the archive would come. Into a file, not a pipe: a
        # second attempt writes over the first.)
        done = subprocess.run(['/usr/bin/curl', '-q', '-fsSL', '--proto', '=https', '--proto-redir', '=https', '--retry', '5',
            '--retry-all-errors', '--connect-timeout', '20', '--speed-limit', '1000', '--speed-time', '30', '--max-filesize', str(n),
            '-r', '%d-%d' % (first, last), '-o', piece, '-w', '%{http_code} %header{content-range}', address], stdout=subprocess.PIPE, text=True)
        if done.returncode:
            sys.exit('curl could not load bytes %d to %d (%d)' % (first, last, done.returncode))
        code, _, span = done.stdout.partition(' ')
        with open(piece, 'rb') as f:
            data = f.read()
        if code != '206' or len(data) != n or not span.startswith('bytes %d-%d/' % (first, last)):
            sys.exit('the server does not send the parts of the file it is asked for')
        return data, span
    def readable(self): return True
    def seekable(self): return True
    def tell(self): return self.at
    def seek(self, to, whence=0):
        self.at = max(0, to + (0, self.at, self.size)[whence])
        return self.at
    def readinto(self, into):
        n = min(len(into), self.size - self.at)
        if n <= 0:
            return 0
        into[:n] = self.ask(self.at, self.at + n - 1)[0]
        self.at += n
        return n

try:
    archive = zipfile.ZipFile(io.BufferedReader(Remote(), 1 << 20))
    with open(os.path.join(out, 'names')) as names:
        for name in names.read().split('\n'):   # our own names, never one the archive brings
            if name:
                path = os.path.join(out, 'wine.app', name)
                os.makedirs(os.path.dirname(path), exist_ok=True)
                with open(path, 'wb') as f:
                    f.write(archive.read(inside + name))
                os.chmod(path, 0o755 if name == 'Contents/MacOS/wine' else 0o644)
except (zipfile.BadZipFile, KeyError, EOFError, ValueError) as e:
    sys.exit('it is another archive than expected: %s' % e)
PY
  loader_is_good "$new/wine.app" || { echo "the start program from $LOADER_AT is not the one this was made for" >&2; exit 3; }
  mkdir -p "${LOADER:h}"
  # (One that was there and is not right goes with the work folder.)
  [[ ! -e $LOADER ]] || mv "$LOADER" "$new/before"
  mv "$new/wine.app" "$LOADER"
  rm -rf "${new:?}"
  trap - EXIT
fi
[[ ${1-} != --fetch ]] || exit 0

# ---- what builds it ----
(( ${$(sw_vers -productVersion)%%.*} >= 27 )) || { echo "the ARM64 Wine needs macOS 27 or newer" >&2; exit 1; }
DEPS="${DEPS:?set DEPS to an arm64 prefix with FreeType and SDL2 (tools/macos/build-deps.sh <prefix> arm64)}"
for lib in libfreetype.6.dylib libSDL2-2.0.0.dylib; do
  [[ "$(lipo -archs "$DEPS/lib/$lib" 2> /dev/null)" == arm64 ]] || { echo "$DEPS has no arm64 $lib: tools/macos/build-deps.sh <prefix> arm64" >&2; exit 1; }
done
for tool in llvm/bin/clang lld/bin/lld-link bison/bin/bison flex/bin/flex; do
  [[ -x $BREW/opt/$tool ]] || { echo "Homebrew's ${tool%%/*} is missing" >&2; exit 1; }
done
# A Wine that something runs in is not changed under it.
! pgrep -f 'victory\.exe (run|translate) ' > /dev/null || { echo "the game is running: close it first" >&2; exit 1; }
# (Nor one that this script did not make.)
[[ ! -e $DEST || -f $DEST/.victory-patches ]] || { echo "$DEST is there and was not made by this script: move it aside first" >&2; exit 1; }

# What the game, its bridge and an empty Wine folder use. The rest of Wine (browsers, scripting, Direct3D up to 11, printing,
# small programs) is left out; its import libraries are still made, so nothing else changes.
KEEP=(
  # the system itself
  ntdll kernelbase kernel32 user32 gdi32 win32u advapi32 sechost ucrtbase msvcrt combase ole32 coml2 oleaut32 rpcrt4
  shell32 shlwapi shcore setupapi newdev cfgmgr32 imm32 version normaliz profapi powrprof userenv psapi wtsapi32
  apisetschema wow64 sxs stdole2.tlb atl atl100 propsys uxtheme comctl32 comctl32_v6 comdlg32 dwmapi oleacc usp10 msimg32 mpr coremessaging
  # the C and C++ runtimes
  msvcp140 msvcp140_1 msvcp140_2 msvcp140_atomic_wait msvcp_win vcruntime140 vcruntime140_1 concrt140
  # security and network
  bcrypt bcryptprimitives crypt32 cryptbase cryptsp ncrypt rsaenh dssenh wintrust sspicli secur32 msv1_0 schannel
  ws2_32 mswsock iphlpapi dnsapi nsi winhttp wininet urlmon iertutil jsproxy wldap32 netapi32 netutils wkscli ntdsapi inetmib1 snmpapi
  # graphics, sound, controllers
  dxgi d3d12 d3d12core d3dcompiler_47 wined3d winevulkan vulkan-1 opengl32 glu32 winemac.drv
  winecoreaudio.drv mmdevapi avrt winmm msacm32 dsound xaudio2_9 mfplat mfreadwrite rtworkq avicap32 msdmo devenum
  hid xinput1_3 xinput1_4 xinput9_1_0 dinput8 gameinput windows.gaming.input
  # drivers and services
  ntoskrnl.exe hal fltmgr.sys tdi.sys netio.sys ndis.sys nsiproxy.sys mountmgr.sys hidclass.sys hidparse.sys winebus.sys winehid.sys winexinput.sys wevtsvc
  # tools
  dbghelp cabinet actxprxy advpack wdscore compstui winspool.drv
  wineboot winedevice services svchost plugplay rpcss explorer rundll32 regsvr32 regedit reg cmd conhost start wineconsole
  winepath dllhost taskkill
)

# ---- build: all of it anew (some two minutes on an M1 Max; the folder is taken away after a good one) ----
SRC="$WORK/src" OBJ="$WORK/obj" OUT="$WORK/out"
rm -rf "${WORK:?}"
mkdir -p "$SRC" "$OBJ"
echo "unpacking $SOURCE"
tar -xJf "$GOT/$SOURCE" -C "$SRC" --strip-components 1
for p in $PATCHES; do
  patch -d "$SRC" -p1 -f -s < "$p" || { echo "${p:t} does not fit Wine $VERSION" >&2; exit 1; }
done
OFF=()
for m in "$SRC"/{dlls,programs}/*/Makefile.in; do (( ${KEEP[(Ie)${m:h:t}]} )) || OFF+=("--disable-${m:h:t}"); done
for name in $KEEP; do [[ -d $SRC/dlls/$name || -d $SRC/programs/$name ]] || { echo "Wine $VERSION has no part called $name" >&2; exit 1; }; done
export PATH="$BREW/opt/bison/bin:$BREW/opt/flex/bin:$BREW/opt/llvm/bin:$BREW/opt/lld/bin:/usr/bin:/bin:/usr/sbin:/sbin" MACOSX_DEPLOYMENT_TARGET=26.0
CLANG="$BREW/opt/llvm/bin/clang"
echo "configuring Wine $VERSION"
# (pipe2 is new in macOS 27: with its SDK configure finds it. Homebrew's clang builds the Windows halves, without a mingw.)
(cd "$OBJ" && CONFIG_SITE=/dev/null "$SRC/configure" --prefix="$OUT" --enable-archs=arm64ec,aarch64 --disable-tests --disable-win16 \
  CC="/usr/bin/clang -arch arm64" CXX="/usr/bin/clang++ -arch arm64" aarch64_CC="$CLANG" arm64ec_CC="$CLANG" x86_64_CC="$CLANG" \
  CFLAGS=-O2 CXXFLAGS=-O2 CROSSCFLAGS=-O2 LDFLAGS="-Wl,-rpath,@loader_path/../../aarch64" PKG_CONFIG=false ac_cv_func_pipe2=no \
  FREETYPE_CFLAGS="-I$DEPS/include/freetype2" FREETYPE_LIBS="-L$DEPS/lib -lfreetype" \
  SDL2_CFLAGS="-I$DEPS/include/SDL2 -D_THREAD_SAFE" SDL2_LIBS="-L$DEPS/lib -lSDL2" \
  --without-{gstreamer,cups,sane,krb5,netapi,pcap,usb,v4l2,capi,gphoto,x,wayland,pulse,alsa,oss,udev,inotify,vulkan,opencl,ffmpeg,gnutls,gettext} \
  $OFF) > "$WORK/configure.log" 2>&1 || { tail -20 "$WORK/configure.log" >&2; echo "configure failed: $WORK/configure.log" >&2; exit 1; }
for x in 'SONAME_LIBSDL2 "libSDL2-2.0.0.dylib"' 'SONAME_LIBFREETYPE "libfreetype.6.dylib"'; do
  grep -q "define $x" "$OBJ/include/config.h" || { echo "configure did not take ${x#* }: $WORK/configure.log" >&2; exit 1; }
done
echo "building Wine $VERSION (${#KEEP} parts)"
make -C "$OBJ" -j"$(sysctl -n hw.ncpu)" > "$WORK/make.log" 2>&1 || { grep -E 'error:|\*\*\*' "$WORK/make.log" | head -20 >&2; echo "the build failed: $WORK/make.log" >&2; exit 1; }
make -C "$OBJ" install-lib > "$WORK/install.log" 2>&1 || { tail -10 "$WORK/install.log" >&2; echo "the installation failed: $WORK/install.log" >&2; exit 1; }

# ---- laid out as target/wine-cx is ----
NEW="$WORK/wine-arm64"
U=lib/wine/aarch64-unix N=lib/wine/aarch64-windows
mkdir -p "$NEW/bin" "$NEW/lib/wine" "$NEW/lib/aarch64" "$NEW/share/wine"
cp "$OUT/bin/wineserver" "$NEW/bin/"
# (This build's own start program stays behind: it is without Apple's permission.)
for f in wine.app wine; do [[ ! -e $OUT/$U/$f ]] || mv "$OUT/$U/$f" "$WORK/own-$f"; done
ditto "$OUT/$U" "$NEW/$U"
ditto "$OUT/$N" "$NEW/$N"
ditto "$LOADER" "$NEW/$U/wine.app"
for f in wine.inf nls fonts winmd; do [[ ! -e $OUT/share/wine/$f ]] || ditto "$OUT/share/wine/$f" "$NEW/share/wine/$f"; done
# (Found by winebus.so and win32u.so through their rpath.)
for lib in libfreetype.6.dylib libSDL2-2.0.0.dylib; do cp -L "$DEPS/lib/$lib" "$NEW/lib/aarch64/$lib"; done
/usr/bin/clang -arch arm64 -O2 -Wall -Werror -o "$NEW/bin/start4k" "$HERE/start4k.c"
install -m 755 "$HERE/wine-arm64.sh" "$NEW/bin/wine"
for f in bin/wineserver $U/{ntdll,win32u,winemac,winecoreaudio,winebus}.so $N/{ntdll,kernelbase,d3d12}.dll $N/wineboot.exe share/wine/wine.inf share/wine/nls/locale.nls; do
  [[ -s $NEW/$f ]] || { echo "the build brought no $f" >&2; exit 1; }
done
loader_is_good "$NEW/$U/wine.app" || { echo "the start program was changed as it was copied" >&2; exit 1; }
# Apple's files that setup.sh put into the one before.
for f in lib/external $U/libcrossarchitecture.so $N/libcrossarchitecture.dll; do
  [[ ! -e $ALIAS/target/wine-arm64/$f || -e $NEW/$f ]] || ditto "$ALIAS/target/wine-arm64/$f" "$NEW/$f"
done
stamp > "$NEW/.victory-patches"
[[ ! -e $DEST ]] || mv "$DEST" "$WORK/before"
mv "$NEW" "$DEST"
rm -rf "${WORK:?}"
echo "the ARM64 Wine is in target/${DEST:t}"
