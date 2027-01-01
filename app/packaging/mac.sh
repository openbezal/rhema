#!/bin/sh
# Makes the Mac app and its .dmg in target/bundle (09-platform-release). Nothing is uploaded.
#
#   packaging/mac.sh <KJV.rhbible>
#
# RHEMA_LIBRARY         where the app gets everything else from (https://…)
# APPLE_SIGN_IDENTITY   signs with a real certificate; without it the app is signed for testing only
# RHEMA_APPLE_TEAM      with a real certificate: its team, the only one updates are then taken from
# RHEMA_UPDATES         where the notice of the newest version is (https://…/latest.json)
# RHEMA_UPDATE_KEY      public key (base64) of the updates this app takes; without both, it never updates
set -eu
cd "$(dirname "$0")/.."
kjv=$1
out=target/bundle
stage=target/bundle-files
rune=${RUNE_CLI:-target/tools/release/rune}

[ -n "${RHEMA_LIBRARY:-}" ] || echo "mac.sh: no RHEMA_LIBRARY, so this app will only ever have the KJV" >&2
[ -n "${RHEMA_UPDATE_KEY:-}" ] || echo "mac.sh: no RHEMA_UPDATE_KEY, so this app will not update itself" >&2
# A library on this computer, without https, is only for trying things out.
profile=ship
case ${RHEMA_LIBRARY:-} in http://127.0.0.1*) profile=trial ;; esac
cargo build --profile "$profile" -p rhema-app
rm -rf "$stage" "$out"
mkdir -p "$stage"
# Half of each of these files is for Macs with Intel, which have their own installer.
lipo -thin arm64 ../sdk/ndi/macos/libndi.dylib -output "$stage/libndi.dylib"
for f in libomt libvmx; do lipo -thin arm64 "../sdk/omt/macos/$f.dylib" -output "$stage/$f.dylib"; done
cp ../sdk/omt/LICENSE.txt "$stage/OMT-licence.txt"
cp "$kjv" "$stage/KJV.rhbible"
"$rune" bundle -p rhema-app --bin-path "target/$profile/rhema" --out-dir "$out" \
  --resource "$stage/KJV.rhbible:KJV.rhbible" --resource "$stage/libndi.dylib:libndi.dylib" \
  --resource "$stage/libomt.dylib:libomt.dylib" --resource "$stage/libvmx.dylib:libvmx.dylib" \
  --resource "$stage/OMT-licence.txt:OMT-licence.txt" --sign-identity "${APPLE_SIGN_IDENTITY:--}"

# The same app, packed for the Rhemas that update themselves. updates.sh signs it.
if [ -n "${RHEMA_UPDATE_KEY:-}" ]; then
  "${RUNE_UPDATE_TOOLS:-target/tools/release}/rune-update-pack" --app-dir "$out/Rhema.app" --root-prefix Rhema.app \
    --out "$out/Rhema-macos-arm64.tar.zst" --target aarch64-apple-darwin --receipt "$stage/receipt.json"
fi
ls -lR "$out" | grep -E "dmg|zst"
