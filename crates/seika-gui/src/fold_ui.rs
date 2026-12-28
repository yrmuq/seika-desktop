use super::*;
use crate::app::chat::DraftShare;
use crate::app::motion::{CreatePane, SearchAction};
use gpui::{Div, ScrollDelta, ScrollEvent, rgba};
use seika_core::models::ShareCard;
use uuid::Uuid;

impl SeikaApp {
    pub(crate) fn open_chat_search(&mut self) {
        self.search_open = true;
        self.fold.search_h.target = 1.0;
        self.select_field_end(ActiveField::ChatSearch);
    }

    pub(crate) fn close_chat_search(&mut self) {
        self.search_open = false;
        self.fold.search_h.target = 0.0;
        self.chat_search.clear();
        if self.active_field == ActiveField::ChatSearch {
            self.active_field = ActiveField::None;
        }
    }

    pub(crate) fn toggle_message_search(&mut self) {
        if self.fold.message_search_open {
            self.close_message_search();
        } else {
            self.fold.message_search_open = true;
            self.fold.msg_search_h.target = 1.0;
            self.select_field_end(ActiveField::MessageSearch);
        }
    }

    pub(crate) fn close_message_search(&mut self) {
        self.fold.message_search_open = false;
        self.fold.msg_search_h.target = 0.0;
        self.fold.message_search.clear();
        if self.active_field == ActiveField::MessageSearch {
            self.active_field = ActiveField::None;
        }
    }

    pub(crate) fn open_directory(&mut self) {
        self.plus_menu_open = false;
        self.fold.selected_chats.clear();
        self.fold.chat_context_menu = None;
        self.fold.directory_open = true;
        self.fold.directory_search.clear();
        self.fold.search_pull.reset();
        self.fold.dir_pill.snap(self.fold.directory_tab as f32);
        self.fold.dir_x.snap(0.0);
        self.fold.directory_bounce.reset();
        self.refresh_directory();
    }

    pub(crate) fn close_directory(&mut self) {
        self.fold.directory_open = false;
        self.fold.directory_search.clear();
        self.fold.right_create = None;
        if self.active_field == ActiveField::DirectorySearch {
            self.active_field = ActiveField::None;
        }
    }

    pub(crate) fn refresh_directory(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.directory_generation += 1;
        let generation = self.directory_generation;
        self.background(async move {
            let (users, groups, bots) = tokio::join!(
                client.list_users(""),
                client.discover_groups(""),
                client.list_bots_query("", true)
            );
            move |app: &mut Self| {
                if generation != app.directory_generation {
                    return;
                }
                if let Ok(users) = users {
                    app.users = users
                }
                if let Ok(groups) = groups {
                    app.fold.discover_groups = groups
                }
                if let Ok(bots) = bots {
                    app.fold.discover_bots = bots
                }
            }
        });
    }

    pub(crate) fn open_right_create_group(&mut self) {
        self.new_group_name.clear();
        self.new_group_mode = "owner".to_string();
        self.fold.new_group_private = true;
        self.fold.new_group_members.clear();
        self.fold.new_group_bots.clear();
        self.fold.group_member_search.clear();
        self.fold.right_create = Some(CreatePane::Group);
        self.refresh_directory();
        self.select_field_end(ActiveField::GroupName);
    }

    pub(crate) fn open_right_create_bot(&mut self) {
        self.last_created_bot_token = None;
        self.last_created_bot_webhook = None;
        self.new_bot_name.clear();
        self.new_bot_username.clear();
        self.fold.new_bot_private = true;
        self.new_bot_avatar_path = None;
        if let Some(old) = self.new_bot_avatar_preview.take() {
            old.retire(&mut self.retired_images);
        }
        self.fold.right_create = Some(CreatePane::Bot);
        self.select_field_end(ActiveField::BotName);
    }

    pub(crate) fn join_or_open_group(&mut self, chat_id: Uuid, from_message_id: Option<Uuid>) {
        if self.chats.iter().any(|c| c.id == chat_id) {
            self.fold.directory_open = false;
            self.fold.right_create = None;
            self.select_chat(chat_id);
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.navigation += 1;
        let nav = self.navigation;
        self.background(async move {
            let result = client.join_group(chat_id, from_message_id).await;
            move |app: &mut Self| {
                if app.navigation != nav {
                    return;
                }
                match result {
                    Ok(chat) => {
                        let id = chat.id;
                        app.fold.directory_open = false;
                        app.fold.right_create = None;
                        app.refresh_workspace();
                        app.select_chat(id);
                    }
                    Err(e) => {
                        app.error_banner = Some(
                            app.i18n
                                .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                        );
                    }
                }
            }
        });
    }

    pub(crate) fn open_bot_dm(&mut self, bot_id: Uuid, from_message_id: Option<Uuid>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.navigation += 1;
        let nav = self.navigation;
        self.background(async move {
            let result = client.open_bot_chat(bot_id, from_message_id).await;
            move |app: &mut Self| {
                if app.navigation != nav {
                    return;
                }
                match result {
                    Ok(chat_id) => {
                        app.fold.directory_open = false;
                        app.fold.right_create = None;
                        app.refresh_workspace();
                        app.select_chat(chat_id);
                    }
                    Err(e) => {
                        app.error_banner = Some(
                            app.i18n
                                .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                        );
                    }
                }
            }
        });
    }

    pub(crate) fn toggle_selected_chat(&mut self, id: Uuid) {
        if let Some(pos) = self.fold.selected_chats.iter().position(|x| *x == id) {
            self.fold.selected_chats.remove(pos);
        } else {
            self.fold.selected_chats.push(id);
        }
        if self.fold.selected_chats.is_empty() {
            self.fold.select_mute_menu = false;
            self.fold.select_confirm_delete = false;
        }
    }

    pub(crate) fn validate_delete_chats(&mut self, ids: &[Uuid]) -> bool {
        let my_id = self.session.as_ref().map(|s| s.user.id);
        for id in ids {
            if self.active_call.as_ref().is_some_and(|c| c.chat_id == *id) {
                self.error_banner = Some(self.i18n.t(360).to_string());
                return false;
            }
            if let Some(chat) = self.chats.iter().find(|c| c.id == *id)
                && chat.kind == "group"
                && chat.governance_mode == "owner"
                && chat.owner_id == my_id
                && chat.members.len() > 1
            {
                self.error_banner = Some(self.i18n.t(359).to_string());
                return false;
            }
        }
        true
    }

    pub(crate) fn apply_chat_action(&mut self, ids: Vec<Uuid>, action: &str, seconds: Option<i64>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if ids.is_empty() {
            return;
        }
        if action == "delete" && !self.validate_delete_chats(&ids) {
            return;
        }
        let action = action.to_owned();
        let selected = self.fold.selected_chats.clone();
        self.request(
            ("chat-action", ids[0]),
            async move {
                client.chat_actions(&ids, &action, seconds).await?;
                Ok((ids, action))
            },
            move |app, (ids, action)| {
                if action == "delete" {
                    for id in &ids {
                        app.forget_chat(*id);
                    }
                    app.chats.retain(|c| !ids.contains(&c.id));
                }
                if action == "mute"
                    && seconds != Some(0)
                    && app
                        .incoming_call
                        .as_ref()
                        .is_some_and(|c| ids.contains(&c.chat_id))
                {
                    app.dismiss_incoming_call();
                }
                if app.fold.selected_chats == selected {
                    app.fold.selected_chats.clear();
                    app.fold.select_mute_menu = false;
                    app.fold.select_confirm_delete = false;
                    app.fold.chat_context_menu = None;
                }
                app.refresh_workspace();
            },
        );
    }

    pub(crate) fn toggle_group_privacy(&mut self, chat_id: Uuid, is_private: bool) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.request(
            ("toggle_group_privacy", chat_id),
            async move { client.update_group(chat_id, None, Some(is_private)).await },
            |app, _| app.refresh_workspace(),
        );
    }

