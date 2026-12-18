# For recording the install shot on this PC: moves your WireFerry's settings,
# key, contacts, history and shared-folder records aside, so the freshly
# installed WireFerry starts like on a new PC. -Restore puts them back.
#
#   powershell -ExecutionPolicy Bypass -File video\fresh-start.ps1            before recording
#   powershell -ExecutionPolicy Bypass -File video\fresh-start.ps1 -Restore   after recording
#
# Only your main WireFerry is touched, not profiles (like the demo's Office and
# Laptop). Received files, shared folders and logs stay where they are.

param(
    [switch]$Restore,
    # For testing on a copy; normally %APPDATA%\WireFerry.
    [string]$DataDir = (Join-Path $env:APPDATA 'WireFerry')
)

$ErrorActionPreference = 'Stop'

$config = Join-Path $DataDir 'config'
$aside = Join-Path $DataDir 'config-before-video'

# config.json, history.db-wal, key.dat... but not config-Office.json (a profile).
function Get-MainFiles {
    Get-ChildItem $config -File -Force -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^(config|history|cowork|key|devices)\.(json|db|dat)([.-].*)?$' }
}

# WireFerry without --profile: the main one.
$running = Get-CimInstance Win32_Process -Filter "Name = 'wireferry.exe'" |
    Where-Object { $_.CommandLine -notmatch '--profile' }
if ($running -and -not $PSBoundParameters.ContainsKey('DataDir')) {
    Write-Host 'WireFerry is running. Quit it first: right-click its tray icon -> Quit.'
    exit 1
}

if (-not $Restore) {
    if (Test-Path $aside) {
        Write-Host "Your data is already set aside in $aside."
        Write-Host 'Run with -Restore to put it back.'
        exit 1
    }
    $files = @(Get-MainFiles)
    if (-not $files) {
        Write-Host 'There is no WireFerry data to set aside: it will start fresh anyway.'
        exit 0
    }
    New-Item -ItemType Directory $aside | Out-Null
    foreach ($f in $files) { Move-Item -LiteralPath $f.FullName -Destination $aside }
    Write-Host "Moved $($files.Count) files to $aside."
    Write-Host 'WireFerry will now start as if it were new. Afterwards, quit it and run this with -Restore.'
    exit 0
}

# Restore.
if (-not (Test-Path $aside)) {
    Write-Host "Nothing to restore: $aside doesn't exist."
    exit 1
}
# What the fresh WireFerry made while recording goes to the Recycle Bin.
$fresh = @(Get-MainFiles)
if ($fresh) {
    Add-Type -AssemblyName Microsoft.VisualBasic
    foreach ($f in $fresh) {
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($f.FullName, 'OnlyErrorDialogs', 'SendToRecycleBin')
    }
    Write-Host "Moved the recording's $($fresh.Count) WireFerry files to the Recycle Bin."
}
$back = @(Get-ChildItem $aside -File -Force)
foreach ($f in $back) { Move-Item -LiteralPath $f.FullName -Destination $config }
Remove-Item $aside
Write-Host "Put back your $($back.Count) files. WireFerry is as it was before."
