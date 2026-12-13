# Windows PowerShell defaults to the system code page for BOM-less files.
# Ignore padding left by damaged saves, but keep unknown settings visible.
function Read-LauncherOptions($path) {
    foreach ($candidate in @($path, "$path.bak", (Join-Path $PSScriptRoot 'options.default.ini'))) {
        if (![IO.File]::Exists($candidate)) { continue }
        $text = [IO.File]::ReadAllText($candidate) -replace '[\x00\uFEFF\u200B]', ''
        if ($text -match '(?m)^[ \t]*[a-z_][a-z0-9_]*[ \t]*=') {
            if ($candidate -ne $path) { Write-Warning "Using $candidate because $path is empty or damaged." }
            return $text
        }
        if (($text -replace '(?m)[;#].*$', '') -match '\S') {
            throw "Invalid settings in $candidate. Check the file before saving."
        }
    }
    throw "No usable options found for $path."
}
