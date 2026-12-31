#!/bin/sh
# Makes the Mac app and its .dmg in target/bundle (09-platform-release). Nothing is uploaded.
#
#   packaging/mac.sh <KJV.rhbible>
#
# RHEMA_LIBRARY         where the app gets everything else from (https://…)
# APPLE_SIGN_IDENTITY   signs with a real certificate; without it the app is signed for testing only
set -eu
cd "$(dirname "$0")/.."
kjv=$1
out=target/bundle
stage=target/bundle-files
rune=${RUNE_CLI:-target/tools/release/rune}

[ -n "${RHEMA_LIBRARY:-}" ] || echo "mac.sh: no RHEMA_LIBRARY, so this app will only ever have the KJV" >&2
cargo build --profile ship -p rhema-app
rm -rf "$stage" "$out"
mkdir -p "$stage"
# Half of each of these files is for Macs with Intel, which have their own installer.
lipo -thin arm64 ../sdk/ndi/macos/libndi.dylib -output "$stage/libndi.dylib"
for f in libomt libvmx; do lipo -thin arm64 "../sdk/omt/macos/$f.dylib" -output "$stage/$f.dylib"; done
cp ../sdk/omt/LICENSE.txt "$stage/OMT-licence.txt"
cp "$kjv" "$stage/KJV.rhbible"
"$rune" bundle -p rhema-app --bin-path target/ship/rhema --out-dir "$out" \
  --resource "$stage/KJV.rhbible:KJV.rhbible" --resource "$stage/libndi.dylib:libndi.dylib" \
  --resource "$stage/libomt.dylib:libomt.dylib" --resource "$stage/libvmx.dylib:libvmx.dylib" \
  --resource "$stage/OMT-licence.txt:OMT-licence.txt" --sign-identity "${APPLE_SIGN_IDENTITY:--}"
ls -l "$out"
