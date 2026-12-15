#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
cd "$root"

arch=${ARCH:-$(uname -m)}
case "$arch" in
    x86_64) ;;
    *) printf 'Unsupported architecture: %s\n' "$arch" >&2; exit 1 ;;
esac

if ! command -v clang++ >/dev/null 2>&1 || ! command -v cmake >/dev/null 2>&1 || ! command -v patchelf >/dev/null 2>&1 || ! pkg-config --exists xkbcommon-x11 fontconfig libxcb alsa glib-2.0 xcomposite xdamage xfixes xrandr gbm libdrm; then
    sh shared-ci/desktop/install.sh clang cmake g++ patchelf pkg-config \
        libasound2-dev libglib2.0-dev libdrm-dev libgbm-dev \
        libvulkan-dev libfontconfig1-dev libfreetype-dev \
        libxkbcommon-dev libxkbcommon-x11-dev \
        libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev \
        libwayland-dev libxcursor-dev libxi-dev libxcomposite-dev libxdamage-dev \
        libxfixes-dev libxrandr-dev libxext-dev libssl-dev
fi

export CC=clang
export CXX=clang++

cargo build --release --locked -p seika-gui

mkdir -p "$root/dist"
appdir=$(mktemp -d "$root/dist/.appimage.XXXXXX")
trap 'rm -rf "$appdir"' EXIT
app_root="$appdir/Seika.AppDir"
binary="$app_root/usr/bin/seika-desktop"
notices="$app_root/usr/share/doc/seika"

install -D target/release/seika-desktop "$binary"
for catalog in English Russian; do
    install -D -m 644 "languages/$catalog.ini" "$app_root/usr/share/seika/languages/$catalog.ini"
done
install -D -m 644 LICENSE "$notices/LICENSE"
cargo metadata --locked --offline --format-version 1 --filter-platform x86_64-unknown-linux-gnu |
    python3 packaging/collect-notices.py > "$notices/THIRD_PARTY_NOTICES"

xkb="$app_root/usr/lib/libxkbcommon-x11.so.0"
install -D -m 644 /usr/lib/x86_64-linux-gnu/libxkbcommon-x11.so.0 "$xkb"
for library in libxkbcommon.so.0 libxcb-xkb.so.1; do
    install -D -m 644 "/usr/lib/x86_64-linux-gnu/$library" "$app_root/usr/lib/xkb/$library"
done
install -m 644 /usr/share/doc/libxkbcommon-x11-0/copyright "$notices/libxkbcommon-COPYRIGHT"
install -m 644 /usr/share/doc/libxcb-xkb1/copyright "$notices/libxcb-COPYRIGHT"

# Bundle small non-excluded X11 capture extensions required by libwebrtc when absent in minimal containers
for xlib in libXcomposite.so.1 libXdamage.so.1 libXfixes.so.3 libXext.so.6 libXrandr.so.2 libXrender.so.1; do
    if [ -f "/usr/lib/x86_64-linux-gnu/$xlib" ] && ! sh shared-ci/desktop/excluded-library.sh "$xlib"; then
        install -D -m 644 "/usr/lib/x86_64-linux-gnu/$xlib" "$app_root/usr/lib/$xlib"
    fi
done

patchelf --set-rpath '$ORIGIN/../lib' "$binary"
patchelf --set-rpath '$ORIGIN/xkb' "$xkb"

install -m 644 packaging/io.github.yrmuq.Seika.desktop assets/io.github.yrmuq.Seika.png "$app_root/"
ln -s usr/bin/seika-desktop "$app_root/AppRun"

export APP_NAME=${APP_NAME:-Seika}
export CHANNEL=${CHANNEL:-test}
sh shared-ci/desktop/appimage.sh "$app_root"
