#!/bin/sh
set -eu

# Use the same native SDK for tests, AppImage and the offline Flatpak build.
manifest=.github/flatpak/io.github.yrmuq.Seika.yml
source='.modules[].sources[] | select(.dest-filename == "webrtc.zip")'
url=$(yq -er "$source | .url" "$manifest")
digest=$(yq -er "$source | .sha256" "$manifest")
tag=${url%/*}
tag=${tag##*/}
test "$url" = "https://github.com/livekit/rust-sdks/releases/download/$tag/webrtc-linux-x64-release.zip"
printf '%s\n' "$digest" | grep -Eq '^[0-9a-f]{64}$'

mode=${1:-fetch}
if [ "$mode" = vendor ]; then
    set -- vendor/webrtc-sys-build-*/src/lib.rs
    test "$#" -eq 1
    sdk_source=$1
else
    metadata=$(cargo metadata --locked --format-version 1 --filter-platform x86_64-unknown-linux-gnu)
    crate=$(printf '%s' "$metadata" | jq -er '.packages[] | select(.name == "webrtc-sys-build") | .manifest_path')
    sdk_source=${crate%/*}/src/lib.rs
fi
if ! grep -Fq "const WEBRTC_TAG: &str = \"$tag\";" "$sdk_source"; then
    echo "Update the pinned WebRTC archive and checksum to match webrtc-sys-build." >&2
    exit 1
fi
if [ "$mode" = vendor ]; then exit 0; fi

dir="${RUNNER_TEMP:?}/seika-webrtc-$digest"
sdk=$dir/linux-x64-release
if [ ! -f "$dir/verified" ]; then
    mkdir -p "$dir"
    curl --fail --silent --show-error --location --proto '=https' --retry 3 "$url" -o "$dir/webrtc.zip"
    printf '%s  %s\n' "$digest" "$dir/webrtc.zip" | sha256sum --check --status
    unzip -qo "$dir/webrtc.zip" -d "$dir"
    touch "$dir/verified"
fi
for part in webrtc.ninja desktop_capture.ninja lib/libwebrtc.a LICENSE.md; do
    test -s "$sdk/$part"
done
printf '%s\n' "$sdk"
