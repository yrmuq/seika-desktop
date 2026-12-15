#!/bin/sh
set -eu

arch=${ARCH:-$(uname -m)}
asset="dist/Seika-$arch.AppImage"
test -s "$asset"

APPIMAGE_EXTRACT_AND_RUN=1 "$asset" --version | grep -Fq "Seika"
APPIMAGE_EXTRACT_AND_RUN=1 "$asset" --check-media | jq -e '.presets | length == 4' >/dev/null
