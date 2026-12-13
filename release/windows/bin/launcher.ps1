# The launcher window, then starts the game as series-x.cmd or series-s.cmd would. Started by
# classic-launcher.cmd in the package's folder.
#   Start      the game's folder, the console, "Recommended for this PC", and how to begin
#   Graphics   the settings of the in-game menu (F10), in the same file: data\7952987A\settings.ini,
#              so the launcher and F10 always agree
#   Controls   mouse and keyboard, button prompts, the keys (bindings.ini)
#   Problems   fixes for one symptom each (options.ini); only when something goes wrong
# Every option says what it does under it (and as a tooltip); options that do nothing on this card
# are left out, options that depend on another one follow it. Comments in every file are kept.
param([string]$Root = (Split-Path -Parent $PSScriptRoot), [switch]$NoStart, [int]$Tab = 0)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
# The console this runs in is hidden here, not by `-WindowStyle Hidden` in launcher.cmd: Windows
# hands that "hidden" to the first window the process shows, which could be this window.
Add-Type -Namespace LarpLauncher -Name Native -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow();
[DllImport("user32.dll")] public static extern bool ShowWindow(System.IntPtr window, int show);
'@
[void][LarpLauncher.Native]::ShowWindow([LarpLauncher.Native]::GetConsoleWindow(), 0)
[System.Windows.Forms.Application]::EnableVisualStyles()

$ini = Join-Path $Root 'options.ini'
$state = Join-Path $Root 'launcher.ini'

# --- options.ini: read and write single `key = value` lines, keeping everything else ---
function Read-Options {
    $o = @{}
    if (Test-Path $ini) {
        foreach ($line in Get-Content $ini) {
            $t = ($line -replace '[;#].*$', '').Trim()
            if (-not $t) { continue }
            $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim().ToLowerInvariant() }
            if ($null -ne $v) { $o[$k] = $v }
        }
    }
    $o
}
function Write-Options([System.Collections.IDictionary]$values) {
    $lines = [System.Collections.Generic.List[string]]::new()
    if (Test-Path $ini) { $lines.AddRange([string[]]@(Get-Content $ini)) }
    foreach ($k in $values.Keys) {
        $set = "$k = $($values[$k])"
        $at = -1
        for ($i = 0; $i -lt $lines.Count; $i++) {
            if ($lines[$i] -match "^\s*$([regex]::Escape($k))\s*=") { $at = $i; break }
        }
        if ($at -ge 0) { $lines[$at] = $set } else { $lines.Add($set) }
    }
    Set-Content -Path $ini -Value $lines -Encoding utf8
}

# --- the game's settings (data\7952987A\settings.ini, the file F10 writes): same `key = value` lines ---
$settingsFile = Join-Path $Root 'data\7952987A\settings.ini'
function Read-Settings {
    $o = @{}
    if (Test-Path $settingsFile) {
        foreach ($line in [IO.File]::ReadAllLines($settingsFile)) {
            $t = ($line -replace '^﻿', '' -replace ';.*$', '').Trim()
            if (-not $t -or $t.StartsWith('[')) { continue }
            $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim() }
            if ($null -ne $v) { $o[$k.ToLowerInvariant()] = $v }
        }
    }
    $o
}
function Write-Settings([System.Collections.IDictionary]$values) {
    $lines = [System.Collections.Generic.List[string]]::new()
    if (Test-Path $settingsFile) { $lines.AddRange([string[]][IO.File]::ReadAllLines($settingsFile)) }
    if ($lines.Count -eq 0) { $lines.Add('[picture]') }
    foreach ($k in $values.Keys) {
        $set = "$k = $($values[$k])"
        $at = -1
        for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i] -match "^\s*$([regex]::Escape($k))\s*=") { $at = $i; break } }
        if ($at -ge 0) { $lines[$at] = $set; continue }
        # A key the file has no line for: under [picture], where the game puts them.
        $section = -1
        for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i].Trim() -eq '[picture]') { $section = $i; break } }
        if ($section -ge 0) { $lines.Insert($section + 1, $set) } else { $lines.Insert(0, $set); $lines.Insert(0, '[picture]') }
    }
    New-Item -ItemType Directory -Force (Split-Path $settingsFile) | Out-Null
    [IO.File]::WriteAllLines($settingsFile, [string[]]$lines, (New-Object System.Text.UTF8Encoding($false)))
}

# --- the card: its name, video memory and maker decide the recommendation and which options show ---
$card = try {
    # The card the game runs on: a dedicated one before a CPU's built-in graphics (larp asks Windows for
    # the high-performance adapter; the first one Windows lists can be the built-in one).
    $all = @(Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Basic|Virtual|Remote' })
    $builtIn = '^(AMD )?Radeon\(TM\) Graphics$|^AMD Radeon Graphics$|Radeon(\(TM\))? [0-9]+M|Vega [0-9]+ Graphics|Intel\(R\) (UHD|HD|Iris|Arc\(TM\) Graphics$)|^Intel\(R\) Graphics'
    $dedicated = @($all | Where-Object { $_.Name -notmatch $builtIn })
    if ($dedicated.Count -gt 0) { $dedicated | Select-Object -First 1 } else { $all | Select-Object -First 1 }
} catch { $null }
$gpu = if ($card) { $card.Name } else { 'unknown' }
$driver = if ($card) { $card.DriverVersion } else { '' }
$isAmd = $gpu -match 'AMD|Radeon'
$isNvidia = $gpu -match 'NVIDIA|GeForce|RTX|GTX'
$isIntel = $gpu -match 'Intel|Arc'
# Video memory: Win32_VideoController stops at 4 GB; the display driver's own entry has the full size.
$vramGb = 0
try {
    $class = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}'
    foreach ($k in @(Get-ChildItem $class -ErrorAction SilentlyContinue | Where-Object { $_.PSChildName -match '^\d{4}$' })) {
        $p = Get-ItemProperty $k.PSPath -ErrorAction SilentlyContinue
        if (-not $p -or $p.DriverDesc -ne $gpu) { continue }
        $m = $p.'HardwareInformation.qwMemorySize'
        if ($m -is [byte[]] -and $m.Length -ge 8) { $m = [BitConverter]::ToUInt64($m, 0) }
        if ($m) { $vramGb = [int][math]::Round([double]$m / 1GB); break }
    }
} catch { }

$opt = Read-Options
function Get-Opt([string]$k, [string]$fallback) { if ($opt.ContainsKey($k)) { $opt[$k] } else { $fallback } }
$gameSet = Read-Settings
# A setting of the game's; `default` (the game's own) and a missing line give the fallback.
function Get-Set([string]$k, [string]$fallback) { if ($gameSet.ContainsKey($k) -and $gameSet[$k] -ne 'default') { $gameSet[$k] } else { $fallback } }
$firstRun = -not (Test-Path $state)
$console = 'x'
if (-not $firstRun) {
    $saved = (Get-Content $state -TotalCount 1).Trim()
    if ($saved -in 'x', 's') { $console = $saved }
}

