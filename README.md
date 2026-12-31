# ZverDVD

**A console runtime for Macs with Apple Silicon. Made for M1 and M2, tuned on the MacBook Pro M1 Max.**

**The fastest port on the M1 Max and the M2 Max, by the results on [MetalWatch](https://metalwatch-vi.github.io/).**

![The ZverDVD 0.6.9 launcher](https://github.com/Animacustoms/ZverDVD/releases/download/zverdvd-v0.6.9/launcher-0.6.9.png)

> **There are no game files here**, neither in this repository nor in the releases. You need your own copy of the console build.

## Next goal: the weakest Macs

> **I bought a base MacBook Air M1: 8 GB of memory, 256 GB of storage, no fan. My ambitious goal is a build that is really playable on it.**
>
> It will be hard: today the port needs far more memory than that Mac has, so I can't promise a date or a frame rate yet.
>
> The port is built with Claude. If you'd like to support it, I'd be grateful for a gift Claude subscription.

**Contents:** [What it does](#what-it-does) · [New in 0.6.9](#new-in-069) · [Install and play](#install-and-play) · [Modes](#modes) · [Frame rates](#frame-rates) · [Known problems](#known-problems) · [Help us test](#help-us-test) · [Build](#build) · [Documentation](#documentation) · [Credits and origins](#credits-and-origins)

## What it does

- **Native Metal.** The console's GPU programs are translated to Metal and run on a graphics layer of our own.
- **Built for M1 and M2.** These chips have no hardware ray tracing and no hardware mesh shading, and the port is made around that.
- **The full world.** Streets, buildings and textures load in full, at top speed too.
- **MetalFX upscaler.** Apple's temporal upscaler with a sharpening pass.
- **Frame generation.** One generated frame between two real ones.
- **HDR.** HDR10 output on displays that support it, with frame generation too.
- **DualSense.** Over USB or Bluetooth: adaptive triggers, rumble and PlayStation button pictures; haptic feedback over USB.
- **Mouse and keyboard.** A first version.
- **A menu over the game.** The counter, frame generation, HDR, the screen effects and the mouse's speed, without leaving the game.
- **Screen effects on demand.** Vignette, dark screen edges, depth of field, heat haze and the aiming vignette can each be turned off.
- **Smooth fast turns.** The game's cap on camera turn between frames is removed.

## New in 0.6.9

- **Metal 4.** On macOS 26 and newer the game's work goes to the GPU through Metal 4.
- **A menu over the game.** Press fn+F10, or View and Menu together on a pad. fn+F9 shows and hides the frame-rate counter.
- **Fast unpacking in every mode.** Streamed data is unpacked by a helper built for Apple silicon.
- **Build for ARM.** If you play from the sources on macOS 27 or newer, the launcher builds the ARM version itself.
- **Mouse and keyboard on ARM.** New, and we have not tried it in the game ourselves: please tell us how it goes.

The menu has not been checked by eye in the game yet either. The full list, with rivers and pools, a second display and what we know to be wrong, is in [What's new](WHATS-NEW.md).

## Install and play

You need a Mac with Apple Silicon, 32 GB of memory and your own copy of the game. Macs with 16 to 24 GB have modes of their own, but nobody has tried them on such a Mac yet.

### macOS 27 and newer

1. Download the app from the [latest release](https://github.com/Animacustoms/ZverDVD/releases/latest) and open it. It is not signed with an Apple Developer ID: here is [how to open it the first time](tools/macos/zverdvd/README.md#opening-an-unsigned-app).
2. Follow the setup. You download Apple's Game Porting Toolkit (4.0 beta 4 or newer) yourself, free from developer.apple.com. The launcher downloads our engine and asks where your copy of the game is.
3. Choose a mode and press **Play**.

If you play from the sources instead, the launcher builds the ARM version for you: press **Build for ARM**.

### macOS 15 to 26

There is no ready-made engine for these versions yet. [Build it from source](#build), then choose the built folder in the launcher under **Folders**. We have not tested 0.6.9 on these versions ourselves: our Mac runs macOS 27.3. Please tell us how it goes.

### Good to know

- **The first run is long, and the screen stays black for several minutes. This is normal:** the game's shaders are being translated. Do not close the game. It happens once, and again after an update. Judge the speed by the second run.
- **More about the launcher** is in [its own guide](tools/macos/zverdvd/README.md).

## Modes

| Mode | Drawn at | Shown at | The world |
|---|---|---|---|
| **Ultra** | 1280x720 | 1920x1080 | The game's own distance, people and vehicles |
| **Quality** | 1280x720 | 1920x1080 | Detailed models to a shorter distance, half the people and vehicles |
| **Balanced** (chosen at first) | 1120x630 | 1920x1080, or 1664x936 | As in Quality |
| **Speed** | 896x504 | 1664x936 | A still shorter distance, half the people and vehicles |

The launcher offers Ultra and Quality on a Max or Ultra chip with 32 GB or more; on other Macs they are under **Advanced**. With 24 GB or less, Balanced draws 1024x576 and shows 1664x936. **If you played in Quality before, choose Ultra for the same size and world.**

Quality and Balanced follow the modes of the same names in [WinMac](https://github.com/sahib453/WinMac), so that the two ports can be compared fairly. To compare, turn frame generation and rays off there and choose MetalFX.

## Frame rates

### Version 0.6.5, 28 December 2026

These are the figures of 0.6.5. There is no table for 0.6.9 yet.

MacBook Pro M1 Max, 32 GB, macOS 27.3, HDR on, frame generation off. One run of each mode, one after another, after a restart of the Mac. Real frames only.

| Mode | Average fps | Fastest 10 % of frames (about) | Best 5 s | Best 10 % of 5 s windows | Worst 10 % of 5 s windows | 1% low | GPU a frame |
|---|---|---|---|---|---|---|---|
| **Ultra** | **21.2** | **28.0** | 23.9 | **23.6** | 18.6 | 15.0 | 43.4 ms |
| **Quality** | **23.1** | **31.6** | 24.8 | **24.7** | 20.9 | 16.9 | 41.8 ms |
| **Balanced** | **24.1** | **32.8** | 26.0 | **25.9** | 22.0 | 17.1 | 39.4 ms |
| **Speed** | **25.7** | **33.6** | 29.8 | **29.2** | 23.1 | 18.2 | 34.9 ms |

The benchmark is Rush Hour, of the [VODKA project](https://github.com/mathiash98/vodka-macos), which adapted it from PengVIn. We thank both for making it open.

### How it got here

All on the same M1 Max, real frames only. Until 20 December the scenes differ from row to row, so those rows show the direction and are not an exact comparison.

| Date | Stage | Output | fps | GPU a frame |
|---|---|---|---|---|
| 6 Dec | First measurements, standing still | 1280x720 | 7.1 | 139.7 ms |
| 8 Dec | Two days later, also standing still | 1280x720 | 16.0 | 60.1 ms |
| 13 Dec | Driving at full output | 1920x1080 | 15.1 | 61.4 ms |
| 17 Dec | 28 minutes of play | 1920x1080 | 19.3 | 49.7 ms |
| 20 Dec | 26 minutes of play | 1920x1080 | 23.6 | 38.5 ms |
| 25 Dec | **0.5.0**, benchmark, Max | 1920x1080 | 19.4 | 48.4 ms |
| 28 Dec | **0.6.0**, benchmark, Quality | 1920x1080 | 21.4 | 44.1 ms |
| 28 Dec | **0.6.5**, benchmark, Ultra | 1920x1080 | 21.2 | 43.4 ms |

Max, Quality of 0.6.0 and Ultra are three names of one mode: 1280x720 with the game's own distance, people and vehicles. The benchmark is another scene than the play above it, so do not compare across that line. The 0.5.0 and 0.6.0 runs had HDR off and the 30 fps limit.

How we measure, and the older results: [Measurements](docs/MEASUREMENTS.md).

### On other Macs

Measured by their owners on version 0.5.0 at 1080p, frame generation off. The scenes are not those of the benchmark.

| Mac | What was played | Real fps |
|---|---|---|
| M2 Max, 38-core GPU, 32 GB ([Odysseus101010](https://github.com/Animacustoms/ZverDVD/issues/17)) | Free play at the wheel, read from the counter on screen | 22 to 30; 30.0 on the motorway, 26.5 on a country road |
| M2 Max, 30-core GPU, 32 GB ([Neophrom](https://github.com/Animacustoms/ZverDVD/issues/16)) | The opening of the story, 205 s, from the log, five screen effects off | 24.6 on average; 22.3 to 28.0 by scene |

## Known problems

- **The first runs.** Many shaders are built only when the game first needs them. Until then you can see stutters, missing textures or black cars for a moment. It fades as you play; if something is still missing, restart the game.
- **Sound.** Short clicks can remain, and music can sound a little strained.
- **The start.** Wine can still crash or hang before the game's window. If it hangs, stop it and press **Play** again.
- **Mouse and keyboard** have not been played with for long, and on ARM we have not tried them in the game at all.
- **One long frame now and then** with Metal 4, as when the scene changes. We have not found the cause yet.
- **View or Menu pressed alone** reaches the game up to 80 ms later, for the menu over the game waits for the other one. `VICTORY_MENU=0` among the extra flags under **Advanced** takes that menu away.
- **Thin things far away,** such as power lines, can look broken up into dashes.
- **An Xbox pad has no rumble.** It is turned off as a guard against a hang of the input.

If a problem keeps coming back, please send us the log.

## Help us test

Our numbers come from one Mac, so your reports matter. We have no results yet from:

- M1, M1 Pro, M1 Ultra, M2, M2 Pro and M2 Ultra;
- M3 and newer. These chips trace rays in hardware; if results come in, I will work on ray tracing for them;
- any Mac with 16 or 24 GB.

[Open an issue](https://github.com/Animacustoms/ZverDVD/issues/new) with your Mac, your version of macOS, what you did and what happened. The best numbers come from the launcher's own **Benchmark** and from the log.

The goal is a steady 30 fps in every mode. Thank you to everyone who has tested so far.

## Build

You need:

- macOS 15 or newer, Xcode Command Line Tools, Homebrew, rustup and Rosetta 2;
- Apple's Game Porting Toolkit, its `.dmg` in Downloads: 4.0 beta 4 or newer on macOS 27 and newer, 4.0 beta 3 or newer before;
- 17 GB of free disk space on macOS 27 and newer, 15 GB before. The shader cache and your copy of the game come on top.

Take the code with `git clone`, not as a ZIP: the scripts ask git which commit they are at.

```sh
git clone https://github.com/Animacustoms/ZverDVD.git
cd ZverDVD
./setup.sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
```

Then choose the folder in the launcher, or start the game from Terminal:

```sh
VICTORY_METAL_CACHE="$HOME/zverdvd-cache" tools/macos/forjavi-play.sh zverdvd 'Z:\path\to\your\copy\of\the\game'
```

`zverdvd` is the profile of Ultra, and with a few lines over it that of Quality and of Balanced; `zverdvd_eco`, with a few over it, that of Speed. Step by step, with updating, the choice of Wine and saved games: [Using ZverDVD](docs/USAGE.md).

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

**Thank you** to everyone who sent pull requests, issues, patches and measurements: [Asypse](https://github.com/Asypse), [h2o-cbr](https://github.com/h2o-cbr), [kettoke](https://github.com/kettoke), [KnutKowalski](https://github.com/KnutKowalski), [Necrom4](https://github.com/Necrom4), [Neophrom](https://github.com/Neophrom), [niebielistki](https://github.com/niebielistki) and [Odysseus101010](https://github.com/Odysseus101010).

This project is not affiliated with or endorsed by the publisher of any game, Microsoft or Apple.

## License

[GPL-3.0-or-later](LICENSE).
