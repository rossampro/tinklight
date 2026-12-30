# Installs the built release binary into %LOCALAPPDATA%\Programs\Tinklight
# and creates a Start Menu shortcut. Works both from an extracted release zip
# (tinklight.exe alongside this script) and from the repo (target\release\tinklight.exe).

param(
    [switch]$Force
)

$ErrorActionPreference = "Stop"

$ZipExe = Join-Path $PSScriptRoot "tinklight.exe"
$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
$RepoExe = Join-Path $RepoRoot "target\release\tinklight.exe"

if (Test-Path $ZipExe) {
    $SrcExe = $ZipExe
} elseif (Test-Path $RepoExe) {
    $SrcExe = $RepoExe
} else {
    throw "Release binary not found at $ZipExe or $RepoExe. Run cargo build --release -p tinklight first or run from an extracted release zip."
}

$InstallDir = Join-Path $env:LOCALAPPDATA "Programs\Tinklight"
$DstExe = Join-Path $InstallDir "tinklight.exe"

$WasRunning = $false
$Running = @(Get-Process -Name "tinklight" -ErrorAction SilentlyContinue | Where-Object {
    $_.Path -and [string]::Equals($_.Path, $DstExe, [System.StringComparison]::OrdinalIgnoreCase)
})
if ($Running.Count -gt 0) {
    if ($Force) {
        $WasRunning = $true
        $Running | Stop-Process -Force
        foreach ($Proc in $Running) {
            try {
                $Proc.WaitForExit(5000) | Out-Null
            } catch {
                # Process already exited.
            }
        }
    } else {
        throw "Tinklight is currently running from $DstExe. Close it first or re-run with -Force."
    }
}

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

# Clean up any stale Windows auto-generated NotifyIconGeneratedAumid_* entries for Tinklight
# (so Windows 11 stops serving an old cached Hermes toast icon from %TEMP%).
$AumidRoot = "HKCU:\Software\Classes\AppUserModelId"
$NotifRoot = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings"
if (Test-Path $AumidRoot) {
    Get-ChildItem -Path $AumidRoot -ErrorAction SilentlyContinue | Where-Object {
        $_.PSChildName -like "NotifyIconGeneratedAumid_*"
    } | ForEach-Object {
        try {
            $Props = Get-ItemProperty -Path $_.PSPath -ErrorAction SilentlyContinue
            if ($Props.DisplayName -match "^Tinklight") {
                if ($Props.IconUri -and (Test-Path $Props.IconUri)) {
                    $TempDir = [System.IO.Path]::GetFullPath($env:TEMP)
                    $IconFull = [System.IO.Path]::GetFullPath($Props.IconUri)
                    if ($IconFull.StartsWith($TempDir, [System.StringComparison]::OrdinalIgnoreCase)) {
                        Remove-Item -Force -Path $IconFull -ErrorAction SilentlyContinue
                    }
                }
                $ChildName = $_.PSChildName
                Remove-Item -Recurse -Force -Path $_.PSPath -ErrorAction SilentlyContinue
                $NotifKey = Join-Path $NotifRoot $ChildName
                if (Test-Path $NotifKey) {
                    Remove-Item -Recurse -Force -Path $NotifKey -ErrorAction SilentlyContinue
                }
            }
        } catch {
            # Best-effort cleanup only.
        }
    }
}

Write-Host "Installed $DstExe"
Write-Host "Created Start Menu shortcut $ShortcutPath"

if ($WasRunning) {
    Start-Process -FilePath $DstExe -WorkingDirectory $InstallDir
    Write-Host "Relaunched $DstExe"
}
