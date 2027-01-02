#!/bin/sh
set -eu

if ! command -v clang++ >/dev/null 2>&1 || ! command -v cmake >/dev/null 2>&1 || ! pkg-config --exists xkbcommon-x11 fontconfig libxcb alsa glib-2.0 libva libpipewire-0.3 xcomposite xdamage xfixes xrandr gbm libdrm; then
    sh shared-ci/desktop/install.sh clang cmake g++ pkg-config \
        libasound2-dev libglib2.0-dev libdrm-dev libgbm-dev libva-dev libpipewire-0.3-dev \
        libvulkan-dev libfontconfig1-dev libfreetype-dev \
        libxkbcommon-dev libxkbcommon-x11-dev \
        libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev \
        libwayland-dev libxcursor-dev libxi-dev libxcomposite-dev libxdamage-dev \
        libxfixes-dev libxrandr-dev libxext-dev libssl-dev desktop-file-utils
fi

export CC=clang
export CXX=clang++
LK_CUSTOM_WEBRTC=$(sh packaging/webrtc.sh)
export LK_CUSTOM_WEBRTC

cargo fmt --all --check
python3 packaging/wayland/cargo.py clippy --workspace --all-targets --locked -- -D warnings
python3 packaging/wayland/cargo.py test --workspace --locked
python3 packaging/wayland/cargo.py test --locked -p seika-gui -p gpui_platform_linux -- wayland::
find packaging -type f -name '*.sh' -exec sh -ec 'for script do sh -n "$script"; done' sh {} +
PYTHONDONTWRITEBYTECODE=1 python3 -m py_compile packaging/collect-notices.py
desktop-file-validate packaging/io.github.yrmuq.Seika.desktop