    pub(crate) fn propose_group_privacy_vote(&mut self, chat_id: Uuid, target_private: bool) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.request(
            ("propose_group_privacy_vote", chat_id),
            async move { client.create_privacy_vote(chat_id, target_private).await },
            |app, _| app.refresh_workspace(),
        );
    }

    pub(crate) fn toggle_bot_privacy(&mut self, bot_id: Uuid, is_private: bool) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.request(
            ("toggle_bot_privacy", bot_id),
            async move {
                client
                    .update_bot(bot_id, None, None, Some(is_private))
                    .await
            },
            move |app, updated| {
                if app.profile_bot.as_ref().is_some_and(|bot| bot.id == bot_id) {
                    app.profile_bot = Some(updated.clone());
                }
                if let Some(b) = app.bots.iter_mut().find(|b| b.id == bot_id) {
                    *b = updated;
                }
            },
        );
    }

    pub(crate) fn toggle_bot_critical_push(&mut self, bot_id: Uuid, allow: bool) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.request(
            ("toggle_bot_critical_push", bot_id),
            async move { client.update_bot_critical_push(bot_id, allow).await },
            move |app, updated| {
                if app.profile_bot.as_ref().is_some_and(|bot| bot.id == bot_id) {
                    app.profile_bot = Some(updated.clone());
                }
                if let Some(b) = app.bots.iter_mut().find(|b| b.id == bot_id) {
                    *b = updated;
                }
            },
        );
    }

    pub(crate) fn shareable_groups(&self) -> Vec<ChatSummary> {
        let Some(my_id) = self.session.as_ref().map(|s| s.user.id) else {
            return Vec::new();
        };
        self.chats
            .iter()
            .filter(|c| c.shareable_by(my_id))
            .cloned()
            .collect()
    }

    pub(super) fn handle_sidebar_wheel(
        &mut self,
        ev: &ScrollEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let is_lines = matches!(ev.delta, ScrollDelta::Lines(_));
        let delta = ev.delta.pixel_delta(px(28.));
        let dx: f32 = delta.x.into();
        let dy: f32 = delta.y.into();
        let horiz = if ev.modifiers.shift { dy } else { dx };
        if horiz.abs() > 1.0 && (ev.modifiers.shift || dx.abs() > dy.abs() * 1.2) {
            let categories = crate::app::motion::chat_categories(&self.chats);
            if categories.len() > 1 {
                let step = self.fold.cat_swipe.on_scroll(horiz);
                if step != 0 {
                    let cur = categories
                        .iter()
                        .position(|&c| c == self.fold.category)
                        .unwrap_or(0);
                    let next = if step > 0 {
                        (cur + 1).min(categories.len() - 1)
                    } else {
                        cur.saturating_sub(1)
                    };
                    if next != cur {
                        self.fold.select_category(&categories, next);
                        self.ensure_anim_loop(cx);
                        cx.notify();
                    }
                }
            }
            return;
        }
        let y = self.fold.sidebar_scroll.offset().y;
        let at_top = y >= px(-1.5);
        match self
            .fold
            .search_pull
            .on_scroll(dy, at_top, self.search_open)
        {
            SearchAction::Open if self.fold.selected_chats.is_empty() => {
                self.open_chat_search();
                window.focus(&self.focus_handle, cx);
                self.ensure_anim_loop(cx);
                cx.notify();
                return;
            }
            SearchAction::Close => {
                self.close_chat_search();
                self.ensure_anim_loop(cx);
                cx.notify();
                return;
            }
            _ => {}
        }
        self.fold
            .sidebar_bounce
            .on_wheel(dy, is_lines, &self.fold.sidebar_scroll);
        if self.fold.sidebar_bounce.active() {
            self.ensure_anim_loop(cx);
            cx.notify();
        }
    }

    pub(super) fn handle_directory_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let is_lines = matches!(ev.delta, ScrollDelta::Lines(_));
        let delta = ev.delta.pixel_delta(px(28.));
        let dx: f32 = delta.x.into();
        let dy: f32 = delta.y.into();
        let horiz = if ev.modifiers.shift { dy } else { dx };
        if horiz.abs() > 1.0 && (ev.modifiers.shift || dx.abs() > dy.abs() * 1.2) {
            let step = self.fold.dir_swipe.on_scroll(horiz);
            if step != 0 {
                let cur = self.fold.directory_tab;
                let next = if step > 0 {
                    (cur + 1).min(2)
                } else {
                    cur.saturating_sub(1)
                };
                if next != cur {
                    self.fold.select_directory_tab(next);
                    self.fold.directory_search.clear();
                    self.ensure_anim_loop(cx);
                    cx.notify();
                }
            }
            return;
        }
        self.fold
            .directory_bounce
            .on_wheel(dy, is_lines, &self.fold.directory_scroll);
        if self.fold.directory_bounce.active() {
            self.ensure_anim_loop(cx);
            cx.notify();
        }
    }

    pub(super) fn handle_settings_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let is_lines = matches!(ev.delta, ScrollDelta::Lines(_));
        let dy: f32 = ev.delta.pixel_delta(px(28.)).y.into();
        self.fold
            .settings_bounce
            .on_wheel(dy, is_lines, &self.fold.settings_scroll);
        if self.fold.settings_bounce.active() {
            self.ensure_anim_loop(cx);
            cx.notify();
        }
    }

    pub(super) fn handle_messages_wheel(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let is_lines = matches!(ev.delta, ScrollDelta::Lines(_));
        let dy: f32 = ev.delta.pixel_delta(px(28.)).y.into();
        self.chat.restore = false;
        self.chat.animating = false;
        self.fold
            .messages_bounce
            .on_wheel(dy, is_lines, &self.messages_scroll_handle);
        if self.fold.messages_bounce.active() {
            self.ensure_anim_loop(cx);
            cx.notify();
        }
    }

    pub(super) fn render_pill_search(
        &self,
        id: &'static str,
        placeholder: &str,
        value: &str,
        field: ActiveField,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let active = self.active_field == field;
        let h = pal.metrics.get(Metric::TabsHeight);
        div()
            .w_full()
            .h(px(h))
            .px(px(14.0))
            .rounded_full()
            .bg(pal.surface_alt)
            .border_1()
            .border_color(if active { pal.accent } else { pal.surface_alt })
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(render_search_icon(if active {
                pal.tint
            } else {
                pal.muted
            }))
            .child(div().flex_1().min_w_0().child(self.render_borderless_input(
                id,
                placeholder,
                value,
                field,
                pal,
                cx,
            )))
    }

    pub(super) fn render_segmented_pill(
        &self,
        id_prefix: &'static str,
        labels: &[String],
        state: (usize, f32),
        pal: Palette,
        on_pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let (selected, position) = state;
        let count = labels.len().max(1);
        let h = pal.metrics.get(Metric::TabsHeight);
        let mut label_size = pal.metrics.get(Metric::Tab);
        if count == 4 && self.sidebar_width < 252. && label_size == f32::from(Metric::Tab.spec().1)
        {
            label_size = 12.;
        }
        let pill_color = pal.accent;
        let inactive = readable_tint(pal.muted, pal.tabs, pal.text);
        let pos_clamped = position.clamp(0.0, (count - 1) as f32);
        let cb = std::rc::Rc::new(on_pick);
        let mut row = div().relative().size_full().flex().items_center();
        for (i, label) in labels.iter().enumerate() {
            let active = i == selected;
            let cb = cb.clone();
            row = row.child(
                div()
                    .id(SharedString::from(format!("{id_prefix}-{i}")))
                    .flex_1()
                    .min_w_0()
                    .px(px(2.))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_size(px(label_size))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if active { pal.accent_text } else { inactive })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cb(this, i, cx);
                        cx.notify();
                    }))
                    .child(div().truncate().child(label.clone())),
            );
        }
        div()
            .w_full()
            .h(px(h))
            .p(px(3.0))
            .rounded_full()
            .border_1()
            .border_color(pal.tabs_border)
            .bg(pal.tabs)
            .relative()
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let w = bounds.size.width / count as f32;
                                let x = bounds.origin.x + w * pos_clamped;
                                let r = bounds.size.height * 0.5;
                                window.paint_quad(quad(
                                    Bounds::new(
                                        point(x, bounds.origin.y),
                                        size(w, bounds.size.height),
                                    ),
                                    r,
                                    pill_color,
                                    Edges::default(),
                                    gpui::rgba(0),
                                    BorderStyle::default(),
                                ));
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(row),
            )
    }

    pub(super) fn render_selection_header(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let selected_objs: Vec<&ChatSummary> = self
            .chats
            .iter()
            .filter(|c| self.fold.selected_chats.contains(&c.id))
            .collect();
        let all_muted = !selected_objs.is_empty() && selected_objs.iter().all(|c| c.muted());
        let ids: Vec<Uuid> = selected_objs.iter().map(|c| c.id).collect();
        let ids_mute = ids.clone();
        let ids_unread = ids.clone();

        let mut header = div()
            .flex_shrink_0()
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div().flex().items_center().justify_between().child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(render_close_cross_btn(
                            "btn-select-clear",
                            pal,
                            cx.listener(|this, _, _, cx| {
                                this.fold.selected_chats.clear();
                                this.fold.select_mute_menu = false;
                                this.fold.select_confirm_delete = false;
                                cx.notify();
                            }),
                        ))
                        .child(
                            div()
                                .text_size(px(pal.metrics.get(Metric::Me)))
                                .text_color(pal.text)
                                .child(format!("{}", selected_objs.len())),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("sel-action-mute")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(pal.surface_alt)
                            .hover(|s| s.bg(pal.item_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .text_size(px(pal.metrics.get(Metric::SmallButton)))
                            .text_color(pal.text)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if all_muted {
                                    this.apply_chat_action(ids_mute.clone(), "mute", Some(0));
                                } else {
                                    this.fold.select_mute_menu = !this.fold.select_mute_menu;
                                }
                                cx.notify();
                            }))
                            .child(render_speaker_icon(!all_muted, pal.text))
                            .child(self.i18n.t(if all_muted { 343 } else { 342 }).to_string()),
                    )
                    .child(
                        div()
                            .id("sel-action-unread")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(pal.surface_alt)
                            .hover(|s| s.bg(pal.item_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .text_size(px(pal.metrics.get(Metric::SmallButton)))
                            .text_color(pal.text)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_chat_action(ids_unread.clone(), "unread", None);
                                cx.notify();
                            }))
                            .child(render_unread_dot_icon(pal.text))
                            .child(self.i18n.t(348).to_string()),
                    )
                    .child(
                        div()
                            .id("sel-action-delete")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(8.0))
                            .bg(pal.surface_alt)
                            .hover(|s| s.bg(pal.item_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .text_size(px(pal.metrics.get(Metric::SmallButton)))
                            .text_color(pal.danger)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.validate_delete_chats(&ids) {
                                    this.fold.select_confirm_delete = true;
                                }
                                cx.notify();
                            }))
                            .child(render_trash_icon(pal.danger))
                            .child(self.i18n.t(89).to_string()),
                    ),
            );

        if self.fold.select_mute_menu {
            let mut row = div().flex().flex_wrap().gap(px(4.0)).pt(px(2.0));
            for (code, secs) in [(344_u32, 3600_i64), (345, 28800), (346, 86400), (347, -1)] {
                let target_ids = self.fold.selected_chats.clone();
                row = row.child(
                    div()
                        .id(("sel-mute-opt", code as usize))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(pal.surface)
                        .border_1()
                        .border_color(pal.border)
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .text_size(px(pal.metrics.get(Metric::SmallButton)))
                        .text_color(pal.text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_chat_action(target_ids.clone(), "mute", Some(secs));
                            cx.notify();
                        }))
                        .child(self.i18n.t(code).to_string()),
                );
            }
            header = header.child(row);
        }
        header
    }

    pub(super) fn render_directory_sidebar(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let tab = self.fold.directory_tab;
        let query = self.fold.directory_search.trim().to_ascii_lowercase();
        let my_id = self.session.as_ref().map(|s| s.user.id);
        let labels = vec![
            self.i18n.t(79).to_string(),
            self.i18n.t(80).to_string(),
            self.i18n.t(81).to_string(),
        ];

        let mut list = div()
            .w_full()
            .min_h_full()
            .px(px(10.0))
            .pb(px(10.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.handle_directory_wheel(ev, cx);
                cx.stop_propagation();
            }));

        if tab == 1 {
            list = list.child(
                div()
                    .id("dir-btn-create-group")
                    .w_full()
                    .min_h(px(38.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .mb(px(4.0))
                    .rounded(px(10.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_size(px(pal.metrics.get(Metric::GroupAction)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_right_create_group();
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(self.i18n.t(14).to_string()),
            );
            for g in &self.fold.discover_groups {
                let title = g
                    .name
                    .clone()
                    .unwrap_or_else(|| self.i18n.t(80).to_string());
                if !query.is_empty() && !title.to_ascii_lowercase().contains(&query) {
                    continue;
                }
                let gid = g.id;
                let sub = format!(
                    "{} {} · {}",
                    g.member_count,
                    self.i18n.t(76),
                    self.i18n.t(if g.is_private { 349 } else { 350 })
                );
                let is_member = g.is_member || self.chats.iter().any(|c| c.id == gid);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("dir-grp-{gid}")))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.join_or_open_group(gid, None);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(render_avatar_circle(
                            &title,
                            pal.metrics.get(Metric::PeopleAvatar),
                            false,
                            false,
                            pal,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::People)))
                                        .text_color(pal.text)
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::Preview)))
                                        .text_color(pal.muted)
                                        .child(sub),
                                ),
                        )
                        .when(!is_member, |el| {
                            el.child(
                                div()
                                    .text_size(px(pal.metrics.get(Metric::SmallButton)))
                                    .text_color(pal.tint)
                                    .child(self.i18n.t(353).to_string()),
                            )
                        }),
                );
            }
        } else if tab == 2 {
            list = list.child(
                div()
                    .id("dir-btn-create-bot")
                    .w_full()
                    .min_h(px(38.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .mb(px(4.0))
                    .rounded(px(10.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_size(px(pal.metrics.get(Metric::BotAction)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_right_create_bot();
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(self.i18n.t(43).to_string()),
            );
            for b in &self.fold.discover_bots {
                if !query.is_empty()
                    && !b.name.to_ascii_lowercase().contains(&query)
                    && !b.username.to_ascii_lowercase().contains(&query)
                {
                    continue;
                }
                let bid = b.id;
                list = list.child(
                    div()
                        .id(SharedString::from(format!("dir-bot-{bid}")))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_bot_dm(bid, None);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(render_avatar_circle(
                            &b.name,
                            pal.metrics.get(Metric::PeopleAvatar),
                            false,
                            true,
                            pal,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::People)))
                                        .text_color(pal.text)
                                        .child(b.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::Preview)))
                                        .text_color(pal.muted)
                                        .child(format!("@{}", b.username)),
                                ),
                        ),
                );
            }
        } else {
            for u in &self.users {
                if Some(u.id) == my_id || u.is_root {
                    continue;
                }
                if !query.is_empty()
                    && !u.display_name.to_ascii_lowercase().contains(&query)
                    && !u.username.to_ascii_lowercase().contains(&query)
                {
                    continue;
                }
                let uid = u.id;
                list = list.child(
                    div()
                        .id(SharedString::from(format!("dir-usr-{uid}")))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(10.0))
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.fold.directory_open = false;
                            this.fold.right_create = None;
                            this.open_or_create_dm(uid);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(render_avatar_circle(
                            &u.display_name,
                            pal.metrics.get(Metric::PeopleAvatar),
                            u.online,
                            false,
                            pal,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::People)))
                                        .text_color(pal.text)
                                        .child(u.display_name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::Preview)))
                                        .text_color(pal.muted)
                                        .child(format!("@{}", u.username)),
                                ),
                        ),
                );
            }
        }

        div()
            .w(px(self.sidebar_width))
            .h_full()
            .flex_shrink_0()
            .bg(pal.sidebar)
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(10.0))
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("dir-back")
                            .size(px(30.0))
                            .rounded(px(8.0))
                            .hover(|s| s.bg(pal.item_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(pal.text)
                            .text_size(px(18.0))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_directory();
                                cx.notify();
                            }))
                            .child("←"),
                    )
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Title)))
                            .text_color(pal.text)
                            .child(self.i18n.t(363).to_string()),
                    ),
            )
            .child(
                div()
                    .px(px(10.0))
                    .pt(px(8.0))
                    .child(self.render_pill_search(
                        "input-dir-search",
                        self.i18n.t(61),
                        &self.fold.directory_search,
                        ActiveField::DirectorySearch,
                        pal,
                        cx,
                    )),
            )
            .child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .child(self.render_segmented_pill(
                        "dir-tab",
                        &labels,
                        (tab, self.fold.dir_pill.value),
                        pal,
                        |this, i, cx| {
                            this.fold.select_directory_tab(i);
                            this.fold.directory_search.clear();
                            this.ensure_anim_loop(cx);
                        },
                        cx,
                    )),
            )
            .child({
                let dir_bounce = self.fold.directory_bounce.offset();
                let dir_x = self.fold.dir_x.value;
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("dir-scroll")
                            .track_scroll(&self.fold.directory_scroll)
                            .relative()
                            .when(dir_bounce.abs() > 0.1, |el| el.top(px(dir_bounce)))
                            .when(dir_x.abs() > 0.1, |el| el.left(px(dir_x)))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .overflow_x_hidden()
                            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                                this.handle_directory_wheel(ev, cx);
                            }))
                            .child(list),
                    )
            })
    }

    pub(super) fn render_right_create_group(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let is_owner = self.new_group_mode == "owner";
        let my_id = self.session.as_ref().map(|s| s.user.id);
        let q = self.fold.group_member_search.trim().to_ascii_lowercase();
        let mut picker = div().flex().flex_col().gap(px(4.0));
        for u in &self.users {
            if Some(u.id) == my_id || u.is_root {
                continue;
            }
            if !q.is_empty()
                && !u.display_name.to_ascii_lowercase().contains(&q)
                && !u.username.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let uid = u.id;
            let checked = self.fold.new_group_members.contains(&uid);
            picker = picker.child(
                div()
                    .id(SharedString::from(format!("cg-u-{uid}")))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(if checked {
                        pal.item_hover
                    } else {
                        pal.surface_alt
                    })
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = this.fold.new_group_members.iter().position(|x| *x == uid)
                        {
                            this.fold.new_group_members.remove(p);
                        } else {
                            this.fold.new_group_members.push(uid);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(render_avatar_circle(
                                &u.display_name,
                                32.,
                                u.online,
                                false,
                                pal,
                            ))
                            .child(
                                div()
                                    .text_size(px(pal.metrics.get(Metric::People)))
                                    .text_color(pal.text)
                                    .child(format!("{} (@{})", u.display_name, u.username)),
                            ),
                    )
                    .child(render_checkbox(checked, pal)),
            );
        }
        for b in &self.fold.discover_bots {
            if !q.is_empty()
                && !b.name.to_ascii_lowercase().contains(&q)
                && !b.username.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let bid = b.id;
            let checked = self.fold.new_group_bots.contains(&bid);
            picker = picker.child(
                div()
                    .id(SharedString::from(format!("cg-b-{bid}")))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
                    .bg(if checked {
                        pal.item_hover
                    } else {
                        pal.surface_alt
                    })
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_between()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(p) = this.fold.new_group_bots.iter().position(|x| *x == bid) {
                            this.fold.new_group_bots.remove(p);
                        } else {
                            this.fold.new_group_bots.push(bid);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(render_avatar_circle(&b.name, 32., false, true, pal))
                            .child(
                                div()
                                    .text_size(px(pal.metrics.get(Metric::People)))
                                    .text_color(pal.text)
                                    .child(format!("{} (@{})", b.name, b.username)),
                            ),
                    )
                    .child(render_checkbox(checked, pal)),
            );
        }

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(20.0))
                    .py(px(14.0))
                    .bg(pal.surface)
                    .border_b_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Dialog)))
                            .text_color(pal.text)
                            .child(self.i18n.t(14).to_string()),
                    )
                    .child(render_close_cross_btn(
                        "close-right-group",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.fold.right_create = None;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("right-create-group-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(24.0))
                    .child(
                        div()
                            .max_w(px(540.0))
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap(px(14.0))
                            .child(self.render_input_box(
                                "right-input-group-name",
                                self.i18n.t(72).to_string(),
                                &self.new_group_name,
                                false,
                                ActiveField::GroupName,
                                pal,
                                cx,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("right-group-owner")
                                            .flex_1()
                                            .h(px(38.0))
                                            .rounded(px(8.0))
                                            .bg(if is_owner {
                                                pal.accent
                                            } else {
                                                pal.surface_alt
                                            })
                                            .text_color(if is_owner {
                                                pal.accent_text
                                            } else {
                                                pal.text
                                            })
                                            .text_size(px(pal.metrics.get(Metric::GroupInfo)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.new_group_mode = "owner".to_string();
                                                cx.notify();
                                            }))
                                            .child(self.i18n.t(15).to_string()),
                                    )
                                    .child(
                                        div()
                                            .id("right-group-comm")
                                            .flex_1()
                                            .h(px(38.0))
                                            .rounded(px(8.0))
                                            .bg(if !is_owner {
                                                pal.accent
                                            } else {
                                                pal.surface_alt
                                            })
                                            .text_color(if !is_owner {
                                                pal.accent_text
                                            } else {
                                                pal.text
                                            })
                                            .text_size(px(pal.metrics.get(Metric::GroupInfo)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.new_group_mode = "communist".to_string();
                                                cx.notify();
                                            }))
                                            .child(self.i18n.t(16).to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("right-group-private")
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fold.new_group_private = !this.fold.new_group_private;
                                        cx.notify();
                                    }))
                                    .child(render_checkbox(self.fold.new_group_private, pal))
                                    .child(
                                        div()
                                            .text_size(px(pal.metrics.get(Metric::Setting)))
                                            .text_color(pal.text)
                                            .child(self.i18n.t(349).to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("right-btn-create-group")
                                    .w_full()
                                    .min_h(px(42.0))
                                    .rounded(px(8.0))
                                    .bg(pal.accent)
                                    .text_color(pal.accent_text)
                                    .text_size(px(pal.metrics.get(Metric::GroupAction)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.create_new_group();
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(87).to_string()),
                            )
                            .child(self.render_pill_search(
                                "right-group-member-search",
                                self.i18n.t(61),
                                &self.fold.group_member_search,
                                ActiveField::GroupMemberSearch,
                                pal,
                                cx,
                            ))
                            .child(picker),
                    ),
            )
    }

    pub(super) fn render_right_create_bot(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(20.0))
                    .py(px(14.0))
                    .bg(pal.surface)
                    .border_b_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Dialog)))
                            .text_color(pal.text)
                            .child(self.i18n.t(43).to_string()),
                    )
                    .child(render_close_cross_btn(
                        "close-right-bot",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.fold.right_create = None;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("right-create-bot-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(24.0))
                    .child(
                        div()
                            .max_w(px(540.0))
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap(px(14.0))
                            .child(self.render_modal_bots(pal, cx)),
                    ),
            )
    }

    pub(super) fn render_chat_context_menu(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let Some((pos, chat_id, mute_sub)) = self.fold.chat_context_menu else {
            return div();
        };
        let muted = self
            .chats
            .iter()
            .find(|c| c.id == chat_id)
            .is_some_and(ChatSummary::muted);
        let mut menu = div()
            .id("chat-row-context-menu")
            .occlude()
            .min_w(px(214.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .shadow_lg()
            .p(px(6.0))
            .rounded(px(11.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .text_size(px(pal.metrics.get(Metric::Menu)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("ctx-chat-select")
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(7.0))
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(pal.text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.fold.chat_context_menu = None;
                        this.toggle_selected_chat(chat_id);
                        cx.notify();
                    }))
                    .child(render_check_icon(pal.text))
                    .child(self.i18n.t(341).to_string()),
            )
            .child(
                div()
                    .id("ctx-chat-mute")
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(7.0))
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(pal.text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if muted {
                            this.apply_chat_action(vec![chat_id], "mute", Some(0));
                        } else if let Some((p, id, sub)) = this.fold.chat_context_menu {
                            this.fold.chat_context_menu = Some((p, id, !sub));
                        }
                        cx.notify();
                    }))
                    .child(render_speaker_icon(!muted, pal.text))
                    .child(self.i18n.t(if muted { 343 } else { 342 }).to_string()),
            );

        if mute_sub && !muted {
            for (code, secs) in [(344_u32, 3600_i64), (345, 28800), (346, 86400), (347, -1)] {
                menu = menu.child(
                    div()
                        .id(("ctx-mute-dur", code as usize))
                        .pl(px(34.0))
                        .pr(px(10.0))
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .text_color(pal.muted)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_chat_action(vec![chat_id], "mute", Some(secs));
                            cx.notify();
                        }))
                        .child(self.i18n.t(code).to_string()),
                );
            }
        }

        menu = menu
            .child(
                div()
                    .id("ctx-chat-unread")
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(7.0))
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(pal.text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_chat_action(vec![chat_id], "unread", None);
                        cx.notify();
                    }))
                    .child(render_unread_dot_icon(pal.text))
                    .child(self.i18n.t(348).to_string()),
            )
            .child(
                div()
                    .id("ctx-chat-delete")
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(7.0))
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(pal.danger)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.fold.chat_context_menu = None;
                        if this.validate_delete_chats(&[chat_id]) {
                            this.fold.selected_chats = vec![chat_id];
                            this.fold.select_confirm_delete = true;
                        }
                        cx.notify();
                    }))
                    .child(render_trash_icon(pal.danger))
                    .child(self.i18n.t(89).to_string()),
            );

        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.fold.chat_context_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.fold.chat_context_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(gpui::anchored().position(pos).snap_to_window().child(menu))
    }

    pub(super) fn render_select_delete_confirm(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let ids = self.fold.selected_chats.clone();
        let has_group = self
            .chats
            .iter()
            .any(|c| ids.contains(&c.id) && c.kind == "group");
        let prompt = self.i18n.t(if has_group { 361 } else { 362 }).to_string();
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(pal.modal_backdrop)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.fold.select_confirm_delete = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(360.0))
                    .p(px(20.0))
                    .rounded(px(14.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Confirmation)))
                            .text_color(pal.text)
                            .child(prompt),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .id("confirm-del-cancel")
                                    .px(px(14.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(pal.surface_alt)
                                    .text_color(pal.text)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fold.select_confirm_delete = false;
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(101).to_string()),
                            )
                            .child(
                                div()
                                    .id("confirm-del-ok")
                                    .px(px(14.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(pal.danger)
                                    .text_color(on_fill(pal.danger))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_chat_action(ids.clone(), "delete", None);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(89).to_string()),
                            ),
                    ),
            )
    }

    pub(super) fn render_composer_plus_menu(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let has_groups = !self.shareable_groups().is_empty();
        let has_bots = !self.bots.is_empty();
        let mut menu = div()
            .id("composer-plus-menu")
            .occlude()
            .min_w(px(168.0))
            .p(px(6.0))
            .rounded(px(11.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .text_size(px(pal.metrics.get(Metric::Menu)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if has_groups {
            menu = menu.child(
                div()
                    .id("plus-share-group")
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(7.0))
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(pal.text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fold.composer_plus_menu = false;
                        this.fold.share_picker = Some("group");
                        cx.notify();
                    }))
                    .child(render_group_icon(pal.text))
                    .child(self.i18n.t(80).to_string()),
            );
        }
        if has_bots {
            menu = menu.child(
                div()
                    .id("plus-share-bot")
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(7.0))
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_color(pal.text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fold.composer_plus_menu = false;
                        this.fold.share_picker = Some("bot");
                        cx.notify();
                    }))
                    .child(render_bot_icon(pal.text))
                    .child(self.i18n.t(81).to_string()),
            );
        }
        menu = menu.child(
            div()
                .id("plus-share-file")
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(7.0))
                .hover(|s| s.bg(pal.item_hover))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_color(pal.text)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.fold.composer_plus_menu = false;
                    this.pick_files();
                    cx.notify();
                }))
                .child(render_file_icon(false, pal.text))
                .child(self.i18n.t(351).to_string()),
        );
        div().absolute().bottom(px(58.0)).left(px(14.0)).child(menu)
    }

    pub(super) fn render_emoji_picker(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let query = self.fold.emoji_search.trim();
        let active_cat = self
            .fold
            .emoji_category
            .min(crate::emoji::CATEGORIES.len().saturating_sub(1));
        let entries = crate::emoji::filter_entries(active_cat, query);

        let mut tabs = div().flex().items_center().gap(px(4.0)).w_full();
        for (idx, cat) in crate::emoji::CATEGORIES.iter().enumerate() {
            let selected = query.is_empty() && idx == active_cat;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("emoji-cat-{idx}")))
                    .w(px(32.0))
                    .h(px(32.0))
                    .rounded(px(8.0))
                    .bg(if selected {
                        pal.item_active
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .hover(move |s| if selected { s } else { s.bg(pal.item_hover) })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(17.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.fold.emoji_category = idx;
                        this.fold.emoji_search.clear();
                        this.fold
                            .emoji_scroll
                            .set_offset(gpui::point(px(0.), px(0.)));
                        cx.notify();
                    }))
                    .child(cat.icon),
            );
        }

        let mut grid = div()
            .id("emoji-picker-grid")
            .w_full()
            .h(px(232.0))
            .overflow_y_scroll()
            .track_scroll(&self.fold.emoji_scroll)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let max_y: f32 = this.fold.emoji_scroll.max_offset().y.into();
                if max_y > 0.5 {
                    let cur_y: f32 = this.fold.emoji_scroll.offset().y.into();
                    let dy: f32 = ev.delta.pixel_delta(px(28.)).y.into();
                    let next_y = (cur_y + dy).clamp(-max_y, 0.0);
                    this.fold
                        .emoji_scroll
                        .set_offset(gpui::point(px(0.), px(next_y)));
                }
                cx.stop_propagation();
                cx.notify();
            }));

        if entries.is_empty() {
            grid = grid.child(
                div()
                    .w_full()
                    .h(px(220.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(pal.metrics.get(Metric::Preview)))
                    .text_color(pal.muted)
                    .child(self.i18n.t(391).to_string()),
            );
        } else {
            let mut inner = div().w_full().flex().flex_wrap().gap(px(2.0));
            for (idx, entry) in entries.iter().enumerate() {
                let glyph = entry.glyph;
                inner = inner.child(
                    div()
                        .id(SharedString::from(format!("emoji-item-{idx}")))
                        .w(px(36.0))
                        .h(px(36.0))
                        .rounded(px(8.0))
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(20.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.insert_emoji(glyph);
                            cx.notify();
                        }))
                        .child(glyph),
                );
            }
            grid = grid.child(inner);
        }

        let cat_label = crate::emoji::CATEGORIES
            .get(active_cat)
            .map(|c| self.i18n.t(c.label_id).to_string())
            .unwrap_or_default();

        let panel = div()
            .id("composer-emoji-picker")
            .occlude()
            .w(px(344.0))
            .p(px(10.0))
            .rounded(px(14.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(pal.metrics.get(Metric::Menu)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(self.i18n.t(390).to_string()),
                    )
                    .child(
                        div()
                            .id("btn-emoji-close")
                            .w(px(26.0))
                            .h(px(26.0))
                            .rounded(px(7.0))
                            .hover(|s| s.bg(pal.item_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(pal.muted)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fold.emoji_picker = false;
                                if this.active_field == ActiveField::EmojiSearch {
                                    this.select_field_end(ActiveField::MessageDraft);
                                }
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            )
            .child(self.render_pill_search(
                "input-emoji-search",
                self.i18n.t(400),
                &self.fold.emoji_search,
                ActiveField::EmojiSearch,
                pal,
                cx,
            ))
            .when(query.is_empty(), |el| {
                el.child(tabs).child(
                    div()
                        .text_size(px(pal.metrics.get(Metric::Section)))
                        .text_color(pal.muted)
                        .child(cat_label),
                )
            })
            .child(div().w_full().overflow_hidden().child(grid));

        div()
            .absolute()
            .bottom(px(58.0))
            .right(px(14.0))
            .child(panel)
    }

    pub(super) fn render_share_picker_overlay(&self, pal: Palette, cx: &mut Context<Self>) -> Div {
        let Some(kind) = self.fold.share_picker else {
            return div();
        };
        let is_group = kind == "group";
        let mut items = div().flex().flex_col().gap(px(6.0));
        if is_group {
            for g in self.shareable_groups() {
                let id = g.id;
                let name = g.name.unwrap_or_else(|| self.i18n.t(80).to_string());
                let avatar_url = g.avatar_url.clone();
                let share = DraftShare {
                    kind: "group".to_string(),
                    id,
                    name: name.clone(),
                    username: String::new(),
                    avatar_url,
                };
                items = items.child(
                    div()
                        .id(SharedString::from(format!("pick-share-g-{id}")))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(9.0))
                        .bg(pal.surface_alt)
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.add_share(share.clone());
                            this.fold.share_picker = None;
                            cx.notify();
                        }))
                        .child(render_avatar_circle(&name, 34., false, false, pal))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(pal.metrics.get(Metric::People)))
                                .text_color(pal.text)
                                .child(name),
                        ),
                );
            }
        } else {
            for b in &self.bots {
                let id = b.id;
                let share = DraftShare {
                    kind: "bot".to_string(),
                    id,
                    name: b.name.clone(),
                    username: b.username.clone(),
                    avatar_url: b.avatar_url.clone(),
                };
                items = items.child(
                    div()
                        .id(SharedString::from(format!("pick-share-b-{id}")))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(9.0))
                        .bg(pal.surface_alt)
                        .hover(|s| s.bg(pal.item_hover))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.add_share(share.clone());
                            this.fold.share_picker = None;
                            cx.notify();
                        }))
                        .child(render_avatar_circle(&b.name, 34., false, true, pal))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(pal.metrics.get(Metric::People)))
                                        .text_color(pal.text)
                                        .child(b.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(pal.metrics.get(Metric::Preview)))
                                        .text_color(pal.muted)
                                        .child(format!("@{}", b.username)),
                                ),
                        ),
                );
            }
        }

        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(pal.modal_backdrop)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.fold.share_picker = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(px(380.0))
                    .max_h(px(460.0))
                    .rounded(px(14.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px(px(16.0))
                            .py(px(12.0))
                            .border_b_1()
                            .border_color(pal.border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(pal.metrics.get(Metric::Dialog)))
                                    .text_color(pal.text)
                                    .child(
                                        self.i18n.t(if is_group { 357 } else { 358 }).to_string(),
                                    ),
                            )
                            .child(render_close_cross_btn(
                                "share-picker-close",
                                pal,
                                cx.listener(|this, _, _, cx| {
                                    this.fold.share_picker = None;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        div()
                            .id("share-picker-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(px(14.0))
                            .child(items),
                    ),
            )
    }

    pub(super) fn render_share_card(
        &self,
        msg_id: Uuid,
        card: &ShareCard,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_group = card.kind == "group";
        let target_id = card.id;
        let name = card
            .name
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.i18n.t(if is_group { 80 } else { 81 }).to_string());
        let already = is_group && (card.is_member || self.chats.iter().any(|c| c.id == target_id));
        let subtitle = if !card.exists {
            self.i18n.t(354).to_string()
        } else if is_group {
            format!(
                "{} {} · {}",
                card.member_count,
                self.i18n.t(76),
                self.i18n.t(80)
            )
        } else {
            format!(
                "@{} · {}",
                card.username.as_deref().unwrap_or(""),
                self.i18n.t(81)
            )
        };
        let mut row = div()
            .min_w(px(230.0))
            .max_w(px(320.0))
            .p(px(10.0))
            .rounded(px(12.0))
            .bg(pal.attachment_bg)
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(render_avatar_circle(&name, 38., false, !is_group, pal))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(pal.metrics.get(Metric::People)))
                            .text_color(pal.attachment_text)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(pal.metrics.get(Metric::Preview)))
                            .text_color(pal.attachment_muted)
                            .child(subtitle),
                    ),
            );
        if card.exists {
            let btn_label = self
                .i18n
                .t(if is_group && !already { 353 } else { 352 })
                .to_string();
            row = row.child(
                div()
                    .id(SharedString::from(format!("card-{msg_id}-{target_id}")))
                    .flex_shrink_0()
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded_full()
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_size(px(pal.metrics.get(Metric::SmallButton)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if is_group {
                            this.join_or_open_group(target_id, Some(msg_id));
                        } else {
                            this.open_bot_dm(target_id, Some(msg_id));
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(btn_label),
            );
        }
        row
    }
}

pub(super) fn render_checkbox(checked: bool, pal: Palette) -> Div {
    div()
        .size(px(18.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(if checked { pal.accent } else { pal.border })
        .bg(if checked { pal.accent } else { rgba(0) })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |el| {
            el.text_size(px(12.0))
                .text_color(pal.accent_text)
                .child("✓")
        })
}

pub(super) fn render_check_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let p = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * 18. / 24.),
                    bounds.origin.y + px(y * 18. / 24.),
                )
            };
            let mut path = PathBuilder::stroke(px(2.0));
            path.move_to(p(4., 12.));
            path.line_to(p(10., 18.));
            path.line_to(p(20., 6.));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(18.0))
}

