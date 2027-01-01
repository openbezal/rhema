#!/bin/sh
# Makes the Windows installer in target/bundle, on Windows, in Git's shell. Nothing is uploaded.
#
#   packaging/windows.sh <KJV.rhbible>
#
# RHEMA_LIBRARY, RHEMA_UPDATES, RHEMA_UPDATE_KEY   as for mac.sh
set -eu
cd "$(dirname "$0")/.."
kjv=$1
out=target/bundle
stage=target/bundle-files
rune=${RUNE_CLI:-target/tools/release/rune}

[ -n "${RHEMA_LIBRARY:-}" ] || echo "windows.sh: no RHEMA_LIBRARY, so this app will only ever have the KJV" >&2
[ -n "${RHEMA_UPDATE_KEY:-}" ] || echo "windows.sh: no RHEMA_UPDATE_KEY, so this app will not update itself" >&2
# Everything in one program: churches are not asked to install Microsoft's runtime first.
# The names of its parts go in a file beside it, to read a crash with. They are not in the installer.
CARGO_PROFILE_SHIP_DEBUG=line-tables-only CARGO_PROFILE_SHIP_STRIP=none \
  RUSTFLAGS="-C target-feature=+crt-static" cargo build --profile ship -p rhema-app --target x86_64-pc-windows-msvc
rm -rf "$stage" "$out"
mkdir -p "$stage"
cp ../sdk/ndi/windows/Processing.NDI.Lib.x64.dll ../sdk/omt/windows/libomt.dll ../sdk/omt/windows/libvmx.dll "$stage/"
cp ../sdk/omt/LICENSE.txt "$stage/OMT-licence.txt"
cp "$kjv" "$stage/KJV.rhbible"
set --
for f in "$stage"/*; do set -- "$@" --resource "$f:$(basename "$f")"; done
"$rune" bundle -p rhema-app --bin-path target/x86_64-pc-windows-msvc/ship/rhema.exe --out-dir "$out" \
  --format win-dir,win-setup --icon packaging/Rhema.ico --publisher openbezal "$@"
# The same app, packed for the Rhemas that update themselves. updates.sh signs it.
if [ -n "${RHEMA_UPDATE_KEY:-}" ]; then
  "${RUNE_UPDATE_TOOLS:-target/tools/release}/rune-update-pack" --app-dir "$out/rhema-windows-x86_64" \
    --out "$out/Rhema-windows-x64.tar.zst" --target x86_64-pc-windows-msvc --receipt "$stage/receipt.json"
fi
ls -l "$out"
