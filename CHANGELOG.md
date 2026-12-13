# ZwynLarp-AMD v4.6.6.2

## Streaming, launcher and packaging fixes

- **Faster world & texture streaming (blurry LOD / slow map loading fix):** `launch.ps1` previously hardcoded `LARP_DSTORAGE_WORKERS=2`, throttling CPU BCPack/zlib texture and map chunk decompression. It now scales `LARP_DSTORAGE_WORKERS` dynamically to CPU thread count (`4`–`8`, e.g. `6` on 12-thread CPUs and `8` on 16-thread CPUs) and respects existing environment overrides (`LARP_DSTORAGE_WORKERS`, `LARP_DSTORAGE_STAGING_MB`, `LARP_SUBRENDER_WORKERS`, `LARP_FRAME_SPIN_US`).
- **Adrenalin profile backup cleanup:** `radeon-profile.ps1` now normalizes executable paths when checking for an existing entry, skips writing a backup when the database is busy, and keeps `gmdb-original.blb` + `gmdb-last-before.blb` instead of creating unbounded per-launch backup files.
- **Faster startup & shader preparation:** Default `options.ini` now uses `compile_threads = max` (uses all CPU threads during startup while `LARP_PIPELINE_BACKGROUND_THREADS=1` keeps gameplay smooth) and `pipeline_hold = drawn` (waits at startup only for pipelines drawn in previous sessions instead of blocking on all 100k+ listed pipelines).
- **Release packaging script:** `tools/package-windows.ps1` now accepts 4-part hotfix version tags (`vX.Y.Z.W`).

---

# ZwynLarp-AMD v4.6.6.1

## Launcher settings recovery

This full Windows package includes the v4.6.6 INI hotfix. Extract it into a new folder and open launcher.cmd. Keep your previous folder for rollback. To retain custom options, copy your previous options.ini and options.ini.bak if available before opening the launcher.

- The Windows launcher and startup script ignore invisible padding that could trigger a blank "not an option" error.
- Saving changed options keeps the previous configuration in options.ini.bak. An empty file falls back to the backup, then to bundled defaults. Review the settings and save to write the recovered configuration.
- Previously lost custom values require a surviving copy. Invalid option names still produce a line-numbered error.

# ZwynLarp-AMD v4.6.6

## Texture allocation and frame diagnostics