pub(super) fn render_unread_dot_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let cx = bounds.origin.x + bounds.size.width * 0.5;
            let cy = bounds.origin.y + bounds.size.height * 0.5;
            let mut ring = PathBuilder::stroke(px(1.7));
            let steps = 20usize;
            for i in 0..=steps {
                let a = std::f32::consts::TAU * (i as f32) / (steps as f32);
                let pt = point(cx + px(6.8 * a.cos()), cy + px(6.8 * a.sin()));
                if i == 0 {
                    ring.move_to(pt);
                } else {
                    ring.line_to(pt);
                }
            }
            if let Ok(path) = ring.build() {
                window.paint_path(path, color);
            }
            window.paint_quad(quad(
                Bounds::new(point(cx - px(2.6), cy - px(2.6)), size(px(5.2), px(5.2))),
                px(2.6),
                color,
                Edges::default(),
                rgba(0),
                BorderStyle::default(),
            ));
        },
    )
    .size(px(18.0))
}

pub(super) fn render_trash_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let p = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * 18. / 24.),
                    bounds.origin.y + px(y * 18. / 24.),
                )
            };
            let mut path = PathBuilder::stroke(px(1.7));
            path.move_to(p(4., 6.));
            path.line_to(p(20., 6.));
            path.move_to(p(9., 6.));
            path.line_to(p(9., 3.5));
            path.line_to(p(15., 3.5));
            path.line_to(p(15., 6.));
            path.move_to(p(6., 6.));
            path.line_to(p(7.2, 20.));
            path.line_to(p(16.8, 20.));
            path.line_to(p(18., 6.));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(18.0))
}

