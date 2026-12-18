# Removes everything setup-demo.ps1 and the recording left: stops the two demo
# devices, then deletes their settings, keys, history, logs, received files,
# shared-folder copies and the demo files. Your own WireFerry is not touched.
#
#   powershell -ExecutionPolicy Bypass -File video\cleanup-demo.ps1
#   ... -Yes        don't ask first

param([switch]$Yes)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\demo-common.ps1"

$data = Join-Path $env:APPDATA 'WireFerry'
$downloads = (New-Object -ComObject Shell.Application).Namespace('shell:Downloads').Self.Path
$documents = [Environment]::GetFolderPath('MyDocuments')

$targets = @()
foreach ($demo in $DemoProfiles.Keys) {
    # config, key, devices, history, cowork (.json/.dat/.db and their -wal, .bak, ...)
    $targets += Get-ChildItem (Join-Path $data 'config') -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like "*-$demo.*" }
    $targets += Get-ChildItem (Join-Path $data 'logs') -File -Filter "wireferry-$demo.*" -ErrorAction SilentlyContinue
    $targets += Get-Item (Join-Path $downloads "WireFerry-$demo") -Force -ErrorAction SilentlyContinue
    # Accepted shared folders: Documents\WireFerry\<folder>-<profile>
    $targets += Get-ChildItem (Join-Path $documents 'WireFerry') -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -like "*-$demo" }
}
# Only what setup-demo.ps1 made: anything else in the folder (recordings
# saved there, for one) stays, and so does the folder then.
$made = 'Meeting notes.txt', 'Website', 'Photos and documents', 'Team project', 'Disk image.iso'
$targets += $made | ForEach-Object { Get-Item -LiteralPath (Join-Path $DemoFiles $_) -ErrorAction SilentlyContinue }
$targets = @($targets | Where-Object { $_ })

$running = @(Get-DemoProcesses)
if (-not $targets -and -not $running) {
    Write-Host 'Nothing to clean up.'
    exit 0
}

if ($running) { Write-Host "Stops $($running.Count) demo WireFerry process(es)." }
if ($targets) {
    Write-Host 'Deletes for good (not into the Recycle Bin):'
    $targets | ForEach-Object { Write-Host "  $($_.FullName)" }
}
if (-not $Yes) {
    $answer = Read-Host 'Go ahead? (y/n)'
    if ($answer -notmatch '^y') { Write-Host 'Nothing changed.'; exit 1 }
}

foreach ($p in $running) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
if ($running) { Start-Sleep -Seconds 1 }   # let them release their files

foreach ($t in $targets) {
    Remove-Item -LiteralPath $t.FullName -Recurse -Force
}
# The demo folder and the shared-folders parent, if the demo was all that was in them.
if ((Test-Path $DemoFiles) -and -not (Get-ChildItem $DemoFiles -Force)) { Remove-Item $DemoFiles }
$parent = Join-Path $documents 'WireFerry'
if ((Test-Path $parent) -and -not (Get-ChildItem $parent -Force)) { Remove-Item $parent }
Write-Host 'Done.'
