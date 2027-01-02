#!/bin/sh
# Signs the notice of a new version, latest.json, in the folder that has the packed apps
# (mac.sh, windows.sh, linux.sh). Every Rhema looks for it, and takes only what this key has signed.
#
#   packaging/updates.sh <folder>
#
# RHEMA_UPDATE_SEED     the private half of RHEMA_UPDATE_KEY. Never in the repository.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -1)
# Always goes up with the version, so an older one can never be passed off as new.
sequence=$(echo "$version" | awk -F. '{print $1 * 1000000 + $2 * 1000 + $3}')
cd "$1"
"$RUNE_UPDATE_TOOLS/rune-update-sign" manifest --app rhema --artifact desktop --channel stable \
  --version "$version" --sequence "$sequence" --key-env RHEMA_UPDATE_SEED --out latest.json \
  --target darwin-aarch64=Rhema-macos-arm64.tar.zst --target macos-arm64-dmg=Rhema-macos-arm64.dmg \
  --target windows-x64-zst=Rhema-windows-x64.tar.zst --target windows-x64-setup=Rhema-windows-x64-setup.exe \
  --target linux-x64-appimage=Rhema-linux-x86_64.AppImage --target linux-x64-deb=Rhema-linux-x86_64.deb
