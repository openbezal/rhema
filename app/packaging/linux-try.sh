#!/bin/bash
# Installs the .deb, opens it and the AppImage the way a church would, and takes pictures.
#
#   packaging/linux-try.sh <folder with both> <folder for the pictures>
set -euo pipefail
files=$(realpath "$1")
mkdir -p "$2"
pictures=$(realpath "$2")
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' "$(dirname "$0")/../Cargo.toml" | head -1)

sudo apt-get install -y --no-install-recommends "$files/Rhema-linux-x86_64.deb"
dpkg -L rhema
ldd /usr/bin/rhema /usr/share/rhema/libndi.so
if ldd /usr/bin/rhema /usr/share/rhema/libndi.so | grep "not found"; then exit 1; fi
chmod +x "$files/Rhema-linux-x86_64.AppImage"
for app in /usr/bin/rhema "$files/Rhema-linux-x86_64.AppImage"; do
  # The updater asks this of a new version before it trusts it.
  said=$(APPIMAGE_EXTRACT_AND_RUN=1 "$app" --version)
  [ "$said" = "rhema $version (stable)" ] || { echo "::error::$app says it is '$said'"; exit 1; }
done

export DISPLAY=:77
Xvfb :77 -screen 0 1366x768x24 &
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
sleep 2
openbox &
sleep 1

# try <name> <program>
try() {
  local home pid
  home=$(mktemp -d)
  env -u WAYLAND_DISPLAY HOME="$home" XDG_DATA_HOME="$home/data" XDG_CONFIG_HOME="$home/config" XDG_STATE_HOME="$home/state" \
    XDG_CACHE_HOME="$home/cache" APPIMAGE_EXTRACT_AND_RUN=1 "$2" > "$home/said" 2>&1 &
  pid=$!
  sleep 25
  import -window root "$pictures/$1-first-start.png"
  cat "$home/said"
  find "$home" -name '*.log' -exec tail -n 40 {} +
  kill -0 "$pid" || { echo "::error::$1 closed by itself"; wait "$pid"; exit 1; }
  kill "$pid"
  wait "$pid" || true
}
try deb /usr/bin/rhema
try appimage "$files/Rhema-linux-x86_64.AppImage"
