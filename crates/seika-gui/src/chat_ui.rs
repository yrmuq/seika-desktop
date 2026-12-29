use super::*;
use crate::{
    app::chat::{self, Popup},
    preview::Source,
};
use gpui::{Div, rgba};
use seika_core::models::ChatMessage;
use uuid::Uuid;

fn message_actions(
    msg: &ChatMessage,
    viewer: Option<Uuid>,
    chat: Option<&ChatSummary>,
) -> Vec<u32> {
    let mut actions = vec![290, 291];
    let Some(user) = viewer else { return actions };
    if msg.call_history.is_some() {
        return actions;
    }
    if msg.sender_user_id == Some(user) && msg.sender_bot_id.is_none() {
        if Utc::now() - msg.created_at < chrono::Duration::hours(3) {
            actions.push(292);
        }
        actions.push(89);
    } else if msg.sender_user_id.is_none()
        && let (Some(bot), Some(chat)) = (msg.sender_bot_id, chat)
        && chat.id == msg.chat_id
        && chat.kind == "direct"
        && chat.is_bot_dm
        && chat
            .bots
            .iter()
            .any(|b| b.bot_id == bot && b.owner_id == user)
    {
        actions.push(89);
    }
    actions
}

impl SeikaApp {
    pub(super) fn chat_popup(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let layer =
            div()
                .absolute()
                .inset_0()
                .when(self.menus.message.active().is_some(), |layer| {
                    layer
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|app, _, _, cx| {
                                app.menus.message.close();
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|app, _, _, cx| {
                                app.menus.message.close();
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        )
                });
        let mut menu = div()
            .occlude()
            .min_w(px(174.))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .shadow_lg()
            .p(px(5.))
            .rounded(px(11.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(px(pal.metrics.get(Metric::Menu)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let Some(popup) = self.menus.message.visible() else {
            return div();
        };
        let (position, id, actions) = match popup {
            Popup::Paste(pos) => (pos, Uuid::nil(), vec![289]),
            Popup::Message(pos, id) => {
                let Some(msg) = self.messages.iter().find(|m| m.id == id) else {
                    return div();
                };
                let viewer = self.session.as_ref().map(|s| s.user.id);
                let chat = self.chats.iter().find(|c| c.id == msg.chat_id);
                let actions = message_actions(msg, viewer, chat);
                (pos, id, actions)
            }
            Popup::Delete(id) => {
                let mut buttons = div().flex().justify_end().gap(px(10.));
                for code in [101, 89] {
                    buttons = buttons.child(
                        div()
                            .id(("confirm-msg", code as usize))
                            .rounded(px(8.))
                            .py(px(9.))
                            .px(px(15.))
                            .bg(if code == 89 {
                                pal.danger
                            } else {
                                pal.surface_alt
                            })
                            .text_color(if code == 89 {
                                on_fill(pal.danger)
                            } else {
                                pal.text
                            })
                            .cursor_pointer()
                            .child(self.i18n.t(code).to_owned())
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.menus.message.close();
                                if code == 89 {
                                    app.confirm_delete(id);
                                }
                                cx.notify();
                            })),
                    );
                }
                return layer
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_b(px(pal.window_radius))
                    .bg(pal.modal_backdrop.opacity(self.menus.message.reveal()))
                    .child(
                        self.menus.message.paint(
                            menu.relative()
                                .top(-self.menus.message.shift())
                                .p(px(20.))
                                .gap(px(18.))
                                .child(self.i18n.t(295).to_owned())
                                .child(buttons),
                        ),
                    );
            }
        };
        for code in actions {
            menu = menu.child(
                div()
                    .id(("chat-context", code as usize))
                    .py(px(8.))
                    .px(px(12.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_color(if code == 89 { pal.danger } else { pal.text })
                    .hover(|b| b.bg(pal.item_hover))
                    .child(self.i18n.t(code).to_owned())
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.menus.message.close();
                        match code {
                            289 => app.paste(cx),
                            290 | 292 => app.compose_for(id, code == 292),
                            291 => {
                                let selected = app.chat.selected().or_else(|| {
                                    app.messages.iter().find(|m| m.id == id).map(|m| {
                                        if m.body.is_empty() {
                                            chat::summary(m)
                                        } else {
                                            m.body.clone()
                                        }
                                    })
                                });
                                if let Some(text) = selected {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                }
                            }
                            89 => app.menus.message.show(Popup::Delete(id)),
                            _ => {}
                        }
                        cx.notify();
                        cx.stop_propagation();
                    })),
            );
        }
        layer.child(
            gpui::anchored()
                .position(position - point(px(0.), self.menus.message.shift()))
                .snap_to_window()
                .child(self.menus.message.paint(menu)),
        )
    }
    pub(super) fn chat_tail(
        &self,
        chat: &ChatSummary,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div()
            .relative()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .w_full()
            .rounded(px(16.))
            .border_1()
            .border_color(pal.border.blend(pal.muted.opacity(0.32)))
            .bg(
                if self.config.theme.is_rose() || self.effective_dark(self.last_system_dark) {
                    pal.surface_alt
                } else {
                    pal.surface
                },
            );
        if self.chat.away {
            let mut arrow = div()
                .id("jump-latest")
                .relative()
                .size(px(38.))
                .rounded_full()
                .shadow_md()
                .bg(pal.surface)
                .border_1()
                .border_color(pal.divider)
                .text_color(pal.text)
                .flex()
                .items_center()
                .justify_center()
                .aria_label(self.i18n.t(298).to_owned())
                .cursor_pointer()
                .occlude()
                .hover(|el| el.bg(pal.surface_alt))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|app, _, _, cx| {
                    app.fold.messages_bounce.reset();
                    app.chat.restore = false;
                    app.chat.animating = true;
                    app.ensure_anim_loop(cx);
                    cx.notify();
                }))
                .text_size(px(23.))
                .child("↓");
            if chat.unread_count > 0 {
                arrow = arrow.child(
                    div()
                        .absolute()
                        .top(px(-14.))
                        .rounded_full()
                        .bg(pal.accent)
                        .text_color(pal.accent_text)
                        .text_size(px(pal.metrics.get(Metric::Badge)))
                        .px(px(5.))
                        .child(chat.unread_count.to_string()),
                );
            }
            panel = panel.child(
                div()
                    .absolute()
                    .bottom_full()
                    .w_full()
                    .flex()
                    .justify_center()
                    .pb(px(10.))
                    .child(arrow),
            );
        }
        let draft = &self.chat.draft;
        if let Some(id) = draft.edit.or(draft.reply) {
            let mut text = div()
                .flex_1()
                .min_w_0()
                .pl(px(10.))
                .border_l_2()
                .border_color(pal.accent);
            if draft.edit.is_some() {
                text = text.child(self.i18n.t(296).to_owned());
            } else if let Some(msg) = self.messages.iter().find(|m| m.id == id) {
                text = text
                    .child(
                        div()
                            .text_color(pal.tint)
                            .truncate()
                            .child(msg.sender_name.clone().unwrap_or_default()),
                    )
                    .child(div().truncate().child(chat::summary(msg)));
            } else {
                text = text.child(self.i18n.t(294).to_owned());
            }
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(8.))
                    .text_size(px(pal.metrics.get(Metric::Preview)))
                    .child(text)
                    .child(
                        div()
                            .id("cancel-context")
                            .cursor_pointer()
                            .text_size(px(22.))
                            .child("×")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.cancel_context();
                                cx.notify();
                            })),
                    ),
            );
        }
        if !draft.files.is_empty() || !draft.shares.is_empty() {
            let files = draft
                .files
                .iter()
                .map(|f| f.details(&self.chat.dir))
                .collect::<Vec<_>>();
            let mut tray = div()
                .id("draft-files")
                .overflow_x_scroll()
                .flex()
                .px(px(14.))
                .py(px(10.))
                .gap(px(10.));
            for (i, share) in draft.shares.iter().enumerate() {
                let is_bot = share.kind == "bot";
                let label = if share.name.is_empty() {
                    self.i18n.t(if is_bot { 81 } else { 80 }).to_owned()
                } else {
                    share.name.clone()
                };
                let kind_label = self.i18n.t(if is_bot { 81 } else { 80 }).to_owned();
                tray = tray.child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .h(px(62.))
                        .pl(px(10.))
                        .pr(px(34.))
                        .rounded(px(12.))
                        .bg(pal.surface_alt)
                        .border_1()
                        .border_color(pal.border)
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(render_avatar_circle(&label, 34., false, is_bot, pal))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .max_w(px(160.))
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::People)))
                                        .text_color(pal.text)
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .text_size(px(pal.metrics.get(Metric::Bytes)))
                                        .text_color(pal.muted)
                                        .child(kind_label),
                                ),
                        )
                        .child(
                            div()
                                .id(("remove-share", i))
                                .absolute()
                                .right(px(6.))
                                .top(px(6.))
                                .size(px(21.))
                                .rounded_full()
                                .aria_label(self.i18n.t(305).to_owned())
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(pal.danger)
                                .text_color(on_fill(pal.danger))
                                .cursor_pointer()
                                .text_size(px(18.))
                                .child("×")
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.remove_share(i);
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        ),
                );
            }
            for (i, (name, bytes, source)) in files.iter().enumerate() {
                let mut card = div()
                    .relative()
                    .flex_shrink_0()
                    .min_h(px(88.))
                    .rounded(px(10.))
                    .bg(pal.surface_alt)
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden();
                if cfg!(feature = "livekit-rtc") && crate::app::voice::is_voice(name) {
                    card = card.w(px(236.)).child(self.voice_player(
                        draft.files[i].clone(),
                        pal.text,
                        pal,
                        cx,
                    ));
                } else if let Some(key) = source.clone()
                    && let Some((image, ..)) = self.image_ready(key.clone())
                {
                    card = card.child(
                        div()
                            .id(("draft-photo", i))
                            .w(px(112.))
                            .h(px(88.))
                            .cursor_pointer()
                            .child(
                                img(image)
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .object_fit(ObjectFit::Cover),
                            )
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let items = app
                                    .chat
                                    .draft
                                    .files
                                    .iter()
                                    .filter_map(|f| f.details(&app.chat.dir).2)
                                    .collect();
                                app.open_photos(items, key.clone());
                                cx.notify();
                            })),
                    );
                } else {
                    card = card
                        .w(px(152.))
                        .p(px(8.))
                        .flex_col()
                        .gap(px(3.))
                        .text_size(px(pal.metrics.get(Metric::Filename)))
                        .child(render_file_icon(false, pal.text))
                        .child(filename_label(name).w_full())
                        .child(div().text_color(pal.muted).child(format_bytes(*bytes)));
                }
                tray = tray.child(
                    card.child(
                        div()
                            .id(("remove-file", i))
                            .absolute()
                            .right(px(4.))
                            .top(px(4.))
                            .size(px(21.))
                            .rounded_full()
                            .aria_label(self.i18n.t(305).to_owned())
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(0xd83345))
                            .text_color(rgb(0xffffff))
                            .cursor_pointer()
                            .text_size(px(18.))
                            .child("×")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.remove_file(i);
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    ),
                );
            }
            panel = panel.child(tray);
        }
        div()
            .w_full()
            .flex()
            .flex_shrink_0()
            .justify_center()
            .pb(px(if self.chat_width() < 600. { 13. } else { 23. }))
            .child(
                div()
                    .w_full()
                    .max_w(px(FEED_WIDTH))
                    .px(px(self.feed_padding()))
                    .child(panel.child(self.render_composer(pal, cx))),
            )
    }
    pub(super) fn photo_tile(
        &self,
        att: &seika_core::models::MessageAttachment,
        token: String,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let key = Source::File(att.id);
        let Some((image, width, height)) = self.image_ready(key.clone()) else {
            return if self.image_loading(&key) {
                self.reserved_preview(&key, true)
            } else {
                None
            };
        };
        let (width, height, fit) = self.preview_frame(width, height);
        let attachment = att.clone();
        let pending = self.downloading(att.id);
        let download = div()
            .id(SharedString::from(format!("save-{token}")))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .rounded(px(7.))
            .bg(rgba(0x12141ac9))
            .hover(|b| b.bg(rgba(0x101116ef)))
            .absolute()
            .bottom(px(7.))
            .right(px(7.))
            .px(px(8.))
            .py(px(4.))
            .text_color(rgb(0xffffff))
            .text_size(px(pal.metrics.get(Metric::Bytes)))
            .child(format_bytes(att.size_bytes))
            .when(pending, |el| el.child("…"))
            .when(!pending, |el| {
                el.child(render_file_icon(true, rgb(0xffffff)))
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                app.save_attachment(&attachment);
                cx.stop_propagation();
                cx.notify();
            }));
        Some(
            div()
                .relative()
                .rounded(px(14.))
                .overflow_hidden()
                .w(px(width.max(126.)))
                .max_w_full()
                .max_h(px(height.max(56.)))
                .aspect_ratio(width.max(126.) / height.max(56.))
                .child(
                    div()
                        .id(SharedString::from(token))
                        .size_full()
                        .cursor_pointer()
                        .child(
                            img(image)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .rounded(px(14.))
                                .object_fit(fit),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let items = app
                                .messages
                                .iter()
                                .flat_map(|m| &m.attachments)
                                .filter(|file| {
                                    file.content_type.starts_with("image/")
                                        || chat::is_photo(&file.filename)
                                })
                                .map(|file| Source::File(file.id))
                                .collect();
                            app.open_photos(items, key.clone());
                            cx.notify();
                        })),
                )
                .child(download),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_bot_owner_in_own_direct_chat_can_delete_but_not_edit_bot_posts() {
        let (owner, bot, dm) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let mut chat: ChatSummary = serde_json::from_value(json!({
            "id": dm, "kind": "direct", "governance_mode": "direct", "is_bot_dm": true,
            "bots": [{"bot_id": bot, "owner_id": owner, "name": "Weather"}]
        }))
        .unwrap();
        let mut msg: ChatMessage = serde_json::from_value(json!({
            "id": Uuid::now_v7(), "chat_id": dm, "sender_bot_id": bot, "created_at": Utc::now()
        }))
        .unwrap();
        assert_eq!(
            message_actions(&msg, Some(owner), Some(&chat)),
            [290, 291, 89]
        );
        assert_eq!(
            message_actions(&msg, Some(Uuid::now_v7()), Some(&chat)),
            [290, 291]
        );
        assert_eq!(message_actions(&msg, None, Some(&chat)), [290, 291]);
        assert_eq!(message_actions(&msg, Some(owner), None), [290, 291]);
        chat.kind = "group".into();
        assert_eq!(message_actions(&msg, Some(owner), Some(&chat)), [290, 291]);
        chat.kind = "direct".into();
        msg.sender_bot_id = Some(Uuid::now_v7());
        assert_eq!(message_actions(&msg, Some(owner), Some(&chat)), [290, 291]);
        msg.sender_bot_id = None;
        msg.sender_user_id = Some(owner);
        assert_eq!(
            message_actions(&msg, Some(owner), Some(&chat)),
            [290, 291, 292, 89]
        );
        msg.created_at -= chrono::Duration::hours(4);
        assert_eq!(
            message_actions(&msg, Some(owner), Some(&chat)),
            [290, 291, 89]
        );
    }
}
