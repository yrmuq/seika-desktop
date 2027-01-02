#!/bin/sh
set -eu

arch=${ARCH:-$(uname -m)}
asset="dist/Seika-$arch.AppImage"
test -s "$asset"

expected=Seika
if [ "${CHANNEL:-test}" = test ]; then expected="Seika dev"; fi
test "$(APPIMAGE_EXTRACT_AND_RUN=1 "$asset" --version)" = "$expected $(cat VERSION)"
APPIMAGE_EXTRACT_AND_RUN=1 "$asset" --check-media | jq -e '.presets | length == 4' >/dev/null
if ! command -v dbus-run-session >/dev/null || ! /usr/bin/python3 -I -c 'import dbus, gi' 2>/dev/null; then
    sh shared-ci/desktop/install.sh dbus-daemon python3-dbus python3-gi
fi
APPIMAGE_EXTRACT_AND_RUN=1 dbus-run-session -- /usr/bin/python3 -I packaging/tests/notifications.py appimage "$expected" "$asset"
