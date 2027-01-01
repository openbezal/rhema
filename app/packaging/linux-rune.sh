#!/usr/bin/env bash
# Mends Rune's video on Linux, where a moving background could stop for ever:
#
# - It limited how many frames may wait before it pressed play, and the two then waited for each other.
# - It opened files with GStreamer's newer player, which can stall, and then got stuck closing it.
#
# Changes the copy of Rune that cargo downloaded. When a newer Rune no longer fits the patch, this
# stops the build: see whether Rune mended it itself, and if so delete this script and the patch.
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
