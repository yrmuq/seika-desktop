#!/bin/sh
set -eu

channel=${1:?Flatpak channel required}
id=io.github.yrmuq.Seika
manifest=".github/flatpak/$id.yml"
sh shared-ci/desktop/install.sh dbus-daemon python3-dbus python3-gi labwc weston xvfb xauth x11-utils

expected=Seika
case "$channel" in
    test)
        id="$id.Dev"
        expected="Seika dev"
        export FLATPAK_USER_DIR
        FLATPAK_USER_DIR=$(mktemp -d)
        trap 'rm -rf "$FLATPAK_USER_DIR"' EXIT
        runtime=$(grep -E "^runtime-version: '[0-9]+\.[0-9]+'" "$manifest" | cut -d"'" -f2)
        test -n "$runtime"
        flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
        flatpak install --user --noninteractive flathub "org.freedesktop.Platform//$runtime"
        flatpak install --user --noninteractive --bundle "dist/Seika-$(uname -m).flatpak"
        ;;
    stable)
        ;;
    *) exit 1 ;;
esac

test "$(flatpak run --user "$id//$channel" --version)" = "$expected $(cat VERSION)"
location=$(flatpak info --user --show-location "$id//$channel")
test -s "$location/files/share/doc/seika/WebRTC-LICENSE.md"
test -s "$location/files/share/doc/seika/THIRD_PARTY_NOTICES"
dbus-run-session -- sh shared-ci/desktop/gui.sh flatpak wayland "$id//$channel"
dbus-run-session -- xvfb-run -a sh shared-ci/desktop/gui.sh flatpak x11 "$id//$channel"
flatpak run --user "$id//$channel" --check-media | jq -e '.presets | length == 4' >/dev/null
dbus-run-session -- /usr/bin/python3 -I packaging/tests/notifications.py flatpak "$expected" flatpak run --user "$id//$channel"
