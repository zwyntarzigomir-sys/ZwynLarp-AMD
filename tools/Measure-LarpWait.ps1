# Read-only. One file per invocation so that reused thread IDs never merge across sessions.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$LogPath,
    [ValidateRange(0,2147483647)][int]$MinDraws = 0
)
$ErrorActionPreference = 'Stop'
$windows = 0
$frames = 0L
$seconds = 0.0
$phaseFrames = 0L
$sum = [ordered]@{}
$threads = @{}
$workers = @{}
$objects = @{}
$workerWindows = 0
$skipped = 0
$extra = 0
$peakDetails = $null
$awaitPeak = $false
$captureMax = $null
$queues = @{}
$worst = $null
$peak = $null
$selected = $false
$coverage = 0
$missed = 0L
$overflow = 0L
$unattributed = 0.0
$sampled = 0
$multi = 0L
$shown = 0L
$issues = 0
function Read-Metrics([string]$Line) {
    $values = @{}
    foreach ($field in [regex]::Matches($Line,'(?:^|\s)([A-Za-z_0-9./]+)=(-?\d+(?:\.\d+)?)(?=\s|$)')) {
        $values[$field.Groups[1].Value] = [double]::Parse($field.Groups[2].Value,[cultureinfo]::InvariantCulture)
    }
    return $values
}
foreach ($raw in (Get-Content -LiteralPath $LogPath -Encoding utf8 -ReadCount 1)) {
    $line = $raw -replace '\x1b\[[0-9;]*m',''
    if ($line.Contains('capture change active=')) {
        $v = Read-Metrics $line
        if ($null -eq $captureMax -or $v.total_ms -gt $captureMax) { $captureMax = $v.total_ms }
    }
    if ($line -match '\sERROR\s') { $issues++ }
    if ($line -match 'frame window: (\d+) frames in ([\d.]+)s, [\d.]+ native fps, [\d.]+ ms/frame, (\d+) draws/frame') {
        $awaitPeak = $false; $selected = [int]$Matches[3] -ge $MinDraws
        if (!$selected) { continue }
        $n = [int]$Matches[1]
        $frames += $n
        $seconds += [double]::Parse($Matches[2],[cultureinfo]::InvariantCulture)
        $windows++
        continue
    }
    if (!$selected) { continue }
    if ($line.Contains('worker coverage skipped=')) {
        $v = Read-Metrics $line
        $workerWindows++
        $skipped += $v.skipped
        $extra += $v.overflow
    } elseif ($line -match 'worker activity tid=(\d+) ') {
        $id = $Matches[1]
        if (!$workers.ContainsKey($id)) { $workers[$id] = @{tid=$id} }
        $row = $workers[$id]
        $v = Read-Metrics $line
        foreach ($key in $v.Keys) {
            if ($key -eq 'peak_ms') { $row[$key] = [math]::Max([double]$row[$key],$v[$key]) }
            elseif ($key -ne 'tid') { $row[$key] += $v[$key] }
        }
    } elseif ($line -match 'worker object handle=(0x[0-9a-f]+) ') {
        $handleKey = $Matches[1]
        if (!$objects.ContainsKey($handleKey)) { $objects[$handleKey] = @{handle=$handleKey} }
        $row = $objects[$handleKey]
        $v = Read-Metrics $line
        foreach ($key in 'waits','wait_ms','unknown','timeouts') { $row[$key] += $v[$key] }
        if ($v.peak_ms -ge $row.peak_ms) { $row.peak_ms=$v.peak_ms; $row.peak_tid=$v.peak_tid }
    } elseif ($awaitPeak -and $line.Contains('producer preceding_signal context=window ')) {
        $peakDetails = $line
        $awaitPeak = $false
    } elseif ($line.Contains('frame phases (present thread,')) {
        $phaseFrames += $n
        $v = Read-Metrics $line
        foreach ($key in $v.Keys) {
            if ($key -ne 'total') { $sum[$key] = [double]$sum[$key] + $n * $v[$key] }
        }
    } elseif ($line.Contains('wait profile v=')) {
        $coverage++
        $v = Read-Metrics $line
        $missed += $v.missing_packets
        $overflow += $v.overflow_signals
    } elseif ($line.Contains('wait signals total_ms=')) {
        $sampled++
        $unattributed += (Read-Metrics $line).unattributed_ms
    } elseif ($line -match 'wait queue=(graphics|compute) ') {
        $q = $Matches[1]
        if (!$queues.ContainsKey($q)) { $queues[$q] = @{} }
        $v = Read-Metrics $line
        foreach ($key in $v.Keys) { $queues[$q][$key] += $v[$key] }
    } elseif ($line -match 'wait producer tid=(\d+) name=("(?:[^"\\]|\\.)*") ') {
        $id = $Matches[1]
        if (!$threads.ContainsKey($id)) { $threads[$id] = @{tid=$id;name=$Matches[2]} }
        $v = Read-Metrics $line
        foreach ($key in $v.Keys) {
            if ($key -ne 'tid') { $threads[$id][$key] += $v[$key] }
        }
    } elseif ($line -match 'present output xess_fg=\w+ shown=(\w+) ') {
        $kind = $Matches[1]
        $v = Read-Metrics $line
        if ($kind -ne 'unknown') { $shown += $v.calls }
        if ($kind -eq 'multi') { $multi += $v.calls }
    } elseif ($line -match 'slowest frame=\d+ interval_ms=([\d.]+)') {
        $value = (Read-Metrics $line).interval_ms
        if (!$worst -or $value -gt $worst.ms) { $worst = @{ms=$value;line=$line} }
    } elseif ($line.Contains('wait peak context=window ')) {
        $value = (Read-Metrics $line).wait_ms
        if (!$peak -or $value -gt $peak.ms) { $awaitPeak = $true; $peakDetails = $null; $peak = @{ms=$value;line=$line} }
    }
}
if ($seconds -le 0) { throw "No complete frame windows with at least $MinDraws draws" }
$rank = foreach ($name in $sum.Keys) {
    [pscustomobject]@{phase=$name;ms=[math]::Round($sum[$name]/$phaseFrames,3)}
}
[pscustomobject]@{
    windows=$windows; min_draws=$MinDraws; frames=$frames; seconds=[math]::Round($seconds,3)
    native_fps=[math]::Round($frames/$seconds,3); phase_frames=$phaseFrames
    top_ms_per_frame=@($rank | Sort-Object ms -Descending | Select-Object -First 6)
    profile_windows=$coverage
    missed_packets=$(if ($coverage) { $missed })
    overflow_signals=$(if ($coverage) { $overflow })
    unattributed_wait_ms=$(if ($sampled) { [math]::Round($unattributed,2) })
    known_output_frames=$shown; multi_output_frames=$(if ($shown) { $multi })
    queues=$queues; producers=@($threads.Values | Sort-Object { $_.wait_ms } -Descending)
    worker_windows=$workerWindows
    skipped_worker_samples=$(if ($workerWindows) { $skipped })
    overflow_worker_rows=$(if ($workerWindows) { $extra })
    workers=@($workers.Values | Sort-Object { $_.wait_ms } -Descending)
    logged_worker_objects=@($objects.Values | Sort-Object { $_.wait_ms } -Descending | Select-Object -First 10)
    peak_producer=$peakDetails; max_capture_ms_whole_log=$captureMax
    worst_frame=$worst.line; peak_wait=$peak.line; errors_whole_log=$issues
}
