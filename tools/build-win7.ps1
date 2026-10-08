<#
.SYNOPSIS
  Builds the 32-bit LANShare that runs on Windows 7 SP1 and later.

.DESCRIPTION
  Rust's regular Windows targets need Windows 10. The i686-win7-windows-msvc
  target keeps Windows 7 support but is "tier 3": it needs the nightly
  toolchain and builds the standard library from source (-Zbuild-std).
  It uses the optimised "dist" profile, like the 64-bit build in the
  installer. The result is checked for imports Windows 7 lacks and copied to
  dist\lanshare-win7-x86.exe.

  -Quick uses the regular release profile instead of dist: much faster,
  slightly larger and slower program. For trying out, not for sharing.

  One-time setup:
    rustup toolchain install nightly --profile minimal --component rust-src
  plus the "MSVC x86" libraries from Visual Studio Build Tools.
#>
param([switch]$Quick)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

if (-not (rustup toolchain list | Select-String nightly)) {
  throw "Nightly Rust is missing. Run: rustup toolchain install nightly --profile minimal --component rust-src"
}

$target = 'i686-win7-windows-msvc'
$profile = if ($Quick) { 'release' } else { 'dist' }
cargo +nightly build --profile $profile --bin lanshare --target $target '-Zbuild-std=std,panic_abort'
if ($LASTEXITCODE) { throw "build failed" }

$exe = "target\$target\$profile\lanshare.exe"
& "$PSScriptRoot\check-win7-imports.ps1" $exe
if ($LASTEXITCODE) { throw "the executable imports functions Windows 7 doesn't have" }

New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item $exe dist\lanshare-win7-x86.exe -Force
"Built dist\lanshare-win7-x86.exe"
