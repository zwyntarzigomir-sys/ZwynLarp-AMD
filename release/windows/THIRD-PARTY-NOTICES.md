# Bundled runtime notices

The release's Windows runtime libraries originate from the earlier ZwynLarp distribution. The main program and corresponding source are published in the same repository and tag.

- [Microsoft DirectX 12 Agility SDK](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2) and the [Visual C++ runtime](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist) are Microsoft components.
- [AMD FidelityFX SDK](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK) supplies the signed FSR components.
- [Intel XeSS SDK](https://github.com/intel/xess) supplies the signed XeSS and XeLL components. Its license is included in bin/xess.
- [SDL 3.4.20](https://github.com/libsdl-org/SDL/tree/release-3.4.20) uses the zlib license. See LICENSE-SDL.txt.
- The MinGW host runtime libraries come from [GCC](https://gcc.gnu.org/) with its [runtime library exception](https://www.gnu.org/licenses/gcc-exception-3.1.html), and [mingw-w64](https://www.mingw-w64.org/) winpthreads.
The experimental mesh and barycentric shader path incorporates modified GPLv3 code from [VIctory-GTX1080Ti](https://github.com/Mikulovefirefly/VIctory-GTX1080Ti/tree/41dfb986d07f08f1e8daf89259f2183059d24fa4). See docs/older-gpus.md and LICENSE.
