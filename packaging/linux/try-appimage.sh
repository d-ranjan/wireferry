#!/bin/sh
# Opens an AppImage the way a person does (mounted, not unpacked) on a virtual
# screen, and waits for its window. A picture of the screen goes to <picture>.
# It is a first run in an empty home folder, which must not switch on start at
# sign-in: people may only be trying the AppImage out.
#
#   sh packaging/linux/try-appimage.sh <AppImage> <picture.png> [bare]
#   (bare: this system lacks xkbcommon-x11, so the AppImage must use its own)
#   (needs xvfb, xdotool, imagemagick and dbus)
set -eu
app=$(realpath "$1")
picture=$2
bare=${3:-}
if [ -n "$bare" ] && ldconfig -p | grep xkbcommon-x11; then
  echo "This system has xkbcommon-x11, so this would test nothing." >&2
  exit 1
fi
home=$(mktemp -d)
export app picture home bare
export HOME="$home" XDG_CONFIG_HOME="$home/config" XDG_DATA_HOME="$home/data"
unset WAYLAND_DISPLAY

xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- sh -eu -c '
  "$app" > "$home/output.txt" 2>&1 &
  pid=$!
  for i in $(seq 40); do
    if xdotool search --onlyvisible --class wireferry > /dev/null 2>&1; then
      ls -d /tmp/.mount_*
      sleep 3
      import -window root "$picture"
      kill -0 $pid
      kill $pid
      if [ ! -f "$XDG_DATA_HOME/wireferry/config/config.json" ]; then
        echo "It saved no settings: was this a first run?" >&2
        find "$home" >&2
        exit 1
      fi
      if [ -e "$XDG_CONFIG_HOME/autostart" ]; then
        echo "It switched on start at sign-in:" >&2
        ls -l "$XDG_CONFIG_HOME/autostart" >&2
        exit 1
      fi
      if ! grep -rh "using the AppImage.s own" "$XDG_DATA_HOME/wireferry/logs" && [ -n "$bare" ]; then
        echo "It opened without its own libraries?" >&2
        exit 1
      fi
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
