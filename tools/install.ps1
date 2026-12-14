# Installs WallPaperME for the current user (no admin rights needed):
#   - uses wallpaperme.exe next to this script (the shareable zip), or builds the
#     release exe when run from the source tree,
#   - quits a running copy cleanly (tray Quit command),
#   - copies the exe to %LOCALAPPDATA%\Programs\WallPaperME,
#   - adds a Start menu shortcut,
#   - registers it to start with Windows (same Run entry as the tray menu toggle),
#   - starts it.
# Usage: powershell -ExecutionPolicy Bypass -File install.ps1 [-NoAutostart] [-Uninstall]
# Works in Windows PowerShell 5.1 and PowerShell 7.
param([switch]$NoAutostart, [switch]$Uninstall)
$ErrorActionPreference = "Stop"
$dest = Join-Path $env:LOCALAPPDATA "Programs\WallPaperME"
$exe = Join-Path $dest "wallpaperme.exe"
$menu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\WallPaperME.lnk"
$run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"

function Stop-WallPaperME {
    # Quit a running copy through its control window (menu command 2099 = Quit),
    # so it restores the normal wallpaper before exiting.
    if (-not ("WpmeInstall" -as [type])) {
        Add-Type @"
using System; using System.Runtime.InteropServices;
public static class WpmeInstall {
  [DllImport("user32.dll")] public static extern IntPtr FindWindow(string c, string n);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
    }
    $h = [WpmeInstall]::FindWindow("WallPaperME.Control", [NullString]::Value)
    if ($h -ne [IntPtr]::Zero) {
        [WpmeInstall]::PostMessage($h, 0x8002, [IntPtr]2099, [IntPtr]0) | Out-Null
        $deadline = (Get-Date).AddSeconds(5)
        while ((Get-Process wallpaperme -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
        Get-Process wallpaperme -ErrorAction SilentlyContinue | Stop-Process -Force
        "stopped running copy"
    }
}

if ($Uninstall) {
    Stop-WallPaperME
    Remove-ItemProperty -Path $run -Name "WallPaperME" -ErrorAction SilentlyContinue
    Remove-Item $menu -Force -ErrorAction SilentlyContinue
    Remove-Item $dest -Recurse -Force -ErrorAction SilentlyContinue
    "uninstalled (settings kept in $env:APPDATA\WallPaperME)"
    return
}

# Prebuilt exe from the shareable zip, or build from source.
$source = Join-Path $PSScriptRoot "wallpaperme.exe"
if (-not (Test-Path $source)) {
    $root = Split-Path $PSScriptRoot
    $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
    Push-Location $root
    try { cargo build --release; if ($LASTEXITCODE) { throw "build failed" } } finally { Pop-Location }
    $source = Join-Path $root "target\release\wallpaperme.exe"
}

Stop-WallPaperME

New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item $source $exe -Force
# Files from a downloaded zip carry a "from the internet" mark; clear it on the installed
# copy so starting with Windows does not show a security prompt each time.
Unblock-File $exe -ErrorAction SilentlyContinue
"installed $exe"

$shell = New-Object -ComObject WScript.Shell
$lnk = $shell.CreateShortcut($menu)
$lnk.TargetPath = $exe
$lnk.WorkingDirectory = $dest
$lnk.Description = "WallPaperME live wallpapers"
$lnk.Save()
"start menu shortcut: $menu"

if ($NoAutostart) {
    Remove-ItemProperty -Path $run -Name "WallPaperME" -ErrorAction SilentlyContinue
    "start with Windows: off"
} else {
    Set-ItemProperty -Path $run -Name "WallPaperME" -Value "`"$exe`""
    "start with Windows: on"
}

Start-Process -FilePath $exe -WorkingDirectory $dest
"started"
