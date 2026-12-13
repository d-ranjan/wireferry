<#
.SYNOPSIS
  Builds the 32-bit AntarShare that runs on Windows 7 SP1 and later.

.DESCRIPTION
  Rust's regular Windows targets need Windows 10. The i686-win7-windows-msvc
  target keeps Windows 7 support but is "tier 3": it needs the nightly
  toolchain and builds the standard library from source (-Zbuild-std).
  It uses the optimised "dist" profile, like the 64-bit build in the
  installer. The result is checked for imports Windows 7 lacks and copied to
  dist\antarshare-win7-x86.exe.

  -Quick uses the regular release profile instead of dist: much faster,
  slightly larger and slower program. For trying out, not for sharing.

  The nightly toolchain is found, in this order:
    -Nightly <folder> or the ANTARSHARE_NIGHTLY environment variable: a
      toolchain folder (one with bin\cargo.exe), e.g. one copied from
      another PC; rustup isn't needed then;
    rustup's nightly, when rustup is installed;
    %USERPROFILE%\.rustup\toolchains\nightly-x86_64-pc-windows-msvc.

  One-time setup (with rustup):
    rustup toolchain install nightly --profile minimal --component rust-src
  plus the "MSVC x86" libraries from Visual Studio Build Tools.
#>
param([switch]$Quick, [string]$Nightly = $env:ANTARSHARE_NIGHTLY)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$copied = "$env:USERPROFILE\.rustup\toolchains\nightly-x86_64-pc-windows-msvc"
$hasRustup = [bool](Get-Command rustup -ErrorAction SilentlyContinue)
if (-not $Nightly -and -not ($hasRustup -and (rustup toolchain list | Select-String nightly))) {
  if (Test-Path "$copied\bin\cargo.exe") { $Nightly = $copied }
}
if ($Nightly) {
  # A toolchain folder is used directly: its cargo, with its rustc.
  $cargo = Join-Path $Nightly 'bin\cargo.exe'
  if (-not (Test-Path $cargo)) { throw "No nightly toolchain in $Nightly (bin\cargo.exe is missing)" }
  if (-not (Test-Path (Join-Path $Nightly 'lib\rustlib\src\rust\library'))) {
    throw "The nightly toolchain in $Nightly has no rust-src component, which the Windows 7 build needs"
  }
  $env:RUSTC = Join-Path $Nightly 'bin\rustc.exe'
  $nightlyArgs = @()
} elseif ($hasRustup) {
  $cargo = 'cargo'
  $nightlyArgs = @('+nightly')
} else {
  throw "Nightly Rust is missing. Install it with: rustup toolchain install nightly --profile minimal --component rust-src. Without rustup, copy a nightly toolchain folder to this PC and pass it as -Nightly <folder> (or set ANTARSHARE_NIGHTLY)."
}

$target = 'i686-win7-windows-msvc'
$profile = if ($Quick) { 'release' } else { 'dist' }
& $cargo @nightlyArgs build --profile $profile --bin antarshare --target $target '-Zbuild-std=std,panic_abort'
if ($LASTEXITCODE) { throw "build failed" }

$exe = "target\$target\$profile\antarshare.exe"
& "$PSScriptRoot\check-win7-imports.ps1" $exe
if ($LASTEXITCODE) { throw "the executable imports functions Windows 7 doesn't have" }

New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item $exe dist\antarshare-win7-x86.exe -Force
"Built dist\antarshare-win7-x86.exe"
