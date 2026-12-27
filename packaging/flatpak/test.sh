#!/bin/sh
set -eu

channel=${1:?Flatpak channel required}
id=io.github.yrmuq.Seika
manifest=".github/flatpak/$id.yml"
sh shared-ci/desktop/install.sh dbus-daemon labwc weston xvfb xauth x11-utils

cleanup() {
    if [ -n "${FLATPAK_USER_DIR:-}" ] && [ -d "$FLATPAK_USER_DIR" ]; then
        find "$FLATPAK_USER_DIR" -depth -delete
    fi
}
trap cleanup EXIT

case "$channel" in
    test)
        id="$id.Dev"
        export FLATPAK_USER_DIR
        FLATPAK_USER_DIR=$(mktemp -d)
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

dbus-run-session -- sh shared-ci/desktop/gui.sh flatpak wayland "$id//$channel"
dbus-run-session -- xvfb-run -a sh shared-ci/desktop/gui.sh flatpak x11 "$id//$channel"
flatpak run --user "$id//$channel" --check-media | jq -e '.presets | length == 4' >/dev/null
