# ZwynLarp-AMD (v4.6.1)

Performance-focused AMD Radeon fork/build of [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd) (GPL-3.0-or-later) for **GTA VI (Xbox Series files)** on Windows.

## Key Improvements
- **Native Fat-LTO Release Build** (`opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = "symbols"`, universal `x86-64-v3` release binary + MinGW GNU Agility SDK export support in `apps/larp/build.rs`).
- **Core `larp-gpu` Optimizations**:
  - Compile-time constant-folded D3D12 fast paths (`perf_flags.rs`).
  - `FastMap` / `FastSet` replacing SipHash in hot draw/copy paths (`host.rs`, `draw.rs`).
  - `KEEP_BYTES` raised to `1 MiB` for command-list container reuse (fewer per-frame allocations).
  - Uncontended `try_lock()` fast path in `queue.rs` (`releasing()`).
  - Hybrid sleep + 1.5 ms spin-wait in `frame.rs` for smooth frame pacing with Frame Generation.
- **GPU & Launcher Tuning (`launch.ps1`, `options.ini`, `settings.ini`)**:
  - Native 5 recording threads (`LARP_SUBRENDER_WORKERS=5`) to keep **Async Compute ON** for RDNA 3+.
  - High visual quality preset (FSR 4 Quality, High GI/Lighting/Water/Shadows/Trees/Details, VRS off, RT dialed back for smooth FPS).
  - Intel XeSS 2x Frame Generation + AMD Anti-Lag 2 + Even Pacing (`LARP_EVEN_PACING=1`).
  - `pipeline_hold = all` + `LARP_PIPELINE_BACKGROUND_THREADS = 1` so background shader compilation never chokes the CPU during gameplay.
  - High process priority for `larp.exe`.
- **PC Mouse & Controls (`lifecycle.rs`, `mnk.rs`, `bindings.ini`)**:
  - **World Map / Pause Menu**: hold LMB + drag to pan, quick LMB click = waypoint/confirm (`A`), RMB = back (`B`), Mouse Wheel = zoom (`RT`/`LT`).
  - **Minigames / Pool / Pressure Washer**: automatic right-stick fallback when `look_pull` is inactive + hold `Alt` or `Mouse5` for Right Stick drag (`Mouse4` for Left Stick drag).
  - **Scope Zoom**: Mouse Wheel while holding RMB.
  - Classic PC GTA bindings in `bindings.ini`.

## Download & Quick Start
1. Download `ZwynLarp-AMD-v4.6.1.zip` from **Releases**.
2. Extract into its own folder (on a drive with 5+ GB free for shader cache).
3. Run `configure.cmd` and enter your game folder path (containing `game_scarlett_master.exe`).
4. Launch via `series-s.cmd` (recommended for highest FPS) or `launcher.cmd`.
5. In-game: `F9` = performance overlay, `F10` = graphics menu, `F6` = release/capture mouse.

> **8 GB VRAM GPUs**: set `xess_fg = off` in `options.ini` and `texture_detail = 1 level down` in `F10`.

## Credits & License
Based on [iceboerg00/larp-amd](https://github.com/iceboerg00/larp-amd) (tag `amd-4.6.1`, commit `42f2cf5`) and Darner. Licensed under **GPL-3.0-or-later** (see `LICENSE`).
