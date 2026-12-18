# What the demo scripts share. Dot-sourced, not run.

# Profile name -> device name, transfer port, look. The window title shows the
# profile name: "WireFerry (Office)".
$DemoProfiles = [ordered]@{
    Office = @{ Name = 'Office PC'; Port = 41901; Appearance = 'light' }
    Laptop = @{ Name = 'Laptop'; Port = 41902; Appearance = 'dark' }
}

# Not WireFerry's 41816: the demo devices see only each other, and the real
# WireFerry on this PC and the network never see them. setup-demo.ps1
# -WithPhone uses WireFerry's own port instead, so the phone sees them too.
$DemoDiscoveryPort = 41899
$RealDiscoveryPort = 41816

$DemoFiles = Join-Path ([Environment]::GetFolderPath('MyVideos')) 'WireFerry demo'

function Find-WireFerry([string]$Exe) {
    $candidates = @(
        $Exe
        (Join-Path $env:ProgramFiles 'WireFerry\wireferry.exe')
        (Join-Path $env:LOCALAPPDATA 'Programs\WireFerry\wireferry.exe')
        (Join-Path $PSScriptRoot '..\target\release\wireferry.exe')
    ) | Where-Object { $_ -and (Test-Path $_) }
    if (-not $candidates) {
        throw 'wireferry.exe not found. Install WireFerry, build it (cargo build --release), or pass -Exe.'
    }
    (Resolve-Path ($candidates | Select-Object -First 1)).Path
}

$DemoConfigDir = Join-Path $env:APPDATA 'WireFerry\config'

# Whether setup-demo.ps1 has run: both profiles have the demo's settings (not
# WireFerry's defaults, which a start without them writes) and the files exist.
# With -Port, also whether they use that discovery port.
function Test-DemoReady([int]$Port = 0) {
    foreach ($demo in $DemoProfiles.Keys) {
        $path = Join-Path $DemoConfigDir "config-$demo.json"
        if (-not (Test-Path $path)) { return $false }
        $config = Get-Content -Raw $path | ConvertFrom-Json
        if ($config.transfer_port -ne $DemoProfiles[$demo].Port) { return $false }
        if ($Port -and $config.discovery_port -ne $Port) { return $false }
    }
    Test-Path $DemoFiles
}

# Running WireFerry processes started with one of the demo profiles.
function Get-DemoProcesses {
    Get-CimInstance Win32_Process -Filter "Name = 'wireferry.exe'" | Where-Object {
        $line = $_.CommandLine
        $DemoProfiles.Keys | Where-Object { $line -match "--profile\s+`"?$_`"?(\s|$)" }
    }
}