- Skip a redundant scan of undersized free blocks when a fragmented D3D12 texture heap cannot fit a request. Ported from [LarpCity 8a462bc6](https://github.com/larpcity/larp/commit/8a462bc6e74d262a7507c2ed361604462b11fde7).
- For a peak presenter wait, look for `worker preceding_signal` in the frame log. Match its frame and context to `wait peak`. The entry identifies the producer, worker, event handle, inner wait duration and largest wall-time phase since that worker's previous observed signal. An `unscoped` interval falls outside measured phases. Intervals can overlap. Signal matches are best-effort and a missing sample is possible.
- Validation covered eight frame-wait tests and a CPU-only D3D12MA virtual block benchmark. After freeing alternate 4 KiB blocks in a full 32 MiB heap, 2,000 failed 8 KiB requests took 21.460 ms before and 0.029 ms after the fix (median of five runs). Freeing the intervening block allowed the next request to succeed in both builds. In-game FPS and frame-time effects remain unmeasured.

# ZwynLarp-AMD v4.6.5

## Graphics and compatibility

- **Ray tracing (DXR)** is available in the launcher under Performance and in F10 under Picture. Auto and On request hardware ray queries when supported. Off disables host DXR. Restart after changing this setting.
- **Old GPUs** is an experimental option for hardware without native mesh shaders. It uses compute and vertex shaders. Enabling it forces DXR off and preserves the saved preference for native mode.
- The renderer keeps separate shader cache keys for the different modes. The first launch after switching may take longer.

## Performance, controls and diagnostics

- Reduced repeated work in descriptor lookups, shadow-buffer comparisons and barrier handling. Updated storage and submission paths.
- Improved handling of custom keyboard axis bindings and separated camera movement from virtual stick input.
- Added frame phase timings, queue and wait diagnostics, plus `tools/Measure-LarpWait.ps1` for analyzing a single log.

## Requirements and test coverage

Old GPUs requires Shader Model 6.6 and D3D12 enhanced barriers. This path uses approximately 152 MiB of extra geometry buffers by default. Some geometry, lighting and reflections may be missing. It is off by default.

The experimental path created 32 of 32 sampled mesh pipelines on the development GPU. The test covered pipeline creation only. GTX 1070 Ti gameplay, visual correctness and FPS remain unverified.

See the [compatibility notes](https://github.com/zwyntarzigomir-sys/ZwynLarp-AMD/blob/v4.6.5/docs/older-gpus.md) for limitations and credits. Mesh emulation is adapted from [VIctory-GTX1080Ti](https://github.com/Mikulovefirefly/VIctory-GTX1080Ti/tree/41dfb986d07f08f1e8daf89259f2183059d24fa4).

---

# ZwynLarp-AMD v4.6.4.1 (Hotfix)

## Fixed

- **Controls (RMB weapon wheel flicker):** Fixed a feedback loop when holding Right Mouse Button (`RMB`) while driving (`VehicleSeat::Driver`) where `RMB` sent `LB` (`LEFT_SHOULDER`) inside an `if !wheel` guard, causing the radial weapon selector (`hud_quick_select`) to rapidly and cyclically open and close. `RMB` no longer triggers `LB` while driving; use `Tab` (bound to `LB`) to open the weapon wheel cleanly.

---

# ZwynLarp-AMD v4.6.4

## Launcher

- Redesigned English WPF launcher with a Vice City-inspired palette, type-to-select dropdowns, and Graphics, Performance, and Controls tabs.
- Added three 1080p presets, resolution and FSR controls, Series X/S selection, shader preparation, Anti-Lag 2, and control hints.
- Settings load from the existing INI files. Save and Play write the selected changes, preserve unrelated keys and comments, and keep the game path separate.
- Automatic per-user AMD Adrenalin registration adds the actual rendering executable on supported local database formats. Registration is idempotent, backs up the database, and leaves global driver settings and AFMF untouched. Set `ZWYN_ADRENALIN_PROFILE=off` in the environment to opt out.

## Graphics and responsiveness

- ZwynMFG extends the native FSR generation path with motion warp for 3×, 4×, 6× and 8×. The standard FSR 2× and Intel XeSS options remain available. XeSS 2× was verified on Radeon RX 7600 XT. Higher ZwynMFG modes may trade image quality and latency for smoother motion.
- Windows Normal process priority, four shader preparation threads by default in the release profile, six command-recording workers and two storage workers.
- The launcher uses a 250 µs busy-wait budget for frame pacing. Added a live Even frame pacing option, display-size detection improvements, and reductions to synchronization overhead for command-list tracking and indirect work.
- Updated the performance overlay and F10 graphics and input settings.

## PC input

- Improved native mouse targeting in menus, map drag and zoom, and in-game cursor handling.
- Added mouse sensitivity, invert Y, minigame stick mode and minigame stick speed to F10. F5 toggles minigame stick mode, F6 toggles mouse capture, and F9 shows performance.

## Install

Extract the release ZIP into its own folder and open `launcher.cmd`. Choose the directory containing your Xbox Series game files. For an upgrade, back up and copy your existing `data` and `game-dir.txt` into the new folder. Shader preparation can take longer on first launch.

The release contains the compatibility layer and launcher. It requires separately supplied game files. The experimental Clancy/XeMFG setup and unverified Intel 4× on Radeon are outside this release.

# Changelog

Changes of this fork (`iceboerg00/larp-amd`) on top of [gamingwithhomie/larp](https://github.com/gamingwithhomie/larp).
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [2026.12.06-amd-4.3-test1] – 2026-12-06 (pre-release)

Test build for AMD Radeon RX 6000 (RDNA 2), on top of 2026.12.05-amd-4.2. Shader recompile: yes.

### Fixed
- RX 6000: the AMD crash fix (`heap_first_lane`) only in pixel shaders; in compute shaders the first
  thread's texture index went to every thread (crashes with damage effects and in cutscenes, #13;
  probably the green water and lights) (5d7f95f).
- RX 6000: compute 3e28ebd6128bd351 (first-cutscene crash) has its heap indices marked non-uniform,
  on by default on RX 6000; `LARP_HEAP_NONUNIFORM` / `heap_nonuniform` to change the list (39da78c).
- A second descriptor heap keeps its table until the GPU has run the list (22dd01b, from
  gamingwithhomie/larp a3eef66).
- Unfilled indirect draw and mesh records run empty; direct mesh dispatches are capped (e670613,
  from gamingwithhomie/larp 037e2b7).
- Boat mission: no hang after the binoculars scene (a128ae1, from gamingwithhomie/larp PR #103).
- Pipeline wait no longer drops one-time colour-table and skin draws (fea84bb, from
  gamingwithhomie/larp c048b3a, #335).
- The device-removed data is logged before a crash stops the game (464871e).

### Added
- First-person view: F7 or the F10 menu (1337ebc, from gamingwithhomie/larp PR #86).
- F10 menu: mouse and keyboard (Darner) on and off (464871e).
- Frame generation without the HUD in the generated frames (d2a20de, from gamingwithhomie/larp
  PR #84); off by default in the package (`fg_hudless`) after a crash report (#56).
- `LARP_DSP_GAIN` and `LARP_DSP_CONVOLVE=0` against crackling sound (e49298a).
- Package: launcher options Pipeline wait, CPU cores, Shader compile threads; `options.ini` keys
  `pipeline_wait`, `cpu_cores`, `compile_threads`, `heap_nonuniform`, `fg_hudless`, `leave_out`.

## [2026.12.05-amd-4.2] – 2026-12-05

Back to the base that worked: **2026.12.05-amd-3 with the RX 6000 fix of test build 3**. amd-4 and
amd-4.1 (upstream v1.1.0 merged) left characters drawn as their hair alone for some players and are
withdrawn; their changes come back one at a time once that is found. Built on gamingwithhomie/larp
v1.0.10.

### Fixed
- **AMD Radeon RX 6000 (RDNA 2) crash** ("device removed", exit -2005270523) a few seconds after
  entering the world: descriptor heap indices are read as one value for the wave before their handle
  is made (`heap_first_lane`, `LARP_HEAP_FIRST_LANE`). On by default on RX 6000 (AMD cards without
  byte offset views); `on` in `options.ini` (or the launcher) also on other AMD cards, which helped an
  RX 9000 that crashed at the gun shop. Found and measured on an RX 6750 XT by a tester.

### Added
- **Launcher** (`launcher.cmd`): a window to pick the console, frame rate, the AMD crash fix, mouse and
  keyboard, shader wave width, FSR frame generation version and GPU crash data, then start the game;
  it can also zip the logs for a bug report. Everything is kept in `options.ini`.
- `logs\system.log` at each start: graphics card and driver, CPU, RAM, Windows (no user names).
- `mesh_counts = exact` (`LARP_MESH_COUNTS`), a test switch ported from Darner; off, it did not fix
  the RX 6000 crash.

## [2026.12.05-amd-3] – 2026-12-05

Same `larp.exe` as 2026.12.05-amd-2; the package changes.

### Added
- **`gpu_debug = on`** in `options.ini` (`LARP_D3D12_DRED=1`): for each list of commands the runtime
  keeps how far the card came and the shader programs it ran, so a crash ("device removed",
  "device hung") names them in `logs\play.log` instead of "no breadcrumbs". Costs some speed;
  turn it on only to send a log of a crash. Off by default.

## [2026.12.05-amd-2] – 2026-12-05

Based on gamingwithhomie/larp up to **v1.0.10**.

### Added
- **Darner mouse and keyboard** as an option (`darner_mouse = on` in `options.ini`, or `LARP_MNK=1`):
  the mouse turns the camera 1:1 instead of emulating the right stick; mouse buttons follow the seat
  (on foot, driving, flying). Click into the window to capture the mouse, **F6** lets it go and takes it
  back, **[** and **]** change the sensitivity. Off by default; when on, the built-in mouse and keyboard
  is not used. Port by IndianStalker of Darner's code (GPL-3.0).
- **`bindings.ini`** beside `series-x.cmd` is read for the Darner keys without a switch
  (`LARP_MNK_BINDINGS` still wins). The package ships one with Darner's defaults.
- **Borderless fullscreen** in the F10 menu (on/off, takes effect at once, `LARP_BORDERLESS`).
  Alt+Enter still switches.
- **FSR frame generation version** can be pinned: `fsr_fg_version = 3.1 | 4.0` in `options.ini`
  (`LARP_FSR_FG_VERSION`). A pin the runtime refuses falls back to its own pick.
- **`LARP_FSR_VERSION=3`** pins the FSR upscaler to 3.1.6 (from gamingwithhomie's `amd-test`).
- `options.ini`: `wave_lanes`, `darner_mouse`, `fsr_fg_version`.
- The pipeline progress panel says that you can continue once the pipelines are compiled.

### Changed
- **English is the default language.** The OS language only when asked for (`LARP_LANGUAGE=auto`);
  any language can still be picked in F10.
- Merged gamingwithhomie/larp v1.0.7 to v1.0.10: water surface mosaic fix, letterbox/pillarbox on
  16:10, 21:9 and 32:9 monitors, faster pipeline prewarm, indexed DirectStorage checks, phone call
  audio, custom resolution fix, 7 UI languages, smoother built-in mouse look, stable shader cache keys
  across line endings.

### Fixed (AMD Radeon)
- **Faces and water:** compute programs that a card with 64-lane waves refused to translate (they were
  dropped, 14 dispatches per frame) are now tried without their early-outs and skips, and, if still
  refused, translated with the forms for 32-lane waves that are tested on NVIDIA. Every program that
  translated before stays as it was.
- Four replacement shaders made for 32-lane waves declare `WaveSize(32)`, so an AMD card runs them as
  NVIDIA does.
- **BVH builder atomic UAV fences** on AMD (`LARP_BVH_FENCES=0|1` overrides; from gamingwithhomie's
  `amd-test`, a port of VIctory-Belobug-AMD / Darner).

### Notes
- Use the **complete ZIP**: `bin\larp.exe` belongs to the `bin\shader-replace` of the same package.
- The first start translates every shader once (20 to 30 minutes).
- Known: with frame generation on as a Series X, the HUD wobbles (it goes through the interpolation);
  as a Series S it does not.
- Tested on an AMD Radeon RX 7800 XT (RDNA 3) with ray tracing on.

## [2026.12.05-amd-fix] – 2026-12-05

Based on gamingwithhomie/larp `1c2a608` with its changes up to `d5656ef3`.

### Fixed (AMD Radeon)
- **Black picture:** the descriptor heap is 1,000,000 views on every card, as on NVIDIA. On AMD it was
  2,097,152, while the replacement shaders have the slots of a 1,000,000-view heap built in (the null
  slots 606,782 and 999,999 and the heap view at 606,783): lighting and ray-traced shadows read other
  views and the picture came out black. `LARP_VIEW_HEAP=uncapped` keeps the larger heap.

### Added
- `LARP_HOST_MAX_WAVE` (32 or 64): the wave width the shader translator assumes; the card's widest by
  default.

### Notes
- The first start translates every shader once.
- Tested on an AMD Radeon RX 7800 XT (RDNA 3) with ray tracing on.
