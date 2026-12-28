#!/bin/sh
# Which Metal bridge tools/macos/test-wine.sh gives the tests, with a stand-in checkout, Wine and cargo: nothing is built.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
c="$t/a checkout"; fails=0
mkdir -p "$c/tools/macos" "$t/bin"
sed "s|^export PATH=.*|export PATH=\"$t/bin:\$PATH\"|" "$here/test-wine.sh" > "$c/tools/macos/test-wine.sh"
: > "$c/tools/macos/metal-bridge.sh"; : > "$c/tools/macos/metal-bridge-arch.sh"
cat > "$t/bin/cargo" <<'C'
#!/bin/sh
[ "$1" = test ] || exit 0
printf '%s\n' "gpu=${VICTORY_GPU:-} dll=${VICTORY_METAL_DLL:-} path=${WINEDLLPATH:-} msc=${VICTORY_MSC_LIB:-} args=$*"
C
chmod +x "$t/bin/cargo"
# A Wine of today's kind, with Apple's converter in it, and an ARM64 one.
for w in old arm; do mkdir -p "$t/$w/bin"; printf '#!/bin/sh\n' > "$t/$w/bin/wine"; chmod +x "$t/$w/bin/wine"; done
msc=lib/external/D3DMetal.framework/Versions/A/Resources; mkdir -p "$t/old/$msc" "$t/arm/lib/wine/aarch64-unix"; : > "$t/old/$msc/libmetalirconverter.dylib"; : > "$t/msc.dylib"
bridge() { # FOLDER UNIX: a bridge newer than its source
    mkdir -p "$c/target/$1/$2" "$c/target/$1/x86_64-windows"; : > "$c/target/$1/x86_64-windows/victory_metal.dll"; : > "$c/target/$1/$2/victory_metal.so"
    touch -t 209901010000 "$c/target/$1/$2/victory_metal.so"
}
check() { # NAME WANTED UNWANTED [VAR=VALUE ...]
    name=$1; yes=$2; no=$3; shift 3
    out=$(env -u VICTORY_GPU -u VICTORY_METAL_DLL -u VICTORY_MSC_LIB -u WINEDLLPATH -u VICTORY_TEST_BRIDGE WINEPREFIX="$t/prefix" "$@" sh "$c/tools/macos/test-wine.sh" -p some 2>&1) || out="exit $?: $out"
    if printf '%s\n' "$out" | grep -qF -- "$yes" && printf '%s\n' "$out" | grep -qF -- "args=test --target x86_64-pc-windows-gnullvm -p some" && { [ -z "$no" ] || ! printf '%s\n' "$out" | grep -qF -- "$no"; }; then echo "ok   $name"
    else printf '%s\n' "FAIL $name: wanted \"$yes\", not \"$no\":"; printf '%s\n' "$out" | sed 's/^/     /'; fails=$((fails + 1)); fi
}
O="WINE=$t/old/bin/wine"; A="WINE=$t/arm/bin/wine"
dll="Z:$(printf '%s' "$c/target" | tr / '\\')"
check "none built" "NO Metal bridge in" "gpu=metal" "$O"
bridge metal-forja x86_64-unix
check "one built" "gpu=metal dll=$dll\\metal-forja\\x86_64-windows\\victory_metal.dll path=$c/target/metal-forja msc=$t/old/$msc/libmetalirconverter.dylib" "" "$O"
check "a WINEDLLPATH there was is kept behind it" "path=$c/target/metal-forja:/there msc=" "" "$O" WINEDLLPATH=/there
check "left out by VICTORY_TEST_BRIDGE=0" "gpu= dll= path= msc= " "gpu=metal" "$O" VICTORY_TEST_BRIDGE=0
check "what is set from outside stays" "gpu=metal dll=Z:\\mine path=/mine" "$dll" "$O" VICTORY_GPU=metal 'VICTORY_METAL_DLL=Z:\mine' WINEDLLPATH=/mine
check "VICTORY_GPU alone from outside stays" "gpu=other dll= " "$dll" "$O" VICTORY_GPU=other
check "an ARM64 Wine does not get the other's" "NO Metal bridge in $c/target/metal-arm64" "gpu=metal" "$A" "VICTORY_MSC_LIB=$t/msc.dylib"
bridge metal-arm64 aarch64-unix
check "an ARM64 Wine gets its own" "gpu=metal dll=$dll\\metal-arm64\\x86_64-windows\\victory_metal.dll path=$c/target/metal-arm64 msc=$t/msc.dylib" "" "$A" "VICTORY_MSC_LIB=$t/msc.dylib"
check "no converter at the place named" "no shader converter at /none" "gpu=metal" "$O" VICTORY_MSC_LIB=/none
touch -t 210001010000 "$c/tools/macos/metal-bridge-arch.sh"
check "one older than a part of its source" "is older than its source" "gpu=metal" "$O"
[ "$fails" = 0 ] || { echo "$fails failed"; exit 1; }
echo "all as wanted"
