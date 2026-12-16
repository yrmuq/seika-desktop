# Error Codes

| Code | Meaning / Cause |
|---|---|
| `SEIKA-DESK-1001` | Invalid server URL or unreachable Seika server endpoint. |
| `SEIKA-DESK-1002` | Authentication failed or rejected by the server (credentials or invite code). |
| `SEIKA-DESK-1003` | TOTP verification failed or challenge expired. |
| `SEIKA-DESK-1004` | WebSocket real-time connection failed or disconnected unexpectedly. |
| `SEIKA-DESK-2001` | Failed to load or send chat messages, attachments, or group updates. |
| `SEIKA-DESK-2002` | Communist group vote action rejected by server (cooldown, closed vote, or invalid option). |
| `SEIKA-DESK-2003` | Owner-mode group leave requires selecting an active successor or converting to communist mode. |
| `SEIKA-DESK-2004` | Attachment request failed or the server rejected the download. |
| `SEIKA-DESK-2005` | Cannot write or replace the selected local file. |
| `SEIKA-DESK-2006` | Received file length differs from the attachment size. |
| `SEIKA-DESK-3001` | Bot creation, token reroll, or interactive button callback failed. |
| `SEIKA-DESK-4001` | Failed to start or join LiveKit call session. |
| `SEIKA-DESK-4002` | Screen capture initialization failed (Wayland XDG Portal / PipeWire or X11 capture unavailable). |
| `SEIKA-DESK-4003` | Hardware video encoder unavailable or pipeline startup failed (VA-API / NVENC / QSV). |
| `SEIKA-DESK-4004` | Audio device initialization failed (PipeWire / ALSA capture or playback error). |
| `SEIKA-DESK-5001` | Failed to read or persist local application preferences (`config.json`). |
| `SEIKA-DESK-5002` | Localization catalog missing, unreadable, or rejected by path safety check. |
