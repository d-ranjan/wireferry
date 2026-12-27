#!/bin/sh
# Collects the libraries the AppImage brings along for systems without them
# (app/src/libraries.rs has the same list), with their licences.
#
#   sh packaging/linux/appimage-libraries.sh <folder>
#   (runs as root on AlmaLinux 8, where the program is built too: a library
#   needs the C library of the distribution it comes from, or a newer one)
set -eu
to=$1
# libX11-common only has libX11's licence.
packages="libX11 libX11-common libX11-xcb libXrender libXfixes libXcursor libXext libXi libxcb libxkbcommon libxkbcommon-x11"
# Again, as the build image has some of them without their licence files.
# shellcheck disable=SC2086
{
  dnf install -y -q $packages
  dnf reinstall -y -q --setopt=tsflags= $packages
}

mkdir -p "$to"
for name in libX11-xcb.so.1 libXrender.so.1 libXfixes.so.3 libXcursor.so.1 libXext.so.6 \
  libXi.so.6 libxcb-xkb.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0; do
  cp -L "/usr/lib64/$name" "$to/"
done

for package in $packages; do
  # Those three are parts of libX11 and libxkbcommon, and go with them.
  library=${package%-common}
  library=${library%-xcb}
  library=${library%-x11}
  rpm -ql "$package" | grep -iE '/(COPYING|LICEN[CS]E)[^/]*$' | while read -r file; do
    if [ -f "$file" ]; then
      mkdir -p "$to/licenses/$library"
      cp "$file" "$to/licenses/$library/"
    fi
  done
done
# libxcb's package has none; from its source, version 1.13.1.
install -Dm644 "$(dirname "$0")/libxcb-COPYING" "$to/licenses/libxcb/COPYING"
for library in libX11 libXrender libXfixes libXcursor libXext libXi libxcb libxkbcommon; do
  if [ ! -d "$to/licenses/$library" ]; then
    echo "no licence for $library; its files:" >&2
    rpm -ql "$library" | grep /usr/share >&2 || true
    missing=1
  fi
done
ls -lR "$to"
[ -z "${missing:-}" ]
