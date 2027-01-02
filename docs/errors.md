# Error Codes

| Code | Meaning / Cause |
|---|---|
| `SEIKA-DESK-1001` | Invalid server URL or unreachable Seika server endpoint. |
| `SEIKA-DESK-1002` | Authentication failed or rejected by the server (credentials or invite code). |
| `SEIKA-DESK-1003` | TOTP verification failed or challenge expired. |
| `SEIKA-DESK-1004` | WebSocket real-time connection failed or disconnected unexpectedly. |
| `SEIKA-DESK-1005` | Registration attempted before choosing a gender. |
| `SEIKA-DESK-1006` | The server did not confirm session revocation on sign-out. |
| `SEIKA-DESK-1007` | Temporary network or server failure while renewing a session. |
| `SEIKA-DESK-2001` | Failed to load or send chat messages, attachments, or group updates. |
| `SEIKA-DESK-2002` | Communist group vote action rejected by server (cooldown, closed vote, or invalid option). |
| `SEIKA-DESK-2003` | Owner-mode group leave requires selecting an active successor or converting to communist mode. |
| `SEIKA-DESK-2004` | Attachment request failed or the server rejected the download. |
| `SEIKA-DESK-2005` | Cannot write or replace the selected local file. |
| `SEIKA-DESK-2006` | Received file length differs from the attachment size. |
| `SEIKA-DESK-2007` | Image preview rejected, unreachable, too large or unsupported. |
| `SEIKA-DESK-3001` | Bot creation, token reroll, or interactive button callback failed. |
| `SEIKA-DESK-4001` | Failed to start or join LiveKit call session. |
| `SEIKA-DESK-4002` | Screen capture initialization failed (Wayland XDG Portal / PipeWire or X11 capture unavailable). |
| `SEIKA-DESK-4003` | Hardware video encoder unavailable or pipeline startup failed (VA-API / NVENC / QSV). |
| `SEIKA-DESK-4004` | Audio device initialization failed (PipeWire / ALSA capture or playback error). |
| `SEIKA-DESK-4005` | The local microphone test lost capture or playback. |
| `SEIKA-DESK-4006` | Failed to deliver the screen stop request to the other participant. |
| `SEIKA-DESK-4007` | GPUI could not open the picture-in-picture window. |
| `SEIKA-DESK-4008` | Repeated ringing was rejected or the participant could not be contacted. |
| `SEIKA-DESK-4009` | Camera capture or publication failed. |
| `SEIKA-DESK-4010` | LiveKit disconnected an active call. |
| `SEIKA-DESK-4011` | The server did not confirm the call connection. |
| `SEIKA-DESK-4012` | The call encryption key was invalid. The client stopped before joining LiveKit. |
| `SEIKA-DESK-4013` | Could not open the separate call window. The call stays active in the main window. |
| `SEIKA-DESK-4014` | The selected application audio could not be isolated. Video continues without audio. |
| `SEIKA-DESK-5001` | Failed to read or persist local application preferences (`config.json`). |
| `SEIKA-DESK-5002` | Localization catalog missing, unreadable, or rejected by path safety check. |
| `SEIKA-DESK-5003` | Failed to persist or reset numeric UI settings. |
| `SEIKA-DESK-5004` | Dev overrides cannot be read. The original file is preserved until reset. |
| `SEIKA-DESK-5005` | GPUI could not create the settings window. |
| `SEIKA-DESK-5006` | Could not persist local chat draft or reading position. |
| `SEIKA-DESK-5007` | Could not read a saved chat draft. The original file is preserved. |
| `SEIKA-DESK-5008` | Attachment path or clipboard image cannot be read or staged. |
| `SEIKA-DESK-5009` | Full-size photo download or decoding failed. |
| `SEIKA-DESK-5010` | Audio input, Opus encoding or private draft staging failed. |
| `SEIKA-DESK-5011` | Voice attachment unavailable, invalid Ogg Opus or output device failed. |
| `SEIKA-DESK-5012` | Could not save an exported Dev bundle. |
| `SEIKA-DESK-5013` | Unsupported or unreadable Dev bundle, or local settings could not be saved. |
| `SEIKA-DESK-5014` | Call, recording, sign-in or send pending during an account switch. |
| `SEIKA-DESK-5015` | An inactive account is refreshing its session. |
| `SEIKA-DESK-5016` | Corrupt preferences were recovered and the original file was preserved. |
| `SEIKA-DESK-5017` | Could not associate legacy draft directories with their original servers. The files are preserved. |
| `SEIKA-DESK-5018` | A local bot file is missing, inaccessible, not a regular document, a desktop launcher, or cannot be opened by the default application. |
| `SEIKA-DESK-5019` | The desktop notification service or portal rejected a request. Only the error name is logged. |
| `SEIKA-DESK-5020` | The notification service could not be reached or did not respond in time. |
| `SEIKA-DESK-5021` | The desktop session or notification reply could not be processed. |
