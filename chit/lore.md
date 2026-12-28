# Lore

## Required Behavior

- Use compact window buttons, a thin outline and the same corner radius for all three windows. Show the app icon, name and dividing line only on the main window. Keep the system titles for window rules. Keep the system frame when the window manager requires it, and hide the custom frame in system fullscreen. Reserve space for a soft shadow on free-standing windows with client decorations. Leave tiled and maximized edges flush. Keep the floating settings window independent.
- Isolate development shortcuts, settings, caches and sessions under io.github.yrmuq.Seika.Dev. Keep stable data in place.
- Run network actions off the UI thread. Merge incoming messages, edits and deletions into pending history pages without restarting the load on each event.
- Persist rotated sessions before fetching unread totals so a list failure cannot invalidate the saved login.
- Retain the client UUIDv7 of an unconfirmed send across restarts. Change it when the draft content changes.
- Preserve unreadable draft files and save new text separately. Keep the current chat open if saving fails.

- Show one bot token on creation or rotation. A missing token prefix means the owner needs to issue a token before using webhooks.
- Offer Delete on bot posts only in the owner's direct chat with the sending bot. Keep Edit for the user's own messages.
- Native Linux GUI built on GPUI (`gpui` + `gpui_platform` with `wayland` and `x11` backends) running natively on Wayland without XWayland and natively on X11 without a Wayland compositor.
- Accepting `--window` opens the main GPUI window titled `Seika` (or `Seika dev` for development builds) cleanly for both normal launches and headless CI checks (`shared-ci/desktop/gui.sh`).
- Server URL is stored only in user preferences (`XDG_DATA_HOME/io.github.yrmuq.Seika/config.json`) and never baked into data structures, allowing instant reconnection when a Seika server migrates to a new domain.
- Media capture and hardware encoding support both Wayland (XDG Desktop Portal + PipeWire) and X11 across AMD/Intel VA-API, NVIDIA NVENC, and Intel QSV, with four screen-share presets (`low`, `medium`, `high`, `original`), live `livekit 0.13` + E2EE (`AES-GCM`), `cpal` 48 kHz stereo audio I/O, and V4L2 webcam capture.
- `webrtc-sys` (used by `livekit`) links Chromium's hermetic `libc++` and requires `CC=clang CXX=clang++` (Clang 21+) during Linux builds; `AppImage` bundles only non-excluded X11 capture extensions (`libXcomposite`, `libXdamage`, `libXfixes`, `libXext`, `libXrandr`, `libXrender`) plus private `libxkbcommon-x11` helpers.

- Keep Dev visibility separate from numeric overrides. Store only changed values and delete the override file on reset so upgrades can change defaults.
- Keep external image requests separate from authenticated attachments to prevent message authors receiving Seika credentials. Disabling automatic external loading must leave attachment previews available.
- Display the actual host for plain links, preserve the original URL on copy, and leave authored Markdown/HTML link text intact. Only a single plain link may request a page preview. External image consent also covers page metadata and favicons.
- In one-to-one calls a short press stops the other screen share, while a 1.5-second hold ends the call. Group viewers only hide a share locally.
- Use the selected palette throughout pending and active call panels. Keep video backdrops black. Overlay the sender name on the video without reserving a footer. Keep a full participant row visible above the controls, including when controls wrap. In direct calls, keep the pair of cards centered on the call pane. Move them up into the header only if both sides have room. Preserve manual divider adjustments.
- Open Seika Call or Seika dev Call once per confirmed join. Place the timer below the current speaker’s name. Group smaller media controls in one pill and keep Hang Up separate. Closing Call or PiP leaves the call running. Closing the main window leaves the call and exits Seika even if Call and PiP are open.
- Keep Call compact with no maximize button or double-click zoom. Always show the voice and stream sliders horizontally in the Call header without resizing the window.
- With automatic PiP off, expand the call in its chat once per new screen share. Respect manual collapse on later frames. With automatic PiP on, only incoming shares trigger PiP.
- Keep the same dimmed backdrop while switching from My Account to Settings.
- Use the full PiP area for video and disable edge resizing. Overlay both button groups only while hovered, even on a still frame. Hovering over the speaker or monitor shows the corresponding 0–200% slider. Clicking toggles mute and restores the previous level. On a local share, the monitor adjusts outgoing audio only if capture is already enabled. Share the latest video frame between windows. Pace capture independently of preview work and discard stale raw frames. Play distinct start and stop sounds for local and remote shares, excluding local hide and resume.
- Show the packaged version in Settings → About. Display dev builds as dev.N.
- The speaker controls voices. The monitor with a speaker immediately before Stop or Hide controls that sender’s screen audio (0–200%, local, reset on call end). Apply levels before mixing. Accept encrypted Android `seika-screen-opus-v1` packets (mono 48 kHz, 20 ms) only for visible shares without native screen audio.

