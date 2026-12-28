# Creates a Windows Start Menu shortcut so RawMode appears in Windows Search & Start Menu.
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $root "target\release\rawmode.exe"
if (-not (Test-Path $exe)) {
    $exe = Join-Path $root "rawmode.exe"
}
if (-not (Test-Path $exe)) {
    Write-Error "rawmode.exe not found in $root or target\release\. Build with 'cargo build --release' first."
    exit 1
}

$ico = Join-Path $root "assets\rawmode.ico"
$startMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$lnkPath = Join-Path $startMenu "RawMode.lnk"

$wsh = New-Object -ComObject WScript.Shell
$sc = $wsh.CreateShortcut($lnkPath)
$sc.TargetPath = $exe
$sc.WorkingDirectory = Split-Path -Parent $exe
if (Test-Path $ico) { $sc.IconLocation = $ico }
$sc.Description = "RawMode v2.0 — Precision Hardware Deck"
$sc.Save()

Write-Host "RawMode added to Start Menu & Windows Search: $lnkPath" -ForegroundColor Green
