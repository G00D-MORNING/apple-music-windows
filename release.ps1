# Builds the app, packs it with the installer into Apple-Music-for-Windows.zip and publishes it as a
# GitHub release of this repository (the README's download button always points at the latest).
#   .\release.ps1 1.0.1 "What's new in this version"
param(
    [Parameter(Mandatory)] [string]$Version,
    [string]$Notes = "Apple Music for Windows $Version"
)
$ErrorActionPreference = 'Stop'
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Set-Location $PSScriptRoot
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }

$stage = 'target\dist\Apple Music'
Remove-Item -Recurse -Force 'target\dist' -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item 'target\release\applemusic.exe' "$stage\Apple Music.exe"
Copy-Item 'installer\Install.ps1', 'installer\Install.cmd' $stage
$zip = 'target\dist\Apple-Music-for-Windows.zip'
Compress-Archive -Path $stage -DestinationPath $zip

# Through a file: Windows PowerShell splits a --notes argument at its double quotes.
$notesFile = Join-Path $PSScriptRoot 'target\dist\notes.md'
[IO.File]::WriteAllText($notesFile, $Notes)
gh release create "v$Version" $zip --title "Apple Music for Windows $Version" --notes-file $notesFile
if ($LASTEXITCODE -ne 0) { throw "publishing the release failed" }
