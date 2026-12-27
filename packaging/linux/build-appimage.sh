#!/bin/sh
# Packs the built program as an AppImage: one file that runs on most Linux
# distributions without being installed. dist/WireFerry-<version>-<arch>.AppImage
#
#   sh packaging/linux/build-appimage.sh <program> <libraries>
#   (<libraries>: the folder appimage-libraries.sh made;
#   needs mksquashfs, zsyncmake, readelf, desktop-file-validate, appstreamcli)
#
# An AppImage is a small loader with a compressed folder right after it. The
# loader is AppImage's own: linked statically, so it needs no libfuse2.
#
# AppImage managers can update it: the loader has room for a line that says
# where new versions are (the latest release here), and with the .zsync file
# made next to the AppImage they download only what changed.
set -eu
cd "$(dirname "$0")/../.."

program=$1
libraries=$2
repo=d-ranjan/wireferry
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
cat >> "$app/usr/share/applications/wireferry.desktop" <<END
X-AppImage-Name=WireFerry
X-AppImage-Version=$version
X-AppImage-Arch=$arch
X-AppImage-Homepage=https://github.com/$repo
X-AppImage-UpdateURL=https://github.com/$repo
END
desktop-file-validate "$app/usr/share/applications/wireferry.desktop"
info=in.drhost.wireferry.appdata.xml
mkdir -p "$app/usr/share/metainfo"
sed -e "s/@VERSION@/$version/" -e "s/@DATE@/$(date -u +%F)/" \
  "packaging/linux/$info" > "$app/usr/share/metainfo/$info"
appstreamcli validate --no-net "$app/usr/share/metainfo/$info"
install -Dm644 LICENSE "$app/usr/share/licenses/wireferry/LICENSE"
# Used only where the system has none (app/src/libraries.rs).
for file in "$libraries"/*.so.*; do
  install -Dm755 "$file" "$app/usr/lib/wireferry/${file##*/}"
done
for package in "$libraries"/licenses/*; do
  install -Dm644 -t "$app/usr/share/licenses/${package##*/}" "$package"/*
done
install -Dm644 website/logo.svg "$app/usr/share/icons/hicolor/scalable/apps/wireferry.svg"
install -Dm644 packaging/linux/wireferry.png "$app/usr/share/icons/hicolor/256x256/apps/wireferry.png"
# What the loader starts, and what adds an AppImage to the apps menu looks for.
ln -s usr/bin/wireferry "$app/AppRun"
ln -s usr/share/applications/wireferry.desktop "$app/wireferry.desktop"
# A PNG, which every file manager can show for the file itself.
cp packaging/linux/wireferry.png "$app/wireferry.png"
cp packaging/linux/wireferry.png "$app/.DirIcon"
chmod 755 "$app"

mksquashfs "$app" "$work/files" -all-root -noappend -no-progress \
  -comp zstd -Xcompression-level 22 -b 1M > /dev/null

# The line for updates goes into the loader's own section for it (all zeros).
update="gh-releases-zsync|${repo%/*}|${repo#*/}|latest|WireFerry-*-$arch.AppImage.zsync"
place=$(readelf -SW "$work/loader" | sed -n 's/^.*\] \.upd_info  *//p' | awk '{print $3, $4}')
if [ -z "$place" ] || [ "${#update}" -ge "$((0x${place#* }))" ]; then
  echo "the loader has no room for the update line" >&2; exit 1
fi
printf %s "$update" |
  dd of="$work/loader" bs=1 seek="$((0x${place% *}))" conv=notrunc 2> /dev/null

mkdir -p dist
name=WireFerry-$version-$arch.AppImage
out=$PWD/dist/$name
cat "$work/loader" "$work/files" > "$out"
chmod 755 "$out"
(cd dist && zsyncmake -u "$name" -o "$name.zsync" "$name")

[ "$("$out" --appimage-updateinformation)" = "$update" ]
grep -aqx "SHA-1: $(sha1sum "$out" | cut -d' ' -f1)" "$out.zsync"
# It unpacks to the same program, and that starts: --firewall without a word
# after it only complains and ends.
(cd "$work" && "$out" --appimage-extract > /dev/null)
cmp "$program" "$work/squashfs-root/AppRun"
code=0
HOME=$work XDG_DATA_HOME=$work/data "$out" --appimage-extract-and-run --firewall || code=$?
[ "$code" -eq 1 ] || { echo "the program in the AppImage didn't start ($code)" >&2; exit 1; }
echo "Built $out"
