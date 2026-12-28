use super::*;
use crate::workspace::render_avatar_circle;
use gpui::{TitlebarOptions, WeakEntity, WindowBounds, WindowOptions};
use seika_media::rtc::CallParticipantInfo;

struct CallWindow {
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

fn current_speaker<'a>(previous: Option<&str>, snap: &'a CallSnapshot) -> Option<&'a str> {
    let speaking = |p: &&CallParticipantInfo| p.is_speaking && !p.mic_muted;
    let local = snap.local_speaking && snap.mic_enabled;
    if local && previous == Some("local") {
        return Some("local");
    }
    let mut peers = snap.participants.iter().filter(speaking);
    peers
        .clone()
        .find(|p| Some(p.identity.as_str()) == previous)
        .or_else(|| peers.next())
        .map(|p| p.identity.as_str())
        .or(local.then_some("local"))
}

impl SeikaApp {
    pub(super) fn update_speaker(&mut self, snap: &CallSnapshot) {
        let next = current_speaker(self.phone.speaker.as_deref(), snap);
        if next != self.phone.speaker.as_deref() {
            self.phone.speaker = next.map(str::to_owned);
        }
    }

    fn panel_size(&self) -> gpui::Size<Pixels> {
        let extra = if self.phone.panel_focused
            && (self.hardware.menu.is_some() || self.call_popover.is_some())
        {
            232.
        } else {
            0.
        };
        let width: f32 = if self.call_snapshot.screen_sharing {
            534.
        } else {
            358.
        };
        let width = self
            .display_bounds
            .map_or(width, |d| width.min(f32::from(d.size.width)));
        let rows = if self.call_snapshot.screen_sharing && width < 505. {
            1.
        } else {
            0.
        };
        size(px(width), px(122. + 44. * rows + extra))
    }

    pub(super) fn open_call_window(&self, cx: &mut Context<Self>) {
        let Some(connection) = self.phone.connection else {
            return;
        };
        let owner = cx.weak_entity();
        let requested = self.panel_size();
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
        let icon = image::load_from_memory_with_format(APP_ICON_PNG, image::ImageFormat::Png)
            .ok()
            .map(|img| Arc::new(img.to_rgba8()));
        let opening = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(format!("{} Call", seika_core::APP_NAME).into()),
                    ..Default::default()
                }),
                app_id: Some(format!("{}.Call", seika_core::APP_ID)),
                focus: false,
                is_resizable: false,
                icon,
                ..Default::default()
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
        self.call_popover = None;
        self.hardware.menu = None;
        self.hardware.hold = None;
        self.stop_hold = None;
        self.dragging_slider = None;
    }

    fn speaker_header(&self, chat: Option<&ChatSummary>, pal: Palette) -> impl IntoElement {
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
                Some(avatar) => img(avatar.for_size(34.))
                    .size(px(34.))
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
                None => render_avatar_circle(&name, 34., false, false, pal).into_any_element(),
            };
            (name, image)
        } else if let Some(chat) = chat {
            let name = self.chat_display_title(chat);
            let image = self.chat_avatar(chat, &name, 34., false, pal);
            (name, image)
        } else {
            let name = self.i18n.t(244).to_string();
            let image = render_avatar_circle(&name, 34., false, false, pal).into_any_element();
            (name, image)
        };
        let seconds = self.phone.joined.map_or(0, |time| time.elapsed().as_secs());
        div()
            .flex()
            .w_full()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(40.))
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
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(pal.surface_alt)
                    .px(px(11.))
                    .py(px(5.))
                    .text_size(px(14.))
                    .child(div().size(px(7.)).rounded_full().bg(pal.success))
                    .child(elapsed(seconds)),
            )
    }
}

impl Render for CallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_draw = Instant::now();
        let Ok(Some(panel)) = self.owner.update(cx, |app, cx| {
            let call = app.active_call.as_ref()?;
            if app.phone.connection != Some(self.connection) {
                return None;
            }
            let requested = app.panel_size();
            if requested != self.requested {
                self.requested = requested;
                window.resize(requested);
            }
            let chat = app.chats.iter().find(|c| c.id == call.chat_id);
            let pal = app.resolve_palette(app.last_system_dark);
            Some(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .p(px(14.))
                    .gap(px(14.))
                    .bg(pal.surface)
                    .text_color(pal.text)
                    .font_family("Inter")
                    .text_size(px(15.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, _, cx| {
                            app.hardware.menu = None;
                            app.call_popover = None;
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
                    .child(app.speaker_header(chat, pal))
                    .child(app.call_controls(chat, true, pal, cx))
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
                    output_muted: false,
                })
                .into(),
            ..Default::default()
        }
    }

    #[test]
    fn keeps_an_active_speaker_and_skips_muted_participants() {
        let mut call = ongoing_call();
        assert_eq!(current_speaker(Some("b"), &call), Some("b"));
        call.participants[1].mic_muted = true;
        assert_eq!(current_speaker(Some("b"), &call), Some("a"));
        call.participants[0].is_speaking = false;
        call.local_speaking = true;
        assert_eq!(current_speaker(Some("a"), &call), Some("local"));
        call.mic_enabled = false;
        assert_eq!(current_speaker(Some("local"), &call), None);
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
