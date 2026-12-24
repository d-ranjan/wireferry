<#
.SYNOPSIS
  Builds the Raspberry Pi package: dist\wireferry_<version>-1_arm64.deb.
  For trying a change; releases get theirs from .github\workflows\linux.yml.

.DESCRIPTION
  Builds the Linux app for 64-bit ARM on this PC (dist profile) and packs it
  as described in app\Cargo.toml, like the .deb for Intel and AMD PCs. For a
  Raspberry Pi 4 or newer with 64-bit Raspberry Pi OS and a desktop, and other
  64-bit ARM PCs with Debian or Ubuntu (glibc 2.28 or newer).

  -Quick uses the regular release profile instead of dist: much faster,
  slightly larger and slower program. For trying out, not for sharing.

  One-time setup:
    rustup target add aarch64-unknown-linux-gnu
    winget install --id zig.zig -e
    cargo install --locked cargo-zigbuild cargo-deb
#>
param([switch]$Quick)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

foreach ($tool in 'cargo-zigbuild', 'cargo-deb') {
  if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
    throw "$tool is missing. Install it with: cargo install --locked $tool"
  }
}

$target = 'aarch64-unknown-linux-gnu'
$profile = if ($Quick) { 'release' } else { 'dist' }
# .2.28: the oldest C library it runs with, as for the other Linux packages.
cargo zigbuild --profile $profile -p wireferry-app --target "$target.2.28"
if ($LASTEXITCODE) { throw "build failed" }

New-Item -ItemType Directory -Force dist | Out-Null
# The program is already stripped (Cargo.toml).
cargo deb -p wireferry-app --no-build --no-strip --profile $profile --target $target --output dist
if ($LASTEXITCODE) { throw "packaging failed" }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$deb = "dist\wireferry_$version-1_arm64.deb"
if (-not (Test-Path $deb)) { throw "$deb wasn't made" }
"Built $deb"
