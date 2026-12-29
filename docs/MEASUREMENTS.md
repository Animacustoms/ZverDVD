# Measurements

How frame rates are measured, and what was measured before Rush Hour became the standard. The table of all versions is [below](#all-versions); the current numbers, and the main stages on the way to them, are in the [README](../README.md#frame-rates).

## How we measure

- **One standard.** Since 23 December frame rates are measured with VODKA's Rush Hour alone, with the profile as a player gets it and no diagnostic switch. What came before is below, under [Earlier measurements](#earlier-measurements).
- **Warm cache.** The first run after a rebuild of the shaders or the bridge only warms the cache and is not counted.
- **Everything logged.** Each log starts with the commit, the build times and every `VICTORY_*` switch; a run is checked against the intended set before its numbers are used.
- **Quiet Mac.** No builds or tests run during a measured run; the background load is logged once a minute.
- **A/B within one run.** A switch's effect is taken from one Rush Hour run in which it goes on and off every 64 frames. Before that it was two runs with it against two without.
- **Apple's shader converter.** The runs of 28 December used the one of 19 October; the ready-made engine takes the one in Game Porting Toolkit 4.0 beta 4. Outside the game about 2,400 of our programs came out with the same instructions from both.

What we tried, what failed and why — see [docs/PLAYBOOK.md](PLAYBOOK.md).

## Earlier measurements

The results of the versions before, back to 6 December. The figures are kept as they were written then; the words "this build" and "the table above" are of their day.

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
| 28 Dec, 0.6.0 | 1920x1080 | Rush Hour, Ultra (then Quality) | 21.4 | 44.1 |
| 28 Dec, 0.6.0 | 1664x936 | Rush Hour, Balanced (of 0.6.0) | 24.4 | 38.6 |
| 28 Dec, 0.6.0 | 1664x936 | Rush Hour, Speed | 25.4 | 36.6 |
| 28 Dec, 0.6.5 | 1920x1080 | Rush Hour, Balanced | 24.1 | 39.4 |
| 28 Dec, 0.6.5 | 1920x1080 | Rush Hour, Quality | 23.1 | 41.8 |
| 28 Dec, 0.6.5 | 1920x1080 | Rush Hour, Ultra | 21.2 | 43.4 |
| 28 Dec, 0.6.5 | 1664x936 | Rush Hour, Speed | 25.7 | 34.9 |

The 0.6.0 rows were measured with the 30 fps limit, most of them with HDR off, so they are not a direct comparison with 0.6.5.

### Before Rush Hour

Everything measured before Rush Hour became the standard: free play, drives and standing scenes, each run different from the next.

**Free play, 20 and 17 December** (20 December: 1920x1080 output in a 1720x938 window, 26 minutes of the owner's ordinary play, real frames, no frame generation, no diagnostic switches):

| | Average fps | Median frame | 1% low | Best 5 s | Best 10 % of 5 s windows | Worst 10 % of 5 s windows | GPU a frame | Frames of 100 ms or more | Peak GPU memory | Crashes |
|---|---|---|---|---|---|---|---|---|---|---|
| **20 December**, 24.8 minutes after loading | **23.6** | 40.7 ms | 13.4 fps | 28.9 fps | 27.1 fps | 18.2 fps | 38.5 ms | 0.09 % | 16.1 GiB | none |
| 17 December, 26.8 minutes after loading | 19.3 | 50.6 ms | 10.5 fps | 25.8 fps | 23.3 fps | 16.0 fps | 49.7 ms | 0.65 % | 15.3 GiB | none |

- Average, median, 1% low, GPU time and long frames are over the whole play after loading; the three 5 s window columns are over the game world alone (menus and the map run at the title's cap of 30 fps). The 17 December row is counted the same way.
- The game world alone, without menus, the map and pauses (20.2 minutes): 22.6 fps on average, 1% low 13.0 fps, GPU 43.1 ms a frame. 47 of its 241 five-second windows ran at 25 fps or more, 12 at 27 or more; the best minute in a row ran at 25.8 fps.
- The 20 December numbers were taken with a set of 79 switches written out in the command (it is in the history of git).
- **By five-minute stretch:** 24.2 / 24.8 / 22.6 / 25.1 / 21.3 fps.
- **No crash, no GPU error, no out-of-memory error.** The swap file did not grow (2,064 → 1,943 MB in use).
- What moved since 17 December:
  - **The ray chain's empty dispatches are left out** (`VICTORY_METAL_SKIP_DISPATCH`, then 61 compute programs, 40 since 24 December): GPU −1.7 to −2.2 ms a frame, frame −1.9 ± 0.8 ms, half the hitches (A/B within one run with the 61, 18 Dec).
  - **Rectangle lists completed by their vertex programs** (`VICTORY_METAL_RECT_VERTEX=1`): GPU −1.7 ± 0.3 ms a frame.
  - **Every compute program without bounds checks** (`VICTORY_METAL_NOBOUNDS_ALL=1`): GPU −0.8 to −1.0 ± 0.2 ms a frame; 71 pixel programs as well (`VICTORY_METAL_NOBOUNDS_PS`): −0.15 ± 0.08 ms.
  - **Smaller GPU steps, each measured within one run:** reads through read-only views before a program writes (`VICTORY_NOFENCE=1`, −0.75 ± 0.08 ms in its program), copies inside compute encoders (`VICTORY_METAL_COPIES_IN_COMPUTE=1`, gaps −0.46 ± 0.07 ms), one encoder for a pass's pulled meshes (`VICTORY_METAL_PULL_ONE_ENC=1`, gaps −0.29 ± 0.08 ms).
  - **A store of kept texture levels** (`VICTORY_KEPT_MIPS_MB=1024`): half the reading for a delivered texture (70.9 → 34.5 KiB); the frame did not change, and GPU memory rose by 1.4 GiB.
  - **Lazy memory** (`VICTORY_METAL_PHYS_LAZY=map`, `VICTORY_METAL_LAZY_WRAPS=cpu,large`, `VICTORY_METAL_ALIAS_LAZY=1`): the Mac's wired memory while driving 18.9 GiB against 20.7 GiB (four runs against four); with the render targets sharing one heap as well (`VICTORY_METAL_ALIAS_SHARE=1`, from WinMac) its peak was 18.2 GiB (three runs). The frame stayed within run-to-run noise. This is wired memory of the whole Mac, not the GPU memory of the table above, whose peak did not fall.
  - **Six recording threads instead of the title's five** (`VICTORY_RECORD_THREADS=6`): each thread's recording is shorter, the frame is the same (52.9 ms against 53.0 ms, three runs against three).
- Frame generation, measured on 20 December in four-minute drives: with `VICTORY_FRAMEGEN=mvfg` the real frame rate was 19.0–19.2 fps and a generated frame cost 1.0 ms of GPU time; with `VICTORY_FRAMEGEN=metalfx` 18.3 fps and 3.64 ms, and the owner saw trails behind moving things. The same drives without generation ran at 19.3 fps. The frame rate on screen was last measured on 13 December (`mvfg`: about 29–30 fps from about 15 real).
- Other pairs of 20 December: `VICTORY_RECORD_THREADS=8` 19.5 fps against 19.3 (two runs against two), within noise.
- Before Rush Hour was the standard, frame rates were also given beside single switches; the effects in milliseconds in the [Switches](SWITCHES.md) table are from those runs too, unless they say Rush Hour.

### Long sessions

- **20 Dec: 26 minutes of ordinary play with no crash**, no GPU error and no out-of-memory error; peak GPU memory 16.1 GiB, no swap growth.
- **17 Dec: 28 minutes of classic title gameplay with no crash** and no out-of-memory error; peak GPU memory 15.3 GiB, no swap growth. One GPU command buffer error (Invalid Resource) in the third minute did not interrupt play.
- The owner's two longest drives on 13 Dec ran **33 and 30 minutes with no crash**.
- **Long sessions:** an out-of-memory condition that used to appear after about 25 minutes of driving was traced to a buffer leak and is fixed in this build (`VICTORY_SHADOW_TYPED_EVICT`, in the recommended command).
