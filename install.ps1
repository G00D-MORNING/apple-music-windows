# Builds a release from source and installs it like the downloadable installer does
# (installer\Install.ps1): exe under %LOCALAPPDATA%\Programs, Start menu entry.
$ErrorActionPreference = 'Stop'
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Set-Location $PSScriptRoot
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }
& "$PSScriptRoot\installer\Install.ps1" -Exe "$PSScriptRoot\target\release\applemusic.exe" -NoLaunch
