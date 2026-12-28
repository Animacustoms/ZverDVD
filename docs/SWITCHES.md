# Switches

For whoever starts the game from Terminal, or wants to know what a mode sets. In the launcher none of this is needed: its modes set everything, and **Advanced** has a line on each switch. Every switch in full: [macos.md](macos.md).

## Profiles and what to know about them

- **The main profile is `zverdvd`.** A switch you set yourself wins over the profile's. The four profiles of before are gone.
- **`zverdvd_eco` is a second one, for Macs with 16 GB and chips that are not a Max:** the main profile with a few lines of its own over it. The picture is lowered there on purpose (detailed models to 0.7 of the distance, a render of 1024x576 for 1080p and 640x360 for 720p), half of the game's crowd and traffic is about, and less memory is held (`VICTORY_KEPT_MIPS_MB=320`). So far it has run on the M1 Max only, not on a Mac with 16 GB. In the ZverDVD app `zverdvd` is **Quality** and `zverdvd_eco` is **Balanced**.
- The set is sized for an M1 Max (8 performance cores, 32 GB or more): `VICTORY_RECORD_THREADS=6` and `VICTORY_KEPT_MIPS_MB=1024` among it. On a Mac with fewer performance cores or less memory set them lower yourself (`VICTORY_RECORD_THREADS` to the performance cores less two; `VICTORY_KEPT_MIPS_MB=512`); neither was measured on another Mac. Two rules of the launch script go by the Mac's memory: 24 GB or less, `VICTORY_METAL_TEX_MIP_DROP=2` (not in `zverdvd_eco`); 32 GB or less, `VICTORY_METAL_BUDGET_GB` at 45% of the memory.
- **More of it is on since 27 December 2026, in every mode:** guards against known crashes of the game, cleaner shaders, fewer passes and barriers, less memory held. Each has a row in the [documentation](macos.md); they were run together in the benchmark, in all four modes on the M1 Max in the ARM64 Wine, and not apart. With the Wine under Rosetta 2 (macOS 15 to 26) they have not been run yet.
- **The first run after updating translates every shader again** (the translator changed, and `VICTORY_METAL_PULL_ONCE=1` asks for programs of its own): several minutes of stutter and a low frame rate, once. Judge the second run.
- **To have the shaders translated before the game starts, add `ZV_TRANSLATE_AHEAD=1`** (off by default). It is done once for each build and set of switches, says how far it is, and Ctrl-C skips the rest. The [documentation](macos.md) has the details.
- The profile has no diagnostic switch in it (a test of the launcher looks for any): the lines the measurements are read from are turned on apart (see Diagnostics below).
- **`VICTORY_METAL_TEX_MIP_DROP=0` only together with `VICTORY_MIPS_ON_CARD=1`.** Without it, keeping every level runs out of memory (21.8 GiB on the device); leave `MIPS_ON_CARD` out only with `VICTORY_METAL_TEX_MIP_DROP=2`. If `MIPS_ON_CARD=1` is set but its patches do not apply to the build, `MIP_DROP` is raised to 2 by itself and the log says so. On a Mac with more than 24 GB the profile keeps every level (0); on 24 GB or less the launch script sets 2.
- `VICTORY_METAL_CACHE` names a folder of your choice for the shader cache and the pipeline archive; keep it between runs. The first run with an empty folder translates shaders for several minutes.
- In the title's own settings file, `vehicleHDCount` 2 instead of 0 draws far vehicles better at no cost to the frame (65.1 ms against 66.1 ms, one drive each).
- For frame generation add `VICTORY_FRAMEGEN=mvfg VICTORY_FRAMEGEN_PACE=1 VICTORY_FRAMEGEN_READY=1 VICTORY_FRAMEGEN_EDGE=1 VICTORY_FRAMEGEN_RIM=1` (measured before Rush Hour only: see [Earlier measurements](MEASUREMENTS.md)), for HDR on an HDR display `VICTORY_HDR=1` (its cost is not measured). If the light flickers with HDR on, turn HDR off and tell us.
- For a DualSense add `VICTORY_DUALSENSE=1 VICTORY_DS_TRIGGERS=1 VICTORY_DS_RUMBLE=1 VICTORY_DS_HAPTICS=1` (in the launcher: the DualSense switch), in a Wine prefix without `DisableHidraw`. What else a pad wants (`VICTORY_AUTO_DRIVE=0`, `VICTORY_PROMPTS=auto`, `VICTORY_PAD_REARM=1`, `VICTORY_MOUSE=0`) is in the profile.
- The profile presses Enter by itself 20, 30 and 40 s after the start (`VICTORY_KEYS`), to get through the first screens; `VICTORY_KEYS=` (empty) turns that off.
- An Xbox pad gets no rumble: `VICTORY_PAD_RUMBLE=0` is in the profile as a guard against a hang of the input; `VICTORY_PAD_RUMBLE=1` brings it back.
- The profile is made for a pad: the mouse as the right stick and the keyboard's automatic driving are off (`VICTORY_MOUSE=0`, `VICTORY_AUTO_DRIVE=0`). For the keyboard with the mouse set `VICTORY_MOUSE=1`.
- `FORJAVI_DRY_RUN=1` prints what would run and starts nothing.
- Each log begins with the commit, the build times and every `VICTORY_*` switch the game was started with.

