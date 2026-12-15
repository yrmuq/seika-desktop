#!/bin/sh
set -eu

if ! command -v cmake >/dev/null 2>&1 || ! command -v g++ >/dev/null 2>&1 || ! pkg-config --exists xkbcommon-x11 fontconfig libxcb; then
    sh shared-ci/desktop/install.sh cmake g++ pkg-config \
        libvulkan-dev libfontconfig1-dev libfreetype-dev \
        libxkbcommon-dev libxkbcommon-x11-dev \
        libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev \
        libwayland-dev libxcursor-dev libxi-dev libssl-dev desktop-file-utils
fi

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
find packaging -name '*.sh' -exec sh -n {} +
PYTHONDONTWRITEBYTECODE=1 python3 -m py_compile packaging/collect-notices.py
desktop-file-validate packaging/io.github.yrmuq.Seika.desktop
