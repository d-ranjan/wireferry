# Starts the two demo devices (see setup-demo.ps1) and puts their windows
# side by side, each taking half of the main screen.
#
#   powershell -ExecutionPolicy Bypass -File video\start-demo.ps1
#   ... -Exe <path to wireferry.exe>
#   ... -NoArrange          leave the windows where WireFerry puts them
#   ... -ArrangeOnly        only put the running demo windows side by side again

param(
    [string]$Exe,
    [switch]$NoArrange,
    [switch]$ArrangeOnly
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\demo-common.ps1"

if (-not (Test-DemoReady)) {
    Write-Host "The demo isn't set up (or was cleaned up). Run setup-demo.ps1, which also starts it."
    exit 1
}

if (-not $ArrangeOnly) {
    $exePath = Find-WireFerry $Exe
    Write-Host "Starting $exePath"
    foreach ($demo in $DemoProfiles.Keys) {
        Start-Process -FilePath $exePath -ArgumentList '--profile', $demo
    }
}
if ($NoArrange) { exit 0 }

Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class DemoWin {
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")]
    public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int ht, bool repaint);
}
'@
# Real pixels, not ones scaled for this PowerShell window.
[DemoWin]::SetProcessDPIAware() | Out-Null
Add-Type -AssemblyName System.Windows.Forms
$area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$half = [int]($area.Width / 2)

$i = 0
foreach ($demo in $DemoProfiles.Keys) {
    $title = "WireFerry ($demo)"
    $hwnd = [IntPtr]::Zero
    foreach ($try in 1..40) {
        $hwnd = [DemoWin]::FindWindow([NullString]::Value, $title)
        if ($hwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 250
    }
    if ($hwnd -eq [IntPtr]::Zero) {
        Write-Warning "No window titled '$title' appeared; move it yourself."
    } else {
        [DemoWin]::ShowWindow($hwnd, 9) | Out-Null   # SW_RESTORE, in case it's maximized
        [DemoWin]::MoveWindow($hwnd, $area.X + $i * $half, $area.Y, $half, $area.Height, $true) | Out-Null
    }
    $i++
}
