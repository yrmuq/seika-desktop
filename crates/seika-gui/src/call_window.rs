use super::*;
use crate::workspace::render_avatar_circle;
use gpui::{WeakEntity, WindowBounds, WindowOptions};
use seika_media::rtc::{CallParticipantInfo, VoiceLevel};

pub(crate) const BUTTON: f32 = 30.;
pub(crate) const TOOLBAR: f32 = BUTTON + 6.;
pub(crate) const HANGUP: f32 = 56.;
pub(crate) const GAP: f32 = 8.;
pub(crate) const KEY_GAP: f32 = 4.;
pub(crate) const PILL_INSET: f32 = 6.;
pub(crate) const ICON_SCALE: f32 = 0.8;
pub(crate) const PRESET_HEIGHT: f32 = 28.;
const SIDE: f32 = 12.;
const HEADER: f32 = 36.;

fn panel_content(keys: usize, available: f32, extra: f32) -> gpui::Size<Pixels> {
    let width = available.min(if keys <= 4 { 288. } else { 320. });
    let group_width = width - 2. * SIDE - HANGUP - GAP - 2. * PILL_INSET;
    let per_row = ((group_width + KEY_GAP) / (BUTTON + KEY_GAP))
        .floor()
        .max(1.) as usize;
    let wrapped = keys.saturating_sub(1) / per_row;
    let height = 10. + HEADER + 10. + TOOLBAR + 12. + wrapped as f32 * (BUTTON + KEY_GAP);
    size(px(width), px(height + extra))
}

struct CallWindow {
    frame: titlebar::WindowFrame,
    owner: WeakEntity<SeikaApp>,
    connection: Uuid,
    requested: gpui::Size<Pixels>,
    last_draw: Instant,
}

fn elapsed(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes < 60 {
        format!("{minutes:02}:{:02}", seconds % 60)
    } else {
        format!(
            "{:02}:{:02}:{:02}",
            minutes / 60,
            minutes % 60,
            seconds % 60
        )
    }
}

fn current_speaker<'a>(
    previous: Option<&str>,
    snap: &'a CallSnapshot,
) -> Option<(&'a str, Option<VoiceLevel>)> {
    let speaking = |p: &&CallParticipantInfo| p.is_speaking && !p.mic_muted;
    let local =
        (snap.local_speaking && snap.mic_enabled).then_some(("local", snap.local_voice_level));
    if local.is_some() && previous == Some("local") {
        return local;
    }
    let mut peers = snap.participants.iter().filter(speaking);
    peers
        .clone()
        .find(|p| Some(p.identity.as_str()) == previous)
        .or_else(|| peers.next())
        .map(|p| (p.identity.as_str(), p.voice_level))
        .or(local)
}

#[derive(Default)]
pub(super) struct VoiceWave {
    levels: [f32; 4],
    last: Option<Instant>,
}

impl VoiceWave {
    fn update(&mut self, sample: Option<VoiceLevel>, now: Instant) {
        let dt = self
            .last
            .replace(now)
            .map_or(0.016, |last| now.duration_since(last).as_secs_f32());
        let target = sample
            .filter(|s| now.duration_since(s.measured) < Duration::from_millis(100))
            .map_or(0., |s| ((s.rms - 0.01) / 0.34).clamp(0., 1.).sqrt());
        // Outer pairs respond a little later than the centre. All four follow the same voice.
        for (i, level) in self.levels.iter_mut().enumerate() {
            let time = if target > *level { 0.020 } else { 0.070 } + i as f32 * 0.010;
            *level += (target - *level) * (1. - (-dt / time).exp());
        }
    }

    fn heights(&self) -> [f32; 7] {
        let [centre, inner, middle, outer] = self.levels;
        [
            outer * 4.,
            middle * 7.,
            inner * 10.,
            centre * 12.,
            inner * 10.,
            middle * 7.,
            outer * 4.,
        ]
        .map(|h| 3. + h)
    }
}

