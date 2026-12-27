#!/bin/sh
# Packs the built program as an AppImage: one file that runs on most Linux
# distributions without being installed. dist/WireFerry-<version>-<arch>.AppImage
#
#   sh packaging/linux/build-appimage.sh [program]     (needs mksquashfs)
#
# An AppImage is a small loader with a compressed folder right after it. The
# loader is AppImage's own: linked statically, so it needs no libfuse2.
set -eu
cd "$(dirname "$0")/../.."

program=${1:-target/release/wireferry}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=$(uname -m)
loader=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-$arch
case $arch in
  x86_64) sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
  aarch64) sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
  *) echo "no AppImage loader for $arch" >&2; exit 1 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -sSfL "$loader" -o "$work/loader"
echo "$sum  $work/loader" | sha256sum -c -

app=$work/AppDir
install -Dm755 "$program" "$app/usr/bin/wireferry"
install -Dm644 packaging/linux/wireferry.desktop "$app/usr/share/applications/wireferry.desktop"
echo "X-AppImage-Version=$version" >> "$app/usr/share/applications/wireferry.desktop"
install -Dm644 website/logo.svg "$app/usr/share/icons/hicolor/scalable/apps/wireferry.svg"
# What the loader starts, and what adds an AppImage to the apps menu looks for.
ln -s usr/bin/wireferry "$app/AppRun"
ln -s usr/share/applications/wireferry.desktop "$app/wireferry.desktop"
ln -s usr/share/icons/hicolor/scalable/apps/wireferry.svg "$app/wireferry.svg"
ln -s wireferry.svg "$app/.DirIcon"
chmod 755 "$app"

mksquashfs "$app" "$work/files" -all-root -noappend -no-progress > /dev/null
mkdir -p dist
out=$PWD/dist/WireFerry-$version-$arch.AppImage
cat "$work/loader" "$work/files" > "$out"
chmod 755 "$out"

# It unpacks to the same program, and that starts: --firewall without a word
# after it only complains and ends.
(cd "$work" && "$out" --appimage-extract > /dev/null)
cmp "$program" "$work/squashfs-root/AppRun"
code=0
HOME=$work XDG_DATA_HOME=$work/data "$out" --appimage-extract-and-run --firewall || code=$?
[ "$code" -eq 1 ] || { echo "the program in the AppImage didn't start ($code)" >&2; exit 1; }
echo "Built $out"
