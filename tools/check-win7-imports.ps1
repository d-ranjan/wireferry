<#
.SYNOPSIS
  Statically checks that an .exe can load on Windows 7.

.DESCRIPTION
  An executable that imports a function Windows 7 lacks fails to start there
  ("The procedure entry point ... could not be located"). This lists every
  imported DLL/function and flags DLLs and functions that only exist on
  Windows 8 or later. It cannot prove the program *works* on Windows 7, only
  that the loader will accept it.

.EXAMPLE
  powershell -File tools\check-win7-imports.ps1 target\i686-win7-windows-msvc\release\lanshare.exe
#>
param([Parameter(Mandatory)] [string] $Exe)

$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -property installationPath
$dumpbin = Get-ChildItem "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" | Select-Object -Last 1
if (-not $dumpbin) { throw "dumpbin.exe not found (needs Visual Studio Build Tools)" }

# DLLs that do not exist on Windows 7 at all.
$newDlls = @('shcore.dll', 'bcryptprimitives.dll', 'combase.dll', 'd3d12.dll', 'dcomp.dll',
             'windows.ui.dll', 'coremessaging.dll', 'api-ms-win-core-winrt')
# Functions added in Windows 8 or later (in DLLs Windows 7 does have).
$newFunctions = @(
  'GetSystemTimePreciseAsFileTime', 'WaitOnAddress', 'WakeByAddressSingle', 'WakeByAddressAll',
  'CreateFile2', 'CopyFile2', 'GetOverlappedResultEx', 'SetThreadDescription', 'GetThreadDescription',
  'PrefetchVirtualMemory', 'GetCurrentThreadStackLimits', 'VirtualAlloc2', 'MapViewOfFile3',
  'GetPackageFamilyName', 'GetCurrentPackageFullName', 'GetCurrentPackageId', 'CompareObjectHandles',
  'SetDefaultDllDirectories', 'AddDllDirectory', 'RemoveDllDirectory', 'LoadPackagedLibrary',
  'GetDpiForWindow', 'GetDpiForSystem', 'SetProcessDpiAwarenessContext', 'SetThreadDpiAwarenessContext',
  'GetThreadDpiAwarenessContext', 'GetWindowDpiAwarenessContext', 'GetAwarenessFromDpiAwarenessContext',
  'AreDpiAwarenessContextsEqual', 'AdjustWindowRectExForDpi', 'GetSystemMetricsForDpi',
  'SystemParametersInfoForDpi', 'EnableNonClientDpiScaling', 'GetDpiForMonitor', 'SetProcessDpiAwareness',
  'LogicalToPhysicalPointForPerMonitorDPI', 'PhysicalToLogicalPointForPerMonitorDPI',
  'EnableMouseInPointer', 'GetPointerType', 'GetPointerInfo', 'GetPointerFrameInfo', 'GetPointerTouchInfo',
  'GetPointerPenInfo', 'RegisterPointerInputTarget', 'IsImmersiveProcess', 'GetDisplayAutoRotationPreferences',
  'SetDisplayAutoRotationPreferences', 'ProcessPrng', 'RoInitialize', 'RoGetActivationFactory',
  'WindowsCreateString', 'CreateDXGIFactory2', 'GetSystemCpuSetInformation', 'SetThreadSelectedCpuSets',
  'DiscardVirtualMemory', 'OfferVirtualMemory', 'ReclaimVirtualMemory', 'GetFirmwareType',
  'SetFileCompletionNotificationModes2'
)

$out = & $dumpbin.FullName /nologo /imports $Exe
$dlls = @(); $functions = @(); $dll = $null
foreach ($line in $out) {
  if ($line -match '^\s{4}(\S+\.dll)\s*$') { $dll = $Matches[1].ToLower(); $dlls += $dll; continue }
  if ($dll -and $line -match '^\s+[0-9A-F]+\s+(\w+)\s*$') { $functions += [pscustomobject]@{ Dll = $dll; Name = $Matches[1] } }
}

"Imports $($functions.Count) functions from $($dlls.Count) DLLs:"
$dlls | Sort-Object -Unique | ForEach-Object { "  $_" }

$bad = @()
$bad += $dlls | Where-Object { $d = $_; $newDlls | Where-Object { $d -like "$_*" } } | ForEach-Object { "DLL missing on Windows 7: $_" }
$bad += $dlls | Where-Object { $_ -match '^api-ms-win-.*-l\d-[2-9]-\d' } | ForEach-Object { "API set newer than Windows 7: $_" }
$bad += $functions | Where-Object { $newFunctions -contains $_.Name } | ForEach-Object { "Windows 8+ function: $($_.Dll)!$($_.Name)" }

if ($bad) {
  ""; "PROBLEMS:"; $bad | Sort-Object -Unique | ForEach-Object { "  $_" }; exit 1
}
""; "OK: no imports that Windows 7 lacks."
