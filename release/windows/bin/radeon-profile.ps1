# Register the actual rendering process in Adrenalin's per-user game list.
function Register-RadeonGame([string]$Root, [string]$DatabasePath) {
    $exe = Join-Path $Root 'bin\larp.exe'
    if (!(Test-Path -LiteralPath $exe -PathType Leaf) -or !(Test-Path -LiteralPath $DatabasePath -PathType Leaf)) { return 'Unavailable' }

    Add-Type -AssemblyName System.Web.Extensions
    $json = New-Object System.Web.Script.Serialization.JavaScriptSerializer
    $json.MaxJsonLength = 16MB
    $before = [IO.File]::ReadAllText($DatabasePath)
    $db = $json.DeserializeObject($before)
    if ($db -isnot [System.Collections.IDictionary] -or !$db.ContainsKey('games') -or $db['games'] -isnot [array]) {
        return 'Unsupported'
    }
    $games = @($db['games'])
    $exeNorm = [IO.Path]::GetFullPath($exe)
    foreach ($game in $games) {
        if ($game -is [System.Collections.IDictionary] -and $game['exe_path']) {
            $gPath = [string]$game['exe_path']
            try { $gPath = [IO.Path]::GetFullPath($gPath) } catch { }
            if ($gPath -ieq $exeNorm) { return 'Already registered' }
        }
    }

    $entry = @{
        title = 'Grand Theft Auto VI (ZwynLarp)'
        exe_path = $exe
        guid = [guid]::NewGuid().ToString()
        image_info = $exe
        manual = 'TRUE'
        amdId = -1
        profileEnabled = 'TRUE'
        profileCustomized = 'FALSE'
        hidden = 'FALSE'
        uninstalled = 'FALSE'
        exe_is_launcher = 'FALSE'
        arguments = ''
        commandline = ''
        rendering_process = ''
        install_location = ''
        installer_id = ''
        steam_id = -1
        origin_id = -1
        uplay_id = -1
        msstore_id = ''
        framegen_enabled = 0
        has_framegen_profile = 'FALSE'
        has_upscaling_profile = 'FALSE'
        upscaling_enabled = 'FALSE'
        averageFPS = -1
        percentile95_msec = -1
        colors = @()
        overdrive = @()
    }
    $db['games'] = $games + @($entry)
    $after = ConvertTo-Json -InputObject $db -Depth 80 -Compress

    $backupDir = Join-Path $Root 'backup-adrenalin'
    [IO.Directory]::CreateDirectory($backupDir) | Out-Null
    $stamp = [guid]::NewGuid().ToString('N')
    $origBackup = Join-Path $backupDir 'gmdb-original.blb'
    $lastBackup = Join-Path $backupDir 'gmdb-last-before.blb'
    $temp = Join-Path (Split-Path -Parent $DatabasePath) ".zwyn-gmdb-$stamp.tmp"
    $encoding = New-Object System.Text.UTF8Encoding($false)
    try {
        [IO.File]::WriteAllText($temp, $after, $encoding)
        if ([IO.File]::ReadAllText($DatabasePath) -cne $before) { return 'Busy' }
        if (![IO.File]::Exists($origBackup)) {
            [IO.File]::WriteAllText($origBackup, $before, $encoding)
        }
        [IO.File]::WriteAllText($lastBackup, $before, $encoding)
        [IO.File]::Replace($temp, $DatabasePath, [NullString]::Value)
        return 'Registered'
    } finally {
        if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
    }
}
