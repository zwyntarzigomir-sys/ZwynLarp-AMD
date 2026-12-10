# ZwynLarp-AMD v4.6.4

ZwynLarp is a Windows x64 compatibility layer for user-supplied Xbox Series game files. It is based on [larp-amd](https://github.com/iceboerg00/larp-amd) amd-4.6.1 and Darner. See [CHANGELOG.md](CHANGELOG.md) for release notes.

## Quick start

1. Download `ZwynLarp-AMD-v4.6.4.zip` from [Releases](https://github.com/zwyntarzigomir-sys/ZwynLarp-AMD/releases).
2. Extract it into its own folder with room for the shader cache. Open `launcher.cmd` and choose the folder that contains `game_scarlett_master.exe`.
3. Choose Graphics and Performance settings and select Play. `F9` opens the performance panel, `F10` opens in-game settings, and `F6` toggles mouse capture.

The launcher saves its data next to itself. On supported versions of AMD Adrenalin, it also registers a per-user graphics profile. This registration backs up the local AMD database into `backup-adrenalin`. Set `ZWYN_ADRENALIN_PROFILE=off` in your environment to disable the integration. The game is launched through ZwynLarp.

## Build and package

The Rust workspace is at the repository root. Build the `larp` binary and replacement shaders with `cargo build --locked --release -p larp`. The build uses Windows DXC and writes generated replacement shaders into `target/shader-replace`. Run the packaging script with the Windows runtime dependencies from a previous ZwynLarp distribution or the corresponding vendor SDKs.

```powershell
.\tools\package-windows.ps1 -RuntimeDir 'D:\ZwynLarp-runtime' -OutputDir 'D:\Releases'
```

This repository and its release archives contain no game executable, assets, or saves. ZwynLarp is distributed under GPL-3.0-or-later. See [LICENSE](LICENSE).
