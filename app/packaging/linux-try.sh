#!/bin/bash
# Installs the .deb, then opens it and the AppImage the way a church would: on a computer with a
# projector. Both screens exist only in memory. Takes pictures of them.
#
#   packaging/linux-try.sh <folder with both> <folder for the pictures>
set -euo pipefail
files=$(realpath "$1")
mkdir -p "$2"
pictures=$(realpath "$2")
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' "$(dirname "$0")/../Cargo.toml" | head -1)

sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends "$files/Rhema-linux-x86_64.deb" mesa-vulkan-drivers libxkbcommon-x11-0 \
  xserver-xorg-core xserver-xorg-video-dummy x11-xserver-utils openbox xdotool imagemagick sqlite3 > /dev/null
dpkg -L rhema
if ldd /usr/bin/rhema /usr/share/rhema/libndi.so | grep "not found"; then exit 1; fi
chmod +x "$files/Rhema-linux-x86_64.AppImage"
for app in /usr/bin/rhema "$files/Rhema-linux-x86_64.AppImage"; do
  # The updater asks this of a new version before it trusts it.
  said=$(APPIMAGE_EXTRACT_AND_RUN=1 "$app" --version)
  [ "$said" = "rhema $version (stable)" ] || { echo "::error::$app says it is '$said'"; exit 1; }
done

export DISPLAY=:77
cat > "$pictures/../screens.conf" <<'EOF'
Section "Device"
  Identifier "memory"
  Driver "dummy"
  VideoRam 256000
EndSection
Section "Screen"
  Identifier "screens"
  Device "memory"
  DefaultDepth 24
  SubSection "Display"
    Depth 24
    Virtual 2646 768
  EndSubSection
EndSection
EOF
sudo Xorg :77 -noreset -ac -config "$pictures/../screens.conf" -logfile /tmp/screens.log > /dev/null 2>&1 &
trap 'sudo pkill Xorg || true' EXIT
sleep 4
# The desk, and the projector to the right of it.
xrandr --newmode desk 85.50 1366 1436 1579 1792 768 771 774 798
xrandr --newmode projector 74.25 1280 1390 1430 1650 720 725 730 750
xrandr --addmode DUMMY0 desk
xrandr --addmode DUMMY1 projector
xrandr --output DUMMY0 --mode desk --pos 0x0 --primary --output DUMMY1 --mode projector --pos 1366x0
xrandr | grep " connected"
openbox &
sleep 1

picture() { import -window root "$pictures/$1.png"; }
start() {
  env -u WAYLAND_DISPLAY HOME="$home" XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config" XDG_STATE_HOME="$home/state" \
    XDG_CACHE_HOME="$home/cache" APPIMAGE_EXTRACT_AND_RUN=1 "$1" >> "$home/said" 2>&1 &
  pid=$!
}
stop() {
  cat "$home/said"
  find "$home" -name '*.log' -exec tail -n 60 {} +
  kill -0 "$pid" || { echo "::error::$1 closed by itself"; wait "$pid"; exit 1; }
  kill "$pid"
  wait "$pid" || true
}
for name in appimage deb; do
  app=/usr/bin/rhema
  [ $name = deb ] || app=$files/Rhema-linux-x86_64.AppImage
  home=$(mktemp -d)
  start "$app"
  sleep 25
  picture "$name-first-start"
  # "Start using Rhema".
  xdotool mousemove 683 512 click 1
  sleep 3
  picture "$name-desk"
  stop "$name"
done

# Again, now with the projector chosen as the main screen, as an operator would in Outputs.
db=$(find "$home" -name profile.sqlite3)
sqlite3 "$db" "insert or replace into profile_sections(section, schema, value) values('outputs', 1, '$(cat <<'EOF'
{"monitor":1,"song_monitor":1,"outputs":[{"id":1,"name":"Main screen","enabled":true,"main":true,"kind":"display","bible":true,"songs":true,
"theme":"builtin.classic-dark","song_theme":"builtin.classic-dark","display":{"native":null,"name":"DUMMY1","size":[1280,720],"position":[1366,0]},
"size":[1920,1080],"fps":30,"see_through":false,"solid_black":false}]}
EOF
)')"
start /usr/bin/rhema
sleep 12
xdotool search --onlyvisible --name Rhema | while read -r w; do xdotool getwindowname "$w" getwindowgeometry "$w"; done
# The first verse in the list.
xdotool mousemove 640 300
sleep 1
xdotool click --repeat 2 --delay 80 1
sleep 3
xdotool key l
sleep 3
picture projector
stop projector
