#!/bin/sh
set -eu

arch=${1:?architecture required}
channel=${2:?channel required}
case "$arch" in x86_64) ;; *) exit 1 ;; esac
case "$channel" in stable|test) ;; *) exit 1 ;; esac

id=io.github.yrmuq.Seika
manifest=".github/flatpak/$id.yml"
runtime=$(yq -er '.runtime-version' "$manifest")
test "$runtime" = "${FREEDESKTOP_RUNTIME:-$runtime}"
extensions=$(yq -er '.sdk-extensions[]' "$manifest")
set -- "org.freedesktop.Platform//$runtime" "org.freedesktop.Sdk//$runtime"
for extension in $extensions; do set -- "$@" "$extension//$runtime"; done

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user --noninteractive --arch="$arch" flathub "$@"
flatpak update --user --noninteractive "$@"

out="$PWD/dist"
state=$(mktemp -d "${RUNNER_TEMP:?}/seika-flatpak.XXXXXX")
trap 'rm -rf "$state"' EXIT
mkdir -p "$out" "$state/src/.cargo"
# Copy the checked-out files, including the version injected by the development workflow.
git ls-files -z -- Cargo.toml Cargo.lock VERSION LICENSE crates assets languages packaging \
    .github/flatpak ':(exclude,icase,glob)**/*.env*' > "$state/files"
xargs -0 cp --parents --no-dereference -t "$state/src" < "$state/files"
cd "$state/src"
cargo vendor --locked --versioned-dirs vendor > "$state/config.toml"
sed 's|^directory = ".*"$|directory = "vendor"|' "$state/config.toml" > .cargo/config.toml
sh packaging/webrtc.sh vendor
if [ "$channel" = test ]; then
    id="$id.Dev"
    dev_manifest=".github/flatpak/$id.yml"
    sed -e "s|packaging/io.github.yrmuq.Seika.desktop|packaging/$id.desktop|" \
        -e "s|.github/flatpak/io.github.yrmuq.Seika.metainfo.xml|.github/flatpak/$id.metainfo.xml|" \
        -e "s/^app-id:.*/app-id: $id/" \
        -e "s|/app/share/applications/[^ ]*desktop|/app/share/applications/$id.desktop|" \
        -e "s|apps/io.github.yrmuq.Seika.png|apps/$id.png|" \
        -e "s|/app/share/metainfo/[^ ]*xml|/app/share/metainfo/$id.metainfo.xml|" \
        "$manifest" > "$dev_manifest"
    manifest=$dev_manifest
    yq -i '.build-options.env.SEIKA_DEV = "1"' "$manifest"
    sed "s/^Name=.*/Name=Seika dev/;s/^Icon=.*/Icon=$id/;s/^StartupWMClass=.*/StartupWMClass=$id/" packaging/io.github.yrmuq.Seika.desktop > "packaging/$id.desktop"
    sed "s/io.github.yrmuq.Seika/$id/g;s|<name>Seika</name>|<name>Seika dev</name>|" .github/flatpak/io.github.yrmuq.Seika.metainfo.xml > ".github/flatpak/$id.metainfo.xml"
fi
flatpak-builder --user --arch="$arch" --disable-rofiles-fuse --force-clean --state-dir="$state/builder" \
    --repo="$state/repo" --default-branch="$channel" "$state/build" "$manifest"
flatpak build-bundle "$state/repo" "$out/Seika-$arch.flatpak" "$id" "$channel" --arch="$arch"
