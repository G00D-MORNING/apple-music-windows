# Installs Apple Music for Windows for the current user: the app under
# %LOCALAPPDATA%\Programs\Apple Music and an entry in the Start menu. No admin rights needed.
# Run it again to update; a running copy keeps playing and the next start uses the new one.
param(
    # The app to install (the release zip has it next to this script).
    [string]$Exe = (Join-Path $PSScriptRoot 'Apple Music.exe'),
    # Don't open the app when done (used when installing from source).
    [switch]$NoLaunch
)
$ErrorActionPreference = 'Stop'

$dir = Join-Path $env:LOCALAPPDATA 'Programs\Apple Music'
New-Item -ItemType Directory -Force $dir | Out-Null
$target = Join-Path $dir 'Apple Music.exe'
# Windows lets a running exe be renamed, so a running copy moves aside instead of being closed.
Get-ChildItem $dir -Filter 'Apple Music.old*.exe' -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
if (Test-Path $target) { Rename-Item $target "Apple Music.old$(Get-Date -Format yyyyMMddHHmmss).exe" }
Copy-Item $Exe $target -Force
# Downloaded files carry a "from the internet" mark; the installed copy shouldn't ask every start.
Unblock-File $target

$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Apple Music.lnk'
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
$shortcut.TargetPath = $target
$shortcut.WorkingDirectory = $dir
$shortcut.Description = 'Apple Music'
$shortcut.Save()

Write-Host "Apple Music is installed. You'll find it in the Start menu." -ForegroundColor Green
if (-not $NoLaunch) { Start-Process $target }
