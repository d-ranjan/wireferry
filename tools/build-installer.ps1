<#
.SYNOPSIS
  Builds the WireFerry installers: dist\WireFerry-Setup-<version>.exe for
  64-bit Windows 10 and 11, and dist\WireFerry-Setup-<version>-win7-x86.exe for
  older and 32-bit Windows.

.DESCRIPTION
  Builds the 64-bit program (dist profile, copied to dist\wireferry-x64.exe)
  and the 32-bit Windows 7 program (tools\build-win7.ps1, copied to
  dist\wireferry-win7-x86.exe), then packs each into an installer of its own
  with Inno Setup 7 (installer\wireferry.iss).

  Needs everything tools\build-win7.ps1 needs, plus Inno Setup 7. ISCC.exe is
  looked for in the INNO_SETUP environment variable (its folder), on PATH and
  in its default install folder.

  -Quick builds both programs with the regular release profile instead of
  dist: much faster, slightly larger and slower programs. For trying out an
  installer, not for sharing.

  -Nightly <folder> is passed on to tools\build-win7.ps1: the nightly
  toolchain to use on a PC without rustup.

  -Name <Name> builds the app under another name: the same app with that name
  in its window, tray, notifications, Start menu and installer
  (docs/building.md#another-name). It makes dist\<Name>-Setup-<version>.exe,
  dist\<Name>-Setup-<version>-win7-x86.exe,
  dist\<name>-x64.exe and dist\<name>-win7-x86.exe. Switching between names
  rebuilds the engine and the app, not the window's generated code.
#>
param([switch]$Quick, [string]$Nightly, [string]$Name = 'WireFerry')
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

if ($Name -notmatch '^[A-Za-z][A-Za-z0-9 ]*$') { throw "-Name takes letters, digits and spaces" }
# The programs' file name stays wireferry.exe: the installer, start at sign-in
# and the firewall rules all go by it.
$stem = $Name.ToLower() -replace ' ', ''

$profile = if ($Quick) { 'release' } else { 'dist' }
# wireferry::NAME is read when the engine is compiled (both builds).
$oldName = $env:WIREFERRY_NAME
$env:WIREFERRY_NAME = if ($Name -eq 'WireFerry') { $null } else { $Name }
try {
  cargo build --profile $profile --bin wireferry
  if ($LASTEXITCODE) { throw "64-bit build failed" }
  # Next to the 32-bit program, so dist\ holds everything to hand out.
  New-Item -ItemType Directory -Force dist | Out-Null
  Copy-Item target\$profile\wireferry.exe dist\$stem-x64.exe -Force
  $win7 = @{ Quick = $Quick }
  if ($Nightly) { $win7.Nightly = $Nightly }
  & "$PSScriptRoot\build-win7.ps1" @win7
} finally {
  $env:WIREFERRY_NAME = $oldName
}
if ($stem -ne 'wireferry') {
  Move-Item dist\wireferry-win7-x86.exe dist\$stem-win7-x86.exe -Force
}

# app\build.rs writes the icon next to the resources it embeds in the program.
$icon = Get-ChildItem target\$profile\build\wireferry-app-*\out\wireferry.ico |
  Sort-Object LastWriteTime | Select-Object -Last 1
if (-not $icon) { throw "wireferry.ico not found; app\build.rs should have written it" }

foreach ($build in 'x64', 'win7-x86') {
  $options = @(
    "/DAppName=$Name"
    "/DAppVersion=$version"
    "/DExe=$root\dist\$stem-$build.exe"
    "/DIconFile=$($icon.FullName)"
    "/DOutputDir=$root\dist"
    if ($build -eq 'x64') { '/DX64' }
  )
  & $iscc /Qp @options installer\wireferry.iss
  if ($LASTEXITCODE) { throw "Inno Setup failed ($build)" }
}
"Built dist\$Name-Setup-$version.exe and dist\$Name-Setup-$version-win7-x86.exe (and dist\$stem-x64.exe, dist\$stem-win7-x86.exe)"
