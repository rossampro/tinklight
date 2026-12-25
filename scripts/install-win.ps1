# Installs the built release binary into %LOCALAPPDATA%\Programs\Tinklight
# and creates a Start Menu shortcut. Run after building target\release\tinklight.exe.

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$SrcExe = Join-Path $RepoRoot "target\release\tinklight.exe"
if (-not (Test-Path $SrcExe)) {
    throw "Release binary not found at $SrcExe. Run cargo build --release -p tinklight first."
}

$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\Tinklight"
$DstExe = Join-Path $InstallDir "tinklight.exe"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item -Force $SrcExe $DstExe

$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$ShortcutPath = Join-Path $StartMenuDir "Tinklight.lnk"
$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = $DstExe
$Shortcut.WorkingDirectory = $InstallDir
$Shortcut.IconLocation = "$DstExe,0"
$Shortcut.Description = "Tinklight, an unofficial native client for Hermes Agent"
$Shortcut.Save()

Write-Host "Installed $DstExe"
Write-Host "Created Start Menu shortcut $ShortcutPath"
