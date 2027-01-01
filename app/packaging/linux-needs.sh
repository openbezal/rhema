#!/bin/sh
# What Ubuntu needs to build, test and open Rhema. GitHub runs it; so can you.
set -eu
sudo apt-get update -o Acquire::Retries=3
sudo apt-get install -y --no-install-recommends -o Acquire::Retries=3 \
  pkg-config libasound2-dev libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 mesa-vulkan-drivers \
  libavahi-client3 gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-libav \
  xvfb openbox imagemagick
