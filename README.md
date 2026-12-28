# ZverDVD

**A console runtime for Macs with Apple Silicon. Made for M1 and M2, tuned on the MacBook Pro M1 Max.**

**The fastest port on the M1 Max and the M2 Max, confirmed by measurements.**

![The ZverDVD 0.6 launcher](https://github.com/Animacustoms/ZverDVD_M1_Max/releases/download/zverdvd-v0.6.0/launcher-0.6.png)

> **There are no game files here**, neither in this repository nor in the releases. You need your own copy of the console build.

**Contents:** [What it does](#what-it-does) · [New in 0.6.0](#new-in-060) · [Install and play](#install-and-play) · [Modes](#modes) · [Frame rates](#frame-rates) · [Known problems](#known-problems) · [Help us test](#help-us-test) · [Build](#build) · [Documentation](#documentation) · [Credits and origins](#credits-and-origins)

## What it does

- **Native Metal.** The console's GPU programs are translated to Metal and run on a graphics layer of our own.
- **Built for M1 and M2.** These chips have no hardware ray tracing and no hardware mesh shading, and the port is made around that.
- **The full world.** Streets, buildings and textures load in full, at top speed too.
- **MetalFX upscaler.** Apple's temporal upscaler with a sharpening pass.
- **Frame generation.** One generated frame between two real ones.
- **HDR.** HDR10 output on displays that support it, with frame generation too.
- **DualSense.** Over USB or Bluetooth: adaptive triggers, rumble and PlayStation button pictures; haptic feedback over USB.
- **Mouse and keyboard.** A first version.
- **Screen effects on demand.** Vignette, dark screen edges, depth of field, heat haze and the aiming vignette can each be turned off.
- **Smooth fast turns.** The game's cap on camera turn between frames is removed.

## New in 0.6.0

- **Faster in every mode.** The numbers are under [Frame rates](#frame-rates).
- **A ready-made engine for macOS 27 and newer.** The launcher installs everything: no Terminal, no Homebrew, no building.
- **ARM64.** On macOS 27 and newer both Wine and our own program are ARM64 code. Only the game's own code still goes through Apple's translator.
- **Four modes with clear names:** Recommended, Quality, Balanced and Speed.
- **Picture fixes:** flickering light on concrete, beams and guard rails, dark stripes in the sun's shadows, rings on concrete roads in the headlights.
- **A new launcher:** a new look, a song of its own (off by default), Ukrainian beside English, Russian and Portuguese.

The full list, with the versions before, is in [What's new](WHATS-NEW.md).

## Install and play

You need a Mac with Apple Silicon, 32 GB of memory and your own copy of the game. Macs with 16 to 24 GB have modes of their own, but nobody has tried them on such a Mac yet.

### macOS 27 and newer

1. Download the app from the [latest release](https://github.com/Animacustoms/ZverDVD_M1_Max/releases/latest) and open it. It is not signed with an Apple Developer ID: here is [how to open it the first time](tools/macos/zverdvd/README.md#opening-an-unsigned-app).
2. Follow the setup. You download Apple's Game Porting Toolkit (4.0 beta 4 or newer) yourself, free from developer.apple.com. The launcher downloads our engine and asks where your copy of the game is.
3. Choose a mode and press **Play**.

### macOS 15 to 26

There is no ready-made engine for these versions yet. [Build it from source](#build), then choose the built folder in the launcher under **Folders**.

### Good to know

- **The first run is long, and the screen stays black for several minutes. This is normal:** the game's shaders are being translated. Do not close the game: the picture comes in part by part. Later runs start quickly, but each place you have not been to yet still stutters for some seconds, the first time only: the shaders are built as you play, through the whole game.
- **More about the launcher** is in [its own guide](tools/macos/zverdvd/README.md).

## Modes

| Mode | Drawn at | Shown at | Frame generation |
|---|---|---|---|
| **Recommended** | 1152x648 | 1664x936 | on, can be turned off |
| **Quality** | 1280x720 | 1920x1080 | off, can be turned on |
| **Balanced** | 1024x576 | 1664x936 | off, can be turned on |
| **Speed** | 896x504 | 1664x936 | off, can be turned on |

On a Mac with 24 GB or less Recommended draws at 1024x576. HDR is on in Recommended and off in the other modes until you turn it on. Every mode can be chosen on every Mac under **Advanced**.

## Frame rates

### Version 0.6.0, 28 December 2026

MacBook Pro M1 Max, 32 GB, macOS 27.3. One run each, with nothing measuring beside it.

| Mode | Average fps | On screen | 1% low | Fastest 10 % of frames | Best 5 s | Best 10 % of 5 s windows | Worst 10 % of 5 s windows | GPU a frame |
|---|---|---|---|---|---|---|---|---|
| **Recommended** | **23.0** | **46.0** | 16.5 | 31.8 | 24.7 | 24.5 | 20.2 | 40.7 ms |
| **Quality** | **21.4** | — | 15.5 | 27.8 | 23.1 | 23.0 | 19.4 | 44.1 ms |
| **Balanced** | **24.4** | — | 16.6 | 33.0 | 26.4 | 26.2 | 21.4 | 38.6 ms |
| **Speed** | **25.4** | — | 17.2 | 33.8 | 28.3 | 27.9 | 22.2 | 36.6 ms |

**On screen** is the average with generated frames. They make movement look smoother; the game itself still runs at its real frame rate, and every other column counts real frames only. No run had a crash or a GPU error.

The benchmark is Rush Hour, of the [VODKA project](https://github.com/mathiash98/vodka-macos), which adapted it from PengVIn. We thank both for making it open.

### All versions

Until 20 December the scenes and picture sizes differ from row to row, so those rows show the direction and cannot be compared with one another.

| Date | Output | Scene | fps | GPU ms a frame |
|---|---|---|---|---|
| 6–8 Dec | 1280x720 | Standing scene | 7.1 → 16.0 | 139.7 → 60.1 |
| 10 Dec | 1920x1080 | Standing / driving | 16.3 / 15.1 | 60.7 / 61.9 |
| 13 Dec | 1920x1080 | Owner's driving, first 20 min, real frames | 15.1 | 61.4 |
| 13 Dec | 1920x1080 | Prologue cutscenes, real frames | about 17 | 55.3 |
| 13 Dec | 1920x1080 | Owner's driving with `mvfg` frame generation, on screen | about 29–30 | — |
| 16 Dec | 1920x1080 | Owner's driving, 4-minute runs, real frames | 15.1–15.8 | 57.9–62.5 |
| 17 Dec | 1920x1080 | Classic title gameplay, 28 minutes, real frames | 19.5 | 47.8 |
| 20 Dec | 1920x1080 | Ordinary play, 26 minutes, real frames, no diagnostic switches | 23.6 | 38.5 |
| 25 Dec, 0.5.0 | 1664x936 | Rush Hour, i just want to play now | 20.5 | 45.6 |
| 25 Dec, 0.5.0 | 1664x936 | Rush Hour, i just want to play now, the set for 24 GB or less | 21.4 | 43.0 |
| 25 Dec, 0.5.0 | 1920x1080 | Rush Hour, Max | 19.4 | 48.4 |
| 25 Dec, 0.5.0 | 1280x720 | Rush Hour, Max | 20.3 | 40.7 |
| 25 Dec, 0.5.0 | 1280x720 | Rush Hour, Pro | 23.1 | 37.7 |
| 28 Dec, 0.6.0 | 1664x936 | Rush Hour, Recommended | 23.0 | 40.7 |
| 28 Dec, 0.6.0 | 1920x1080 | Rush Hour, Quality | 21.4 | 44.1 |
| 28 Dec, 0.6.0 | 1664x936 | Rush Hour, Balanced | 24.4 | 38.6 |
| 28 Dec, 0.6.0 | 1664x936 | Rush Hour, Speed | 25.4 | 36.6 |

How we measure, and the older results in full: [Measurements](docs/MEASUREMENTS.md).

### On other Macs

Measured by their owners on version 0.5.0 at 1080p, frame generation off. The scenes are not those of the benchmark.

| Mac | What was played | Real fps |
|---|---|---|
| M2 Max, 38-core GPU, 32 GB ([Odysseus101010](https://github.com/Animacustoms/ZverDVD_M1_Max/issues/17)) | Free play at the wheel, read from the counter on screen | 22 to 30; 30.0 on the motorway, 26.5 on a country road |
| M2 Max, 30-core GPU, 32 GB ([Neophrom](https://github.com/Animacustoms/ZverDVD_M1_Max/issues/16)) | The opening of the story, 205 s, from the log, five screen effects off | 24.6 on average; 22.3 to 28.0 by scene |

## Known problems

- **The sound.** It can break up and stutter. The car radio makes it easiest to hear, because it never pauses, and other sounds on top of it make it worse. Some cutscenes run in slow motion while the frame rate stays high; the sound may be the cause, we have not confirmed it yet. We have not found a simple and exact fix, and it is not our first priority now: frame rate and picture come first. If you can fix it, we will be grateful for a pull request. If nobody does, we will do it ourselves, a little later.
- **Mouse and keyboard** have not been played with for long. Please tell us what is wrong.
- **Thin things far away,** such as power lines, can look broken up into dashes.
- **An Xbox pad has no rumble.** It is turned off as a guard against a hang of the input.
- **The Series X console profile** is slower on the M1 Max than Series S and takes more memory.

## Help us test

We have one Mac, so your reports matter. Wanted most of all:

- M1, M1 Pro and M1 Ultra, M2, M2 Pro and M2 Ultra: we have no results from any of them;
- M2 Max with version 0.6.0;
- any Mac with 16 or 24 GB.

Any other Mac with Apple Silicon is welcome too. [Open an issue](https://github.com/Animacustoms/ZverDVD_M1_Max/issues/new) and say what you did, what happened, which Mac you have and which version of macOS. The best numbers come from the launcher's own **Benchmark** and from the log.

What we are after first of all is a steady 30 fps in every mode. Thank you to everyone who has tested so far.

## Build

You need:

- macOS 15 or newer, Xcode Command Line Tools, Homebrew, rustup and Rosetta 2;
- Apple's Game Porting Toolkit, its `.dmg` in Downloads: 4.0 beta 4 or newer on macOS 27 and newer, 4.0 beta 3 or newer before;
- 17 GB of free disk space on macOS 27 and newer, 15 GB before. The shader cache and your copy of the game come on top.

Take the code with `git clone`, not as a ZIP: the scripts ask git which commit they are at.

```sh
git clone https://github.com/Animacustoms/ZverDVD_M1_Max.git
cd ZverDVD_M1_Max
./setup.sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"

# the Metal bridge, on macOS 27 and newer:
VICTORY_BRIDGE_ARCH=arm64 sh tools/macos/metal-bridge.sh target/metal-arm64 tools/macos/gnullvm-cc.sh
# the Metal bridge, on macOS 15 to 26:
sh tools/macos/metal-bridge.sh target/metal-forja tools/macos/gnullvm-cc.sh
```

Then choose the folder in the launcher, or start the game from Terminal:

```sh
VICTORY_METAL_CACHE="$HOME/zverdvd-cache" tools/macos/forjavi-play.sh zverdvd 'Z:\path\to\your\copy\of\the\game'
```

`zverdvd` is the profile of Quality, `zverdvd_eco` that of Balanced. Step by step, with updating, the choice of Wine and saved games: [Using ZverDVD](docs/USAGE.md).

## Documentation

| | |
|---|---|
| [What's new](WHATS-NEW.md) | Every version, change by change |
| [The launcher](tools/macos/zverdvd/README.md) | Its windows, settings and benchmark |
| [Using ZverDVD](docs/USAGE.md) | Building and playing from Terminal, step by step |
| [Switches](docs/SWITCHES.md) | What the modes set, and what each switch gave when measured |
| [Measurements](docs/MEASUREMENTS.md) | How we measure, and the older results |
| [Playbook](docs/PLAYBOOK.md) | What we tried, what failed and why |

## Credits and origins

ZverDVD is a fork of [ForjaVI](https://github.com/devkingsos/ForjaVI) by devkingsos, which builds on *VIctory* and *ApplePickerVI* by halfwave50, Marvis, Pragyaan Gaur, maxdp66 and their contributors.

It also contains work from these projects, all under GPL-3.0 or later: [vodka-macos](https://github.com/mathiash98/vodka-macos), [WinMac](https://github.com/sahib453/WinMac), [HybridMac](https://github.com/TheHandsomeShr3k/HybridMac), [Florida](https://codeberg.org/RobinWithoutBatman/florida-driving-sim), [larp-macos](https://git.gtahub.st/baghdady92usa/larp-macos), [BareMetalVI](https://github.com/BareMetalVI/BareMetalVI) and [macbox-gdk](https://github.com/srt54558/macbox-gdk). What came from whom is in [Credits](docs/CREDITS.md); every source with its author, commit and licence is in the [notices](NOTICE.txt).

**Thank you** to everyone who sent pull requests, issues, patches and measurements: [Asypse](https://github.com/Asypse), [h2o-cbr](https://github.com/h2o-cbr), [kettoke](https://github.com/kettoke), [KnutKowalski](https://github.com/KnutKowalski), [Neophrom](https://github.com/Neophrom) and [Odysseus101010](https://github.com/Odysseus101010).

This project is not affiliated with or endorsed by the publisher of any game, Microsoft or Apple.

## License

[GPL-3.0-or-later](LICENSE).
