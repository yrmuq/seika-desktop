<div align="center">

<img src="assets/logo.webp" alt="Seika" width="96">

# Seika Desktop

[![Latest release](https://img.shields.io/github/v/release/yrmuq/seika-desktop)](https://github.com/yrmuq/seika-desktop/releases/latest)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

</div>

---

> [!NOTE]
> Seika Desktop is under active development. If a custom layout stops working after an update, use **Reset all Dev settings** in the Dev settings panel. **Appearance → Reset colors** restores the four manual colors separately.

> [!WARNING]
> Both packages include WebRTC and third-party codecs. Keep the bundled licenses and copyright notices with redistributed copies.

---

Seika Desktop is a Linux client for [Seika Server](https://github.com/yrmuq/seika-server). It brings conversations, calls and screen sharing on your own server into one workspace. The Rust client uses `GPUI` for native Wayland and X11 windows and keeps network and media work off the UI thread so you can keep chatting during a call.

<table align="center">
  <tr>
    <td align="center"><a href="assets/screenshot-dark.webp"><img src="assets/screenshot-dark.webp" alt="Chat list and conversation with a shared photo in the dark theme"></a><br>Dark Theme</td>
    <td align="center"><a href="assets/screenshot-light.webp"><img src="assets/screenshot-light.webp" alt="Chat list and conversation with a shared photo in the light theme"></a><br>Light Theme</td>
  </tr>
</table>

The conversation and accounts shown here are examples.

---

## Features

- Switch between accounts and servers. Sign in with two-factor authentication and register according to the server's invitation policy.
- Send messages, files and voice notes in direct or group chats. Search earlier messages, keep drafts locally and resume reading where you left off.
- Manage groups with an owner or by member votes. Create bots, configure webhooks and interact with bot messages.
- Make encrypted voice and video calls, choose audio devices and use microphone monitoring or noise suppression.
- Share a window or screen at four quality levels. Watch in picture-in-picture (PiP) and adjust voices and stream audio independently.
- Choose English, Russian or the system language. Follow the system theme or select Light, graphite Dark, Rose White or Rose Black. Material You can derive colors from a wallpaper.

---

<details>
<summary><h2>Controls &amp; Shortcuts</h2></summary>

| Input | Action |
|---|---|
| `Ctrl+K` or pull down at the top of the chat list | Open chat search. |
| Right-click a conversation or message | Open the available actions. |
| Magnifier in an open chat | Search loaded messages. Choose **Search older messages** to continue through earlier pages. |
| `Enter` | Send a message or submit the active form. |
| `Ctrl+C` / `Ctrl+V` | Copy or paste in the focused field. |
| Paperclip | Choose a file or share a group or bot. |
| Hold the microphone in an empty composer | Record a voice note. Release to attach it or press `Escape` to cancel. Choose **Send** to publish it. |
| Voice waveform | Click or drag to seek. Select 1×, 1.5× or 2× playback. |
| Speaker in a call | Adjust voice playback from 0% to 200%. Hold to choose the output device. |
| Monitor with a speaker | Adjust the selected stream's audio from 0% to 200%. On your own stream, this changes what viewers hear when audio sharing is enabled. |
| Hover over PiP | Reveal window and call controls. Hover over either volume icon for its slider or click to mute and restore. |
| Red monitor in PiP | Stop your share. For an incoming share, stop it in a direct call or hide it locally in a group. |
| Divider below the call or beside the chat list | Drag to adjust the size of the pane. |
| Close Seika Call or PiP | Keep the call running. The red phone ends the call. |
| Close the main window | Leave the call and quit Seika. |
| My Account → Settings | Open preferences. **About** shows the installed version. |
| `Escape` | Dismiss a prompt, close settings or clear input focus. |
| `--version` | Print the application name and version. |
| `--check-media` | Print the display backend, GPU, encoder capabilities and screen sharing presets as JSON. |
| `--window` | Launch the main window. |

When Seika cannot isolate a window's sound, it shares the video silently. Select system audio explicitly to include other applications. Hardware encoding depends on the GPU and installed drivers.

</details>

---

## Installation & Usage

### Architecture & Format Support

| Format | x86_64 | arm64 |
|---|---|---|
| AppImage | ✅ | ❌ |
| Flatpak | ✅ | ❌ |

| Format | Native Wayland | Native X11 |
|---|---|---|
| AppImage | ✅ | ✅ |
| Flatpak | ✅ | ✅ |

### Release Scheme

[Latest](https://github.com/yrmuq/seika-desktop/releases/latest) points to the current stable release. [All releases](https://github.com/yrmuq/seika-desktop/releases) lists earlier versions and their checksums. Maintainers merge tested changes from `dev` into `main` for manual releases. Breaking changes increment the major version, new features the minor version and fixes the patch version. Eligible dependency and security fixes on `main` can ship on Fridays at 17:00 UTC.

Development builds are named **Seika dev** and keep their own accounts, settings, caches and drafts.

On first launch, choose **Sign In** and enter your server address and credentials, or choose **Register** if your server allows new accounts. For Wayland screen sharing, install PipeWire and the desktop portal backend for your environment. See the [error code reference](docs/errors.md) to troubleshoot failures.

### AppImage

Use an x86_64 Linux desktop with a working graphics driver and AppImage runtime support. Download `Seika-x86_64.AppImage` from [Latest](https://github.com/yrmuq/seika-desktop/releases/latest) or [a specific release](https://github.com/yrmuq/seika-desktop/releases), allow execution in the file properties and open it.

For desktop integration, import only the `.AppImage` into [Gear Lever](https://flathub.org/apps/it.mijorus.gearlever). Stable builds contain update metadata that locates the matching `.zsync` file on GitHub. Development builds are replaced manually.

### Flatpak

Install Flatpak and enable Flathub for the Freedesktop runtime. Seika itself comes from [GitHub Releases](https://github.com/yrmuq/seika-desktop/releases/latest) and the project's signed repository on GitHub Pages.

Open `Seika.flatpakref` with your software manager to install Seika and configure its update source. Get updates through the software manager or run `flatpak update`. [Warehouse](https://flathub.org/apps/io.github.flattool.Warehouse) can manage installed applications and remotes.

For a standalone installation, download `Seika-x86_64.flatpak` and open it in your software manager. The bundle contains the application for that release. If no update source is configured, install a newer bundle to update it.

---

## License & Attribution

Seika Desktop is licensed under [`GPL-3.0-or-later`](LICENSE). Both packages include `THIRD_PARTY_NOTICES` ([notice generator](packaging/collect-notices.py)) and the native WebRTC distribution's `WebRTC-LICENSE.md` in `share/doc/seika/` under the installation prefix.

| Component | Upstream | License | Integration Details |
|---|---|---|---|
| `GPUI` | [zed-industries/gpui](https://github.com/zed-industries/gpui) | `Apache-2.0` | Native windowing and GPU rendering. |
| `LiveKit` | [livekit/rust-sdks](https://github.com/livekit/rust-sdks) | `Apache-2.0` | Call signaling and encrypted media sessions. |
| `WebRTC` | [webrtc/src](https://webrtc.googlesource.com/src/) | `BSD-3-Clause` | Native call transport and codecs. Bundled components have separate notices. |
| `CPAL` | [RustAudio/cpal](https://github.com/RustAudio/cpal) | `Apache-2.0` | Microphone input and audio playback. |
| `nnnoiseless` | [jneem/nnnoiseless](https://github.com/jneem/nnnoiseless) | `BSD-3-Clause` | Microphone noise suppression. |
| `opus` | [SpaceManiac/opus-rs](https://github.com/SpaceManiac/opus-rs) | `MIT OR Apache-2.0` | Voice note encoding and decoding. |
| `WSOLA` | [jhheider/pdcst](https://github.com/jhheider/pdcst) | `MIT` | Variable-speed voice playback. |
| `v4l` | [raymanfx/libv4l-rs](https://github.com/raymanfx/libv4l-rs) | `MIT` | Webcam capture. |
| `RFD` | [PolyMeilex/rfd](https://github.com/PolyMeilex/rfd) | `MIT` | Portal file dialogs. |
| `Reqwest` | [seanmonstar/reqwest](https://github.com/seanmonstar/reqwest) | `MIT OR Apache-2.0` | HTTP API and attachment transfers. |
| `tokio-tungstenite` | [snapview/tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) | `MIT` | Live chat and call events. |
| Inter | [rsms/inter](https://github.com/rsms/inter) | [`OFL-1.1`](assets/fonts/OFL-Inter.txt) | Conversations and settings. |
| Manrope | [googlefonts/manrope](https://github.com/googlefonts/manrope) | [`OFL-1.1`](assets/fonts/OFL.txt) | Window title and category tabs. |
| Seika Emoji | [googlefonts/noto-emoji](https://github.com/googlefonts/noto-emoji) | [`OFL-1.1`](assets/fonts/OFL-NotoColorEmoji.txt) | Color emoji with a width mapping for GPUI. |
| Lucide | [lucide-icons/lucide](https://github.com/lucide-icons/lucide) | [`ISC AND MIT`](assets/Lucide-LICENSE.txt) | Interface icons, including Feather derivatives. |
