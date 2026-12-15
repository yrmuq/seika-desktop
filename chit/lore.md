# Lore

## Required Behavior

- Native Linux GUI built on GPUI (`gpui` + `gpui_platform` with `wayland` and `x11` backends) running natively on Wayland without XWayland and natively on X11 without a Wayland compositor.
- Accepting `--window` opens the main GPUI window titled `Seika` cleanly for both normal launches and headless CI checks (`shared-ci/desktop/gui.sh`).
- Server URL is stored only in user preferences (`XDG_DATA_HOME/io.github.yrmuq.Seika/config.json`) and never baked into data structures, allowing instant reconnection when a Seika server migrates to a new domain.
- Media capture and hardware encoding support both Wayland (XDG Desktop Portal + PipeWire DMA-BUF) and X11 (`ximagesrc` / MIT-SHM) across AMD/Intel VA-API, NVIDIA NVENC, and Intel QSV, with four screen-share presets (`low`, `medium`, `high`, `original`).
- AppImage excludes all host-coupled libraries (glibc, Mesa, Vulkan, DRM, GBM, Wayland, libX11, core libxcb, fontconfig) and ships only private `libxkbcommon-x11` helpers matching `yrmuq/.github` excludelist checks.