# --- the window ---
$form = New-Object System.Windows.Forms.Form
$form.Text = 'ZwynLarp-AMD launcher'
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.Font = New-Object System.Drawing.Font('Segoe UI', 9)
$form.AutoScaleMode = 'Dpi'
$bold = New-Object System.Drawing.Font('Segoe UI', 9, [System.Drawing.FontStyle]::Bold)
$headFont = New-Object System.Drawing.Font('Segoe UI', 10, [System.Drawing.FontStyle]::Bold)
$tip = New-Object System.Windows.Forms.ToolTip
$tip.AutoPopDelay = 30000
$tip.InitialDelay = 300

$tabs = New-Object System.Windows.Forms.TabControl
$tabs.Location = New-Object System.Drawing.Point(8, 8)
$tabs.Size = New-Object System.Drawing.Size(704, 590)
function New-Page([string]$name) {
    $p = New-Object System.Windows.Forms.TabPage
    $p.Text = $name
    $p.AutoScroll = $true
    [void]$tabs.TabPages.Add($p)
    $p
}
$startPage = New-Page 'Start'
$picturePage = New-Page 'Graphics'
$keysPage = New-Page 'Controls'
$problemPage = New-Page 'Problems'
$form.Controls.Add($tabs)

# --- building blocks: every page fills from the top, $script:y is the next free line ---
$textWidth = 660
function Measure-Height([string]$text, [System.Drawing.Font]$font, [int]$width) {
    $size = [System.Windows.Forms.TextRenderer]::MeasureText($text, $font, (New-Object System.Drawing.Size($width, 0)), [System.Windows.Forms.TextFormatFlags]::WordBreak)
    [Math]::Max(18, $size.Height + 2)
}
function Add-Label([string]$text, [int]$top, [int]$left = 10, [int]$width = $textWidth, [bool]$dim = $false) {
    $l = New-Object System.Windows.Forms.Label
    $l.Text = $text
    $l.Location = New-Object System.Drawing.Point($left, $top)
    $l.Size = New-Object System.Drawing.Size($width, (Measure-Height $text $form.Font $width))
    if ($dim) { $l.ForeColor = [System.Drawing.Color]::DimGray }
    $script:page.Controls.Add($l)
    $l
}
# A paragraph across the page.
function Add-Text([string]$text, [bool]$dim = $true) {
    $l = Add-Label $text $script:y 10 $textWidth $dim
    $script:y += $l.Height + 6
    $l
}
function Add-Heading([string]$text) {
    $script:y += 8
    $l = Add-Label $text $script:y 10 $textWidth
    $l.Font = $headFont
    $l.Height = 22
    $script:y += 26
    $l
}
# A setting: its name on the left, the choices on the right, what it does under the choices.
function Add-Choice([string]$label, [object[]]$items, [int]$selected, [string]$hint) {
    $name = Add-Label $label ($script:y + 3) 10 205
    $c = New-Object System.Windows.Forms.ComboBox
    $c.DropDownStyle = 'DropDownList'
    $c.MaxDropDownItems = 12
    $c.Location = New-Object System.Drawing.Point(220, $script:y)
    $c.Size = New-Object System.Drawing.Size(450, 24)
    foreach ($i in $items) { [void]$c.Items.Add($i[0]) }
    $c.SelectedIndex = [Math]::Max(0, $selected)
    $script:page.Controls.Add($c)
    $script:y += 27
    if ($hint) {
        $h = Add-Label $hint $script:y 220 450 $true
        $tip.SetToolTip($c, $hint); $tip.SetToolTip($name, $hint)
        $script:y += $h.Height + 8
    } else { $script:y += 6 }
    $c
}
function Index-Of([object[]]$items, [string]$value) {
    for ($i = 0; $i -lt $items.Count; $i++) { if ($items[$i][1] -eq $value) { return $i } }
    0
}
# The choices without those for other makers' cards; the one set now always stays.
function Only-For-Card([object[]]$items, [string[]]$hide, [string]$now) {
    $out = @()
    foreach ($i in $items) { if ($i[1] -notin $hide -or $i[1] -eq $now) { $out += , $i } }
    , $out
}
$notHere = @()
if ($isAmd -or $isIntel) { $notHere += 'dlss', 'dlss2', 'dlss3', 'dlss4', 'reflex', 'boost' }
if ($isNvidia -or $isIntel) { $notHere += 'antilag2' }
if (-not $isIntel -and ($isAmd -or $isNvidia)) { $notHere += 'xess3', 'xess4' }

# ================================ Start ================================
$script:page = $startPage
$script:y = 12
$cardText = "Graphics card: $gpu" + $(if ($vramGb) { ", $vramGb GB video memory" } else { '' }) + $(if ($driver) { " (driver $driver)" } else { '' })
(Add-Text $cardText $false).Font = $bold

# Older architectures may need the experimental mesh path.
if ($gpu -match 'RX\s*5\d{3}|RX\s*[45]\d0\b|Vega|GTX\s*1\d{3}') {
    (Add-Text "$gpu may lack mesh shaders. Try Old GPUs in Graphics. This experimental mode needs Shader Model 6.6 and enhanced barriers. It turns DXR off." $false).ForeColor = [System.Drawing.Color]::Firebrick
}
# Little RAM with a small page file: the game runs out of memory ("memory allocation of ... bytes failed").
try {
    $os = Get-CimInstance Win32_OperatingSystem
    $ramGb = [math]::Round($os.TotalVisibleMemorySize / 1MB)
    $commitGb = [math]::Round($os.TotalVirtualMemorySize / 1MB)
    if ($ramGb -le 24 -and $commitGb -lt 48) {
        (Add-Text "This PC has $ramGb GB RAM and $commitGb GB with the page file. larp needs about 11 GB: set Windows' page file to ""System managed"" (or 32 GB) or it can run out of memory." $false).ForeColor = [System.Drawing.Color]::DarkOrange
    }
} catch { }

