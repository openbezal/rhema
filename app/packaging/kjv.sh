#!/bin/sh
# Gets the KJV that goes into the installers from the online library, and checks it.
#
#   RHEMA_LIBRARY=https://… packaging/kjv.sh <out.rhbible>
set -eu
kjv=$(curl -fsSL --retry 3 "$RHEMA_LIBRARY/latest.json" | jq -r '.files[] | select(.kind == "bible" and .name == "KJV") | "\(.sha256) \(.file)"' | tr -d '\r')
curl -fsSL --retry 3 "$RHEMA_LIBRARY/${kjv#* }" -o "$1"
echo "${kjv%% *}  $1" | shasum -a 256 -c -
