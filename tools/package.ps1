# Builds the shareable zip: dist\WallPaperME-<version>.zip
# Contents: wallpaperme.exe, install.ps1, Install.cmd, Uninstall.cmd, README.txt.
# Usage: pwsh -File tools\package.ps1
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot
$version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
Push-Location $root
try { cargo build --release; if ($LASTEXITCODE) { throw "build failed" } } finally { Pop-Location }

$dist = Join-Path $root "dist"
$stage = Join-Path $dist "WallPaperME"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item (Join-Path $root "target\release\wallpaperme.exe") $stage
Copy-Item (Join-Path $PSScriptRoot "install.ps1") $stage

# .cmd wrappers run the script past PowerShell's default execution policy.
Set-Content (Join-Path $stage "Install.cmd") -Encoding Ascii -Value @'
@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1"
pause
'@
Set-Content (Join-Path $stage "Uninstall.cmd") -Encoding Ascii -Value @'
@echo off
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Uninstall
pause
'@
Set-Content (Join-Path $stage "README.txt") -Encoding Ascii -Value @"
WallPaperME $version - live, interactive wallpapers for Windows 10 and 11

Install
  1. Extract this zip to any folder (right-click > Extract All).
  2. Double-click Install.cmd.
     If Windows shows "Windows protected your PC", click "More info", then "Run anyway".
     (The app is not code-signed.)
  3. It installs for your user only (no admin), starts now, and starts with Windows.
     Find it in the tray (click the ^ arrow next to the clock).

Use
  Right-click or left-click the tray icon to pick a wallpaper per monitor, pause,
  change the frame rate, or turn start-with-Windows on or off.

PCs without a graphics card
  WallPaperME switches to software rendering by itself: one-third resolution,
  up to 20 fps, and Particles (the lightest wallpaper) by default.
  Fluid ink, Sky and Audio waves cost the most CPU in this mode.

Uninstall
  Double-click Uninstall.cmd (settings stay in %APPDATA%\WallPaperME).
"@

New-Item -ItemType Directory -Force $dist | Out-Null
$zip = Join-Path $dist "WallPaperME-$version.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Remove-Item $stage -Recurse -Force
"package: $zip ({0:N0} KB)" -f ((Get-Item $zip).Length / 1KB)