pub(super) fn render_group_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let p = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * 18. / 24.),
                    bounds.origin.y + px(y * 18. / 24.),
                )
            };
            let mut path = PathBuilder::stroke(px(1.7));
            path.move_to(p(3., 19.));
            path.curve_to(p(15., 19.), p(9., 13.));
            path.move_to(p(14., 18.));
            path.curve_to(p(21., 18.), p(18., 13.));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
            window.paint_quad(quad(
                Bounds::new(p(6., 5.), size(px(5.2), px(5.2))),
                px(2.6),
                color,
                Edges::default(),
                rgba(0),
                BorderStyle::default(),
            ));
            window.paint_quad(quad(
                Bounds::new(p(14., 6.5), size(px(4.2), px(4.2))),
                px(2.1),
                color,
                Edges::default(),
                rgba(0),
                BorderStyle::default(),
            ));
        },
    )
    .size(px(18.0))
}

pub(super) fn render_bot_icon(color: gpui::Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let p = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(x * 18. / 24.),
                    bounds.origin.y + px(y * 18. / 24.),
                )
            };
            let mut path = PathBuilder::stroke(px(1.7));
            path.move_to(p(12., 3.));
            path.line_to(p(12., 7.));
            path.move_to(p(4., 8.));
            path.line_to(p(20., 8.));
            path.line_to(p(20., 19.));
            path.line_to(p(4., 19.));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
            for x in [8.5, 14.0] {
                window.paint_quad(quad(
                    Bounds::new(p(x, 12.), size(px(2.4), px(2.4))),
                    px(1.2),
                    color,
                    Edges::default(),
                    rgba(0),
                    BorderStyle::default(),
                ));
            }
        },
    )
    .size(px(18.0))
}
