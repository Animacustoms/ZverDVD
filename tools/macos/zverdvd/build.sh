#!/bin/sh
# Builds ZverDVD.app (arm64, macOS 14+) into tools/macos/zverdvd/build/, signed ad-hoc (no developer account).
# Usage: tools/macos/zverdvd/build.sh        then: open tools/macos/zverdvd/build/ZverDVD.app
# ZV_JOBS=2: with that many threads.
set -e
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
swift build -c release --arch arm64 ${ZV_JOBS:+--jobs "$ZV_JOBS"}
bin=$(swift build -c release --arch arm64 --show-bin-path)/ZverDVD
app="$here/build/ZverDVD.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/ZverDVD"
# Without the debugging records: they name the folders it was built in, the user's name among them.
strip -S "$app/Contents/MacOS/ZverDVD"
# A copy of the catalog, used only if the repository's tools/macos/zverdvd/flags.json is not found.
cp "$here/flags.json" "$app/Contents/Resources/flags.json"
# The same of what "Balanced", "Quality" and "Speed" set.
cp "$here/play-now.txt" "$here/quality.txt" "$here/speed.txt" "$app/Contents/Resources/"
# And of what each switch does.
cp "$here/about.json" "$app/Contents/Resources/"
# The song. It is not in the repository (no sound file is): music.py computes it, for which python3 needs numpy. Without it
# the app is as good, and plays the short tune it computes itself.
if [ ! -f "$here/music.m4a" ]; then
    wav=$(mktemp -d)/music.wav
    if python3 -I "$here/music.py" "$wav" >/dev/null 2>&1 && afconvert -f m4af -d aac -b 160000 "$wav" "$here/music.m4a"; then :; else
        rm -f "$here/music.m4a"
        echo "build: no song in this app (python3 with numpy makes it): the short tune is played" >&2
    fi
    rm -rf "$(dirname "$wav")"
fi
[ ! -f "$here/music.m4a" ] || cp "$here/music.m4a" "$app/Contents/Resources/music.m4a"
# The icon: one picture of 1024x1024 with the margins a Mac's icon has, in every size macOS asks for.
icons=$(mktemp -d)/ZverDVD.iconset
mkdir "$icons"
for size in 16 32 128 256 512; do
    sips -z $size $size "$here/../../../docs/images/launcher-icon.png" --out "$icons/icon_${size}x$size.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) "$here/../../../docs/images/launcher-icon.png" --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/ZverDVD.icns"
rm -rf "$(dirname "$icons")"
# What Setup runs.
cp "$here/../install-engine.sh" "$app/Contents/Resources/install-engine.sh"
# A program for Intel that does nothing: opening one is how macOS itself comes to offer Rosetta 2 (Setup, macOS 15 to 26).
intel="$app/Contents/Resources/ZverDVD Rosetta Check.app"
mkdir -p "$intel/Contents/MacOS"
echo 'int main(void) { return 0; }' | xcrun clang -arch x86_64 -mmacosx-version-min=14.0 -x c -o "$intel/Contents/MacOS/check" -
cat > "$intel/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>check</string>
    <key>CFBundleIdentifier</key><string>com.animacustoms.zverdvd.rosetta-check</string>
    <key>CFBundleName</key><string>ZverDVD Rosetta Check</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>1.0</string>
    <key>LSMinimumSystemVersion</key><string>14.0</string>
    <key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$intel"
# The interface strings: Localizable.xcstrings compiled into ru.lproj, pt-BR.lproj, en-GB.lproj and uk.lproj.
xcrun xcstringstool compile "$here/Localizable.xcstrings" --output-directory "$app/Contents/Resources"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>ZverDVD</string>
    <key>CFBundleIdentifier</key><string>com.animacustoms.zverdvd</string>
    <key>CFBundleIconFile</key><string>ZverDVD</string>
    <key>CFBundleName</key><string>ZverDVD</string>
    <key>CFBundleDisplayName</key><string>ZverDVD</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleDevelopmentRegion</key><string>en-GB</string>
    <key>CFBundleLocalizations</key><array><string>en-GB</string><string>pt-BR</string><string>ru</string><string>uk</string></array>
    <key>CFBundleShortVersionString</key><string>0.6.9</string>
    <key>CFBundleVersion</key><string>11</string>
    <key>LSMinimumSystemVersion</key><string>14.0</string>
    <key>LSArchitecturePriority</key><array><string>arm64</string></array>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSHumanReadableCopyright</key><string>ZverDVD. GPL-3.0-or-later.</string>
    <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
sh "$here/check-app.sh" "$app"
echo "built $app"
