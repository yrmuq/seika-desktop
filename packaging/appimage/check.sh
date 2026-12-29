#!/bin/sh
set -eu

arch=${ARCH:-$(uname -m)}
asset="dist/Seika-$arch.AppImage"
test -s "$asset"

expected=Seika
if [ "${CHANNEL:-test}" = test ]; then expected="Seika dev"; fi
test "$(APPIMAGE_EXTRACT_AND_RUN=1 "$asset" --version)" = "$expected $(cat VERSION)"
APPIMAGE_EXTRACT_AND_RUN=1 "$asset" --check-media | jq -e '.presets | length == 4' >/dev/null
