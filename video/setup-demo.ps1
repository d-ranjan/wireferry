# Sets up two demo devices on this PC for recording the showcase video:
# profiles "Office" and "Laptop", named "Office PC" and "Laptop", on their own
# discovery port so they don't see (or show up on) the real network, plus the
# demo files the script uses. Then starts both, side by side.
#
#   powershell -ExecutionPolicy Bypass -File video\setup-demo.ps1
#   ... -Exe <path to wireferry.exe>      another build than the installed one
#   ... -NoStart                          only write the settings and files
#   ... -WithPhone                        on WireFerry's own port, so your phone (and
#                                         your own WireFerry, if it runs) see them too
#
# cleanup-demo.ps1 removes all of it again.

param(
    [string]$Exe,
    [switch]$NoStart,
    [switch]$WithPhone,
    # Size of "Disk image.iso", the big file.
    [long]$BigFileGB = 3
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\demo-common.ps1"

$configDir = $DemoConfigDir
$port = if ($WithPhone) { $RealDiscoveryPort } else { $DemoDiscoveryPort }
if (Test-DemoReady $port) {
    Write-Host 'The demo is already set up. Run cleanup-demo.ps1 first to start fresh,'
    Write-Host 'or start-demo.ps1 to start it again.'
    exit 1
}

# Demo windows started without the demo's settings: they'd keep their defaults.
$running = @(Get-DemoProcesses)
if ($running) {
    Write-Host 'Closing the demo windows that are open, to give them the demo settings.'
    foreach ($p in $running) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 1
}

# Settings. Fields left out get WireFerry's defaults (a new id, the download folder).
New-Item -ItemType Directory -Force $configDir | Out-Null
foreach ($demo in $DemoProfiles.Keys) {
    $p = $DemoProfiles[$demo]
    $config = [ordered]@{
        name                      = $p.Name
        discovery_port            = $port
        transfer_port             = $p.Port
        appearance                = $p.Appearance
        accent                    = 'cyan'
        sound                     = $true
        ask_before_receiving      = $false
        ask_unverified            = $false
        autostart_default_applied = $true
    }
    $path = Join-Path $configDir "config-$demo.json"
    [IO.File]::WriteAllText($path, ($config | ConvertTo-Json))
    Write-Host "Settings: $path"
}

# Demo files.
$root = $DemoFiles
New-Item -ItemType Directory -Force $root | Out-Null

Set-Content -Encoding UTF8 (Join-Path $root 'Meeting notes.txt') @'
Meeting notes, 18 December

- Launch moves to January
- Ana sends the new designs on Friday
- Next meeting: Tuesday, 10:00
'@

# A small website: a handful of files in folders, for Ctrl+V.
$site = Join-Path $root 'Website'
foreach ($dir in 'css', 'js', 'images') { New-Item -ItemType Directory -Force (Join-Path $site $dir) | Out-Null }
Set-Content -Encoding UTF8 (Join-Path $site 'index.html') '<!DOCTYPE html><html><head><title>Our trip</title><link rel="stylesheet" href="css/style.css"></head><body><h1>Our trip</h1><script src="js/main.js"></script></body></html>'
Set-Content -Encoding UTF8 (Join-Path $site 'about.html') '<!DOCTYPE html><html><head><title>About</title></head><body><h1>About us</h1></body></html>'
Set-Content -Encoding UTF8 (Join-Path $site 'css\style.css') 'body { font-family: sans-serif; margin: 2rem; }'
Set-Content -Encoding UTF8 (Join-Path $site 'js\main.js') 'console.log("hello");'
foreach ($i in 1..12) {
    $bytes = New-Object byte[] (40KB + $i * 3KB)
    [Random]::new($i).NextBytes($bytes)
    [IO.File]::WriteAllBytes((Join-Path $site ("images\photo-{0:D2}.webp" -f $i)), $bytes)
}

# 2,500 small files in 25 folders, for the "thousands of small files" shot.
$many = Join-Path $root 'Photos and documents'
$rng = [Random]::new(7)
foreach ($m in 1..25) {
    $dir = Join-Path $many ('{0:D2} {1}' -f $m, (Get-Culture).DateTimeFormat.GetMonthName((($m - 1) % 12) + 1))
    New-Item -ItemType Directory -Force $dir | Out-Null
    foreach ($i in 1..100) {
        $bytes = New-Object byte[] ($rng.Next(2KB, 60KB))
        $rng.NextBytes($bytes)
        [IO.File]::WriteAllBytes((Join-Path $dir ('IMG_{0:D4}.dat' -f (($m - 1) * 100 + $i))), $bytes)
    }
}

# The folder for co-work.
$team = Join-Path $root 'Team project'
New-Item -ItemType Directory -Force $team | Out-Null
Set-Content -Encoding UTF8 (Join-Path $team 'Plan.txt') @'
Plan for the launch

1. Finish the designs
2. Test on every PC
'@
Set-Content -Encoding UTF8 (Join-Path $team 'Budget.csv') "Item,Cost`r`nDesign,1200`r`nPrinting,300"
Set-Content -Encoding UTF8 (Join-Path $team 'Ideas.md') "# Ideas`r`n`r`n- A video for the website"

# The big file: its length is set at once, without writing 3 GB.
$big = Join-Path $root 'Disk image.iso'
$fs = [IO.File]::Open($big, 'Create', 'Write')
try { $fs.SetLength($BigFileGB * 1GB) } finally { $fs.Dispose() }

Write-Host "Demo files: $root"

if (-not $NoStart) {
    & "$PSScriptRoot\start-demo.ps1" -Exe $Exe
}