Add-Heading '1.  The game''s folder' | Out-Null
$gameDirFile = Join-Path $Root 'game-dir.txt'
$gameBox = New-Object System.Windows.Forms.TextBox
$gameBox.Location = New-Object System.Drawing.Point(10, $script:y)
$gameBox.Size = New-Object System.Drawing.Size(560, 22)
$gameBox.ReadOnly = $true
$startPage.Controls.Add($gameBox)
$browse = New-Object System.Windows.Forms.Button
$browse.Text = 'Browse...'
$browse.Location = New-Object System.Drawing.Point(580, ($script:y - 1))
$browse.Size = New-Object System.Drawing.Size(90, 25)
$startPage.Controls.Add($browse)
$script:y += 28
$gameState = Add-Label '' $script:y 10 $textWidth
$script:y += 24
function Show-GameDir {
    $dir = if (Test-Path $gameDirFile) { (Get-Content $gameDirFile -TotalCount 1).Trim() } else { '' }
    if ($dir -and (Test-Path (Join-Path $dir 'game_scarlett_master.exe'))) {
        $gameBox.Text = $dir
        $gameState.Text = 'Found: game_scarlett_master.exe is in this folder.'
        $gameState.ForeColor = [System.Drawing.Color]::ForestGreen
    } else {
        $gameBox.Text = $(if ($dir) { $dir } else { '' })
        $gameState.Text = 'Not chosen yet: press Browse and pick the folder with game_scarlett_master.exe.'
        $gameState.ForeColor = [System.Drawing.Color]::Firebrick
    }
}
$browse.Add_Click({
    $pick = New-Object System.Windows.Forms.FolderBrowserDialog
    $pick.Description = 'The game''s folder: the one with game_scarlett_master.exe'
    if ($pick.ShowDialog() -eq 'OK') {
        if (Test-Path (Join-Path $pick.SelectedPath 'game_scarlett_master.exe')) {
            Set-Content -Path $gameDirFile -Value $pick.SelectedPath -Encoding utf8
        } else {
            [System.Windows.Forms.MessageBox]::Show('There is no game_scarlett_master.exe in that folder.', 'larp-amd') | Out-Null
        }
        Show-GameDir
    }
})
Show-GameDir

Add-Heading '2.  Settings for this PC' | Out-Null
$recommend = New-Object System.Windows.Forms.Button
$recommend.Text = 'Use the recommended settings for this PC'
$recommend.Location = New-Object System.Drawing.Point(10, $script:y)
$recommend.Size = New-Object System.Drawing.Size(300, 30)
$recommend.Font = $bold
$startPage.Controls.Add($recommend)
$script:y += 36
$recommendNote = Add-Label 'Sets the console, texture detail, upscaler, frame generation and low latency for your card, and every fix on the Problems tab back to its default. Fine-tune afterwards on the Graphics and Controls tabs.' $script:y 10 $textWidth $true
$recommendNote.Height = 50
$script:y += 54

$consoles = @(@('Xbox Series X (best picture; cards with 12 GB or more)', 'x'), @('Xbox Series S (lower detail; cards with 8 to 10 GB)', 's'))
$cConsole = Add-Choice 'Console' $consoles (Index-Of $consoles $console) 'Which Xbox larp acts as. The game picks its detail, its memory use and its own resolution from it.'

Add-Heading '3.  Start' | Out-Null
Add-Text 'Press "Start game" below. The first start after an update builds the shaders once, which takes a while; later starts take seconds. In the game: F10 opens the graphics settings (the same as the Graphics tab), F9 shows the frame rate and memory use.' | Out-Null
Add-Text 'Something goes wrong? Open the Problems tab: each fix there says which symptom it is for. For a bug report press "Zip logs for a report" and attach the zip.' | Out-Null

Add-Heading 'Game' | Out-Null
$languages = @(@('English (default)', 'default'), @('Deutsch', 'de'), @('Francais', 'fr'), @('Polski', 'pl'), @('Turkce', 'tr'), @('Chinese (simplified)', 'zh-CN'), @('Chinese (traditional)', 'zh-TW'))
$cLang = Add-Choice 'Menu language' $languages (Index-Of $languages ($(if ($gameSet.ContainsKey('language')) { $gameSet['language'] } else { 'default' }))) 'The language of the game''s menus and subtitles.'

