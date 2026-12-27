#!/bin/sh
# Opens an AppImage the way a person does (mounted, not unpacked) on a virtual
# screen, and waits for its window. A picture of the screen goes to <picture>.
#
#   sh packaging/linux/try-appimage.sh <AppImage> <picture.png>
#   (needs xvfb, xdotool, imagemagick and dbus)
set -eu
app=$(realpath "$1")
picture=$2
home=$(mktemp -d)
export app picture home
export HOME="$home" XDG_CONFIG_HOME="$home/config" XDG_DATA_HOME="$home/data"
unset WAYLAND_DISPLAY

xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- sh -eu -c '
  "$app" --profile try > "$home/output.txt" 2>&1 &
  pid=$!
  for i in $(seq 40); do
    if xdotool search --onlyvisible --class wireferry > /dev/null 2>&1; then
      ls -d /tmp/.mount_*
      sleep 3
      import -window root "$picture"
      kill -0 $pid
      kill $pid
      echo "The window opened."
      exit 0
    fi
    sleep 1
  done
  echo "No window after 40 seconds:" >&2
  cat "$home/output.txt" >&2
  kill $pid 2> /dev/null || true
  exit 1
'
