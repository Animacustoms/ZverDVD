#!/bin/zsh
# Fetches Microsoft's ARM64EC C runtime and Windows SDK import libraries (the ARM64X ucrt and um ones) into a folder
# outside the repository, so that `cargo build --target arm64ec-pc-windows-msvc` links with `lld-link`
# (tools/macos/arm64ec-lld-link.sh). Nothing of them belongs in git.
#
# They are Microsoft's, under the license terms the channel's manifest names. The script prints where those terms are and
# does nothing until VICTORY_MS_LICENSE=accepted says the person at this Mac has read and accepted them.
# Every file is taken from the address the manifest gives and compared with the SHA-256 the manifest gives for it; the
# packages chosen, their versions and sums are written to <folder>/fetched.txt.
#
# From the WinMac port (0bdc68f, dartersfloss, GPL-3.0-or-later, tools/macos/fetch-arm64ec-sdk.sh); ours: the names, the
# license gate, the sums and the list of what was fetched.
set -eu

SDK_DIR="${VICTORY_ARM64EC_SDK:-$HOME/Library/Caches/zverdvd-arm64/arm64ec-sdk}"
MSIEXTRACT="${MSIEXTRACT:-$(command -v msiextract || echo /opt/homebrew/bin/msiextract)}"
MSIINFO="${MSIINFO:-$(command -v msiinfo || echo /opt/homebrew/bin/msiinfo)}"

if [[ -f "$SDK_DIR/crt/lib/arm64ec/msvcrt.lib" && -f "$SDK_DIR/sdk/lib/ucrt/arm64/ucrt.lib" && -f "$SDK_DIR/sdk/lib/um/arm64/kernel32.lib" ]]; then
    echo "fetch-arm64ec-sdk: the libraries are at $SDK_DIR already"
    exit 0
fi
[[ -x "$MSIEXTRACT" && -x "$MSIINFO" ]] || {
    echo "fetch-arm64ec-sdk: msitools (msiextract, msiinfo) not found" >&2
    exit 1
}

WORK="$(mktemp -d "${TMPDIR:-/tmp}/zverdvd-arm64ec-sdk.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT

python3 - "$SDK_DIR" "$WORK" "$MSIEXTRACT" "$MSIINFO" "${VICTORY_MS_LICENSE:-}" <<'PY'
import hashlib, json, os, re, shutil, subprocess, sys, zipfile

sdk_dir, work, msiextract, msiinfo, license_word = sys.argv[1:6]
fetched = []

def fetch_json(url):
    # (curl, which goes by the system's certificates; Python's own list may lack them.)
    return json.loads(subprocess.check_output(["curl", "-q", "-fsSL", "--retry", "3", "--max-time", "120", url]))

