<div align="center">

<img src="assets/logo.webp" alt="Seika" width="96">

# Seika Desktop

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

</div>

---

> [!NOTE]
> Seika Desktop is under active development. Pair it with [Seika Server](https://github.com/yrmuq/seika-server).

---

Seika Desktop is a native Linux client built in Rust with GPUI (`gpui` + `gpui_platform`) for high-FPS screen sharing, 48 kHz studio Opus voice/video calls, direct and group chats, democratic group governance, and interactive webhook bots. Its architecture renders natively on both Wayland and X11 with hardware GPU encoding across AMD, NVIDIA, and Intel GPUs.

<table align="center"><tr><td align="center"><img src="assets/screenshot-dark.webp" alt="Dark Theme"><br>Dark Theme</td><td align="center"><img src="assets/screenshot-light.webp" alt="Light Theme"><br>Light Theme</td></tr></table>

---

## Features

- **High-FPS GPU UI:** Native Rust + GPUI (`wgpu`/Vulkan) interface designed for HiDPI displays and 120+ FPS responsiveness on both Wayland (without XWayland) and X11 (without Wayland).
- **Hardware-Accelerated Screen Sharing:** Four quality/FPS presets (`Low`, `Medium`, `High`, `Original`) backed by Wayland XDG Portal + PipeWire DMA-BUF zero-copy and X11 capture with AMD/Intel VA-API, NVIDIA NVENC, and Intel QSV encoders (AV1, HEVC, H.264).
- **Studio-Grade Audio:** 48 kHz stereo Opus up to 510 kbps over PipeWire with optional noise suppression.
- **Domain-Agnostic Server Connection:** Point the client at a new `SEIKA_DOMAIN` at any time without losing server history, bots, or TOTP 2FA.
- **Full Seika Protocol Support:** Mandatory TOTP authentication, invite-only or open registration, owner-managed and communist voting groups, interactive bot buttons, and English and Russian localization.
- **Appearance:** Choose Light, graphite Dark, System, Rose White or Rose Black. The title bar follows the active palette on desktops that support app-drawn window frames. Switching back from a Rose theme restores your previous Material You or manual colors.

---

<details>
<summary><h2>Controls &amp; Shortcuts</h2></summary>

| Input | Action |
|---|---|
| `Enter` | Submit the active form field or send the current chat message. |
| Retry after a dropped call | Rejoin the same call if it is still active. To start another one, use the call button. |
| Close the main window | Leave the call and quit Seika, including Call and PiP. |
| Seika Call | See who is speaking and how long you have been connected. Closing the window keeps the call active. Use the red phone to hang up. |
| Speaker or monitor with a speaker in Seika Call | Click to adjust voices or the stream independently. Both sliders open horizontally in the Call header without resizing the window. |
| New screen share | With automatic PiP off, the call expands inside its chat. You can collapse it again. With automatic PiP on, incoming shares open in PiP. |
| Picture-in-picture (PiP) | Hover over the video to show the window buttons and call controls. Drag the top of the video to move the window. Set its size in Settings. Dragging its edges leaves the size unchanged. |
| Hover over the speaker or monitor in PiP | Drag the slider to adjust voices or the selected stream from 0% to 200%. Click the icon to mute or restore the previous level. On your own stream, this changes what viewers hear if audio sharing is enabled. |
| Red monitor in PiP | Stop your share or the other person's share in a direct call. In a group, hide another person's share just for yourself. |
| Divider below the call | Drag to resize the call area. The controls stay below the participants. |
| Speaker in a call | Adjust voice playback from 0% to 200%. Hold to choose the output device. |
| Monitor with a speaker beside Stop or Hide | Adjust only that participant's screen audio from 0% to 200% for this call. Update both clients when sharing sound from Android. |
| Hold the microphone in an empty composer | Record a voice note. Release to attach it or press Escape to cancel. Click Send separately to publish it. |
| Share a window with audio | Select an audio source. If automatic detection cannot isolate the app, the stream starts without sound. Choose system audio explicitly to include other applications. |
| Search in a chat | Search loaded messages regardless of case, then select Search older messages to continue through earlier pages. |
| Voice waveform | Click or drag to seek. Toggle pause with the play button or select 1×, 1.5× or 2× playback. |
| My Account → Settings | Open a separate window. Close it with the top-right button or `Escape`. |
| Settings → About | Check the installed version, including the build number for development versions. |
| Appearance → Reset colors | Restore the four manual colors without changing the theme. |
| Mute a conversation | Move it below the other chats in its category. Muted chats stay ordered by latest message. |
| Right-click a conversation | Open its chat menu. |
| Paperclip | Toggle the menu for files and available groups or bots. |
| `Ctrl+K` | Focus the search field above the chat list. |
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

[Releases](https://github.com/yrmuq/seika-desktop/releases) contains development drafts for maintainers. [Latest](https://github.com/yrmuq/seika-desktop/releases/latest) will become available with the first stable release from `main`. After that, eligible dependency and security patches run on Fridays.

### AppImage

Development builds use the name **Seika dev** and separate settings, account sessions, caches and drafts. The first launch of the isolated build requires signing in again. Existing Seika data stays in its original location. On x86_64 Linux, download the numbered AppImage from the development draft, allow execution and open it directly. For desktop integration, import only the `.AppImage` file into [Gear Lever](https://flathub.org/apps/it.mijorus.gearlever).

### Flatpak

Signed distribution is pending verification of the publishing key and an installation and update test. Development bundles use a separate application ID.

## License & Attribution

Licensed under [GNU GPLv3](LICENSE).

| Component | Upstream | License | Integration Details |
|---|---|---|---|
| Inter | [rsms/inter](https://github.com/rsms/inter) | OFL-1.1 | Conversation and settings text. |
| Seika Emoji | [Noto Color Emoji](https://github.com/googlefonts/noto-emoji/tree/3f09871afd5de7289104b2feb6192f5c196af32a/2D/fonts) | [OFL-1.1](assets/fonts/OFL-NotoColorEmoji.txt) | Bundled color emoji font with a width mapping for GPUI. |
| Lucide | [lucide-icons/lucide](https://github.com/lucide-icons/lucide) | ISC and MIT | Interface icons. |
| Manrope | [googlefonts/manrope](https://github.com/googlefonts/manrope) | OFL-1.1 | Window title and category tabs. |
| GPUI | [zed-industries/gpui](https://github.com/zed-industries/gpui) | Apache-2.0 | Native GPU-accelerated Linux Wayland/X11 UI framework (`gpui` + `gpui_platform`). |
| LiveKit Rust SDK | [livekit/rust-sdks](https://github.com/livekit/rust-sdks) | Apache-2.0 | Real-time WebRTC voice, video, screen capture, and E2EE room transport. |
| WSOLA | [jhheider/pdcst](https://github.com/jhheider/pdcst) | MIT | Time stretching for voice notes. |
| CPAL | [RustAudio/cpal](https://github.com/RustAudio/cpal) | Apache-2.0 | Native Linux 48 kHz stereo audio input and output streams. |
| v4l | [raymanfx/libv4l-rs](https://github.com/raymanfx/libv4l-rs) | MIT | Video4Linux2 webcam capture. |
| RFD | [PolyMeilex/rfd](https://github.com/PolyMeilex/rfd) | MIT | Native XDG Desktop Portal file and avatar picker dialogs. |
| Reqwest | [seanmonstar/reqwest](https://github.com/seanmonstar/reqwest) | MIT / Apache-2.0 | Async Rustls HTTP client for Seika Server REST v1 API. |
| tokio-tungstenite | [snapview/tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) | MIT | Real-time WebSocket event client. |
