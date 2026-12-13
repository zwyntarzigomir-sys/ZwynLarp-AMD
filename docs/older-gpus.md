# Old GPUs (experimental)

Select Performance > Old GPUs in Zwyn Launcher, or Graphics > Old GPUs in the classic launcher. Save and restart. The regular Series S and Series X launchers read the same options.ini file. Separate diagnostic executables need their own rebuild.

| Setting | Default | Effect |
| --- | --- | --- |
| old_gpu | off | on enables mesh emulation and forces hardware DXR off |
| rt_mode | auto | on requests DXR where supported, off disables host DXR and ray-query substitution |

F10 > Picture > Ray tracing (DXR) changes the same preference as the launcher. Confirm with Enter, then restart to rebuild the affected shaders. Default maps to Auto. Both On and Auto use the hardware feature only where available. Old GPUs locks the F10 control to Off without overwriting the stored preference.

The launcher sets LARP_OLD_GPU to 1 or 0, LARP_RT to on, off or auto, and LARP_RT_OPTIONS to the shared options.ini path for the child process. Standalone runs without those variables store the setting in settings.ini. The renderer reports legacy_mesh and host_dxr_allowed in its startup log. Old GPUs preserves the stored RT preference. Switching back to native restores that preference. Some software lighting work may continue even with DXR off.

## Requirements and limits

The fallback requires Shader Model 6.6 and Direct3D 12 enhanced barriers. Driver capabilities vary. It replaces a one-dimensional mesh dispatch with compute output into scratch buffers followed by a vertex-pulling draw. Four scratch slots use 152 MiB by default. Indirect calls allow up to 64 records. Counts are bounded by slot capacity. Per-primitive exports are unsupported. These limits can lead to missing geometry. Lighting and reflections may differ. No performance or Pascal compatibility guarantee.

The first launch can rebuild cached shaders. Native and emulated translations have separate cache keys. Emulated mesh layouts are rebuilt in memory. To revert, select Old GPUs Off and Ray tracing Auto, save and restart.

## Source and modifications

Adapted from [VIctory-GTX1080Ti](https://github.com/Mikulovefirefly/VIctory-GTX1080Ti/tree/41dfb986d07f08f1e8daf89259f2183059d24fa4) under GPL v3. See LICENSE at the project root.

Changes on 2026-12-13 include the mesh and barycentric translation in larp-shader, the scratch allocator and barriers in larp-gpu, and integration with the local pipeline, binding, draw, shader cache and launcher code. This version uses a four-slot ring and immediate submission without deferred batching.