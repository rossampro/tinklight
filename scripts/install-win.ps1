# Installs the built release binary into %LOCALAPPDATA%\Programs\HermesDesktopRs
# and creates a Start Menu shortcut. Run after building target\release\hermes-desktop-rs.exe.

$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..\..\..")
$SrcExe = Join-Path $RepoRoot "apps\desktop-rs\target\release\hermes-desktop-rs.exe"
if (-not (Test-Path $SrcExe)) {
    throw "Release binary not found at $SrcExe. Run cargo build --release -p hermes-desktop first."
}

$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\HermesDesktopRs"
$DstExe = Join-Path $InstallDir "hermes-desktop-rs.exe"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item -Force $SrcExe $DstExe

$StartMenuDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$ShortcutPath = Join-Path $StartMenuDir "Hermes Desktop (Rust).lnk"
$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = $DstExe
$Shortcut.WorkingDirectory = $InstallDir
$Shortcut.IconLocation = "$DstExe,0"
$Shortcut.Description = "Hermes Desktop native Rust client"
$Shortcut.Save()

Write-Host "Installed $DstExe"
Write-Host "Created Start Menu shortcut $ShortcutPath"
