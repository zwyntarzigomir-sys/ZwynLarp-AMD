param(
    [Parameter(Mandatory)][string]$RuntimeDir,
    [Parameter(Mandatory)][string]$OutputDir
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = (Get-Content -LiteralPath (Join-Path $root 'VERSION') -Raw).Trim()
if ($version -notmatch '^v\d+\.\d+\.\d+(\.\d+)?$') { throw "Invalid release version $version" }
$name = "ZwynLarp-AMD-$version"
$stage = Join-Path $OutputDir $name
$zip = "$stage.zip"
foreach ($path in $stage, $zip, "$zip.sha256") {
    if (Test-Path -LiteralPath $path) { throw "Package output already exists: $path" }
}
$template = Join-Path $root 'release\windows'
$target = Join-Path $root 'target'
$exe = Join-Path $target 'release\larp.exe'
$shaders = Join-Path $target 'shader-replace'
if (!(Test-Path -LiteralPath $exe -PathType Leaf) -or !(Test-Path -LiteralPath $shaders -PathType Container)) {
    throw 'Build larp and its replacement shaders before packaging.'
}
$runtimeFiles = @(
    'bin\libgcc_s_seh-1.dll', 'bin\libstdc++-6.dll', 'bin\libwinpthread-1.dll', 'bin\SDL3.dll',
    'bin\msvcp140.dll', 'bin\vcruntime140.dll', 'bin\vcruntime140_1.dll',
    'bin\D3D12\D3D12Core.dll', 'bin\D3D12\d3d12SDKLayers.dll',
    'bin\fsr\amd_fidelityfx_loader_dx12.dll', 'bin\fsr\amd_fidelityfx_upscaler_dx12.dll',
    'bin\fsr\amd_fidelityfx_framegeneration_dx12.dll',
    'bin\xess\libxess_fg.dll', 'bin\xess\libxell.dll', 'bin\xess\LICENSE-XeSS.txt'
)
foreach ($file in $runtimeFiles) {
    if (!(Test-Path -LiteralPath (Join-Path $RuntimeDir $file) -PathType Leaf)) { throw "Missing runtime file: $file" }
}
New-Item -ItemType Directory -Path $stage | Out-Null
foreach ($item in Get-ChildItem -LiteralPath $template) { Copy-Item -LiteralPath $item.FullName -Destination $stage -Recurse }
foreach ($file in $runtimeFiles) {
    $dest = Join-Path $stage $file
    New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $RuntimeDir $file) -Destination $dest
}
Copy-Item -LiteralPath $exe -Destination (Join-Path $stage 'bin\larp.exe')
Copy-Item -LiteralPath $shaders -Destination (Join-Path $stage 'bin\shader-replace') -Recurse
foreach ($file in 'LICENSE','README.md','CHANGELOG.md','VERSION') { Copy-Item -LiteralPath (Join-Path $root $file) -Destination $stage }
foreach ($file in 'docs\older-gpus.md','tools\Measure-LarpWait.ps1') {
    $dest = Join-Path $stage $file
    New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $root $file) -Destination $dest
}
$commit = git -C $root rev-parse HEAD
if ($LASTEXITCODE -ne 0 -or !$commit) { throw 'Cannot determine the source revision' }
@("ZwynLarp-AMD $version", "Source revision: $commit", 'Windows x64 release build') | Set-Content -LiteralPath (Join-Path $stage 'BUILD.txt') -Encoding ascii
Compress-Archive -LiteralPath $stage -DestinationPath $zip -CompressionLevel Optimal
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
Set-Content -LiteralPath "$zip.sha256" -Value "$hash  $name.zip" -Encoding ascii
Write-Output $zip
