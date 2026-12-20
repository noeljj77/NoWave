# Installs NoWave for the current user: copies it to %LOCALAPPDATA%\Programs\NoWave and adds
# Start menu and desktop shortcuts. Run it from the folder that holds nowave.exe.
#   .\install.ps1              install or update
#   .\install.ps1 -Uninstall   remove the app and its shortcuts (settings and caches are kept)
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
    Remove-Item (Join-Path $Destination 'nowave.exe'), (Join-Path $Destination 'config.example.toml') -ErrorAction SilentlyContinue
    Write-Host "Removed NoWave. Your config.toml is still in $Destination."
    return
}

$source = $PSScriptRoot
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
