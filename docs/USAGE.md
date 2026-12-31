# Using ZverDVD, step by step

Tested on a MacBook Pro with an **M1 Max and 32 GB**, macOS 27.3 (the steps were first written for the project this one comes from, on an M2 Pro with macOS 27.2). Everything happens in Terminal, from the repository's folder.

## 1. What you need

| What | Where to get it |
|---|---|
| An Apple Silicon Mac with **32 GB**, macOS 15 or newer | For 16 to 24 GB there is the profile `zverdvd_eco` (in the launcher **Balanced** on such a Mac, and **Speed** on any). It has not been tried on such a Mac; the main profile runs out of GPU memory on 16 GB once you're in the world |
| Free disk space | `setup.sh` asks for 17 GB before it starts on macOS 27 and newer, for 15 GB before; about 12 GB were taken after a first install with the Wine under Rosetta 2, the Homebrew tools included (with the ARM64 Wine not measured yet). The shader cache and your copy of the game come on top |
| Xcode Command Line Tools | `xcode-select --install` |
| Homebrew | https://brew.sh |
| rustup | `brew install rustup` (not the `rust` package) |
| Apple's Game Porting Toolkit: **4.0 beta 4 or newer** on macOS 27 and newer, 4.0 beta 3 or newer before | Free with an Apple ID at developer.apple.com → Downloads. Leave the `.dmg` in Downloads: D3DMetal and the shader converter come from it, and on macOS 27 Apple's x86-64 translator |
| Your copy of the title | For example in `~/Games/<title>/`. It is never copied or modified |

## 2. One-time setup (18 minutes on an M1 Max that had the Homebrew tools; longer without them)

```bash
git clone https://github.com/Animacustoms/ZverDVD.git
cd ZverDVD
./setup.sh
```

Take the code with `git clone`, not as a ZIP: the build and launch scripts ask git which commit they are at.

`setup.sh` installs anything missing through Homebrew, builds Wine (on macOS 27 and newer an ARM64 one from Wine's own source, before that one from CrossOver's, which runs under Rosetta 2; `--wine rosetta` chooses the second), adds D3DMetal from the Game Porting Toolkit, and builds the program and its Metal bridge. If it stops halfway, run it again: it skips the steps that are already done. On macOS 27 and newer what you play with stays as it was until its last step, after an update too; ZverDVD does the same with its key **Build for ARM**.

**Which Wine.** The setup goes by your macOS. On macOS 27 and newer it builds an ARM64 Wine, from Wine 11.23 as published with our changes; Wine's start program comes signed from MetalSharp Wine, for Apple gives its translator only to such a one. On macOS 15 to 26 it builds CodeWeavers' CrossOver Wine, which runs under Rosetta 2. For the ARM64 Wine our program is built twice: as ARM64 code itself, and as an x86-64 program, which runs there only when asked for (`FORJAVI_EXE=x86_64`). For the other Wine there is the x86-64 one alone; a pair that cannot work is not started, and the script says why. `./setup.sh --wine rosetta` builds that Wine and its program on macOS 27 too, and `FORJAVI_WINE=rosetta` starts it. If a part of the ARM64 Wine cannot be downloaded, setup ends before it has built anything; it never takes the other Wine by itself.

**Saved games.** Each Wine has a folder of its own. If you played under Rosetta 2 before, each start in the ARM64 Wine says where your earlier saves are and which line to add to play on with them (`VICTORY_DATA_DIR`), until you add it. They are not copied or changed.

## 3. After a change of the code

```bash
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
VICTORY_BRIDGE_ARCH=arm64 sh tools/macos/metal-bridge.sh target/metal-arm64 tools/macos/gnullvm-cc.sh    # macOS 27 and newer
sh tools/macos/metal-bridge.sh target/metal-forja tools/macos/gnullvm-cc.sh    # macOS 15 to 26
```

`setup.sh` has built the program and the Metal bridge, and run again after an update it builds what has become older. By hand, the bridge is built with the lines above, and before it the program:

```bash
FORJAVI_BUILD_ONLY=1 tools/macos/victory.sh
```

## 4. Play

```bash
tools/macos/forjavi-play.sh zverdvd 'Z:\Users\<your user>\Games\<title>\<executable>.exe'
```

The path is the executable as Wine sees it: `Z:` followed by your Mac path, with backslashes.

The main profile is `zverdvd`: its switches are the lines of `tools/macos/profile-zverdvd.txt`, and a switch you set yourself before the command wins over its line. It is made for a pad; for the keyboard with the mouse set `VICTORY_MOUSE=1`. The output is 1080p; for 720p set `VICTORY_OUTPUT=1280x720 VICTORY_UI_SIZE=1280x720`.

`zverdvd_eco` in its place is for Macs with 16 GB and for chips that are not a Max: the same switches with the few lines of `tools/macos/profile-zverdvd_eco.txt` over them. It draws less (detailed models of the world to 0.7 of the distance, a render of 1024x576 for the 1080p output and 640x360 for 720p) and holds less memory. It has not been run on a Mac with 16 GB: whether the title fits there, and how fast it is, is not known.

**The first launch** sits on a black or very slow screen for several minutes while shaders are translated. Later launches use the cache.

To quit the title from Terminal:

```bash
WINEPREFIX="$PWD/target/wineprefix-arm64" target/wine-arm64/bin/wineserver -k    # macOS 27 and newer
WINEPREFIX="$PWD/target/wineprefix-play" target/wine-cx/bin/wineserver -k        # macOS 15 to 26
```

## 5. Checking how it runs

The log goes to `runs/<yyyymmdd_hhmmss>_zverdvd.log`, and `runs/zverdvd.log` links to the newest one. Every 5 seconds it writes a `metal frame summary` line with:

| Field | Meaning |
|---|---|
| `fps` | average fps over those 5 s |
| `frame_ms` / `gpu_ms` | time per frame, total / on the GPU |
| `upload_ms` | time spent uploading textures that frame |
| `worst_ms` | the slowest frame (the stutters) |
| `under5` / `under8` | how many frames fell below 5 / 8 fps |

To see the latest ones:

```bash
grep "metal frame summary" runs/zverdvd.log | tail -5
```

## 6. Troubleshooting

| Symptom | What to do |
|---|---|
| Black world or garbled text | The profile already sets `VICTORY_METAL_MSC_APPLE10_FLAGS=1`; add it if you use another launcher |
| Black silhouettes or coloured blocks after a long session | The GPU hit a memory fault (it shows up after about 45 minutes). Quit and relaunch; your save is safe |
| Textures full of coloured noise | Don't use `VICTORY_METAL_UPLOAD_BUDGET_MB` or `VICTORY_NMT_PAGES` |
| Black screen at the start | Normal on the first launch (shaders). Give it a few minutes |

Measured results of the project this one comes from, on an M2 Pro, are in [BENCHMARKS-M2PRO.md](BENCHMARKS-M2PRO.md) (history).
