# Builds a release and installs it as "Apple Music": exe under %LOCALAPPDATA%\Programs and a
# Start menu shortcut, so it shows up in Windows search like any installed app.
$ErrorActionPreference = 'Stop'
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Set-Location $PSScriptRoot
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }

$dir = Join-Path $env:LOCALAPPDATA 'Programs\Apple Music'
New-Item -ItemType Directory -Force $dir | Out-Null
# A running app keeps playing: Windows lets a running exe be renamed, so the old one moves aside
# and the next start picks up the new one. Leftovers from earlier installs go first.
$exe = Join-Path $dir 'Apple Music.exe'
Get-ChildItem $dir -Filter 'Apple Music.old*.exe' -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
if (Test-Path $exe) { Rename-Item $exe "Apple Music.old$(Get-Date -Format yyyyMMddHHmmss).exe" }
Copy-Item 'target\release\applemusic.exe' $exe -Force

$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Apple Music.lnk'
$shell = New-Object -ComObject WScript.Shell
$s = $shell.CreateShortcut($lnk)
$s.TargetPath = $exe
$s.WorkingDirectory = $dir
$s.Description = 'Apple Music'
$s.Save()
"Installed: $($s.TargetPath)"
"Start menu: $lnk"
