#!/bin/sh
# Gets the official tool that makes an AppImage, and the small program every AppImage starts with.
# Only these exact files are used.
#
#   packaging/appimage-tool.sh <folder>
set -eu
mkdir -p "$1"
get() {
  curl -fsSL --retry 3 "https://github.com/AppImage/$1" -o "$3"
  echo "$2  $3" | sha256sum -c -
}
get appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
  ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0 "$1/appimagetool"
get type2-runtime/releases/download/20251108/runtime-x86_64 \
  2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d "$1/runtime"
chmod +x "$1/appimagetool"