## The table

"In the profile" means it is a line of the `zverdvd` profile. The whole list has 251 switches; this table describes the part of it that has been written about, and some switches that are not in it. "Optional" means it is off unless you add it. Measured effects come from the logs of A/B runs (11 Dec: what the frame loses when the switch is taken out of the base) or of check runs.

| Switch | What it does | Recommended | Measured effect |
|---|---|---|---|
| **GPU and shader translation** | | | |
| `VICTORY_METAL_SERIAL_COMPUTE=0` | Compute dispatches run concurrently | in the profile | without it: frame +14.4 ms, GPU +19.5 ms, GPU faults |
| `VICTORY_F16_HOST=1` + `VICTORY_LEGACY_MUL=plain` | Native half-precision maths, plain multiply | in the profile | without them: frame +10.0 ms, GPU +12.1 ms |
| `VICTORY_METAL_MESH_PULL=1` (+ `_AHEAD=1`) | Mesh draws run as compute before their pass | in the profile | without it: frame +7.4 ms, GPU +8.8 ms |
| `VICTORY_RCP_FAST=1` | Fast approximate reciprocals in compute and pixel programs; exact ones stay where precision matters (positions, programs that would spill more) | in the profile | GPU −1.0 ms in a direct pair, −1.5 ms against four base runs; no GPU errors, no visible change |
| `VICTORY_METAL_NOBOUNDS=<hashes>` + `VICTORY_METAL_NULL_GUARD=1` | The listed compute programs run without the shader converter's bounds checks; entries that name no memory point at memory of ours, so a read without a check finds zeros | in the profile (the four shadow programs) | GPU −1.17 ± 0.21 ms (A/B within one run, 17 Dec) |
| `VICTORY_METAL_NOBOUNDS_ALL=1` | Compute programs are built without bounds checks, their writes kept inside their views | in the profile | GPU −0.8 to −1.0 ± 0.2 ms, all of it in compute (A/B within one run) |
| `VICTORY_METAL_NOBOUNDS_PS=<hashes>` | The listed pixel programs are also built without bounds checks | in the profile (71 programs) | pixel passes −0.15 ± 0.08 ms (A/B within one run, 19 Dec) |
| `VICTORY_METAL_SKIP_DISPATCH=<hashes>` | The dispatches of the listed compute programs are left out | in the profile (32 programs of the ray chain; 61 until 24 Dec, see `docs/macos.md`) | with the 61: GPU −1.7 to −2.2 ms, frame −1.9 ± 0.8 ms, hitches 10.9 → 5.7 in 1,000 frames (A/B within one run, 18 Dec). The 40 leave out less: about 0.6 ms of it comes back by an estimate, no A/B yet |
| `VICTORY_METAL_RECT_VERTEX=1` | Rectangle lists are completed by their vertex programs and drawn as triangles | in the profile | GPU −1.7 ± 0.3 ms (A/B within one run) |
| `VICTORY_NOFENCE=all` | Compute programs read the textures they write through read-only views, before they write any | in the profile (`1`, one program, until 27 Dec) | `1`: −0.75 ± 0.08 ms in its program (A/B within one run); `all` not measured apart |
| `VICTORY_METAL_COPIES_IN_COMPUTE=1`, `VICTORY_METAL_PULL_ONE_ENC=1` | Copies go into compute encoders; the pulled meshes of a pass share one encoder | in the profile | gaps between encoders −0.46 ± 0.07 and −0.29 ± 0.08 ms (A/B within one run) |
| `VICTORY_HALVES_SITE_SLOTS=<hashes>` | In the listed sun-shadow programs a lockstep branch outside a loop has slots of its own and no barrier after its loads (from the macbox-gdk fork) | in the profile (six programs; two, `1`, until 27 Dec) | `1`: −0.16 ± 0.10 ms in its program, at the edge of noise |
| `VICTORY_METAL_PULL_LEAN=reads,f16` | A pulled mesh program writes only the channels of a vertex its pixel program reads (`reads`), half-precision ones as 16 bits (`f16`) | in the profile | `reads`: the pull ring 15.2 % smaller; frame and GPU within noise |
| `VICTORY_METAL_PULL_ONCE=1` | A pulled mesh program writes each primitive to the ring once, not an empty one first | in the profile | the geometry kernels 5.95 → 5.49 ms of GPU time a frame (one run of 23 December against four earlier ones, taken together with `VICTORY_SHADER_CLEAN=1`, which the profile has since 27 December with other passes; the share of each is not measured); average fps unchanged |
| `VICTORY_METAL_BARRIER_AFTER_PIPES=<hashes>` | A barrier after each dispatch of the listed programs | in the profile (one program) | correctness |
| `VICTORY_GATHER_CLAMP=1` | Gathers at a texture level read no texel outside it | in the profile | correctness |
| `VICTORY_MED3_NAN=1` | A median of a NaN is the least of the others, and a zero keeps its sign before a reciprocal (with `VICTORY_FAST_MINMAX=1`) | in the profile | correctness |
| `VICTORY_MSC_COMPUTE_UNORM=1` | Compute programs keep the shader converter's float-to-unorm patch | in the profile | correctness |
| `VICTORY_METAL_UNORM_CLEARS=1` | Whole numbers cleared into a normalized texture are its channels' bits, as in D3D12 (255 into R8 is 1.0) | in the profile | correctness |
| `VICTORY_RECORD_THREADS=6` (also `7`, `8`, `check`) | The title records its render phases on six threads instead of the five compiled into it; the title's own async compute is switched off with it | in the profile | frame 52.9 ms against 53.0 ms (three runs against three, 20 Dec); with `8` within noise |
| `VICTORY_TITLE_ASYNC_COMPUTE=0` | The title's own async compute switched off | set by the launch script when `VICTORY_RECORD_THREADS` is not set | part of the 20 Dec base |
| `VICTORY_RECORDING_CHEAP=used,counts,shapes` | The recording threads write less to what they share | in the profile | not measured alone |
| `VICTORY_PUT_OFF_CLOSE_LEAVES=1` | A command list's Close makes none of the heap slots put off; the heap sync before the submission makes them | in the profile | not measured alone |
| `VICTORY_RANGE_ALLOCATOR_FIX=1` | Two fixes of the title's range allocator: its slot check runs under the allocator's lock, and a free node with a −1 link is rejected | in the profile | correctness |
| `VICTORY_METAL_MESH_PULL_MORE=clip,linked` | Also pulls mesh draws with clip distances (`clip`) and those translated as a linked pair (`linked`) | in the profile | draws left to the mesh stage: `clip` 38 → 0, `linked` 144 → 0; gaps between encoders 8.1–8.7 ms against 11.5–12.6 ms without (four runs, 16 Dec) |
| `VICTORY_HOST_DAZ=1`, `VICTORY_HALVES_GROUP_SKIP=1` | Denormals as zero; group-wide skips in the shadow walkers | in the profile | measured on older builds |
| `VICTORY_FAST_MINMAX`, `VICTORY_HALVES_FAST_FIRST`, `VICTORY_MSC_STAGE_FLAGS`, `VICTORY_METAL_MERGE_PASSES`, `VICTORY_METAL_RT_LAZY_USAGE` | Small shader and pass switches | in the profile | together within run-to-run noise |
| `VICTORY_METAL_CLAMP_NO_SPLIT=1` | No encoder split at indirect clamps | in the profile | within run-to-run noise |
| `VICTORY_FLOAT_EMU=plain` | Leaves out the console's float fix-ups (denormal flushes, signed-zero min/max, turn reduction of sine and cosine) in translated programs | in the profile | part of the 16 Dec base series; no visible change |
| `VICTORY_METAL_CLEAR_PAST_BARRIER=1` | A barrier with no resource keeps deferred clears for their own pass | in the profile | part of the 16 Dec base series |
| `VICTORY_METAL_TILE16=1` | 16x16 tiles for small render passes | in the profile | part of the 16 Dec base series |
| `VICTORY_METAL_BLEND_ONES=1` | A new or reset command list starts with a blend factor of ones, as on the console | in the profile | correctness |
| `VICTORY_VIEW_SHAPE_PADDING=2` | Zeroes the padding words of placed view shapes | in the profile | correctness |
| `VICTORY_METAL_INIT_PROBE_RAYS=1` | Zeroes the probe ray directions when ray activation is left out | in the profile | correctness |
| `VICTORY_CONSERVATIVE_HIZ=1` | The depth pyramid's first level from minimum gathers, so no texel misses an occluder (from WinMac) | in the profile | correctness |
| `VICTORY_AMBIENT_FLOOR=0.3`, `VICTORY_AMBIENT_SKY=0.36,0.05,0.4` | Ambient light estimate: no texel gets less than 0.3 of the stand-in light; the ambient follows the sky dome | in the profile | picture |
| `VICTORY_METAL_RR_FRAG_WAIT=3` | Half the render passes wait only before their fragment stage | in the profile | about 0 on average (GPU −4.3 ms by day, +1.1 and +3.2 ms by night) |
| `VICTORY_SHADOW_TYPED_EVICT=120` | Every 120 frames, frees typed-view shadow buffers no slot uses | in the profile | check run: 1,321 of 1,415 freed |
| `VICTORY_SHADOW_TYPED_REFILL=1` | A typed-view shadow found again is copied again from game memory | in the profile | on in the same check run |
| **Textures and streaming** | | | |
| `VICTORY_METAL_DETILE_FAST=1` + `VICTORY_METAL_BG_REFRESH=1` | Faster detiling, background texture refresh | in the profile | without them: uploads +5.1 ms a frame |
| `VICTORY_METAL_STREAM_FAST=1` | Five parts of texture streaming made faster | in the profile | without it: uploads +1.7 ms a frame |
| `VICTORY_MIPS_ON_CARD=1` | The title's mip streaming is replaced: streamed texture levels are handled on the GPU, all ten of the title's functions or none (from WinMac) | in the profile | pair of runs: frame 66.8 → 64.2 ms, frames of 90 ms or more 11.4 → 6.0 %, peak memory 16.0 → 15.0 GiB; smoother, the world loads in better |
| `VICTORY_KEPT_MIPS_MB=1024` | A store of texture levels already read, up to this many MB | in the profile | changes found in the store 21 → 64 %, reading for a delivered texture 70.9 → 34.5 KiB; frame unchanged; GPU memory +1.4 GiB (pair of runs, 18 Dec) |
| `VICTORY_BCPACK_FAST=1` | The fast BCPack decoder for streamed textures. `wide`, which the ARM64 program gets by itself: HybridMac's, with wide lanes | in the profile | 155,276 reads in nine runs, none refused |
| `VICTORY_METAL_TEX_MIP_DROP=0` / `=2` | `=2` leaves out the two most detailed levels of large textures; `=0` keeps them all | `=0` in the profile (the launch script sets 2 on 24 GB or less), **only with `MIPS_ON_CARD`**; `=2` without it | `=0` with `MIPS_ON_CARD`: sharp loading-screen art, peak 15.3 GiB in 28 minutes. `=2` against `=1`: texture delivery 1.5–2 times faster, 1.4 GiB less memory, part of the 2D art softer. `=0` without `MIPS_ON_CARD`: out of memory |
| `VICTORY_METAL_TEX_MIP_KEEP_SCREEN=1` (+ `_FIRST_MIB=<MiB>`, default 64) | With `MIP_DROP`, keeps whole the textures that look like screen art: sides not powers of two, plain formats, a whole mip chain, and the first MiB made while the loading screen shows | optional | saves part of the art; the rest of the loading screen stays soft |
| `VICTORY_METAL_TEX_MIP_COPY_REMADE=1` | A GPU copy into a level `MIP_DROP` left out goes to the texture made again whole, instead of being dropped | in the profile (matters with `MIP_DROP=2`) | — |
| `VICTORY_METAL_CACHE=<folder>` | Shader cache and the bridge's pipeline archive, kept in segments of 512 pipelines or 128 MB, saved every 128 | you set it (the cache's folder) | the shader queue empties within seconds of the world appearing (5–11 minutes before) |
| `VICTORY_MIRROR_PUT_OFF=1` + `VICTORY_BUILDING_SHORT=1` | A recording thread that finds the heap lock busy puts its changed heap slots off to the sync before the submission instead of waiting; a heap sync lets the lock go about every 256 slots | in the profile | frame −6.5 to −10.3 ms in two pairs of runs, almost all of it CPU gap; texture delivery is slower (p50 13–20 ms against 6–9) |
| **Memory** | | | |
| `VICTORY_METAL_PHYS_LAZY=map` | Large physical-page allocations in sections made resident when first mapped | in the profile | with the next two: wired memory while driving 18.9 GiB against 20.7 GiB (four runs against four, 20 Dec); frame within noise |
| `VICTORY_METAL_LAZY_WRAPS=cpu,large` | The title's commits are wrapped without residency until the GPU can reach them | in the profile | measured with `PHYS_LAZY` |
| `VICTORY_METAL_ALIAS_LAZY=1` | The physical pages of the render targets' pool in sections of 1 MiB, resident when the GPU reaches them (from WinMac) | in the profile | measured with `PHYS_LAZY` |
| `VICTORY_METAL_ALIAS_SHARE=1` | The render targets of the title's pool are placed in one Metal heap and share memory where the title has them share pages (from WinMac) | in the profile | with the three above: peak wired memory 18.2 GiB against 20.7 GiB (three runs, 20 Dec) |
| `VICTORY_EXIT_BY_HOST=1` | Where our layer ends the game's process, the Metal bridge ends it by the system's own call, after the pipelines are kept | in the profile | correctness: one run of 22 December hung at its end without it |
| `VICTORY_AUDIO_STEADY=1` | When Wine's spatial audio buffer is full, the title's update is tried again for up to 40 ms instead of failing, so the title does not stop asking for sound (from WinMac) | in the profile | correctness |
| `VICTORY_METAL_BG_NO_WAIT=1` | A submission does not wait for a background texture refresh still running | in the profile | — |
| `VICTORY_DSTORAGE_BATCH=oldest` | The streaming batch the title asked for first goes first; with `=1`, the one with the fewest bytes left, as in WinMac | in the profile (`oldest`) | `=1`: the world fills in sooner (the owner's eye); status latency of large batches p50/p95 18/114 ms against 22/121. `=oldest`: not measured alone |
| `VICTORY_DSTORAGE_INFLATE=libdeflate`, `VICTORY_DSTORAGE_INFLATE_CACHE=256` | Faster decompression of streamed data, with a cache of inflated data | `VICTORY_DSTORAGE_INFLATE=libdeflate`: in the profile; the cache: optional | works, not measured alone |
| `VICTORY_DSTORAGE_SKIP_ADLER=1`, `VICTORY_DSTORAGE_BCPACK_DIRECT=1` | More decompression shortcuts | in the profile | `VICTORY_DSTORAGE_SKIP_ADLER=1`: 1.03 to 1.05 times the unpacking speed outside the game; in the game not measured |
| `VICTORY_DSTORAGE_UNPACK=arm` | Large streamed blocks are unpacked by a helper process built for Apple silicon (without it the program unpacks by itself) | in the profile (not in `zverdvd_eco`) | outside the game 1.2 to 1.3 times the speed, on an M1 Max with ten helper threads; the frame not measured alone |
| `VICTORY_IMAGE_PAGES=1`, `VICTORY_PAGER_ARENA_IDLE=5`, `VICTORY_TEX_EVICT_UNUSED_MB=64,32`, `VICTORY_SPILL_SHADERS=1`, `VICTORY_METAL_BUF_HEAP_MB=64`, `VICTORY_METAL_LAZY_STEP_MB=4`, `VICTORY_HEAP_TABLES_LAZY=1` | Less memory held: what lies empty or unused goes back to the system sooner, or takes no memory until it is needed | in the profile | less than in the runs beside it (two runs of the benchmark, 27 December: docs/macos.md, `VICTORY_IMAGE_PAGES`); the frame unchanged within the scatter |
| `VICTORY_PAGER_ARENA=1`, `VICTORY_METAL_RESIDENCY_KEEP=250` | The title's streaming pool is replaced by an arena of ours (from WinMac); the second is what it needs | in the profile | no pause of the world on the motorway in five runs with it (Rush Hour, 22 Dec); with `VICTORY_THREAD_PRIORITY=record_high` as well see that row; the title's page mappings 743 to 25 ms of every 5 s; the recording threads wait 7 to 9 ms a frame longer. Not run on a Mac with 24 GB or less |
| `VICTORY_METAL_STEP_PLACE=1` | An address in that arena is answered by the number of its 32 MiB step, without the lock | in the profile | the lock taken for the arena about 6,500 → 0 times a frame (by halves of the frames in one run, 23 Dec); no difference seen in the frame |
| `VICTORY_XMEM_BATCH=1`, `VICTORY_XMEM_LEAN=1`, `VICTORY_XMEM_WRAPS=1`, `VICTORY_UNWRAP_BATCH=1`, `VICTORY_MIRROR_VIEW_NOLOCK=1` | The title's page mappings go in portions with fewer waits for locks; they work as one set | in the profile | the pauses of the world before the motorway were gone; on the motorway two runs with the set, without the arena, still had 7 and 8 (Rush Hour, 22 Dec) |
| `VICTORY_HEAP_SYNC_CALLER=1`, `RAYON_NUM_THREADS=4` | The thread that asks for a heap sync does its share itself; four helper threads instead of one a core | in the profile | with four threads 62 to 73 ms a frame less waiting for a core, summed over the threads; the frame within noise (Rush Hour, 22 Dec) |
| `VICTORY_QOS=1` | Starts Wine and the game at the highest throughput and latency tiers (`taskpolicy`) | in the profile | the frame within noise (Rush Hour, 22 Dec) |
| `VICTORY_THREAD_PRIORITY=record_high` | The title's recording threads run one step above our own pools (40 on macOS, 36 before) | in the profile | frame 59.0 → 53.2 ms (Rush Hour, A/B within one run that ended before the motorway, 22 Dec); in Pro at 720p 21.1 → 23.1 fps (a run each, 23 Dec). Streaming reads on the motorway take longer with it: three full runs with diagnostics on had pauses of the world of 0.1 to 0.7 s there; five clean runs of 23 Dec had none longer than about 0.1 s by the scenario's clock |
| `VICTORY_HEAP_SYNC_TYPED=1` | Typed buffer views are kept between frames where they can be, instead of being made again | in the profile | frame −1.1 ms, 95 % between −2.3 and 0 (Rush Hour, A/B within one run, 23 Dec); no difference from the usual way in a checked run |
| `VICTORY_SLEEP_ZERO_SKIP=2` | Two `Sleep(0)` calls the title makes once a frame each return at once | in the profile | recording −0.6 ms, the frame within noise (Rush Hour, 22 Dec) |
| **Upscaler and frame generation** | | | |
| `VICTORY_METAL_UPSCALER=metalfx` | MetalFX temporal upscaler, then sharpening (`VICTORY_METAL_UPSCALER_SHARPEN=<0..1>`) | in the profile | GPU 52.9 and 53.3 ms a frame against 55.5 ms with the title's own (single runs) |
| `VICTORY_FRAMEGEN=mvfg` | A generated frame from the title's motion vectors | optional | 1.0 ms of GPU time a generated frame (20 Dec); frame rates in [Earlier measurements](MEASUREMENTS.md) |
| `VICTORY_FRAMEGEN=metalfx` | A generated frame with Apple's frame interpolator | optional | 3.64 ms of GPU time a generated frame (20 Dec); trails behind moving things (the owner's eye) |
| `VICTORY_FRAMEGEN_PACE=1` | With frame generation, holds a generated picture for whole refreshes so that the title's frame sits nearer the middle of its pair | optional | the title's frame off the middle of its pair by 6 ms against 16 ms, the pair no longer than the frame; 3–7 % of the title's frames go without a generated one shown (20 Dec) |
| `VICTORY_TURN_LIMIT_PATCH=1` | Removes the title's cap on camera turn between frames | in the profile | — |
| `VICTORY_FRAMEGEN_READY=1`, `VICTORY_FRAMEGEN_EDGE=1`, `VICTORY_FRAMEGEN_RIM=1` | With frame generation: a picture is shown as soon as it is done; fewer trails at the edge of the car's shadow; no thin line near the picture's edges | in the launcher's first mode | see `docs/macos.md` |
| `VICTORY_HDR=1` | HDR10 output on an HDR display, with frame generation too (`mvfg`) | in the launcher's first mode | not measured |
| **Pad** | | | |
| `VICTORY_DUALSENSE=1` | PlayStation pads (DualSense, DualSense Edge, DualShock 4) read over HID, USB or Bluetooth | optional | about 2 % of one core over USB |
| `VICTORY_DS_TRIGGERS=1` | Adaptive triggers, including the throttle notch in vehicles | optional | — |
| `VICTORY_DS_RUMBLE=1` | Rumble with the DualSense motor curve | optional | — |
| `VICTORY_DS_HAPTICS=1` | Haptic feedback through the pad's USB audio endpoint, USB only (`VICTORY_DS_HAPTICS_GAIN_DB`) | optional | — |
| `VICTORY_PROMPTS=playstation` or `=auto` | PlayStation button pictures (`auto`: when a PlayStation pad is open) | in the profile (`auto`) | — |
| `VICTORY_AUTO_DRIVE=0` | Turns off the keyboard's driving mode that switches itself on from the trigger rumble; with a pad it is not needed | in the profile | — |
| `VICTORY_PAD_REARM=1` | A pad whose packets stop arriving has its read armed again | in the profile | — |
| `VICTORY_MOUSE=0` | Leaves out the mouse as the right stick and triggers | in the profile | — |
| `VICTORY_MOUSE=direct` | The mouse straight to the camera, the menus and the map, beside the pad (from Florida; see [docs/macos.md](macos.md#the-mouse-victory_mouse)) | optional, not yet tried in the game | not measured |
| `VICTORY_PAD_RUMBLE=0` | The title's rumble does not go to an Xbox pad (a guard against a hang of the input); `1` lets it through | in the profile | — |
| **Screen effects** (all on unless you leave them out) | | | |
| `VICTORY_POSTFX_VIGNETTE=0`, `_DARK_EDGES=0`, `_DOF=0`, `_HEAT_HAZE=0` | Leave out the vignette, the dark screen edges, depth of field or heat haze. Turning one off translates only the programs that have it again | optional | not measured |
| `VICTORY_POSTFX_AIM_VIGNETTE=0` | Leaves out the darker vignette when aiming or moving fast | optional | not measured |
| **Picture fixes and memory** | | | |
| `VICTORY_HAIR_TABLES=1` | Hair that flashes in another colour when characters come and go (from vodka-macos) | in the profile | not measured |
| `VICTORY_METAL_ALIAS_GLASS=1` | A try at the red glass in cars and shop windows, whose cause is not proven: the light in glass keeps memory of its own | in the profile | about 12 MiB more (computed) |
| `VICTORY_METAL_R8_ATOMICS=1` | Masks of transparent things are kept in a format Metal can count in | in the profile | not measured |
| `VICTORY_SHAPES_SHARED=1` | One table of view shapes for all threads instead of a copy each | in the profile | 16 MiB at the end of a 13-minute drive; the copies held about 460 after 15 minutes of another |
| `VICTORY_TYPED_VIEW_SWEEP=1200` | Small Metal objects nothing uses any more are released, about once a minute; `0` turns it off | in the profile | not measured against a run without it |
| **Picture fixes to try** (off by default, but for the water's) | | | |
| `VICTORY_WATER_FIX=1` | Coloured specks where water meets what stands in it, black blocks along the waterline, dark blocks and diamond holes on open water (from WinMac) | in the profile | not measured |
| `VICTORY_FOG_FIX=1` | Rectangles of the previous frame's sky in the fog while the camera turns past a bright sky (from WinMac) | optional | not measured |
| `VICTORY_D16S8_BIAS=1` | Stripes or specks on surfaces drawn into the console's 16-bit depth with stencil, where a depth bias counts for too little here (from larp-macos) | optional | not measured |
| `VICTORY_AMBIENT_OPEN=3,0.02,0.08,40,150` | Near black shadows and figures against the light out of doors by day: the sky's light is added while the picture looks out into the open (from larp-macos) | optional | not measured |
| **Fewer people and vehicles** (not in the main profile, and so not in Quality) | | | |
| `VICTORY_CROWD_DENSITY=0.5`, `VICTORY_TRAFFIC_DENSITY=0.5` | A part of the game's own crowd, and of its traffic with the parked vehicles, 0 to 1 (from WinMac) | in the modes Recommended, Balanced and Speed | not measured |
| **Diagnostics** | | | |
| `VICTORY_METAL_MEMLOG=1` | Every 5 s: device memory allocated and memory by kind | optional (the peak in the 20 December table was read from it) | — |
| `VICTORY_INPUT_WATCH=1` | A log line a second about a pad that is off rest (off by default since 21 December; the scripts set it before) | — | — |
| `VICTORY_METAL_CPU_TIMES=1`, `VICTORY_METAL_GPU_TIMES=1`, `VICTORY_METAL_QUEUE_STATS=1`, `VICTORY_METAL_SEND_REPORT=1` | Timing and queue lines in the log | optional (the 17 December numbers were measured with them) | — |
| `VICTORY_CPU_LOAD=1` | The Mac's load by process, a line a minute into `<log>.cpu.txt` | optional | — |
| `VICTORY_METAL_DELIVERY_LOG=1` | Texture delivery by step and the guard lock's waits by thread, a line beside the streaming split | optional | — |
| `VICTORY_DSTORAGE_STATS=1` | DirectStorage latency and throughput in the log | optional | — |
| `VICTORY_ALIAS_PHYSICAL=count` | Counts of sections and reservations in the log | optional | — |

Tried on 17 Dec and left off (the code stays, off by default): `VICTORY_METAL_CLEAR_PAST_PASS` (clears waiting past other passes, no change), `VICTORY_LOD_SCALE` with `VICTORY_VEHICLE_LOD_BIAS` (no visible gain, more memory). `VICTORY_LOOP_CONSTANTS` (loop constants in registers, −0.1 ms then, noise) was left off with them and is in the profile since 27 December, as one of the shaders' set. Taken out after the A/B series: `VICTORY_MERGE_DRAWS` (no loss without it). Removed from the code after they failed or gained nothing on the M1 Max: Metal IR without bounds checks (`VICTORY_METAL_FAST_IR`: command buffers fail), enhanced barrier groups (`VICTORY_METAL_ENHANCED_BARRIERS`: 2.75 ms slower, a GPU fault), `VICTORY_MEMORY_FAST` (GPU errors), `VICTORY_METAL_BIND_DETILE`, `VICTORY_DSTORAGE_WORKERS` and `VICTORY_MIRROR_SYNC_WORKERS`.
