# ZverDVD

ZverDVD is a native macOS app (SwiftUI) for starting the console runtime in this repository on an Apple Silicon Mac. It sets the switches, paths and profile in one window and then runs the repository's own launch script from the repository root. A run started from ZverDVD is the same as one typed into Terminal: **Copy the command** gives you that exact command.

ZverDVD changes no scripts and no code. It only builds the environment the script is started with.

ZverDVD contains no game files, and none come with the repository. You need your own copy of a console build.

## Requirements

| What | Notes |
|---|---|
| Apple Silicon Mac (M1 or newer) | Measured on an M1 Max with 32 GB. Ultra (Quality in 0.6.0) runs out of GPU memory on 16 GB; for 24 GB or less there are Balanced and Speed, which have not been tried on such a Mac. |
| macOS 14 Sonoma or newer for ZverDVD itself | The runtime's one-step setup (`./setup.sh`) asks for macOS 15 Sequoia or newer. |
| Rosetta 2 | `softwareupdate --install-rosetta`. On macOS 27 and newer only the build asks for it. |
| The ready-made engine, or a built checkout of this repository | On macOS 27 and newer ZverDVD installs the engine itself ([Installing a release build](#installing-a-release-build)); the rows on Wine, `setup.sh` and the build tools are then not for you. On macOS 15 to 26 it takes a checkout (see below). |
| Wine | Built by `./setup.sh`: on macOS 27 and newer an ARM64 one into `target/wine-arm64/`, before that one from CrossOver's source into `target/wine-cx/`. ZverDVD takes the first where it is there. |
| Apple's Game Porting Toolkit: 4.0 beta 4 or newer on macOS 27 and newer, 4.0 beta 3 or newer before | Free from developer.apple.com → Downloads. `./setup.sh` takes D3DMetal and the Metal shader converter from it. |
| Xcode Command Line Tools, Homebrew, rustup | Needed to build the runtime. `./setup.sh` installs the rest (llvm, lld, mingw-w64…). |
| Xcode (Swift 5.9+) | Only to build ZverDVD from source. |

### The checkout ZverDVD needs

Not needed with the ready-made engine. ZverDVD checks for these before it lets you press **Play**, and says which one is missing. What is not built it builds itself ([Build for ARM](#build-for-arm)); in Terminal that is:

```sh
git clone https://github.com/Animacustoms/ZverDVD.git
cd ZverDVD
./setup.sh                                   # once: Homebrew tools, Wine, D3DMetal, victory.exe and the Metal bridge (18 minutes on an M1 Max that had the Homebrew tools; longer without them)
```

The full walk-through is in [docs/USAGE.md](../../../docs/USAGE.md).

## Installing a release build

1. Download `ZverDVD.zip` from the release page and check it against the `.sha256` file next to it:
   ```sh
   shasum -a 256 -c ZverDVD.zip.sha256
   ```
2. Unzip it and move `ZverDVD.app` to Applications (or anywhere you like).
3. Open it the first time as described in [Opening an unsigned app](#opening-an-unsigned-app).
4. **On macOS 27 and newer** follow its Setup: it downloads our ready-made engine, takes Apple's part from the Game Porting Toolkit (4.0 beta 4 or newer) that you download from Apple, and asks where your copy of the game is. Nothing has to be built, and none of the checkout above is needed. What each step does is under [Setup](#setup).

**On macOS 15 to 26 there is no ready-made engine in 0.6.9:** build a checkout as above. Setup does not open there; **Folders** says so and is where the checkout is chosen.

**To play from a checkout of your own,** on any macOS: press **I already have a build** on Setup's first page and choose the checkout; later it can be changed under **Folders**. ZverDVD remembers it, and Setup does not open again. An app built inside a checkout finds it by itself.

## Building from source

```sh
cd <your checkout>
tools/macos/zverdvd/build.sh
open tools/macos/zverdvd/build/ZverDVD.app
```

It does these steps:
1. Runs `swift build -c release --arch arm64`.
2. Puts the result together as `build/ZverDVD.app`: the app's description for macOS, copies of the switches' catalogue and of the lines on them, and the interface strings in the four languages.
3. Takes the debugging records out (`strip -S`): they name the folders the app was built in, your user name among them.
4. Signs the app ad hoc (`codesign -s -`). No developer account is needed.
5. Looks through the finished app for such paths and stops if one is left.

There are no third-party dependencies, and `build/` and `.build/` are not tracked by git.

An app built inside the checkout finds the repository by itself: it walks up from the app to the folder that holds the launch script.

`open -n ZverDVD.app --args --settings <file>` starts it with settings of their own, for another checkout or other folders; the usual ones are neither read nor changed.

Tests:

```sh
cd tools/macos/zverdvd && swift test
```

`ZVER_BENCH_LOGS=<log>:<log> swift test --filter testRealLogs` prints what the performance test would show for finished runs' logs.

The package has two parts:
- `ZverCore` is a library without SwiftUI: the flag catalogue, settings, the environment, numbers, languages and the time slider. The tests cover it.
- `ZverDVD` is the app. Its tests take the performance test through on a made-up checkout, without the game.

## Opening an unsigned app

ZverDVD is not signed with an Apple Developer ID and not notarised, so the first time you open it macOS says it cannot check it for malicious software.

1. Double-click `ZverDVD.app`, and close the warning with **Done** (not **Move to Bin**).
2. Open **System Settings → Privacy & Security**.
3. Scroll to the **Security** section. You'll see a line saying ZverDVD was blocked. Click **Open Anyway**.
4. Confirm with your password or Touch ID, then click **Open Anyway** once more.

macOS remembers this choice. You only do it once for each copy of the app.

**Fallback.** If there is no **Open Anyway** button (it disappears after about an hour), remove the quarantine flag that the download put on the app. Then open it as usual:

```sh
xattr -dr com.apple.quarantine /Applications/ZverDVD.app
```

Only do this for a copy whose SHA-256 you have checked.

## The window

Version 0.6 has one window of a fixed size, a road by the sea at sunset in large dots, with four modes on a Mac with a Max or Ultra chip and two on the others. New since 0.5.0: the look, the song, the switch **Controls**, the modes and their names, and what each Mac is offered. The game has not been started from the new launcher itself yet: Balanced's switches were driven with from Terminal. If something goes wrong, start the game from there ([docs/USAGE.md](../../../docs/USAGE.md)), and tell us.

| Mode | What it is |
|---|---|
| **Ultra** (Quality in 0.6.0, Max in 0.5.0) | Drawn at 1280x720, shown at 1920x1080. The `zverdvd` profile, for Max chips, with nothing over it: the game's whole world. |
| **Quality** | The same sizes and the same profile, with the three lines of `quality.txt` over it: detailed models to 0.7 of the distance, half of the people and vehicles. |
| **Balanced** (what opens first; "Recommended" in 0.6.0, "i just want to play now" in 0.5.0) | Drawn at 1120x630, shown at 1920x1080, or at 1664x936 if you choose that under **Output**. One chosen set of switches, given to the launch script over the `zverdvd` profile: detailed models to 0.7 of the distance, half of the people and vehicles. Frame generation and HDR are off, and either can be turned on; **Controls** is yours to choose. The rest is shown and locked. At the foot of the window are the code of the run's settings, **Advanced**, and at the left a camera: it opens our Instagram page in your browser. The launcher itself asks nothing of the network for it. Nothing you set under the other modes is passed, but your folders are. |
| **Speed** (Pro at 720p in 0.5.0) | Drawn at 896x504, shown at 1664x936. The `zverdvd_eco` profile with the lines of `speed.txt` over it: detailed models to half of the distance, half of the people and vehicles. It has run on an M1 Max only, not yet on a Mac with 16 GB. |

What was called Balanced in 0.6.0 (Pro in 0.5.0), the `zverdvd_eco` profile by itself, is no mode of its own any more. The sizes of Speed are of 27 December 2026; those of Balanced, what Quality sets and the distance in Speed are of 28 December. All four modes as they are now went through the benchmark on an M1 Max on 28 December, one run each, started from Terminal; the figures are in the [main README](../../../README.md#frame-rates).

**What each Mac is offered.** One table in the launcher's sources. The level is the chip's by its name (`machdep.cpu.brand_string`), and lower where the memory is too little for it. An "Apple M…" whose name says no more goes by its graphics cores (24 and more, 14 and more); any other name counts as base.

| Level | Which Macs | The main window |
|---|---|---|
| Max, Ultra | a Max or Ultra chip with 32 GB or more | everything below |
| Pro | a Pro chip with 24 GB or more | Balanced and Speed; no Render and Benchmark, and Output in Balanced alone |
| base | every other Mac, a Pro chip with 16 or 18 GB among them | the same; with 24 GB or less Balanced has one size, and Output is not there to choose |

Speed is on every Mac without exception, one whose chip is not known among them. Whatever is not there is in **Advanced**, on every Mac, Ultra and Quality too. What is chosen in Advanced stays: the main window then says that settings of your own are on, and one press on **Back to the usual** goes back to Balanced (what you set stays saved). Only an Ultra or a Quality left by older settings, not chosen in Advanced, or a Speed the chosen checkout does not have, becomes Balanced where it is not offered.

Balanced leaves what you set under the other modes as it is, for when you come back. Between Quality, Ultra and Speed your settings go along, all but the sizes: each begins with its own. Settings saved by 0.5.0 and older go over by themselves: Max is Quality (choose Ultra for the picture it had) with the size you had, Pro at 1080p is Balanced, and Pro at 720p is Speed, both at their own sizes. Of 0.6.0, Recommended and Balanced are both Balanced: who had Balanced keeps the frame generation and the HDR chosen there; who had Recommended starts with both off, for there they were on by themselves and the saved settings do not tell whether you wanted it.

**What you start from.** The interface is in English unless you choose another language in the app's settings (⌘,: Russian, Portuguese, Ukrainian, or "as the system"); the menu bar and the file dialog follow the same choice (a language changed in the settings reaches those two at the next start). The console is Xbox Series S, the one the profile is measured on. Settings saved by an older version are brought to the same start when 0.3.1 or later first loads them: a saved Series X goes back to Series S, a language that followed the system becomes English (one chosen by name stays), and a saved repository folder without the main profile (an older checkout, or a place that is gone) is dropped and asked for again. Paths to the game and what you set by hand stay.

### The main screen

| Control | What it does |
|---|---|
| **Render** | The size the scene is drawn at: `VICTORY_FFX_SCALE`. Only sizes the game takes are offered: from half of the output up to all of it, sides that divide by 8. Left alone it is the mode's. Until 0.6 this sent `VICTORY_RENDER_SIZE`, which does nothing beside MetalFX: the window showed a size the game did not draw at. One saved then is dropped. |
| **Output** | The picture's size. `VICTORY_OUTPUT` and `VICTORY_UI_SIZE` are always passed, both at the size chosen, or the mode's; Speed offers only the sizes the game takes its own for (it draws half of the output or more). Balanced offers two on every Mac with more than 24 GB, 1920x1080 and 1664x936, and keeps that choice apart from the other modes'; how sharp far trees are goes with it (`VICTORY_FAR_TREES`), the size drawn does not. In the others the interface can be given another size under Advanced. |
| **Frame generation** | In the main window in every mode, on every Mac. Off unless you turn it on; off, `VICTORY_FRAMEGEN` is not passed; the lines beside it are, and do nothing without it (`tools/macos/tests/framegen-off.sh`): the menu over the game (fn+F10) can turn it on while the game runs. Balanced keeps a choice of its own: what is chosen in another does not touch it. On passes Balanced's `VICTORY_FRAMEGEN…` lines; a value set by hand among the extra flags wins. |
| **HDR** | `VICTORY_HDR=1`. Off at first in every mode; the first keeps a choice of its own. On a display without HDR the switch is off and cannot be turned on; it is looked at again when the displays change, and your choice stays. For displays that have HDR. If the light flickers with HDR on, turn HDR off and tell us. |
| **Controls** | **DualSense** passes nothing: the profile is made for a pad, and this is the one it was tried with. ZverDVD does not look which pad is connected. **Mouse and keyboard** passes `VICTORY_MOUSE=full` (docs/macos.md, The mouse). The same choice in all modes; a `VICTORY_MOUSE` set by hand among the extra flags wins in all but the first, `direct` (the mouse beside the pad) among them, which the row shows as neither of the two. Not yet tried in the game. Where the chosen checkout has a game that does not know it, only DualSense is shown. |
| **Version** | Whether the next run is **ARM**, **x86 (ARM Wine)** (our x86-64 `victory.exe` in the ARM64 Wine: with `FORJAVI_EXE=x86_64`) or **x86 (Rosetta)**. Where x86 runs on macOS 27 or newer, a line says why and what to do; before 27 there is nothing else, and nothing is said. The rule is the launch script's (`HowItRuns.swift`; a test compares the two), and the performance test's report has the same. |
| **The last line** | The run's settings in one line. After a run that ended with an error, how it ended. |
| **Play** | Starts the game, and is **Stop** while it runs. While something a run needs is missing it opens Folders, where it is named. |
| **Advanced** | Small, at the end of the last line. The four modes, whatever the Mac; and for all but the first generated frames, the pad, the console, the sizes, the textures, the game-time slow-down, the caches and the Wine prefix, the presets, what the profile sets, and the extra flags. |
| **Folders** | The built checkout or the engine (**Repository**), your copy of the game's executable (**Game**) and the **Data folder** (`VICTORY_DATA_DIR`); then the checks, the command, the log and the logs folder. The button is amber while something is missing, the game's own files do not look whole, or the data folder holds no saves. |
| **Benchmark** | See [Performance test](#performance-test). |
| **Music** | Off at first; the choice is kept. While it plays, the windows of the town go by it. |

**The data folder.** Under the field ZverDVD names the folder a run would really use and how many save files it holds; with none it says so in amber, because the game then starts from its beginning (as it should for someone who has no saves yet). Empty means the game's own folder inside the launcher's Wine prefix (`target/wineprefix-play` of the repository, `target/wineprefix-arm64` with the ARM64 Wine), which a new prefix has empty: if your saves are elsewhere, choose that folder. Where the repository has got the ARM64 Wine and your saves are in the other's folder, ZverDVD names that folder here by itself; nothing is copied. If the new folder has saves as well, it says that there are earlier ones and asks which to use.

**The pad.** DualSense (under Advanced) passes `VICTORY_DUALSENSE=1 VICTORY_DS_TRIGGERS=1 VICTORY_DS_RUMBLE=1 VICTORY_DS_HAPTICS=1`; Balanced has them in its set. What else a pad wants (`VICTORY_PAD_REARM=1`, `VICTORY_PROMPTS=auto`, `VICTORY_MOUSE=0`, `VICTORY_AUTO_DRIVE=0`) is in the profile. An Xbox pad gets no rumble: `VICTORY_PAD_RUMBLE=0` is in the profile (a guard against a hang of the input).

**The picture and the music** stop while the game runs and while the window cannot be seen. With "Reduce motion" on in macOS the picture stands still.

**Balanced on a Mac with 24 GB or less** has the `zverdvd_eco` profile instead, and over it only the output 1664x936, the scene drawn at 1024x576 (`VICTORY_FFX_SCALE=1024x576`), and Balanced's own lines for generated frames, for a DualSense and for the picture's way to the screen (`VICTORY_PRESENT_SCALE=screen`, in the screen's own pixels; `VICTORY_PRESENT_FIT=1`, in its own shape). The picture is softer there for the sake of speed and memory. **This set has not been tried in the game:** `zverdvd_eco` has not been run with generated frames, with these sizes or, as far as is on record, with HDR, and neither has it been run on a Mac with 16 or 24 GB. What `VICTORY_PRESENT_SCALE=screen` costs a smaller GPU is not known. So the picture is that of the `zverdvd_eco` profile, with the pad on by itself; generated frames and HDR are yours to turn on.

**The set of Balanced** on every other Mac is one list and nothing else: the repository's, or the app's own copy for a checkout that has none. A script beside it compares what the mode gives the game with the dry run of the run that was approved, switch for switch, and fails while the list is marked provisional.

**One place for the set of the other modes.** ZverDVD sets no switch of it itself. The set is the profile chosen, `zverdvd` or `zverdvd_eco` (the same with a few lines over it): a flat list, which the launch script and ZverDVD both read, and a few rules of the script that depend on the Mac's memory. ZverDVD shows both (**Advanced → What the profile sets**) and passes only what you choose in the window. A run from ZverDVD is the launch script with the profile and the game, the two sizes and what you turned on, switch for switch; a test runs the script dry and compares what is shown with what the game gets, both ways. The profile has no instrument in it (a switch that only logs, counts or checks); a test looks for any. Settings saved by versions 0.1.0 and 0.2.0 load: a set of their own (0.1.0) is dropped and a profile chosen among the four of before (0.2.0) becomes `zverdvd`; the paths stay.

**The profile presses Enter by itself** 20, 30 and 40 s after the start (`VICTORY_KEYS`), to get through the first screens; `VICTORY_KEYS=` (empty, under Advanced) turns that off. **It is made for a pad:** the mouse as the right stick and the keyboard's automatic driving are off (`VICTORY_MOUSE=0`, `VICTORY_AUTO_DRIVE=0`); for the keyboard with the mouse set `VICTORY_MOUSE=1`.

**The first run after updating the checkout translates every shader again** (minutes of stutter, once): judge the second run.

### Performance test

**Benchmark** runs the game without hands and gives its frame rates.

**You need a save from the open world.** A new game starts with the prologue and cutscenes, and the benchmark cannot run there. Play until you can walk around freely, save on foot, then come back. The game loads its latest save, so that is the one that must be on foot, not in a vehicle.

- **What happens.** The game starts, plays one scene, always the same (on foot, through the city, a fight, the highway), and closes. About 5 minutes, the first run longer. Leave the keyboard, the mouse and the gamepad alone, and the Mac unlocked. Without a gamepad connected the test has not been tried yet.
- **The first run builds the shaders:** a black screen, stutter and drawing errors are possible. Run the test a second time and trust that result. ZverDVD marks a result as a first run's where 200 or more shaders and pipelines were built during it.
- **Your saves do not change.** The test runs on a copy of the data folder (`~/Library/Application Support/ZverDVD/benchmark`), without old crash reports; the folder itself is only read. On APFS the copy takes no room; where the data folder is on another volume the window says how much will be copied. The copy is removed afterwards; if ZverDVD is closed meanwhile, the next test removes it.
- **The result:** the average, the best and the worst of the 5-second reports, the 1% low (marked "≈": it is read from counts of frames in steps of 5 to 200 ms), the four parts, the Mac, the profile, the picture's size and the version. **Copy the result** gives the same as text, with no user name and no path.
- **It never waits for ever.** ZverDVD closes the game it started if the scene has not begun after 5 minutes, stands still for 2, or the whole run takes 20, and says why. If the scene goes off its course there are no numbers, only the reason.
- **What it was tried on:** the scene itself on an M1 Max with one save. The scene is written for one build of the game; with another the test says so and closes the game.

The scene is the scenario run of `VICTORY_RUSH=1` ([docs/macos.md](../../../docs/macos.md)): "Rush Hour" from **vodka-macos** ee7f16f, itself from PengVIn 786830e6, GPL-3.0-or-later.

### This Mac

This panel shows the model, chip, CPU and GPU core counts, memory, the macOS version, and the Metal device with its `recommendedMaxWorkingSetSize`. All of it is read from the system.

### Console profile: Series S / Series X

The runtime can present itself as either console. The two differ in how much memory the title gets and how many GPU compute units it is told about.

| Profile | What is passed | Status |
|---|---|---|
| **Xbox Series S** (default) | Nothing: the script passes `--console series-s` itself. | All measured runs use it. |
| **Xbox Series X** | `VICTORY_CONSOLE=series-x` | More title memory (10 + 3.5 GiB) and 52 compute units. Not tested on the M1 Max, so treat it as experimental. |


### Graphics

| Setting | Variable | Notes |
|---|---|---|
| Output | `VICTORY_OUTPUT` | Only the title's own modes: 1280x720, 1664x936, 1920x1080, 2560x1440, 3840x2160. |
| Interface | `VICTORY_UI_SIZE` | The size the HUD and subtitles are laid out for. Usually the same as the output. |
| Render | `VICTORY_FFX_SCALE` | As on the main screen. Experimental: only the modes' own sizes are chosen for them. |
| Textures | `VICTORY_METAL_TEX_MIP_DROP` | 0–3: large textures lose that many of their most detailed levels. 1 is "High". Left alone it is 0 (every level) on a Mac with more than 24 GB and 2 on 24 GB or less (the script's rule). |

### Game-time slow-down

This slider sets `VICTORY_TIME_STEP_MAX`, the longest step of game time that one frame may count. While frames are shorter than the step, game time runs with the clock. When a frame takes longer than the step, game time slows down for that frame:

speed = min(1, step × fps)

| Position | Slows down below | Passed? |
|---|---|---|
| As on the console (1/15 s, default) | 15 fps | No: the game's own limit. No launch script sets the switch (until 12 December 2026 they set 0.25). |
| 0.1 s | 10 fps | `VICTORY_TIME_STEP_MAX=0.1` |
| 0.2 s | 5 fps | `VICTORY_TIME_STEP_MAX=0.2` |
| 0.25 s | 4 fps | `VICTORY_TIME_STEP_MAX=0.25` |

Settings saved by an older ZverDVD with 0.25 (then the default) load as "as on the console".

- **Smaller steps** give smoother motion in heavy scenes. The catch is that timers, physics and AI fall behind the clock.
- **The ⓘ button** has a calculator: type your average fps to see the game-time speed at each position.

### Paths

| Field | Variable | Empty means |
|---|---|---|
| **Game executable** (required) | the script's second argument | — |
| **Data folder** (saves; under Folders) | `VICTORY_DATA_DIR` | `%LOCALAPPDATA%\victory\data` in the Wine prefix (below) |
| **Caches** (shaders, pipelines) | `VICTORY_CACHE_DIR` | `%LOCALAPPDATA%\victory\cache` in the same prefix |
| **Metal cache** | `VICTORY_METAL_CACHE` (a Mac path, passed as it is) | ZverDVD's own folder, `~/Library/Caches/ZverDVD/metal` (made at the first run); where a **Caches** folder outside the prefix is chosen, nothing is passed and the bridge keeps its Metal cache in that folder (a folder inside the prefix reaches the game as `C:\…`, which the bridge cannot use: ZverDVD's own folder is passed then) |
| **Wine prefix** | `WINEPREFIX` | `target/wineprefix-play` of the repository; with the ARM64 Wine `target/wineprefix-arm64`. One chosen here is the Wine's under Rosetta 2, and that Wine runs |

- **Path conversion.** You pick Mac paths. ZverDVD turns them into the paths Wine sees: `C:\…` inside the prefix's `drive_c`, `Z:\…` for anything else.
- **Saves.** The data folder keeps one `<title id>/{saves, storage, temp}` folder per title. ZverDVD counts the save files there (files, at any depth: the game makes `saves/<user id>/` at its first start, before anything is saved) and shows the number under the field.
- **Caches.** A new cache folder means the first run is cold: shaders are translated again.
- **Metal cache.** The bridge's shader cache and pipeline archive, kept between runs: without a folder every run would compile its Metal shaders and pipelines again, which is stutter in the first minutes, so ZverDVD passes a folder of its own when you choose none (it is what the repository's README passes as `VICTORY_METAL_CACHE` on the command line). Choose another to keep the cache elsewhere; a Metal cache set by hand among the switches wins over the field.
- **Wine prefix.** The prefix holds the game's data and caches wherever the fields above are empty, so a run in another prefix has neither your saves nor the translated shaders. If you have run the game from a terminal in a prefix of your own, choose that prefix here (and your data folder under Folders) to get the same run. Under the field ZverDVD names the prefix a run would use and says, in amber, when it is not there yet (Wine then makes a new, empty one). **Stop** ends everything that runs in the chosen prefix, and the launch script does the same before a run: choose only a prefix made by these scripts, never another program's (a CrossOver bottle), which this Wine would also rebuild for itself. Play always runs in the prefix the window names, whatever `WINEPREFIX` the app itself was started with.

### Flag preset and Extra flags

The switches ZverDVD knows are listed in one catalogue, in Russian, Portuguese (Brazil), English and Ukrainian. For each one it gives:
- category and status;
- group and dependencies;
- what it does, what it gives, what it doesn't give, its risks and its source.

Presets:

| Preset | What it is |
|---|---|
| **Recommended** (default) | Nothing set by ZverDVD: the `zverdvd` profile as it is, with no diagnostics. |
| **Stable** | For now the same as Recommended. |
| **Diagnostics** | Recommended plus the CPU/GPU timing lines the measurements are read from. |
| **Custom** | Whatever you set yourself. |

**Extra flags…** opens the full list:
- **ⓘ** on any switch shows its card;
- switches that are dead on Metal or empty are hidden until you tick **Show «dead on Metal» and «empty»**.

How a switch reaches the run:
- **No value in ZverDVD:** the switch is not passed. The script's value (shown in grey as "script: …": the profile's) or the program's own default applies.
- **Turning off a switch the script sets:** ZverDVD passes `=0`, or an empty value for lists. The scripts treat an empty value as set.
- **Grouped switches:** a group with a main switch (`MESH_PULL`, `STREAM_FAST`, the heap sync) is switched as a whole. Parts of `STREAM_FAST` follow it unless set themselves.
- **Numbers:** they always go into the environment with a decimal point, whatever the interface language. `14,4` typed into a field is passed as `14.4`.

The catalogue is read from the repository. To change it, edit it there and restart ZverDVD; no rebuild is needed. The copy inside the app is used only when the repository's file is not found.

**What the mode sets.** Advanced has the whole list for the mode chosen, each switch with its value on this Mac and under it a line on what it does; the field above it searches the names and the lines. The lines are in the same four languages. A switch that a profile, a mode or the launch script sets needs one there: a test names those without.

### Launch

- **Checks.** Before a run ZverDVD checks for:
  - the repository and Wine (`target/wine-arm64/bin/wine` or `target/wine-cx/bin/wine`);
  - the Metal shader converter;
  - the bridge and our program (with the ARM64 Wine both: the native one and the x86-64 one; the script takes the native one, unless `FORJAVI_EXE=x86_64` asks for the other);
  - the game executable and the folders.

  If anything is missing, **Play** starts nothing and opens **Folders**, where the reason is shown.
- **The game's own files.** ZverDVD compares the archives and sets of textures in the game's folder with the list the folder itself has, and looks whether an archive was copied or downloaded to its end: an empty one, one with zeros at its beginning or end, one of whole 64 KiB blocks. This is a hint under **Folders** and never stops **Play**; files changed by a mod are not told of, and nothing is written there. An archive cut off at another length is not noticed.
- **A run still alive.** If our program or Wine's server from an earlier run is still running, ZverDVD only warns: the script itself waits for it for up to 180 s.
- **Stop** ends the prefix's Wine server (`wineserver -k`), then the script.
- **Copy the command** gives the same run as a Terminal command, to be run from the repository root.

## Logs

Every run writes one log to `runs/` in the repository, named `<yyyymmdd_hhmmss>_zverdvd.log`. **Open the logs folder** opens it.

The log begins with a header:
- the commit;
- when our program and the Metal bridge were built;
- the switches given from outside.

After the header come the runtime's lines. With the Diagnostics preset these include the per-frame CPU/GPU timing lines.

## Settings and languages

- **Settings file:** `~/Library/Application Support/ZverDVD/settings.json`. On first start, ZverDVD reads the settings of the older launcher folder if there are any.
- **Environment:** `VICTORY_*` variables from the environment ZverDVD was opened in are not passed to the run. Only what the command shows is passed.
- **Settings window (⌘,):**
  - **Interface language:** English (UK), which is what it opens in, Russian, Portuguese (Brazil) or Ukrainian. "As the system" goes by the first of the system's languages: Russian, any Portuguese and Ukrainian give theirs, anything else English.
  - **Repository folder**.

## Screenshots without screen recording

The windows are drawn off screen, and no game is started:

```sh
tools/macos/zverdvd/build/ZverDVD.app/Contents/MacOS/ZverDVD --snapshot <folder> [--snapshot-exe <path>]
```

For each language it writes:
- the main window in each mode, Advanced and Folders;
- in Russian and Ukrainian only, Balanced's states (`state-…`): ready, running, a file missing, a run that failed, HDR off, frame generation off, a screen without HDR, each level of Mac in each mode it is offered (`state-level-…`), Quality chosen in Advanced on a base Mac (`state-own-settings…`);
- the time slider's help;
- Extra flags;
- one switch's ⓘ card;
- the performance test's screens (`--snapshot-bench <log>` adds those with numbers, from a finished test's log).

It also writes one Russian Advanced with a 0.1 s step, Series X and a budget typed as "14,4", and the commands of the modes.

## Setup

For whoever has neither the sources nor the developer tools: the engine (Wine, our program, the Metal bridge, the scripts) ready-made, installed by the window into `~/Library/ZverDVD`. It comes from this version's release page (`Release.engineAddress`), and there is one for macOS 27 and newer only. The network is asked for nothing before the download itself (but see "Build for ARM"). To try an engine from elsewhere: `ZverDVD --settings <a file> --engine-from <a folder with an engine and its .sha256>`; it is installed into the same place.

| Step | What is done |
|---|---|
| **Your Mac** | macOS 27 or newer and 4 GB free. **I already have a build** takes a checkout of your own instead. |
| **Apple's toolkit** | The player downloads the Game Porting Toolkit from Apple. Downloads is looked through every two seconds while the page is open, and each .dmg judged by what is in it: 4.0 beta 4 or newer is needed. |
| **Engine** | Download, sha256, unpacking beside the engine there is, Apple's files, a first start. Only then does it take its place, so whatever fails, all is as it was. Pause stops the download, and Continue goes on from there. It has the ARM64 Wine. |
| **Game folder** | The program the game's own description names, else the largest 64-bit one. Nothing in it is changed. |

Saves: the Wine folder lies outside the engine, and an update does not touch it. Whoever comes from a checkout (Folders, "Install the ready-made engine") keeps their saves where they are: the folder is named (`VICTORY_DATA_DIR`), not copied. At the end the shaders can be prepared before the first start (`ZV_TRANSLATE_AHEAD=1`); Skip leaves the rest to the game. The log is `~/Library/Logs/ZverDVD/setup.log`; "Copy details" puts its end on the clipboard without the home folder's name, and sends nothing. An engine has a list of its own files with their sums, and the launch script starts only what is on it. Setup follows WinMac's (see the notices in the repository).

### Build for ARM

For whoever plays from a checkout on macOS 27 or newer: where the row **Version** says x86 because the ARM64 Wine is not built, its key **Build for ARM** does what `./setup.sh` does in Terminal, in the same window. **Folders** has it too, as **Build ARM again** once it is there (after an update of the sources), and before macOS 27 as **Build** where a part of the x86 build is missing. (Run for real once, on an M1 Max on 31 December 2026, with the downloads there already; the tests have stand-ins for all that is built.)

- First it looks at what the Mac lacks (`./setup.sh --check --wine arm64`, which changes nothing): free space, Rosetta 2, Apple's developer tools and their licence, Homebrew, a folder in the way. Each has a key that opens the window of macOS or the page it is got from, and the page sees by itself when it is there. Apple's toolkit is asked for as in Setup.
- Then `./setup.sh --app --wine arm64` runs in a group of processes of its own, with no input. Six stages and the time so far are shown; a percentage it does not have. **To the main window** leaves it at work behind, **Cancel** ends all of it, and so does closing ZverDVD. The Mac is kept awake meanwhile.
- All is made beside what is played with. The last step puts it in place (`tools/macos/setup-place.sh`, by a note in `target/setup-place`); cut off there, it is brought to its end by the next start of ZverDVD, of the game or of the setup, and where a part cannot be put in place all of what was there before goes back. A Wine folder that is there, with the saves in it, is never replaced.
- Before that all of it is tried in a Wine folder made for it: both `victory.exe` and the Metal bridge in the ARM64 Wine, and where the Wine under Rosetta 2 is there, its `victory.exe` and its bridge, which is built with them, in that one.
- A game started meanwhile makes it stand still, and it goes on when the game has ended. If ZverDVD itself ends without a word meanwhile (a crash), the building that stands still is ended too, as by **Cancel**. While the new build is tried (stage 6) no game can be started.
- If this version's ready-made engine is on the release page, **Ready-made engine** is offered beside it, for which nothing is built and no tools are needed. For that the page is asked once, when the window is opened.

The other reasons for x86 have a key as well: the usual Wine folder again (the saves played with stay in use), ARM in place of `FORJAVI_EXE=x86_64`, and the ARM engine in place of an x86 one.

## Licence

GPL-3.0-or-later, like the rest of the repository. The window's picture is drawn dot by dot in code. The song is computed when the app is built (no sound file is in the repository; it needs python3 with numpy), and a build without it plays a short tune computed by the app; both were made for ZverDVD. No font or recording of anyone else's is in the app. The text is in Menlo, which macOS has.