- Send typing actions without draft content to keep unsent text private.
- Confirm attendance only after LiveKit connects. Retry transient confirmation failures once with the same connection ID. Bind rejoin and hangup to the intended call so a delayed event cannot end or start another one.
- Accept both a LiveKit base URL and a URL ending in `/rtc`. Preserve proxy prefixes and require a 32-byte encryption key before joining.
- Use the same processed camera frames for the test and outgoing video so the crop and mirror settings match what other participants see.

- Preserve each call card's original position and ignore older updates so completed calls stay stopped and later chat messages keep their preview.
- Share only mute and zero playback flags with call participants to keep exact volume levels private.

- Stage files locally until explicit send. Preserve drafts and scroll anchors separately by account and chat so switching conversations cannot mix attachments.
- Advance the read cursor only through visible messages in the active main window and keep the reading position stable while the user is browsing history.
- Decide remote screen control from the chat type. A group with two connected users is still a group.

- Voice notes use mono Ogg Opus at 48 kHz with voice-*.ogg names for recognition across clients. Releasing the button stages a draft, and only a separate send action publishes it.
- Switching accounts keeps the previous session available. Revoke a session only on explicit sign-out.

- Decode waveform peaks only for visible voice notes and cap the compressed audio cache to avoid fetching an entire conversation.

