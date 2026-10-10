<#
.SYNOPSIS
  Builds the LANShare installer: dist\LANShare-Setup-<version>.exe.

.DESCRIPTION
  Builds the 64-bit program (dist profile, copied to dist\lanshare-x64.exe)
  and the 32-bit Windows 7 program (tools\build-win7.ps1, copied to
  dist\lanshare-win7-x86.exe), then packs both into one installer with Inno
  Setup 7 (installer\lanshare.iss). The installer picks the right build per PC.

  Needs everything tools\build-win7.ps1 needs, plus Inno Setup 7. ISCC.exe is
  looked for in the INNO_SETUP environment variable (its folder), on PATH and
  in its default install folder.

  -Quick builds both programs with the regular release profile instead of
  dist: much faster, slightly larger and slower programs. For trying out an
  installer, not for sharing.

  -Nightly <folder> is passed on to tools\build-win7.ps1: the nightly
  toolchain to use on a PC without rustup.

  Refuses to build (with or without -Quick) until src\update\master.pub holds
  the update key: see docs\updates.md#making-the-key-and-the-master.
#>
param([switch]$Quick, [string]$Nightly)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$iscc = @(
  $(if ($env:INNO_SETUP) { Join-Path $env:INNO_SETUP 'ISCC.exe' }),
  (Get-Command ISCC.exe -ErrorAction SilentlyContinue).Source,
  'C:\Program Files\Inno Setup 7\ISCC.exe',
  'C:\Program Files (x86)\Inno Setup 7\ISCC.exe'
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 7 is missing (ISCC.exe not found). Install it, or set INNO_SETUP to its folder." }

# Without the update key built in, the installed LANShare could never update
# itself (docs/updates.md), so no installer is built without it.
$updateKey = Get-Content src\update\master.pub |
  Where-Object { $_ -match '^\s*[0-9a-fA-F]{64}\s*$' } | Select-Object -First 1
if (-not $updateKey) {
  throw ("src\update\master.pub holds no update key, so this installer's LANShare could never update itself.`n" +
         "Make the key once (the secret half goes to the file you name; keep it off the network):`n" +
         "  cargo run --bin update-key -- F:\update-key.txt`n" +
         "See docs\updates.md#making-the-key-and-the-master.")
}

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value

$profile = if ($Quick) { 'release' } else { 'dist' }
cargo build --profile $profile --bin lanshare
if ($LASTEXITCODE) { throw "64-bit build failed" }
# Next to the 32-bit program, so dist\ holds everything to hand out.
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\$profile\lanshare.exe dist\lanshare-x64.exe -Force
$win7 = @{ Quick = $Quick }
if ($Nightly) { $win7.Nightly = $Nightly }
& "$PSScriptRoot\build-win7.ps1" @win7

# build.rs writes the icon next to the resources it embeds in the program.
$icon = Get-ChildItem target\$profile\build\lanshare-*\out\lanshare.ico |
  Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $icon) { throw "lanshare.ico not found; build.rs should have written it" }

& $iscc /Qp `
  "/DAppVersion=$version" `
  "/DX64Exe=$root\dist\lanshare-x64.exe" `
  "/DX86Exe=$root\dist\lanshare-win7-x86.exe" `
  "/DIconFile=$($icon.FullName)" `
  "/DOutputDir=$root\dist" `
  installer\lanshare.iss
if ($LASTEXITCODE) { throw "Inno Setup failed" }
"Built dist\LANShare-Setup-$version.exe (and dist\lanshare-x64.exe, dist\lanshare-win7-x86.exe)"