def download(payload, dst):
    """One payload of the manifest, compared with the manifest's SHA-256."""
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    if not os.path.exists(dst):
        print(f"downloading {os.path.basename(dst)} ...")
        subprocess.check_call(["curl", "-q", "-fsSL", "--retry", "3", "-o", dst + ".part", payload["url"]])
        os.replace(dst + ".part", dst)
    want = (payload.get("sha256") or "").lower()
    if not want:
        sys.exit(f"fetch-arm64ec-sdk: the manifest gives no SHA-256 for {payload['fileName']}: not used")
    h = hashlib.sha256()
    with open(dst, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    if h.hexdigest() != want:
        os.remove(dst)
        sys.exit(f"fetch-arm64ec-sdk: {payload['fileName']} is not the file the manifest names (SHA-256 differs): removed")
    fetched.append((payload["fileName"], want, payload["url"]))

chan = fetch_json("https://aka.ms/vs/17/release/channel")
item = next(i for i in chan["channelItems"] if i["type"] == "Manifest")
terms = sorted({r.get("license") for i in chan["channelItems"] for r in i.get("localizedResources", []) if r.get("license")})
print("Microsoft's license terms for these files:")
for url in terms or ["(the channel names none: see https://visualstudio.microsoft.com/license-terms/)"]:
    print("   ", url)
if license_word != "accepted":
    sys.exit("fetch-arm64ec-sdk: nothing fetched. Read the terms above; if you accept them, run again with VICTORY_MS_LICENSE=accepted")

man = fetch_json(item["payloads"][0]["url"])
pkgs = man["packages"]

# 1. The newest MSVC ARM64 desktop and store CRT packages (.vsix), no Spectre, OneCore or debug ones. Their lib/arm64/
#    archives are ARM64X: they hold the ARM64EC objects too.
crt_out = os.path.join(sdk_dir, "crt", "lib", "arm64ec")
os.makedirs(crt_out, exist_ok=True)
chosen = []
if not os.path.exists(os.path.join(crt_out, "msvcrt.lib")):
    for kind in ("crt.arm64.desktop.base", "crt.arm64.store.base"):
        cands = []
        for p in pkgs:
            pid = p.get("id", "")
            low = pid.lower()
            if kind in low and "onecore" not in low and "spectre" not in low and "debug" not in low and p.get("payloads"):
                cands.append((p.get("version", ""), pid, p))
        assert cands, f"no Microsoft.VC.*.{kind} package in the manifest"
        cands.sort(key=lambda x: [int(n) for n in re.findall(r"\d+", x[0])])
        ver, pid, crt_pkg = cands[-1]
        chosen.append(f"{pid} {ver}")
        for pl in crt_pkg["payloads"]:
            vsix = os.path.join(work, "crt", pl["fileName"])
            download(pl, vsix)
            with zipfile.ZipFile(vsix) as zf:
                for name in zf.namelist():
                    norm = name.replace("\\", "/")
                    if os.path.dirname(norm).lower().endswith("/lib/arm64") and norm.lower().endswith(".lib"):
                        with zf.open(name) as src, open(os.path.join(crt_out, os.path.basename(norm).lower()), "wb") as out:
                            shutil.copyfileobj(src, out)

# 2. The newest Win11SDK_10.0.* package: the ucrt and um libraries for arm64 (ARM64X).
ucrt_out = os.path.join(sdk_dir, "sdk", "lib", "ucrt", "arm64")
um_out = os.path.join(sdk_dir, "sdk", "lib", "um", "arm64")
os.makedirs(ucrt_out, exist_ok=True)
os.makedirs(um_out, exist_ok=True)
if not (os.path.exists(os.path.join(ucrt_out, "ucrt.lib")) and os.path.exists(os.path.join(um_out, "kernel32.lib"))):
    sdk_cands = [(int(p["id"].rsplit(".", 1)[1]), p["id"], p) for p in pkgs if re.fullmatch(r"Win11SDK_10\.0\.\d+", p.get("id", "")) and p.get("payloads")]
    assert sdk_cands, "no Win11SDK_10.0.* package in the manifest"
    sdk_cands.sort()
    _, sdk_pid, sdk_pkg = sdk_cands[-1]
    chosen.append(f"{sdk_pid} {sdk_pkg.get('version', '')}")
    by_name = {pl["fileName"].lower(): pl for pl in sdk_pkg["payloads"]}
    wanted = [
        "installers/windows sdk for windows store apps libs-x86_en-us.msi",
        "installers/windows sdk desktop libs arm64-x86_en-us.msi",
        "installers/universal crt headers libraries and sources-x86_en-us.msi",
    ]
    msi_dir = os.path.join(work, "sdk")
    ext_dir = os.path.join(work, "extracted")
    os.makedirs(ext_dir, exist_ok=True)
    for rel in wanted:
        pl = by_name[rel]
        msi_path = os.path.join(msi_dir, os.path.basename(pl["fileName"]))
        download(pl, msi_path)
        media = subprocess.check_output([msiinfo, "export", msi_path, "Media"], text=True)
        for line in media.splitlines()[3:]:
            parts = line.split("\t")
            if len(parts) >= 4 and parts[3].lower().endswith(".cab"):
                cab = by_name.get("installers/" + parts[3].lower())
                if cab:
                    download(cab, os.path.join(msi_dir, parts[3]))
        subprocess.check_call([msiextract, "-C", ext_dir, msi_path], stdout=subprocess.DEVNULL)
    for root, _, files in os.walk(ext_dir):
        low = root.replace("\\", "/").lower()
        for fn in files:
            if not fn.lower().endswith(".lib"):
                continue
            if low.endswith("/ucrt/arm64"):
                shutil.copy2(os.path.join(root, fn), os.path.join(ucrt_out, fn.lower()))
            elif low.endswith("/um/arm64"):
                shutil.copy2(os.path.join(root, fn), os.path.join(um_out, fn.lower()))

with open(os.path.join(sdk_dir, "fetched.txt"), "a") as out:
    out.write("packages: " + "; ".join(chosen) + "\n")
    for name, sha, url in fetched:
        out.write(f"{sha}  {name}  {url}\n")
for label, d in [("crt/lib/arm64ec", crt_out), ("sdk/lib/ucrt/arm64", ucrt_out), ("sdk/lib/um/arm64", um_out)]:
    print(f"  {label}: {len(os.listdir(d))} .lib files")
PY

echo "fetch-arm64ec-sdk: the libraries are at $SDK_DIR (what was fetched: $SDK_DIR/fetched.txt)"
