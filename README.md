<div align="center">

# Seika Desktop

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

</div>

---

> [!NOTE]
> Seika Desktop is under active development. Pair it with [Seika Server](https://github.com/yrmuq/seika-server).

---

Seika Desktop is a native Linux client built in Rust with GPUI (`gpui` + `gpui_platform`) for high-FPS screen sharing, 48 kHz studio Opus voice/video calls, direct and group chats, democratic group governance, and interactive webhook bots. Its architecture renders natively on both Wayland and X11 with hardware GPU encoding across AMD, NVIDIA, and Intel GPUs.

---

## Features

- **High-FPS GPU UI:** Native Rust + GPUI (`wgpu`/Vulkan) interface designed for HiDPI displays and 120+ FPS responsiveness on both Wayland (without XWayland) and X11 (without Wayland).
- **Hardware-Accelerated Screen Sharing:** Four quality/FPS presets (`Low`, `Medium`, `High`, `Original`) backed by Wayland XDG Portal + PipeWire DMA-BUF zero-copy and X11 capture with AMD/Intel VA-API, NVIDIA NVENC, and Intel QSV encoders (AV1, HEVC, H.264).
- **Studio-Grade Audio:** 48 kHz stereo Opus up to 510 kbps over PipeWire with optional noise suppression.
- **Domain-Agnostic Server Connection:** Point the client at a new `SEIKA_DOMAIN` at any time without losing server history, bots, or TOTP 2FA.
- **Full Seika Protocol Support:** Mandatory TOTP authentication, invite-only or open registration, owner-managed and communist voting groups, interactive bot buttons, and live Light/Dark/System themes with English and Russian localization.

---

<details>
<summary><h2>Controls &amp; Shortcuts</h2></summary>

| Input | Action |
|---|---|
| `Enter` | Submit the active form field or send the current chat message. |
| Hold Send | Record a voice note, release to attach it, or press Escape to cancel. |
| Voice waveform | Click or drag to seek. Toggle pause with the play button or select 1×, 1.5× or 2× playback. |
| `Ctrl+V` / `Ctrl+C` | Paste into or copy from the focused text field. |
| `Escape` | Clear active input focus or close prompts. |
| `--check-media` | Print detected display backend, GPU vendor, hardware encoders, and screen-share presets as JSON. |
| `--window` | Launch the native GUI window explicitly (used by automated Wayland and X11 smoke checks). |

</details>

---

## Installation & Usage

### Architecture & Format Support

| Format | x86_64 | arm64 |
|---|---|---|
| AppImage | Unverified | ❌ |
| Flatpak | Unverified | ❌ |

| Format | Native Wayland | Native X11 |
|---|---|---|
| AppImage | Unverified | Unverified |
| Flatpak | Unverified | Unverified |

### Release Scheme

Manual releases are published from `main` via [Releases](https://github.com/yrmuq/seika-desktop/releases) ([Latest](https://github.com/yrmuq/seika-desktop/releases/latest)), and eligible dependency/security patches run on the weekly Friday schedule.

### AppImage

Requires standard system graphics/display libraries (`libvulkan1`, Mesa/NVIDIA/Intel GPU drivers, PipeWire for Wayland capture, and GStreamer hardware encoder plugins). Download `Seika-x86_64.AppImage` from [Latest](https://github.com/yrmuq/seika-desktop/releases/latest) or [Releases](https://github.com/yrmuq/seika-desktop/releases) and manage updates with [Gear Lever](https://flathub.org/apps/it.mijorus.gearlever) (import only `.AppImage`; embedded metadata locates the stable `.zsync` automatically).

### Flatpak

Published through the GitHub Pages Flatpak repository (`Seika.flatpakref`) and standalone `.flatpak` bundles on [Releases](https://github.com/yrmuq/seika-desktop/releases) (not yet listed on Flathub). Manage installations with [Warehouse](https://flathub.org/apps/io.github.flattool.Warehouse) or install via `Seika.flatpakref` so `flatpak update` tracks signed stable releases.

---

## License & Attribution

Licensed under [GNU GPLv3](LICENSE).

| Component | Upstream | License | Integration Details |
|---|---|---|---|
| GPUI | [zed-industries/gpui](https://github.com/zed-industries/gpui) | Apache-2.0 | Native GPU-accelerated Linux Wayland/X11 UI framework (`gpui` + `gpui_platform`). |
| LiveKit Rust SDK | [livekit/rust-sdks](https://github.com/livekit/rust-sdks) | Apache-2.0 | Real-time WebRTC voice, video, screen capture, and E2EE room transport. |
| WSOLA | [jhheider/pdcst](https://github.com/jhheider/pdcst) | MIT | Time stretching for voice notes. |
| CPAL | [RustAudio/cpal](https://github.com/RustAudio/cpal) | Apache-2.0 | Native Linux 48 kHz stereo audio input and output streams. |
| v4l | [raymanfx/libv4l-rs](https://github.com/raymanfx/libv4l-rs) | MIT | Video4Linux2 webcam capture. |
| RFD | [PolyMeilex/rfd](https://github.com/PolyMeilex/rfd) | MIT | Native XDG Desktop Portal file and avatar picker dialogs. |
| Reqwest | [seanmonstar/reqwest](https://github.com/seanmonstar/reqwest) | MIT / Apache-2.0 | Async Rustls HTTP client for Seika Server REST v1 API. |
| tokio-tungstenite | [snapview/tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) | MIT | Real-time WebSocket event client. |
