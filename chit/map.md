# Module Map

- `crates/seika-core/` — Seika Server REST v1 and WebSocket client, domain-agnostic config persistence, i18n INI loader (`languages/English.ini`, `languages/Russian.ini`), and permanent `SEIKA-DESK-xxxx` error codes.
- `crates/seika-media/` — Display server detector (Wayland/X11), hardware GPU encoder/decoder probe (AMD/Intel VA-API, NVIDIA NVENC, Intel QSV), PipeWire DMA-BUF / X11 screen capture pipeline builder, 48 kHz stereo Opus audio configuration, and LiveKit room signaling bridge.
- `crates/seika-gui/` — Native GPUI (`gpui 0.3` + `gpui_platform 0.3`) high-FPS desktop application with auth/TOTP, direct & group chats (owner and communist voting), interactive bot buttons, voice/video/screen-share call controls, live theme (`Light`/`Dark`/`System`) and language (`English`/`Russian`/`System`) switching.
- `languages/` — Bundled UTF-8 localization catalogs (`English.ini`, `Russian.ini`).
- `packaging/` and `.github/flatpak/` — AppImage and Flatpak (`org.freedesktop.Platform//26.08`) build, check, and verification scripts.
