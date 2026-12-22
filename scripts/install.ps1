# Installs NoWave for the current user: copies it to %LOCALAPPDATA%\Programs\NoWave and adds
# Start menu and desktop shortcuts. Run it from a release zip, or from the repo after
# 'cargo build --release'.
#   .\install.ps1              install or update
#   .\install.ps1 -Uninstall   remove the app, its shortcuts and its startup entry (settings and caches are kept)
param(
    [switch]$Uninstall,
    [switch]$NoShortcuts,
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\NoWave')
)
$ErrorActionPreference = 'Stop'
$exe = Join-Path $Destination 'nowave.exe'
$links = @([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop')) |
    ForEach-Object { Join-Path $_ 'NoWave.lnk' }

if (Get-Process nowave -ErrorAction SilentlyContinue | Where-Object Path -eq $exe) {
    throw 'NoWave is running. Quit it from its tray icon, then run this again.'
}

if ($Uninstall) {
    $links | Where-Object { Test-Path $_ } | Remove-Item
    # Start with Windows, if it points at this copy.
    $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    $entry = (Get-ItemProperty $run -ErrorAction SilentlyContinue).NoWave
    if ($entry -and $entry.StartsWith("`"$exe`"", [StringComparison]::OrdinalIgnoreCase)) {
        Remove-ItemProperty $run -Name NoWave
    }
    Remove-Item (Join-Path $Destination 'nowave.exe'), (Join-Path $Destination 'config.example.toml') -ErrorAction SilentlyContinue
    Write-Host "Removed NoWave. Your config.toml is still in $Destination."
    return
}

# From a release zip the files sit beside this script; from the repo, use the release build.
$source = $PSScriptRoot
if (-not (Test-Path (Join-Path $source 'nowave.exe'))) {
    $repo = Split-Path $PSScriptRoot -Parent
    $built = Join-Path $repo 'target\release\nowave.exe'
    if (-not (Test-Path $built)) { throw "nowave.exe not found. Run 'cargo build --release' in $repo first." }
    New-Item -ItemType Directory -Force (Join-Path $env:TEMP 'nowave-install') | Out-Null
    $source = Join-Path $env:TEMP 'nowave-install'
    Copy-Item $built, (Join-Path $repo 'config.example.toml') $source -Force
}
New-Item -ItemType Directory -Force $Destination | Out-Null
Copy-Item (Join-Path $source 'nowave.exe'), (Join-Path $source 'config.example.toml') $Destination -Force
$config = Join-Path $Destination 'config.toml'
if (-not (Test-Path $config)) {
    Copy-Item (Join-Path $source 'config.example.toml') $config
    Write-Host "Created $config. Add your Spotify Client ID to it."
}

if (-not $NoShortcuts) {
    $shell = New-Object -ComObject WScript.Shell
    foreach ($path in $links) {
        $link = $shell.CreateShortcut($path)
        $link.TargetPath = $exe
        $link.WorkingDirectory = $Destination
        $link.Description = 'A lightweight player for Spotify'
        $link.Save()
    }
}
Write-Host "Installed NoWave to $Destination"