- Keep file names intact for downloads and accessibility. Only the displayed prefix may be truncated. Use local calendar days when showing relative dates.
- Count manual unread chats alongside unread messages in badges and sections, render a dot when `unread_count` is zero, and clear the manual marker on opening the chat.
- Pulse empty required bot creation fields in red instead of showing an error banner.
- Mirror the mobile foldable layout on desktop: category pill with sliding indicator in the sidebar, hidden search above categories (Ctrl+K or pull past the top), in-chat search icon to the left of the call button, two-pane layout inside the draggable floating settings window, the sidebar compose action opening a centered directory with back navigation for creating groups and bots, right-click chat context menu with labeled icons starting with Select for multi-select, and a paperclip toggling file and available group/bot options.
- Drive desktop UI animations and smooth scrolling via an on-demand 8ms async loop (`ensure_anim_loop` + `cx.notify()`) updating `ScrollHandle::set_offset` directly within `[-max_offset, 0]` (intercepting wheel events on inner children with `cx.stop_propagation()`); lock sidebar pull-to-search per gesture until idle plus cooldown and close open search on a fresh scroll in either direction; never apply `.top()`/`.left()` offsets to children inside `overflow_y_scroll()` containers (wrap scroll containers in outer `overflow_hidden()` clip divs so `ScrollHandle::max_offset` stays exact), and place the feed before painting. Follow the bottom or the saved message and pixel offset through delayed images and rich text without overriding wheel gestures, search or explicit navigation.
- Use Inter for chat content and Manrope for the category tabs and title bar. Region sizes and pane widths stay adjustable. Fixed Rose White and Rose Black take precedence over Material You and manual colors without overwriting either preference.
- Fit the sidebar to the window unless the user has dragged the divider. Retain the reading position during a drag and remember manual widths even at the legacy default. Keep full-width selected rows, a narrow accent stripe, separated category headings and a 46 px avatar at default scale. Keep the profile next to the chat when there is enough room, with typing, search and read receipts still available. Open the chat menu by secondary click. Keep the header phone icon white on a green circle.
- Fetch group avatars from the authenticated chat endpoint. Cache them for the current session only and keep them separate from user avatars.
- Align outgoing bubbles to the right and incoming bubbles to the left in every theme. Show message avatars only in groups. Give incoming light-theme bubbles a pale blue fill unless a custom color applies. Keep timestamps and read receipts inside the bubble. Keep date separators inside the message row to preserve one scroll anchor per message.
- Keep theme color labels aligned with mobile (`Accent`, `Messages`, `Replies`, `Attachments`) and apply `Attachments` to rounded embedded message widgets (files, voice notes, share cards, quotes, code, links, spoilers, bot cards, collapsible `<details>` blocks and default bot buttons); when Material You is enabled, auto-detect readable desktop wallpapers and show an Upload button via the native file portal (`rfd`) when the wallpaper cannot be read (such as inside Flatpak), persisting the extracted seed color.
- Render bot messages from top-level `title` (with extra bottom spacing before content), `body`, `image_file` (authenticated, prioritized over `image_url`), `image_url` (direct external request honoring the external images preference), and link-only `buttons` (`sign`, `url`) placed outside below the bubble (Telegram-style rounding for 1/2/>2 buttons, 2-per-row grid when >2); hide `BOT` badges in 1-on-1 chats; strip Markdown and hide `[spoiler]` contents in sidebar previews (configurable 1–4 lines, default 1, under Appearance); render Markdown plus `[spoiler]...[/spoiler]` and `[spoiler="Title"]...[/spoiler]` only (no raw HTML, `<details>`, `<spoiler>`, or `||...||`); prefer KDE Plasma wallpaper detection in KDE sessions (handling `images_dark`, package names, slideshows, and host CLI decoding for `.jxl` and other non-native formats with AppImage library paths cleaned).
- Provide a Notifications settings tab with an enable toggle (default on) and content mode (`Full text` default, `Sender`, `Hidden`), dispatching native desktop notifications over `org.freedesktop.Notifications` via `gdbus call` (with AppImage library paths cleaned) and suppressing them when the message is own, the chat is muted, or the active main window has that chat open.
- Provide independent incoming message sound settings under Sound: an enable toggle (default on), a dropdown of 10 synthesized sounds (each with a speaker preview button), and a volume slider that previews the selected sound once on release; play the sound for any incoming unmuted message (open chat, background chat, or inactive window) independently of desktop notifications.
- Render copyable single-line plain-text `[box]...[/box]` fields (copy button on the right, value shown in previews) and masked `[box]...[/hide]` fields (dots, eye toggle, and copy button copying the flattened raw value even when masked, shown as `Hidden` in previews and notifications): normalize newlines to spaces everywhere, center text vertically, fade overflowing edges softly before the buttons, allow horizontal wheel scrolling and partial read-only selection only when plain or revealed (closing the eye resets scroll and clears selection), and parse no Markdown inside; add a top-right copy icon on code blocks with brief checkmark feedback.
- Order chats inside their own category (`Groups`, `People`, `Bots`) without separate unread sections: show unmuted unread chats, then unmuted read chats, then all muted chats regardless of unread state. Sort each tier by descending `last_message_at`. Each category header displays its total unread count even when collapsed.
- Center-crop and Lanczos3-downscale all desktop avatars into 84px/168px mip pairs (`AvatarImage`) because GPUI `RenderImage` textures have no mipmaps and raw high-resolution avatars alias severely when drawn in small circles.
- Persist downloaded avatars (with TTL revalidation), chat image attachments, and external previews (only after external-image consent) in `XDG_CACHE_HOME/io.github.yrmuq.Seika` (`cache.rs`) with bounded bucket pruning so restarts and AppImage updates do not re-download media.
- Show local time or date in chat rows when the sidebar is at least 284 px wide, use compact unread badges (20 px minimum, `Badge` default 12) and 9 px dots, and trim leading spaces/tabs before the first character of sidebar message previews without altering newlines.
- Provide a categorized searchable composer emoji picker backed by the Renovate-tracked `emojis` crate (`emoji.rs`), excluding skin-tone variants and feline emojis matching `utaru-mobile`.

- Open settings directly in a separate window from My Account. Use a reversible scale and fade for both. Blur the main chat behind foreground settings outside calls. Keep the title in navigation only and start Appearance with the theme cards. Persist the settings navigation width independently of the contact pane.
- Keep the composer caret hidden on chat entry until a click or text input. Keep time next to a standalone title, truncating only its display.
- Show a single check on outgoing chat previews and two when all eligible peers have read the message. An older server may omit the outgoing flag. Only infer it from a matching loaded message.
- Use the bundled emoji font for text fallback and the picker even on systems without an emoji font.

## Compatibility Workarounds

- For E2EE screen sharing, use hardware H.264 or software VP9. WebRTC a6e4448 encrypts the AV1 OBU headers needed by the RTP packetizer. Re-enable encrypted AV1 only after an SDK upgrade passes a two-client decode test.
- Normalize H.264 Annex B start codes to four bytes before encryption. WebRTC rebuilds them at the receiver, so mixed lengths invalidate the authenticated header. Retain until both ends preserve the same bytes automatically.
