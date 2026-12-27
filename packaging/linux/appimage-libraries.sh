#!/bin/sh
# Collects the libraries the AppImage brings along for systems without them
# (app/src/libraries.rs has the same list), with their licences.
#
#   sh packaging/linux/appimage-libraries.sh <folder>
#   (runs as root on AlmaLinux 8, where the program is built too: a library
#   needs the C library of the distribution it comes from, or a newer one)
set -eu
to=$1
packages="libX11-xcb libXrender libXfixes libXcursor libXext libXi libxcb libxkbcommon libxkbcommon-x11"
# shellcheck disable=SC2086
dnf install -y -q $packages

mkdir -p "$to"
for name in libX11-xcb.so.1 libXrender.so.1 libXfixes.so.3 libXcursor.so.1 libXext.so.6 \
  libXi.so.6 libxcb-xkb.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0; do
  cp -L "/usr/lib64/$name" "$to/"
done
for package in $packages; do
  # libX11-xcb's and libxkbcommon-x11's are in the package they belong to.
  rpm -qL "$package" "${package%-x*}" "${package%-x*}-common" | sort -u | while read -r file; do
    [ -f "$file" ] || continue
    mkdir -p "$to/licenses/${package%-x*}"
    cp "$file" "$to/licenses/${package%-x*}/"
  done
  [ -d "$to/licenses/${package%-x*}" ] || { echo "no licence for $package" >&2; exit 1; }
done
ls -lR "$to"