impl CallUi {
    pub(super) fn update_speaker(&mut self, snap: &CallSnapshot) {
        let (next, level) = current_speaker(self.speaker.as_deref(), snap).unzip();
        if next != self.speaker.as_deref() {
            self.speaker = next.map(str::to_owned);
            self.wave = VoiceWave::default();
        }
        if let Some(sample) = level {
            self.wave.update(sample, Instant::now());
        }
    }
}

impl SeikaApp {
    // The local stream settings occupy a separate row below the button group.
    pub(crate) fn panel_presets_height(&self) -> f32 {
        if self.call_snapshot.screen_sharing {
            PRESET_HEIGHT + GAP
        } else {
            0.
        }
    }

    fn panel_size(&self, client: bool) -> gpui::Size<Pixels> {
        let extra = if self.phone.panel_focused
            && (self.menus.devices.visible().is_some()
                || matches!(
                    self.menus.call.visible(),
                    Some(CallPopover::Resolution | CallPopover::Fps)
                )) {
            232.
        } else {
            0.
        };
        let keys = 3
            + usize::from(self.hardware.has_camera())
            + 2 * usize::from(self.stop_target().is_some())
            + usize::from(
                self.redial_target(
                    self.active_call
                        .as_ref()
                        .and_then(|call| self.chats.iter().find(|c| c.id == call.chat_id)),
                )
                .is_some(),
            );
        let frame = titlebar::panel_size(size(px(0.), px(0.)), client);
        let available = self.display_bounds.map_or(f32::INFINITY, |area| {
            f32::from(area.size.width - frame.width).max(0.)
        });
        let content = panel_content(keys, available, self.panel_presets_height() + extra);
        let mut requested = titlebar::panel_size(content, client);
        if let Some(display) = self.display_bounds {
            requested.width = requested.width.min(display.size.width);
            requested.height = requested.height.min(display.size.height);
        }
        requested
    }

