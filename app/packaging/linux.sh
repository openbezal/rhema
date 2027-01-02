#!/bin/sh
# Makes the Linux AppImage and .deb in target/bundle, on Linux. Nothing is uploaded.
#
#   packaging/linux.sh <KJV.rhbible>
#
# RHEMA_LIBRARY, RHEMA_UPDATES, RHEMA_UPDATE_KEY   as for mac.sh
# APPIMAGETOOL, APPIMAGE_RUNTIME                   AppImage's own tool, and the start of every AppImage
#
# Built on the oldest Ubuntu GitHub has, because it runs only on systems as new as the one it was
# built on. There is no official OMT for Linux, so this app has NDI and full screens.
set -eu
cd "$(dirname "$0")/.."
kjv=$1
out=target/bundle
rune=${RUNE_CLI:-target/tools/release/rune}
id=com.openbezal.rhema

[ -n "${RHEMA_LIBRARY:-}" ] || echo "linux.sh: no RHEMA_LIBRARY, so this app will only ever have the KJV" >&2
[ -n "${RHEMA_UPDATE_KEY:-}" ] || echo "linux.sh: no RHEMA_UPDATE_KEY, so this app will not update itself" >&2
packaging/linux-rune.sh
cargo build --profile ship -p rhema-app
rm -rf "$out"
"$rune" bundle -p rhema-app --bin-path target/ship/rhema --out-dir "$out" --format linux-dir \
  --icon packaging/icon.svg --category "AudioVideo;Presentation;"
dir=$out/rhema-linux-x86_64
share=$dir/usr/share/rhema
mkdir -p "$share"
cp "$kjv" "$share/KJV.rhbible"
cp ../sdk/ndi/linux/libndi.so "$share/libndi.so"
chmod 644 "$share"/*

# The .deb: called "rhema" like that of the previous Rhema, so it takes its place.
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -1)
deb=$out/deb
cp -R "$dir" "$deb"
mkdir "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<EOF
Package: rhema
Version: $version
Section: sound
Priority: optional
Architecture: amd64
Installed-Size: $(du -sk "$dir" | cut -f1)
Maintainer: openbezal <hello@openbezal.com>
Homepage: https://openrhema.com
Depends: libc6 (>= 2.35), libgcc-s1, libasound2t64 | libasound2, libxkbcommon0, libwayland-client0, libavahi-client3, libavahi-common3
Recommends: libxkbcommon-x11-0, mesa-vulkan-drivers, avahi-daemon, xdg-desktop-portal, gstreamer1.0-plugins-good, gstreamer1.0-libav
Description: Bible verses and songs on your church's screens
 Rhema listens to the sermon, finds the Bible verses as they are said, and puts
 them on your projector, TV or livestream. It shows songs too.
EOF
dpkg-deb --root-owner-group --build "$deb" "$out/Rhema-linux-x86_64.deb"
rm -rf "$deb"

# The AppImage: one file that runs on any Linux, and that updates itself.
app=$out/Rhema.AppDir
cp -R "$dir" "$app"
ln -s usr/bin/rhema "$app/AppRun"
cp "$dir/usr/share/applications/$id.desktop" "$app/"
cp packaging/icon.svg "$app/$id.svg"
ln -s "$id.svg" "$app/.DirIcon"
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "${APPIMAGETOOL:-appimagetool}" --no-appstream \
  ${APPIMAGE_RUNTIME:+--runtime-file "$APPIMAGE_RUNTIME"} "$app" "$out/Rhema-linux-x86_64.AppImage"
rm -rf "$app"
ls -l "$out"
