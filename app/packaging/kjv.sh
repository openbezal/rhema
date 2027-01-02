#!/bin/sh
# Gets the KJV that goes into the installers from the online library, and checks it.
#
#   RHEMA_LIBRARY=https://… packaging/kjv.sh <out.rhbible>
set -eu
kjv=$(curl -fsSL --retry 3 "$RHEMA_LIBRARY/latest.json" | jq -r '.files[] | select(.kind == "bible" and .name == "KJV") | "\(.sha256) \(.file)"' | tr -d '\r')
curl -fsSL --retry 3 "$RHEMA_LIBRARY/${kjv#* }" -o "$1"
sum=$(if command -v sha256sum >/dev/null; then sha256sum < "$1"; else shasum -a 256 < "$1"; fi)
[ "${sum%% *}" = "${kjv%% *}" ] || { echo "kjv.sh: the KJV is not the one the library lists" >&2; exit 1; }
