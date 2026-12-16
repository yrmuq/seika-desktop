# Module Map

- `crates/seika-core/` — Seika Server REST v1 and WebSocket client, authenticated attachment downloads with atomic saving, domain-agnostic config persistence, i18n INI loader (`languages/English.ini`, `languages/Russian.ini`), and permanent `SEIKA-DESK-xxxx` error codes.
- `crates/seika-media/` — Display server detector (Wayland/X11), GPU encoder probe, live `livekit` WebRTC + E2EE session manager (`rtc.rs`), `cpal` 48 kHz stereo microphone/speaker I/O, RNNoise and click suppression (`audio_dsp.rs`), GStreamer hardware encoding (`gst_hw_enc.rs`), Wayland/X11 screen capture with 4 presets (`low`/`medium`/`high`/`original`), and V4L2 webcam capture.
- `crates/seika-gui/` — Native GPUI (`gpui 0.3` + `gpui_platform 0.3`) high-FPS desktop application with auth/TOTP, live WebSocket updates, direct & group chats (owner and communist voting), native attachment save dialog and file/avatar picker (`rfd`), clipboard paste/copy, interactive bot buttons, live GPU video/screen-share call stage (`RenderImage`), and live theme (`Light`/`Dark`/`System`) and language (`English`/`Russian`/`System`) switching.
- `languages/` — Bundled UTF-8 localization catalogs (`English.ini`, `Russian.ini`).
- `packaging/` and `.github/flatpak/` — AppImage and Flatpak (`org.freedesktop.Platform//26.08`) build, check, and verification scripts.
