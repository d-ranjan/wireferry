<#
.SYNOPSIS
  Builds the AntarShare installer: dist\AntarShare-Setup-<version>.exe.

.DESCRIPTION
  Builds the 64-bit program (dist profile, copied to dist\antarshare-x64.exe)
  and the 32-bit Windows 7 program (tools\build-win7.ps1, copied to
  dist\antarshare-win7-x86.exe), then packs both into one installer with Inno
  Setup 7 (installer\antarshare.iss). The installer picks the right build per PC.

  Needs everything tools\build-win7.ps1 needs, plus Inno Setup 7. ISCC.exe is
  looked for in the INNO_SETUP environment variable (its folder), on PATH and
  in its default install folder.

  -Quick builds both programs with the regular release profile instead of
  dist: much faster, slightly larger and slower programs. For trying out an
  installer, not for sharing.

  -Nightly <folder> is passed on to tools\build-win7.ps1: the nightly
  toolchain to use on a PC without rustup.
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

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value

$profile = if ($Quick) { 'release' } else { 'dist' }
cargo build --profile $profile --bin antarshare
if ($LASTEXITCODE) { throw "64-bit build failed" }
# Next to the 32-bit program, so dist\ holds everything to hand out.
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\$profile\antarshare.exe dist\antarshare-x64.exe -Force
$win7 = @{ Quick = $Quick }
if ($Nightly) { $win7.Nightly = $Nightly }
& "$PSScriptRoot\build-win7.ps1" @win7

# app\build.rs writes the icon next to the resources it embeds in the program.
$icon = Get-ChildItem target\$profile\build\antarshare-app-*\out\antarshare.ico |
  Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $icon) { throw "antarshare.ico not found; app\build.rs should have written it" }

& $iscc /Qp `
  "/DAppVersion=$version" `
  "/DX64Exe=$root\dist\antarshare-x64.exe" `
  "/DX86Exe=$root\dist\antarshare-win7-x86.exe" `
  "/DIconFile=$($icon.FullName)" `
  "/DOutputDir=$root\dist" `
  installer\antarshare.iss
if ($LASTEXITCODE) { throw "Inno Setup failed" }
"Built dist\AntarShare-Setup-$version.exe (and dist\antarshare-x64.exe, dist\antarshare-win7-x86.exe)"