Add-Heading 'Your settings in one file' | Out-Null
Add-Text 'Export saves every setting in a zip: the launcher''s, options.ini, your keys and the game''s settings (F10). Import puts such a zip back, on this PC or another (no saves, no game folder). A copy of the settings before an import is kept next to launcher.cmd.' | Out-Null
$exportButton = New-Object System.Windows.Forms.Button
$exportButton.Text = 'Export settings...'
$exportButton.Location = New-Object System.Drawing.Point(10, $script:y)
$exportButton.Size = New-Object System.Drawing.Size(160, 28)
$startPage.Controls.Add($exportButton)
$importButton = New-Object System.Windows.Forms.Button
$importButton.Text = 'Import settings...'
$importButton.Location = New-Object System.Drawing.Point(180, $script:y)
$importButton.Size = New-Object System.Drawing.Size(160, 28)
$startPage.Controls.Add($importButton)
$script:y += 36
# The files of a settings zip, by their path under the package's folder.
$settingsFiles = @('options.ini', 'bindings.ini', 'launcher.ini', 'data\7952987A\settings.ini')
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
function Export-SettingsZip([string]$zipPath) {
    if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
    $zip = [System.IO.Compression.ZipFile]::Open($zipPath, 'Create')
    try {
        foreach ($f in $settingsFiles) {
            $full = Join-Path $Root $f
            if (Test-Path $full) { [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $full, $f.Replace('\', '/')) }
        }
    } finally { $zip.Dispose() }
}
$exportButton.Add_Click({
    Save-Choices
    $dlg = New-Object System.Windows.Forms.SaveFileDialog
    $dlg.Filter = 'larp-amd settings (*.zip)|*.zip'
    $dlg.FileName = 'larp-amd-settings-' + (Get-Date -Format 'yyyyMMdd') + '.zip'
    if ($dlg.ShowDialog() -ne 'OK') { return }
    try {
        Export-SettingsZip $dlg.FileName
        [System.Windows.Forms.MessageBox]::Show("Settings saved to:`n$($dlg.FileName)", 'larp-amd') | Out-Null
    } catch { [System.Windows.Forms.MessageBox]::Show("Not exported: $($_.Exception.Message)", 'larp-amd') | Out-Null }
})
$importButton.Add_Click({
    $dlg = New-Object System.Windows.Forms.OpenFileDialog
    $dlg.Filter = 'larp-amd settings (*.zip)|*.zip'
    if ($dlg.ShowDialog() -ne 'OK') { return }
    try {
        $zip = [System.IO.Compression.ZipFile]::OpenRead($dlg.FileName)
        try {
            $known = @($zip.Entries | Where-Object { $settingsFiles -contains $_.FullName.Replace('/', '\') })
            if ($known.Count -eq 0) { throw 'there are no larp-amd settings in this zip' }
            $answer = [System.Windows.Forms.MessageBox]::Show("Replace your settings with the $($known.Count) files of this zip?`nA copy of your current settings is kept next to launcher.cmd.", 'larp-amd', 'YesNo')
            if ($answer -ne 'Yes') { return }
            Export-SettingsZip (Join-Path $Root ('settings-before-import-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.zip'))
            foreach ($e in $known) {
                $to = Join-Path $Root $e.FullName.Replace('/', '\')
                New-Item -ItemType Directory -Force (Split-Path $to) | Out-Null
                [System.IO.Compression.ZipFileExtensions]::ExtractToFile($e, $to, $true)
            }
        } finally { $zip.Dispose() }
        [System.Windows.Forms.MessageBox]::Show('Settings imported. The launcher opens again with them.', 'larp-amd') | Out-Null
        Start-Process powershell -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-STA', '-File', ('"' + $PSCommandPath + '"') -WorkingDirectory $Root
        $form.Close()
    } catch { [System.Windows.Forms.MessageBox]::Show("Not imported: $($_.Exception.Message)", 'larp-amd') | Out-Null }
})

# ================================ Graphics ================================
$script:page = $picturePage
$script:y = 8
Add-Text 'The same settings as F10 in the game: a change in either shows in the other. Hover over a setting for its explanation.' | Out-Null

Add-Heading 'Screen' | Out-Null
$resolutions = @(@('The game''s (default)', 'default'), @('3840x2160', '3840x2160'), @('2560x1440', '2560x1440'), @('1920x1080', '1920x1080'), @('1664x936', '1664x936'), @('1280x720', '1280x720'))
# Ultrawide (21:9, 32:9): the game's picture and HUD at the monitor's own width (pull request 172) with Series X; Series S starts, 16:9 with bars.
$resolutions += @(@('3440x1440 (ultrawide 21:9)', '3440x1440'), @('2560x1080 (ultrawide 21:9)', '2560x1080'), @('3840x1600 (ultrawide 21:9)', '3840x1600'), @('5120x1440 (super ultrawide 32:9)', '5120x1440'))
$cRes = Add-Choice 'Resolution' $resolutions (Index-Of $resolutions (Get-Set 'resolution' 'default')) 'The size of the picture larp shows. Higher is sharper and slower. An ultrawide size fills a 21:9 or 32:9 monitor without black bars (with borderless fullscreen).'
$legacyItems = @(@('Off (native mesh shaders)', 'off'), @('On (compute + vertex)', 'on'))
$cLegacy = Add-Choice 'Old GPUs' $legacyItems (Index-Of $legacyItems (Get-Opt 'old_gpu' 'off')) 'Experimental mesh emulation. Forces DXR off. May be slower or show missing geometry.'
$rtItems = @(@('Auto', 'auto'), @('On', 'on'), @('Off', 'off'))
$cRt = Add-Choice 'Ray tracing (DXR)' $rtItems (Index-Of $rtItems (Get-Opt 'rt_mode' 'auto')) 'On requests DXR when supported. Also available in F10. Restart to apply.'
function Update-GpuOptions {
    $legacy = $cLegacy.SelectedIndex -eq 1
    $cRt.Enabled = !$legacy
    $index = $cRt.SelectedIndex
    $cRt.Items[0] = if ($legacy) { 'Off (Old GPUs)' } else { 'Auto' }
    $cRt.Items[1] = if ($legacy) { 'Off (Old GPUs)' } else { 'On' }
    $cRt.SelectedIndex = $index
}
$cLegacy.Add_SelectedIndexChanged({ Update-GpuOptions })
Update-GpuOptions
$displays = @(@('Window', 'off'), @('Borderless fullscreen', 'on'))
$cDisplay = Add-Choice 'Display' $displays (Index-Of $displays (Get-Set 'borderless' 'off')) 'Borderless fullscreen covers the whole monitor; Alt+Tab still works.'
$rates = @(@('30 (the game''s own)', '30'), @('40', '40'), @('60 (default)', '60'))
$cRate = Add-Choice 'Frame-rate cap' $rates (Index-Of $rates (Get-Set 'frame_rate' '60')) 'The most frames the game makes per second. Frame generation shows more pictures on top of these.'

Add-Heading 'Upscaling and frame generation' | Out-Null
$ownUpscaler = if ($isNvidia) { 'dlss' } else { 'fsr' }
$upscalers = @(@('FSR (AMD; works on every card)', 'fsr'), @('DLSS (NVIDIA cards only)', 'dlss'), @('The game''s own (no frame generation)', 'off'))
$upNow = Get-Set 'upscaler' $ownUpscaler
$upscalers = Only-For-Card $upscalers $notHere $upNow
$cUp = Add-Choice 'Upscaler' $upscalers (Index-Of $upscalers $upNow) 'Renders fewer pixels and fills in the rest: more frames per second. Frame generation needs FSR or DLSS here.'
$modes = @(@('Native (full resolution, only smooths edges)', 'native'), @('Quality', 'quality'), @('Balanced (default)', 'balanced'), @('Performance', 'performance'), @('Ultra performance (blurry)', 'ultra performance'))
$cMode = Add-Choice 'Upscaler quality' $modes (Index-Of $modes (Get-Set 'upscaler_mode' 'balanced')) 'How many pixels are rendered: Quality is sharper, Performance is faster.'
$sharps = @(@('Off (default)', 'off'), @('0.2', '0.2'), @('0.4', '0.4'), @('0.6', '0.6'), @('0.8', '0.8'), @('1.0', '1'))
$cSharp = Add-Choice 'Sharpening' $sharps (Index-Of $sharps (Get-Set 'upscaler_sharpening' 'off')) 'Makes an upscaled picture crisper. 0.2 to 0.4 is usually enough.'

# Frame generation in one list: Intel XeSS (options.ini xess_fg, made at the start) or the game menu's FSR/DLSS.
$fgs = @(@('Intel XeSS 2x (every card; 12 GB or more)', 'xess2'), @('Off', 'off'))
$fgs += @(@('Intel XeSS 3x (Intel Arc)', 'xess3'), @('Intel XeSS 4x (Intel Arc)', 'xess4'))
$fgs += @(@('FSR 2x', 'fsr2'), @('FSR 3x (where the card offers it; else 2x)', 'fsr3'), @('FSR 4x (where the card offers it; else 2x)', 'fsr4'))
$fgs += @(@('DLSS 2x (NVIDIA cards only)', 'dlss2'), @('DLSS 3x (NVIDIA RTX 50)', 'dlss3'), @('DLSS 4x (NVIDIA RTX 50)', 'dlss4'))
$fgNow = switch -Regex ((Get-Opt 'xess_fg' 'off')) {
    '^[234]$' { 'xess' + $_; break }
    default {
        $n = Get-Set 'frame_generation' 'off'
        if ($n -match '^([234])x$') { if ((Get-Set 'frame_generator' 'fsr') -eq 'dlss') { 'dlss' + $Matches[1] } else { 'fsr' + $Matches[1] } } else { 'off' }
    }
}
$fgs = Only-For-Card $fgs $notHere $fgNow
$cFrameGen = Add-Choice 'Frame generation' $fgs (Index-Of $fgs $fgNow) 'Shows an extra picture between the game''s frames: smoother motion, slightly more input lag. XeSS downloads Intel''s files once (77 MB).'

$lowLags = @(, @($(if ($isNvidia) { 'AMD Anti-Lag 2 (AMD cards only)' } else { 'AMD Anti-Lag 2 (default)' }), 'antilag2'))
$lowLags += , @($(if ($isNvidia) { 'NVIDIA Reflex (default)' } else { 'NVIDIA Reflex (NVIDIA cards only)' }), 'reflex')
$lowLags += , @('NVIDIA Reflex + Boost (NVIDIA cards only)', 'boost')
$lowLags += , @('Off', 'off')
$lagDefault = if ($isNvidia) { 'reflex' } elseif ($isAmd) { 'antilag2' } else { 'off' }
$lagNow = if ((Get-Set 'antilag2' '') -eq 'on') { 'antilag2' } elseif ((Get-Set 'reflex' '') -in 'on', 'boost') { if ($gameSet['reflex'] -eq 'boost') { 'boost' } else { 'reflex' } } elseif ((Get-Set 'antilag2' '') -eq 'off' -or (Get-Set 'reflex' '') -eq 'off') { 'off' } else { $lagDefault }
$lowLags = Only-For-Card $lowLags $notHere $lagNow
$cLag = Add-Choice 'Low latency' $lowLags (Index-Of $lowLags $lagNow) 'Shortens the time from a key press to the picture. Use your card''s own.'
$fgNote = Add-Label '' $script:y 220 450 $false
$fgNote.ForeColor = [System.Drawing.Color]::DarkOrange
$script:y += 22

Add-Heading 'Detail' | Out-Null
$textures = @(@('Full (default)', 'full'), @('1 level down (8 GB cards)', '1 level down'), @('2 levels down', '2 levels down'))
$cTex = Add-Choice 'Texture detail' $textures (Index-Of $textures (Get-Set 'texture_detail' 'full')) 'Lower it on cards with 8 GB, or when the game stutters or crashes with too little video memory.'
$blurs = @(@('The game''s (default)', 'default'), @('Off', 'off'), @('On', 'on'))
$cBlur = Add-Choice 'Motion blur' $blurs (Index-Of $blurs ($(if ($gameSet.ContainsKey('motion_blur')) { $gameSet['motion_blur'] } else { 'default' }))) 'Blurs fast movement like a camera does.'

# ================================ Controls ================================
$script:page = $keysPage
$script:y = 8
$mouse = @(@('Off (gamepad)', 'off'), @('On (1:1 mouse camera, the keys below)', 'on'))
$mouseNow = if ((Get-Opt 'darner_mouse' 'default') -in 'on', 'off') { Get-Opt 'darner_mouse' 'off' } else { Get-Set 'darner_mouse' 'off' }
$cMouse = Add-Choice 'Mouse and keyboard' $mouse (Index-Of $mouse $mouseNow) 'Play with mouse and keyboard instead of a gamepad. A connected gamepad keeps working.'
# The game's button prompts (LARP_PROMPTS): key caps with mouse and keyboard, PlayStation symbols, or the game's own.
$prompts = @(@('Auto (key caps with mouse and keyboard, else PlayStation/Xbox)', 'auto'), @('Keyboard key caps', 'keys'), @('PlayStation symbols', 'playstation'), @('Xbox (the game''s own)', 'xbox'))
$cPrompts = Add-Choice 'Button prompts' $prompts (Index-Of $prompts (Get-Opt 'prompts' 'auto')) 'Which buttons the game shows in its hints. Auto follows mouse and keyboard and a connected PlayStation pad.'

$firsts = @(@('Off (default)', 'off'), @('On', 'on'))
$cFirst = Add-Choice 'First-person view' $firsts (Index-Of $firsts (Get-Set 'first_person' 'off')) 'Plays from the character''s eyes instead of behind them.'
Add-Heading 'Keys' | Out-Null
$keysNote = Add-Text 'Each gamepad button and which keys press it. Several keys: separate with commas. Keys: letters, digits, Space, Enter, Esc, Tab, Shift, Ctrl, Alt, Backspace, Up, Down, Left, Right, Mouse1 to Mouse5. An empty box: larp''s own key.'
$bindFile = Join-Path $Root 'bindings.ini'
$bindLines = [System.Collections.Generic.List[string]]::new()
if (Test-Path $bindFile) { $bindLines.AddRange([string[]]@(Get-Content $bindFile)) }
$names = [ordered]@{ MoveUp = 'Move forward'; MoveDown = 'Move back'; MoveLeft = 'Move left'; MoveRight = 'Move right'
    RT = 'RT (right trigger)'; LT = 'LT (left trigger)'; A = 'A button'; B = 'B button'; X = 'X button'; Y = 'Y button'
    LB = 'LB (left bumper)'; RB = 'RB (right bumper)'; LS = 'Left stick click'; RS = 'Right stick click'
    Menu = 'Menu button'; View = 'View button (map)'; DpadUp = 'D-pad up'; DpadDown = 'D-pad down'; DpadLeft = 'D-pad left'; DpadRight = 'D-pad right'
    LookUp = 'Right stick up'; LookDown = 'Right stick down'; LookLeft = 'Right stick left'; LookRight = 'Right stick right' }
$keyBoxes = @{}
$gridTop = $script:y
$i = 0
foreach ($k in $names.Keys) {
    $cur = ''
    foreach ($line in $bindLines) { if ($line -match "^\s*$k\s*=\s*(.*?)\s*(#.*)?$") { $cur = $Matches[1]; break } }
    $col = [Math]::Floor($i / 12); $row = $i % 12
    $top = $gridTop + $row * 29; $left = 10 + $col * 335
    Add-Label $names[$k] ($top + 3) $left 140 | Out-Null
    $t = New-Object System.Windows.Forms.TextBox
    $t.Location = New-Object System.Drawing.Point(($left + 145), $top)
    $t.Size = New-Object System.Drawing.Size(170, 22)
    $t.Text = $cur
    $keysPage.Controls.Add($t)
    $keyBoxes[$k] = $t
    $i++
}
$script:y = $gridTop + 12 * 29 + 4
# Only the keys above (larp-amd issue 308): without it larp also keeps Darner's built-in keys (LARP_BINDINGS_ONLY).
$onlyBox = New-Object System.Windows.Forms.CheckBox
$onlyBox.Text = 'Only these keys (turn off the built-in extra keys)'
$onlyBox.Location = New-Object System.Drawing.Point(10, $script:y)
$onlyBox.Size = New-Object System.Drawing.Size(560, 24)
$onlyBox.Checked = (Get-Opt 'bindings_only' 'off') -eq 'on'
$tip.SetToolTip($onlyBox, 'larp also has extra keys of its own; tick this when they get in the way of yours.')
$keysPage.Controls.Add($onlyBox)
$keyNames = '^([A-Za-z0-9]|Space|Enter|Esc|Tab|Shift|Ctrl|Alt|Backspace|Up|Down|Left|Right|Mouse[1-5])$'
function Save-Keys {
    # No bindings.ini and nothing typed: larp keeps Darner's defaults; an empty file would unbind every key.
    if (-not (Test-Path $bindFile) -and -not (@($keyBoxes.Values | Where-Object { $_.Text.Trim() }).Count)) { return }
    foreach ($k in $keyBoxes.Keys) {
        $keys = @($keyBoxes[$k].Text -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
        $bad = @($keys | Where-Object { $_ -notmatch $keyNames })
        if ($bad.Count) { throw "$($names[$k]): not a key: $($bad -join ', ')" }
        $set = "$k = " + ($keys -join ', ')
        $at = -1
        for ($j = 0; $j -lt $bindLines.Count; $j++) { if ($bindLines[$j] -match "^\s*$k\s*=") { $at = $j; break } }
        # An empty box: no line (an empty binding is no key; a line there is removed).
        if ($keys.Count -eq 0) { if ($at -ge 0) { $bindLines.RemoveAt($at) }; continue }
        if ($at -ge 0) { $bindLines[$at] = $set } else { $bindLines.Add($set) }
    }
    # Without a byte-order mark (PowerShell 5's -Encoding utf8 writes one; larp 4.5 took it for a wrong binding).
    [System.IO.File]::WriteAllLines($bindFile, [string[]]$bindLines, (New-Object System.Text.UTF8Encoding($false)))
}

# ================================ Problems ================================
$script:page = $problemPage
$script:y = 8
Add-Text 'Only for when something goes wrong. Each setting names the symptom it is for. Change one at a time, play a few minutes, and set it back if it does not help. The defaults are right for most PCs.' $false | Out-Null

Add-Heading 'Common fixes' | Out-Null
$waits = @(@('Full (default; always right)', 'full'), @('8 ms (smoother)', '8'), @('4 ms (smoothest)', '4'))
$cWait = Add-Choice 'Pipeline wait' $waits (Index-Of $waits (Get-Opt 'pipeline_wait' 'full')) 'For: short stutters while driving or turning. Try 8 ms. Side effect: something new can be missing for one frame.'
$holds = @(@('All shaders (default)', 'all'), @('Only those used before (faster)', 'drawn'))
$cHold = Add-Choice 'Start waits for' $holds (Index-Of $holds (Get-Opt 'pipeline_hold' 'all')) 'For: a long wait before the title screen. The rest is built while you play (some stutter at first).'
$cores = @(@('Fast cores (default)', 'fast'), @('Free (Windows decides)', 'free'))
$cCores = Add-Choice 'CPU cores' $cores (Index-Of $cores (Get-Opt 'cpu_cores' 'fast')) 'For: stutter on Intel CPUs with E-cores. Try Free.'
$proxies = @(@('larp (default)', 'off'), @('AMD swap chain (more even pacing on some PCs)', 'on'))
$cProxy = Add-Choice 'Frame generation pacing' $proxies (Index-Of $proxies (Get-Opt 'fg_proxy' 'off')) 'Only with FSR frame generation. AMD''s swap chain paces it more evenly on some PCs (its black flicker is fixed in 4.6.1); go back to larp if you see black frames or a crash.'
$huds = @(@('Left out (default)', 'on'), @('In the generated frames', 'off'))
$cHud = Add-Choice 'HUD in frame generation' $huds (Index-Of $huds (Get-Opt 'fg_hudless' 'on')) 'For: a crash in a cutscene with frame generation on. Left out, the HUD stays still when you turn; in the generated frames it smears.'
$taa = @(@('Off while FSR, XeSS or DLSS upscales (default: sharper)', 'auto'), @('Keep the game''s own', 'keep'))
$cTaa = Add-Choice 'Game''s anti-aliasing' $taa (Index-Of $taa (Get-Opt 'game_taa' 'auto')) 'For: thin lines that look jagged or a picture that flickers under FSR or XeSS: keep the game''s own (softer picture).'
$debug = @(@('On (default)', 'on'), @('Off', 'off'))
$cDebug = Add-Choice 'GPU crash data' $debug (Index-Of $debug (Get-Opt 'gpu_debug' 'on')) 'For: crashes ("device removed"). On lets larp learn from a crash and name the cause in the log; costs no measurable fps.'

Add-Heading 'Expert (change only when asked to in an issue)' | Out-Null
$heap = @(@('Auto (on for AMD cards)', 'default'), @('On', 'on'), @('Off', 'off'))
$cHeap = Add-Choice 'AMD crash fix' $heap (Index-Of $heap (Get-Opt 'heap_first_lane' 'default')) 'Keep Auto. A change builds all shaders again.'
$fg = @(@('Auto (3.1 with AMD''s swap chain)', 'default'), @('3.1', '3.1'), @('4.0 (RX 9000, untested)', '4.0'))
$cFg = Add-Choice 'FSR frame generation version' $fg (Index-Of $fg (Get-Opt 'fsr_fg_version' 'default')) 'Only with FSR frame generation and the AMD swap chain.'
$threads = @(@('Max (default; all of the CPU)', 'max'), @('Fewer (3/4 of the CPU, at most 8 on AMD)', 'default'))
$cThreads = Add-Choice 'Shader build threads' $threads (Index-Of $threads (Get-Opt 'compile_threads' 'max')) 'How many CPU threads build the shaders at the first start. For: a crash while the shaders are built (amdxc64 in the log): try Fewer.'
$waves = @(@('Auto', 'default'), @('32', '32'), @('64', '64'))
$cWave = Add-Choice 'Shader wave width' $waves (Index-Of $waves (Get-Opt 'wave_lanes' 'default')) 'Keep Auto. A change builds all shaders again.'

$reset = New-Object System.Windows.Forms.Button
$reset.Text = 'Set every fix back to its default'
$reset.Location = New-Object System.Drawing.Point(10, ($script:y + 4))
$reset.Size = New-Object System.Drawing.Size(240, 28)
$problemPage.Controls.Add($reset)
function Reset-Problems {
    $cLegacy.SelectedIndex = 0; $cRt.SelectedIndex = 0
    $cWait.SelectedIndex = Index-Of $waits 'full'; $cHold.SelectedIndex = Index-Of $holds 'all'
    $cCores.SelectedIndex = Index-Of $cores 'fast'; $cProxy.SelectedIndex = Index-Of $proxies 'off'
    $cTaa.SelectedIndex = Index-Of $taa 'auto'; $cDebug.SelectedIndex = Index-Of $debug 'on'; $cHud.SelectedIndex = Index-Of $huds 'on'
    $cHeap.SelectedIndex = Index-Of $heap 'default'; $cFg.SelectedIndex = Index-Of $fg 'default'
    $cThreads.SelectedIndex = Index-Of $threads 'max'; $cWave.SelectedIndex = Index-Of $waves 'default'
}
$reset.Add_Click({ Reset-Problems })

# ================================ how the settings depend on each other ================================
$summary = New-Object System.Windows.Forms.Label
$summary.Location = New-Object System.Drawing.Point(12, 604)
$summary.Size = New-Object System.Drawing.Size(700, 36)
$form.Controls.Add($summary)
function Update-Summary {
    $c = if ($consoles[$cConsole.SelectedIndex][1] -eq 's') { 'Xbox Series S' } else { 'Xbox Series X' }
    $res = $resolutions[$cRes.SelectedIndex][1]; if ($res -eq 'default') { $res = 'the game''s resolution' }
    $disp = if ($displays[$cDisplay.SelectedIndex][1] -eq 'on') { 'borderless' } else { 'window' }
    $up = $upscalers[$cUp.SelectedIndex][1]
    $upText = if ($up -eq 'off') { 'the game''s own upscaling' } else { $up.ToUpper() + ' ' + $modes[$cMode.SelectedIndex][1] }
    $f = $fgs[$cFrameGen.SelectedIndex][1]
    $fgText = if ($f -eq 'off') { 'no frame generation' } else { 'frame generation ' + ($f -replace '^(xess|fsr|dlss)(\d)$', '$1 $2x').Replace('xess', 'XeSS').Replace('fsr', 'FSR').Replace('dlss', 'DLSS') }
    if ($f -like 'fsr*') { $fgText += $(if ($proxies[$cProxy.SelectedIndex][1] -eq 'on') { ' (AMD''s pacing)' } else { ' (larp''s pacing)' }) }
    $mk = if ($mouse[$cMouse.SelectedIndex][1] -eq 'on') { 'mouse and keyboard' } else { 'gamepad' }
    $script:summary.Text = "Starts as $c, $res in a $disp, $upText, $fgText, $($rates[$cRate.SelectedIndex][1]) fps cap, $mk."
}
$script:syncing = $false
# Frame generation takes its inputs from larp's upscaler: picking one sets FSR (or DLSS), and the game's
# own upscaler turns frame generation off. Quality and sharpening belong to larp's upscaler only.
function Sync-Picture([string]$changed) {
    if ($script:syncing) { return }
    $script:syncing = $true
    try {
        $f = $fgs[$cFrameGen.SelectedIndex][1]
        $up = $upscalers[$cUp.SelectedIndex][1]
        $fgNote.Text = ''
        if ($f -ne 'off' -and $up -eq 'off') {
            if ($changed -eq 'upscaler') {
                $cFrameGen.SelectedIndex = Index-Of $fgs 'off'
                $fgNote.Text = 'Frame generation is off: it needs FSR or DLSS as upscaler.'
            } else {
                $want = if ($f -like 'dlss*') { 'dlss' } elseif ($f -like 'fsr*') { 'fsr' } else { $ownUpscaler }
                $cUp.SelectedIndex = Index-Of $upscalers $want
                $fgNote.Text = "Upscaler set to $($upscalers[$cUp.SelectedIndex][0]): frame generation needs it."
            }
        }
        $up = $upscalers[$cUp.SelectedIndex][1]
        $f = $fgs[$cFrameGen.SelectedIndex][1]
        $cMode.Enabled = $up -ne 'off'
        $cSharp.Enabled = $up -ne 'off'
        $cProxy.Enabled = $f -like 'fsr*'
        $cFg.Enabled = $f -like 'fsr*'
        $on = $mouse[$cMouse.SelectedIndex][1] -eq 'on'
        foreach ($b in $keyBoxes.Values) { $b.Enabled = $on }
        $onlyBox.Enabled = $on
        $keysNote.ForeColor = $(if ($on) { [System.Drawing.Color]::DimGray } else { [System.Drawing.Color]::DarkOrange })
        $keysNote.Text = $(if ($on) { 'Each gamepad button and which keys press it. Several keys: separate with commas. Keys: letters, digits, Space, Enter, Esc, Tab, Shift, Ctrl, Alt, Backspace, Up, Down, Left, Right, Mouse1 to Mouse5. An empty box: larp''s own key.' } else { 'The keys are used only with "Mouse and keyboard" on (above).' })
        Update-Summary
    } finally { $script:syncing = $false }
}
$cUp.Add_SelectedIndexChanged({ Sync-Picture 'upscaler' })
$cFrameGen.Add_SelectedIndexChanged({ Sync-Picture 'framegen' })
$cMouse.Add_SelectedIndexChanged({ Sync-Picture 'mouse' })
foreach ($c in @($cConsole, $cRes, $cDisplay, $cRate, $cMode, $cProxy)) { $c.Add_SelectedIndexChanged({ Update-Summary }) }

# The recommendation: Series X from 12 GB on (11 GB cards report a little less), Series S below; textures one
# level down on 8 GB; the card's own upscaler and low latency; XeSS 2x frame generation; every fix at its default.
function Set-Recommended {
    $x = ($vramGb -eq 0) -or ($vramGb -ge 11)
    $cConsole.SelectedIndex = Index-Of $consoles $(if ($x) { 'x' } else { 's' })
    $cTex.SelectedIndex = Index-Of $textures $(if ($vramGb -gt 0 -and $vramGb -le 8) { '1 level down' } else { 'full' })
    $cUp.SelectedIndex = Index-Of $upscalers $ownUpscaler
    $cMode.SelectedIndex = Index-Of $modes 'balanced'
    # NVIDIA: DLSS 2x. AMD and Intel: XeSS 2x from 12 GB of video memory on; below, none (XeSS frame generation
    # took an RX 7600 8 GB from 22 to 8 game fps, larp-amd issue 596; it also removed the device on an RTX 4080, issue 601).
    $fgRec = if ($isNvidia) { 'dlss2' } elseif ($vramGb -eq 0 -or $vramGb -ge 11) { 'xess2' } else { 'off' }
    $cFrameGen.SelectedIndex = Index-Of $fgs $fgRec
    $cLag.SelectedIndex = Index-Of $lowLags $lagDefault
    $cRate.SelectedIndex = Index-Of $rates '60'
    Reset-Problems
    Sync-Picture 'framegen'
    $mem = if ($vramGb) { "$vramGb GB" } else { 'unknown video memory' }
    $recommendNote.ForeColor = [System.Drawing.Color]::ForestGreen
    $fgText = $fgs[$cFrameGen.SelectedIndex][0]
    if ($fgs[$cFrameGen.SelectedIndex][1] -like 'fsr*' -and $proxies[$cProxy.SelectedIndex][1] -eq 'on') { $fgText = 'FSR 2x through AMD''s swap chain' }
    $recommendNote.Text = "Set for $gpu ($mem): $($consoles[$cConsole.SelectedIndex][0]), textures $($textures[$cTex.SelectedIndex][1]), $($upscalers[$cUp.SelectedIndex][0]) balanced, frame generation $fgText, $($lowLags[$cLag.SelectedIndex][0]). Saved when you press Start game or Save."
}
$recommend.Add_Click({ Set-Recommended })

function Save-Choices {
    try { Save-Keys } catch { [System.Windows.Forms.MessageBox]::Show("Controls: $($_.Exception.Message)", 'larp-amd') | Out-Null }
    $fgPick = $fgs[$cFrameGen.SelectedIndex][1]
    $values = [ordered]@{
        heap_first_lane = $heap[$cHeap.SelectedIndex][1]
        wave_lanes      = $waves[$cWave.SelectedIndex][1]
        fsr_fg_version  = $fg[$cFg.SelectedIndex][1]
        old_gpu         = $legacyItems[$cLegacy.SelectedIndex][1]
        rt_mode         = $rtItems[$cRt.SelectedIndex][1]
        gpu_debug       = $debug[$cDebug.SelectedIndex][1]
        pipeline_wait   = $waits[$cWait.SelectedIndex][1]
        cpu_cores       = $cores[$cCores.SelectedIndex][1]
        compile_threads = $threads[$cThreads.SelectedIndex][1]
        pipeline_hold   = $holds[$cHold.SelectedIndex][1]
        fg_proxy        = $proxies[$cProxy.SelectedIndex][1]
        xess_fg         = $(if ($fgPick -match '^xess([234])$') { $Matches[1] } else { 'off' })
        game_taa        = $taa[$cTaa.SelectedIndex][1]
        fg_hudless      = $huds[$cHud.SelectedIndex][1]
        bindings_only   = $(if ($onlyBox.Checked) { 'on' } else { 'off' })
        prompts         = $prompts[$cPrompts.SelectedIndex][1]
    }
    Write-Options $values
    # options.ini no longer fixes what the game's settings hold (it would win over F10 and this tab).
    Write-Options ([ordered]@{ frame_rate = 'default'; darner_mouse = 'default'; antilag2 = 'menu' })
    $up = $upscalers[$cUp.SelectedIndex][1]
    # Frame generation takes its inputs from larp's upscaler (Sync-Picture keeps this; this is the last guard).
    if ($fgPick -ne 'off' -and $up -eq 'off') { $up = $ownUpscaler }
    $lag = $lowLags[$cLag.SelectedIndex][1]
    $game = [ordered]@{
        resolution          = $resolutions[$cRes.SelectedIndex][1]
        borderless          = $displays[$cDisplay.SelectedIndex][1]
        frame_rate          = $rates[$cRate.SelectedIndex][1]
        upscaler            = $up
        upscaler_mode       = $modes[$cMode.SelectedIndex][1]
        upscaler_sharpening = $sharps[$cSharp.SelectedIndex][1]
        frame_generation    = $(if ($fgPick -match '^(fsr|dlss)([234])$') { $Matches[2] + 'x' } else { 'off' })
        frame_generator     = $(if ($fgPick -like 'dlss*') { 'dlss' } else { 'fsr' })
        antilag2            = $(if ($lag -eq 'antilag2') { 'on' } else { 'off' })
        reflex              = $(if ($lag -eq 'reflex') { 'on' } elseif ($lag -eq 'boost') { 'boost' } else { 'off' })
        texture_detail      = $textures[$cTex.SelectedIndex][1]
        motion_blur         = $blurs[$cBlur.SelectedIndex][1]
        first_person        = $firsts[$cFirst.SelectedIndex][1]
        darner_mouse        = $mouse[$cMouse.SelectedIndex][1]
        language            = $languages[$cLang.SelectedIndex][1]
    }
    Write-Settings $game
    Set-Content -Path $state -Value $consoles[$cConsole.SelectedIndex][1] -Encoding ascii
}

# ================================ the buttons under the tabs ================================
$y = 646
$start = New-Object System.Windows.Forms.Button
$start.Text = 'Start game'
$start.Font = $bold
$start.Location = New-Object System.Drawing.Point(500, $y)
$start.Size = New-Object System.Drawing.Size(115, 32)
$start.Add_Click({
    Save-Choices
    $dir = if (Test-Path $gameDirFile) { (Get-Content $gameDirFile -TotalCount 1).Trim() } else { '' }
    if (-not $dir -or -not (Test-Path (Join-Path $dir 'game_scarlett_master.exe'))) {
        $tabs.SelectedTab = $startPage
        $browse.PerformClick()
        $dir = if (Test-Path $gameDirFile) { (Get-Content $gameDirFile -TotalCount 1).Trim() } else { '' }
        if (-not $dir -or -not (Test-Path (Join-Path $dir 'game_scarlett_master.exe'))) { return }
    }
    if (-not $NoStart) {
        $cmd = if ($consoles[$cConsole.SelectedIndex][1] -eq 's') { 'series-s.cmd' } else { 'series-x.cmd' }
        Start-Process -FilePath (Join-Path $Root $cmd) -WorkingDirectory $Root
    }
    $form.Close()
})
$form.Controls.Add($start)

$save = New-Object System.Windows.Forms.Button
$save.Text = 'Save'
$save.Location = New-Object System.Drawing.Point(622, $y)
$save.Size = New-Object System.Drawing.Size(90, 32)
$save.Add_Click({ Save-Choices; [System.Windows.Forms.MessageBox]::Show('Saved (the game''s settings, options.ini and bindings.ini).', 'larp-amd') | Out-Null })
$form.Controls.Add($save)

$logs = New-Object System.Windows.Forms.Button
$logs.Text = 'Open logs folder'
$logs.Location = New-Object System.Drawing.Point(10, $y)
$logs.Size = New-Object System.Drawing.Size(130, 32)
$logs.Add_Click({
    $dir = Join-Path $Root 'logs'
    New-Item -ItemType Directory -Force $dir | Out-Null
    Start-Process explorer.exe $dir
})
$form.Controls.Add($logs)

$zip = New-Object System.Windows.Forms.Button
$zip.Text = 'Zip logs for a report'
$zip.Location = New-Object System.Drawing.Point(146, $y)
$zip.Size = New-Object System.Drawing.Size(150, 32)
$zip.Add_Click({
    # logs\*.log, options.ini and the game's settings in one zip, the Windows user name taken out
    $tmp = Join-Path $env:TEMP ('larp-logs-' + [guid]::NewGuid().ToString('n'))
    New-Item -ItemType Directory -Force $tmp | Out-Null
    $files = @(Get-ChildItem (Join-Path $Root 'logs') -Filter *.log -ErrorAction SilentlyContinue)
    $files += @(Get-Item (Join-Path $Root 'options.ini') -ErrorAction SilentlyContinue)
    $files += @(Get-ChildItem (Join-Path $Root 'data') -Recurse -Include settings.ini, crashes.log -ErrorAction SilentlyContinue)
    foreach ($f in $files) {
        $text = [IO.File]::ReadAllText($f.FullName)
        $text = $text.Replace("\Users\$env:USERNAME", '\Users\<user>').Replace("/Users/$env:USERNAME", '/Users/<user>')
        [IO.File]::WriteAllText((Join-Path $tmp $f.Name), $text)
    }
    $made = Join-Path $Root ('larp-logs-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.zip')
    if ($files.Count -gt 0) {
        Compress-Archive -Path (Join-Path $tmp '*') -DestinationPath $made -Force
        Start-Process explorer.exe "/select,`"$made`""
    } else {
        [System.Windows.Forms.MessageBox]::Show('No logs yet: start the game once.', 'larp-amd') | Out-Null
    }
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
})
$form.Controls.Add($zip)
$tip.SetToolTip($zip, 'Puts the logs and settings in one zip (your Windows user name taken out) to attach to an issue.')

# The first start: the recommendation is already chosen (nothing is saved until Start game or Save).
if ($firstRun) { Set-Recommended } else { Sync-Picture 'start' }

$form.AcceptButton = $start
$form.Add_Shown({ $tabs.SelectedIndex = [Math]::Min([Math]::Max(0, $Tab), $tabs.TabCount - 1); $form.Activate() })
$form.ClientSize = New-Object System.Drawing.Size(720, ($y + 44))
[void]$form.ShowDialog()
