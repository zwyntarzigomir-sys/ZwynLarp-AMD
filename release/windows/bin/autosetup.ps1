# ZwynLarp-AMD AutoSetup: lets user select GTA VI folder, tunes VRAM settings, and creates Desktop shortcut.
param([string]$Root = (Split-Path -Parent $PSScriptRoot), [switch]$Quiet)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms

Write-Host '=== ZwynLarp-AMD AutoSetup ===' -ForegroundColor Magenta

# 1. Detect existing/nearby game folder as a suggestion, then let the user confirm or browse
$gameFile = Join-Path $Root 'game-dir.txt'
$detected = $null
if (Test-Path -LiteralPath $gameFile) {
    $cur = (Get-Content -LiteralPath $gameFile -TotalCount 1 -ErrorAction SilentlyContinue).Trim()
    if ($cur -and (Test-Path -LiteralPath (Join-Path $cur 'game_scarlett_master.exe'))) { $detected = $cur }
}
if (-not $detected) {
    foreach ($c in @((Split-Path -Parent $Root), $Root)) {
        if ($c -and (Test-Path -LiteralPath (Join-Path $c 'game_scarlett_master.exe'))) { $detected = $c; break }
    }
}
if (-not $detected) {
    foreach ($drv in (Get-PSDrive -PSProvider FileSystem | Where-Object { $_.Free -ne $null })) {
        foreach ($d in (Get-ChildItem -LiteralPath $drv.Root -Directory -ErrorAction SilentlyContinue)) {
            if (Test-Path -LiteralPath (Join-Path $d.FullName 'game_scarlett_master.exe')) {
                $detected = $d.FullName; break
            }
        }
        if ($detected) { break }
    }
}

$gameDir = $null
if ($Quiet -and $detected) {
    $gameDir = $detected
} else {
    if ($detected) {
        $useDetected = [System.Windows.Forms.MessageBox]::Show(
            "GTA VI was detected at:`n$detected`n`nUse this folder? (Click No to choose another folder)",
            'ZwynLarp-AMD AutoSetup',
            [System.Windows.Forms.MessageBoxButtons]::YesNoCancel,
            [System.Windows.Forms.MessageBoxIcon]::Question
        )
        if ($useDetected -eq [System.Windows.Forms.DialogResult]::Cancel) { exit 0 }
        if ($useDetected -eq [System.Windows.Forms.DialogResult]::Yes) { $gameDir = $detected }
    }
    while (-not $gameDir) {
        $dlg = New-Object System.Windows.Forms.FolderBrowserDialog
        $dlg.Description = 'Select your GTA VI folder (containing game_scarlett_master.exe)'
        if ($detected) { $dlg.SelectedPath = $detected }
        if ($dlg.ShowDialog() -ne [System.Windows.Forms.DialogResult]::OK) { exit 0 }
        $sel = $dlg.SelectedPath.Trim()
        if (Test-Path -LiteralPath (Join-Path $sel 'game_scarlett_master.exe')) {
            $gameDir = $sel
        } else {
            [System.Windows.Forms.MessageBox]::Show(
                "game_scarlett_master.exe was not found in:`n$sel`n`nPlease select the folder containing game_scarlett_master.exe.",
                'ZwynLarp-AMD AutoSetup',
                [System.Windows.Forms.MessageBoxButtons]::OK,
                [System.Windows.Forms.MessageBoxIcon]::Warning
            ) | Out-Null
        }
    }
}

$gameDir | Set-Content -LiteralPath $gameFile -Encoding utf8
Write-Host "Game folder: $gameDir" -ForegroundColor Green

# 2. Auto-detect GPU VRAM and tune 8 GB cards safely
$vramGb = 0
$gpuName = 'Unknown GPU'
try {
    $cards = @(Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Basic|Virtual|Remote' })
    $ded = @($cards | Where-Object { $_.Name -notmatch '^(AMD )?Radeon\(TM\) Graphics$|^AMD Radeon Graphics$|Intel\(R\) (UHD|HD|Iris)' })
    $card = if ($ded.Count -gt 0) { $ded[0] } elseif ($cards.Count -gt 0) { $cards[0] } else { $null }
    if ($card) { $gpuName = $card.Name }
    $class = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}'
    foreach ($k in @(Get-ChildItem $class -ErrorAction SilentlyContinue | Where-Object { $_.PSChildName -match '^\d{4}$' })) {
        $p = Get-ItemProperty $k.PSPath -ErrorAction SilentlyContinue
        if (-not $p -or $p.DriverDesc -ne $gpuName) { continue }
        $m = $p.'HardwareInformation.qwMemorySize'
        if ($m -is [byte[]] -and $m.Length -ge 8) { $m = [BitConverter]::ToUInt64($m, 0) }
        if ($m) { $vramGb = [int][math]::Round([double]$m / 1GB); break }
    }
} catch {}
Write-Host "GPU: $gpuName ($vramGb GB VRAM)" -ForegroundColor Cyan

if ($vramGb -gt 0 -and $vramGb -le 8) {
    $optPath = Join-Path $Root 'options.ini'
    if (Test-Path -LiteralPath $optPath) {
        ((Get-Content -LiteralPath $optPath -Raw) -replace '(?m)^\s*xess_fg\s*=.*$', 'xess_fg = off') | Set-Content -LiteralPath $optPath -Encoding utf8
    }
    $setPath = Join-Path $Root 'data\7952987A\settings.ini'
    if (Test-Path -LiteralPath $setPath) {
        $txt = [IO.File]::ReadAllText($setPath) -replace '(?m)^\s*texture_detail\s*=.*$', 'texture_detail = 1 level down'
        [IO.File]::WriteAllText($setPath, $txt, (New-Object System.Text.UTF8Encoding($false)))
    }
    Write-Host 'Applied 8 GB VRAM profile (xess_fg = off, texture_detail = 1 level down).' -ForegroundColor Yellow
}

# 3. Create Desktop shortcut "GTA VI.lnk" with custom VI icon
$desktop = [Environment]::GetFolderPath('Desktop')
$lnkPath = Join-Path $desktop 'GTA VI.lnk'
$target  = Join-Path $Root 'ZwynLarp-Launcher.cmd'
$icon    = Join-Path $Root 'assets\icon.ico'

$wsh = New-Object -ComObject WScript.Shell
$sc = $wsh.CreateShortcut($lnkPath)
$sc.TargetPath = $target
$sc.WorkingDirectory = $Root
$sc.WindowStyle = 7
$sc.Description = 'Grand Theft Auto VI — ZwynLarp-AMD'
if (Test-Path -LiteralPath $icon) { $sc.IconLocation = "$icon,0" }
$sc.Save()
Write-Host "Desktop shortcut created: $lnkPath" -ForegroundColor Green

if (-not $Quiet) {
    $res = [System.Windows.Forms.MessageBox]::Show(
        "ZwynLarp-AMD setup complete!`n`nGame folder: $gameDir`nGPU: $gpuName ($vramGb GB VRAM)`nDesktop shortcut 'GTA VI' has been created.`n`nOpen the launcher now?",
        'ZwynLarp-AMD AutoSetup',
        [System.Windows.Forms.MessageBoxButtons]::YesNo,
        [System.Windows.Forms.MessageBoxIcon]::Information
    )
    if ($res -eq [System.Windows.Forms.DialogResult]::Yes) {
        Start-Process -FilePath $target -WorkingDirectory $Root
    }
}
