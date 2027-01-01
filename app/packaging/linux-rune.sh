#!/usr/bin/env bash
# Mends Rune's video on Linux, where a moving background could stop for ever: it limited how many
# frames may wait before it pressed play, and the two then waited for each other. Changes the copy
# of Rune that cargo downloaded. Once Rune has this itself, the patch no longer applies and this
# stops the build: delete this script and the patch then.
set -euo pipefail
cd "$(dirname "$0")/.."
patch=$PWD/packaging/rune-linux-video.patch
cargo fetch --locked
rune=$(cargo metadata --locked --format-version 1 | jq -r '.packages[] | select(.name == "rune-media-av") | .manifest_path')
cd "$(dirname "$rune")/../.."
if patch -p1 -R --dry-run -f -s <"$patch" >/dev/null; then
  echo "Rune's video is already mended"
  exit 0
fi
patch -p1 -N <"$patch"
# Cargo does not look for changes in what it downloaded.
cd - >/dev/null
cargo clean -p rune-media-av
cargo clean -p rune-media-av --profile ship
