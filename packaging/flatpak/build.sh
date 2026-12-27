#!/bin/sh
set -eu

arch=${1:?architecture required}
channel=${2:?channel required}
case "$arch" in x86_64) ;; *) exit 1 ;; esac
case "$channel" in stable|test) ;; *) exit 1 ;; esac

id=io.github.yrmuq.Seika
manifest=".github/flatpak/$id.yml"
if [ -n "${FREEDESKTOP_RUNTIME:-}" ]; then
    sed -i "s/^runtime-version: '[0-9][0-9]*\.[0-9][0-9]*'/runtime-version: '$FREEDESKTOP_RUNTIME'/" "$manifest"
fi
runtime=$(grep -E "^runtime-version: '[0-9]+\.[0-9]+'" "$manifest" | cut -d"'" -f2)
test -n "$runtime"

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user --noninteractive --arch="$arch" flathub \
    "org.freedesktop.Platform//$runtime" "org.freedesktop.Sdk//$runtime" \
    "org.freedesktop.Sdk.Extension.rust-stable//$runtime"
flatpak update --user --noninteractive \
    "org.freedesktop.Platform//$runtime" "org.freedesktop.Sdk//$runtime" \
    "org.freedesktop.Sdk.Extension.rust-stable//$runtime"

mkdir -p .cargo dist
cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml
state="$RUNNER_TEMP/seika-flatpak"
mkdir -p "$state"
if [ "$channel" = test ]; then
    id="$id.Dev"
    dev_manifest=".github/flatpak/$id.yml"
    trap 'rm -f "$dev_manifest" "packaging/$id.desktop" ".github/flatpak/$id.metainfo.xml"' EXIT
    sed -e "s|packaging/io.github.yrmuq.Seika.desktop|packaging/$id.desktop|" \
        -e "s|.github/flatpak/io.github.yrmuq.Seika.metainfo.xml|.github/flatpak/$id.metainfo.xml|" \
        -e "s/^app-id:.*/app-id: $id/" -e 's/ - cargo build/ - SEIKA_DEV=1 cargo build/' \
        -e "s|/app/share/applications/[^ ]*desktop|/app/share/applications/$id.desktop|" \
        -e "s|apps/io.github.yrmuq.Seika.png|apps/$id.png|" \
        -e "s|/app/share/metainfo/[^ ]*xml|/app/share/metainfo/$id.metainfo.xml|" \
        "$manifest" > "$dev_manifest"
    manifest=$dev_manifest
    sed "s/^Name=.*/Name=Seika dev/;s/^Icon=.*/Icon=$id/;s/^StartupWMClass=.*/StartupWMClass=$id/" packaging/io.github.yrmuq.Seika.desktop > "packaging/$id.desktop"
    sed "s/io.github.yrmuq.Seika/$id/g;s|<name>Seika</name>|<name>Seika dev</name>|" .github/flatpak/io.github.yrmuq.Seika.metainfo.xml > ".github/flatpak/$id.metainfo.xml"
fi
flatpak-builder --user --arch="$arch" --disable-rofiles-fuse --force-clean --state-dir="$state/builder" \
    --repo="$state/repo" --default-branch="$channel" "$state/build" "$manifest"
flatpak build-bundle "$state/repo" "dist/Seika-$arch.flatpak" "$id" "$channel" --arch="$arch"
rm -rf "$state/build"