    pub(super) fn open_call_window(&self, cx: &mut Context<Self>) {
        let Some(connection) = self.phone.connection else {
            return;
        };
        let owner = cx.weak_entity();
        let frame = titlebar::WindowFrame::new(titlebar::FrameStyle::Call);
        let requested = self.panel_size(self.frame.client);
        let bounds = self
            .display_bounds
            .map(|area| {
                let origin = point(
                    (area.right() - requested.width - px(18.)).max(area.left()),
                    (area.top() + px(18.))
                        .min(area.bottom() - requested.height)
                        .max(area.top()),
                );
                Bounds::new(origin, requested)
            })
            .unwrap_or_else(|| Bounds::centered(None, requested, cx));
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: false,
                is_resizable: false,
                ..frame.options()
            },
            move |window, cx| {
                cx.new(|cx: &mut Context<CallWindow>| {
                    if let Some(app) = owner.upgrade() {
                        cx.observe(&app, |view, app, cx| {
                            let app = app.read(cx);
                            // The timer and controls don't need to follow every video frame.
                            if app.phone.connection != Some(view.connection)
                                || app.phone.panel_focused
                                || app.video_tiles.is_empty()
                                || view.last_draw.elapsed() >= Duration::from_millis(80)
                            {
                                cx.notify();
                            }
                        })
                        .detach();
                        cx.observe_release(&app, |_, _, cx| cx.notify()).detach();
                    }
                    cx.observe_window_activation(window, |view, window, cx| {
                        // A resize issued while minimized may have been ignored.
                        if window.is_window_active() && window.viewport_size() != view.requested {
                            view.requested = size(px(0.), px(0.));
                        }
                        let _ = view.owner.update(cx, |app, cx| {
                            if app.phone.connection == Some(view.connection) {
                                app.set_panel_focus(window.is_window_active());
                                cx.notify();
                            }
                        });
                        cx.notify();
                    })
                    .detach();
                    cx.on_release(|view, cx| {
                        let _ = view.owner.update(cx, |app, cx| {
                            if app.phone.connection == Some(view.connection) {
                                app.set_panel_focus(false);
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    cx.spawn(async move |view, cx| {
                        loop {
                            cx.background_executor().timer(Duration::from_secs(1)).await;
                            if view.update(cx, |_, cx| cx.notify()).is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    CallWindow {
                        frame,
                        owner,
                        connection,
                        requested,
                        last_draw: Instant::now(),
                    }
                })
            },
        );
        cx.spawn(async move |owner, cx| {
            if opening.await.is_err() {
                let _ = owner.update(cx, |app, cx| {
                    if app.phone.connection == Some(connection) {
                        app.error_banner = Some(format!("[SEIKA-DESK-4013] {}", app.i18n.t(459)));
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn set_panel_focus(&mut self, active: bool) {
        if self.phone.panel_focused == active {
            return;
        }
        self.phone.panel_focused = active;
        // An outgoing popup belongs to the old window, not the newly focused one.
        self.menus.call.clear();
        self.menus.devices.clear();
        self.hardware.hold = None;
        self.stop_hold = None;
        self.dragging_slider = None;
    }

    fn inline_panel_volume(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.phone.panel_focused {
            return None;
        }
        let (kind, level, label) = match self.menus.call.visible()? {
            CallPopover::Volume => (
                SliderKind::CallVolume,
                self.audio.call_volume_percent.min(200),
                401,
            ),
            CallPopover::StreamVolume(id) => (
                SliderKind::StreamVolume(id),
                self.stream_volumes.get(&id.to_string()),
                402,
            ),
            _ => return None,
        };
        Some(
            gpui::deferred(
                div()
                    .id("panel-volume")
                    .relative()
                    .top(self.menus.call.shift())
                    .map(|slider| self.menus.call.paint(slider))
                    .aria_label(format!("{} {level}%", self.i18n.t(label)))
                    // Let the panel receive moves and releases while dragging over the rail.
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded_full()
                    .bg(pal.surface_alt)
                    .text_size(px(13.))
                    .h(px(HEADER))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().min_w_0().flex_1().child(self.horizontal_rail(
                        "panel-volume-rail",
                        kind,
                        f32::from(level) / 200.,
                        pal,
                        cx,
                    )))
                    .child(div().w(px(40.)).flex_shrink_0().child(format!("{level}%"))),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    fn speaker_header(
        &self,
        chat: Option<&ChatSummary>,
        pal: Palette,
        client: bool,
    ) -> impl IntoElement {
        let speaker = self.phone.speaker.as_deref();
        let peer = self
            .call_snapshot
            .participants
            .iter()
            .find(|p| Some(p.identity.as_str()) == speaker);
        let speaker_face = if speaker == Some("local") {
            self.session
                .as_ref()
                .map(|s| (s.user.display_name.clone(), self.my_avatar_image.as_ref()))
        } else {
            peer.map(|p| {
                (
                    p.name.clone(),
                    p.identity
                        .parse()
                        .ok()
                        .and_then(|id: Uuid| self.activity.avatars.get(&id)),
                )
            })
        };
        let (name, face) = if let Some((name, face)) = speaker_face {
            let image = match face {
                Some(avatar) => img(avatar.for_size(30.))
                    .size(px(30.))
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => render_avatar_circle(&name, 30., false, false, pal).into_any_element(),
            };
            (name, image)
        } else if let Some(chat) = chat {
            let name = self.chat_display_title(chat);
            let image = self.chat_avatar(chat, &name, 30., None, pal);
            (name, image)
        } else {
            let name = self.i18n.t(244).to_string();
            let image = render_avatar_circle(&name, 30., false, false, pal).into_any_element();
            (name, image)
        };
        let seconds = self.phone.joined.map_or(0, |time| time.elapsed().as_secs());
        div()
            .flex()
            .w_full()
            .items_center()
            .gap(px(8.))
            .flex_shrink_0()
            .when(client, |d| d.pr(px(54.)))
            .child(
                div()
                    .size(px(HEADER))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_2()
                    .border_color(if speaker.is_some() {
                        pal.success
                    } else {
                        pal.border
                    })
                    .child(face),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(12.))
                            .line_height(px(15.))
                            .text_color(pal.muted)
                            .child(div().flex().items_center().gap(px(2.)).children(
                                self.phone.wave.heights().map(|h| {
                                    div().rounded_full().w(px(2.)).h(px(h)).bg(
                                        if speaker.is_some() {
                                            pal.success
                                        } else {
                                            pal.muted
                                        },
                                    )
                                }),
                            ))
                            .child(elapsed(seconds)),
                    ),
            )
    }
}

impl Render for CallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_draw = Instant::now();
        self.frame.prepare(window, cx);
        let Ok(Some(panel)) = self.owner.update(cx, |app, cx| {
            if app.menus.animating() {
                app.ensure_anim_loop(cx);
            }
            let call = app.active_call.as_ref()?;
            if app.phone.connection != Some(self.connection) {
                return None;
            }
            let requested = app.panel_size(self.frame.client);
            if !window.is_maximized() && !window.is_fullscreen() && requested != self.requested {
                self.requested = requested;
                window.resize(requested);
            }
            let chat = app.chats.iter().find(|c| c.id == call.chat_id);
            let mut pal = app.resolve_palette(app.last_system_dark);
            pal.window_radius = titlebar::window_radius(window);
            let client = titlebar::client_frame(window).is_some();
            let header = if let Some(slider) = app.inline_panel_volume(pal, cx) {
                div()
                    .h(px(HEADER))
                    .flex_shrink_0()
                    .when(client, |d| d.pr(px(54.)))
                    .child(slider)
                    .into_any_element()
            } else {
                if app.phone.speaker.is_some() {
                    window.request_animation_frame();
                }
                app.speaker_header(chat, pal, client).into_any_element()
            };
            let panel = div()
                .size_full()
                .rounded(px(pal.window_radius))
                .flex()
                .flex_col()
                .px(px(SIDE))
                .pt(px(10.))
                .pb(px(12.))
                .gap(px(10.))
                .bg(pal.surface)
                .text_color(pal.text)
                .font_family("Inter")
                .text_size(px(15.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.menus.devices.close();
                        app.menus.call.close();
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|app, ev: &MouseMoveEvent, _, cx| {
                    if let Some(kind) = app.dragging_slider
                        && app.phone.panel_focused
                    {
                        if ev.pressed_button == Some(MouseButton::Left) {
                            app.update_slider_from_pos(kind, ev.position);
                        } else {
                            app.dragging_slider = None;
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|app, ev: &MouseUpEvent, _, cx| {
                        if let Some(kind) = app.dragging_slider.take() {
                            app.update_slider_from_pos(kind, ev.position);
                            let _ = app.config.save();
                            cx.notify();
                        }
                    }),
                )
                .child(header)
                .child(app.call_controls(chat, true, pal, cx));
            Some(
                self.frame
                    .wrap(div().size_full(), panel, app, pal, window)
                    .into_any_element(),
            )
        }) else {
            window.remove_window();
            return div().into_any_element();
        };
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_counts_from_join_and_preserves_hours() {
        assert_eq!(elapsed(0), "00:00");
        assert_eq!(elapsed(3599), "59:59");
        assert_eq!(elapsed(3601), "01:00:01");
    }

    #[test]
    fn compact_call_fits_camera_and_stream_controls_in_one_row() {
        for keys in [3, 4] {
            assert_eq!(panel_content(keys, 900., 0.), size(px(288.), px(104.)));
        }
        for keys in [5, 6] {
            assert_eq!(panel_content(keys, 900., 0.), size(px(320.), px(104.)));
        }
    }

    #[test]
    fn narrow_panel_reserves_space_for_wrapped_controls_and_presets() {
        let presets = PRESET_HEIGHT + GAP;
        assert_eq!(panel_content(6, 280., presets), size(px(280.), px(174.)));
        assert_eq!(panel_content(6, 320., presets), size(px(320.), px(140.)));
    }

    #[test]
    fn wave_tracks_loudness_symmetrically_and_releases_stale_audio() {
        let mut wave = VoiceWave::default();
        let now = Instant::now();
        assert_eq!(wave.heights(), [3.; 7]);
        let sample = |rms| Some(VoiceLevel { measured: now, rms });
        wave.update(sample(0.04), now);
        let quiet = wave.heights();
        wave.update(sample(0.32), now + Duration::from_millis(48));
        let loud = wave.heights();
        for i in 0..4 {
            assert_eq!(loud[i], loud[6 - i]);
            assert!(loud[i] > quiet[i] && loud[i] <= 15.);
        }
        assert!(loud[..4].windows(2).all(|pair| pair[0] < pair[1]));
        wave.update(sample(0.), now + Duration::from_millis(64));
        let fading = wave.heights()[3];
        assert!(fading > quiet[3] && fading < loud[3]);
        wave.update(sample(0.32), now + Duration::from_secs(1));
        assert!(wave.heights().iter().all(|&h| h < 3.01));
    }

    fn ongoing_call() -> CallSnapshot {
        CallSnapshot {
            connected: true,
            participants: ["a", "b"]
                .map(|id| CallParticipantInfo {
                    identity: id.into(),
                    name: id.into(),
                    has_audio: true,
                    has_video: false,
                    has_screen: false,
                    mic_muted: false,
                    is_speaking: true,
                    voice_level: None,
                    output_muted: false,
                })
                .into(),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_an_active_speaker_and_skips_muted_participants() {
        let mut call = ongoing_call();
        let mut phone = CallUi {
            speaker: Some("b".into()),
            ..Default::default()
        };
        call.participants[1].voice_level = Some(VoiceLevel {
            measured: Instant::now(),
            rms: 0.3,
        });
        phone.update_speaker(&call);
        assert_eq!(phone.speaker.as_deref(), Some("b"));
        assert!(phone.wave.heights()[3] > 3.);
        call.participants[1].mic_muted = true;
        phone.update_speaker(&call);
        assert_eq!(phone.speaker.as_deref(), Some("a"));
        assert_eq!(phone.wave.heights(), [3.; 7]);
        call.participants[0].is_speaking = false;
        call.local_speaking = true;
        call.local_voice_level = Some(VoiceLevel {
            measured: Instant::now(),
            rms: 0.2,
        });
        phone.update_speaker(&call);
        assert_eq!(phone.speaker.as_deref(), Some("local"));
        assert!(phone.wave.heights()[3] > 3.);
        call.mic_enabled = false;
        phone.update_speaker(&call);
        assert_eq!(phone.speaker, None);
        assert_eq!(phone.wave.heights(), [3.; 7]);
    }

    #[test]
    fn share_sounds_follow_each_publisher_and_ignore_local_hiding() {
        let before = ongoing_call();
        let mut call = before.clone();
        call.participants[0].has_screen = true;
        assert_eq!(share_changes(&before, &call), (true, false));
        let active = call.clone();
        call.hidden_screen_senders.push("a".into());
        assert_eq!(share_changes(&active, &call), (false, false));
        call.participants[0].has_screen = false;
        assert_eq!(share_changes(&active, &call), (false, true));
        call.participants[1].has_screen = true;
        assert_eq!(share_changes(&active, &call), (true, true));
        call.connected = false;
        assert_eq!(share_changes(&active, &call), (false, false));
        let mut local = before.clone();
        local.screen_sharing = true;
        assert_eq!(share_changes(&before, &local), (true, false));
        assert_eq!(share_changes(&local, &before), (false, true));
    }
}
