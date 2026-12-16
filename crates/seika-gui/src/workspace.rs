use chrono::{DateTime, Local, Utc};
use gpui::prelude::FluentBuilder;
use gpui::{
    ClipboardItem, Context, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, div, img, px, rgb,
};
use seika_core::config::{LanguagePref, ThemePref};
use seika_core::models::{ChatSummary, GroupVote};
use seika_media::ScreenQualityPreset;

use crate::app::{ActiveField, ActiveModal, RenderedVideoTile, SeikaApp};
use crate::theme::{Palette, avatar_color_for};

impl SeikaApp {
    pub(crate) fn render_workspace(
        &self,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .bg(pal.bg)
            .child(self.render_sidebar(pal, cx))
            .child(self.render_main_pane(pal, cx));

        if let Some(modal) = self.active_modal {
            root = root.child(self.render_modal_overlay(modal, pal, cx));
        }

        root
    }

    fn chat_display_title(&self, chat: &ChatSummary) -> String {
        if let Some(name) = chat.name.as_deref().filter(|s| !s.trim().is_empty()) {
            return name.to_string();
        }
        if chat.is_bot_dm
            && let Some(bot) = chat.bots.first()
        {
            return bot.name.clone();
        }
        let my_id = self.session.as_ref().map(|s| s.user.id);
        if let Some(peer) = chat.members.iter().find(|m| Some(m.user_id) != my_id) {
            return peer.display_name.clone();
        }
        chat.members
            .first()
            .map(|m| m.display_name.clone())
            .unwrap_or_else(|| "Chat".to_string())
    }

    fn chat_is_peer_online(&self, chat: &ChatSummary) -> bool {
        if chat.kind != "direct" || chat.is_bot_dm {
            return false;
        }
        let my_id = self.session.as_ref().map(|s| s.user.id);
        chat.members
            .iter()
            .find(|m| Some(m.user_id) != my_id)
            .map(|m| m.online)
            .unwrap_or(false)
    }

    fn render_sidebar(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let me_name = self
            .session
            .as_ref()
            .map(|s| s.user.display_name.clone())
            .unwrap_or_else(|| "Seika".to_string());

        let top_bar = div()
            .h(px(58.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .border_b_1()
            .border_color(pal.border)
            .child(
                div()
                    .id("sidebar-profile-btn")
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .min_w_0()
                    .flex_1()
                    .cursor_pointer()
                    .rounded(px(8.0))
                    .p(px(4.0))
                    .hover(|s| s.bg(pal.item_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_modal = Some(ActiveModal::Settings);
                        cx.notify();
                    }))
                    .child(if let Some(icon) = &self.app_icon_image {
                        img(icon.clone())
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(15.0))
                            .object_fit(ObjectFit::Contain)
                            .into_any_element()
                    } else {
                        render_avatar_circle(&me_name, 30.0, false, false, pal).into_any_element()
                    })
                    .child(
                        div()
                            .text_sm()
                            .text_color(pal.text)
                            .truncate()
                            .child(me_name),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(icon_action_btn(
                        "btn-top-dm",
                        "+",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = Some(ActiveModal::NewDm);
                            cx.notify();
                        }),
                    ))
                    .child(icon_action_btn(
                        "btn-top-group",
                        "G",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = Some(ActiveModal::NewGroup);
                            this.select_field_end(ActiveField::GroupName);
                            cx.notify();
                        }),
                    ))
                    .child(icon_action_btn(
                        "btn-top-bots",
                        "B",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = Some(ActiveModal::Bots);
                            this.select_field_end(ActiveField::BotName);
                            cx.notify();
                        }),
                    ))
                    .child(icon_action_btn(
                        "btn-top-settings",
                        "⚙",
                        pal,
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = Some(ActiveModal::Settings);
                            cx.notify();
                        }),
                    )),
            );

        let search_bar = div()
            .px(px(10.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(pal.border)
            .child(self.render_compact_input(
                "input-chat-search",
                self.i18n.t(61),
                &self.chat_search,
                false,
                ActiveField::ChatSearch,
                pal,
                cx,
            ));

        let query = self.chat_search.trim().to_ascii_lowercase();
        let matches_query = |c: &ChatSummary| -> bool {
            if query.is_empty() {
                return true;
            }
            self.chat_display_title(c)
                .to_ascii_lowercase()
                .contains(&query)
        };

        let mut unread_groups: Vec<&ChatSummary> = self
            .chats
            .iter()
            .filter(|c| c.kind == "group" && c.unread_count > 0 && matches_query(c))
            .collect();
        unread_groups.sort_by_key(|a| std::cmp::Reverse(a.last_message_at));

        let mut unread_people: Vec<&ChatSummary> = self
            .chats
            .iter()
            .filter(|c| {
                c.kind == "direct" && !c.is_bot_dm && c.unread_count > 0 && matches_query(c)
            })
            .collect();
        unread_people.sort_by_key(|a| std::cmp::Reverse(a.last_message_at));

        let mut unread_bots: Vec<&ChatSummary> = self
            .chats
            .iter()
            .filter(|c| c.is_bot_dm && c.unread_count > 0 && matches_query(c))
            .collect();
        unread_bots.sort_by_key(|a| std::cmp::Reverse(a.last_message_at));

        let mut read_groups: Vec<&ChatSummary> = self
            .chats
            .iter()
            .filter(|c| c.kind == "group" && c.unread_count == 0 && matches_query(c))
            .collect();
        read_groups.sort_by_key(|a| std::cmp::Reverse(a.last_message_at));

        let mut read_people: Vec<&ChatSummary> = self
            .chats
            .iter()
            .filter(|c| {
                c.kind == "direct" && !c.is_bot_dm && c.unread_count == 0 && matches_query(c)
            })
            .collect();
        read_people.sort_by_key(|a| std::cmp::Reverse(a.last_message_at));

        let mut read_bots: Vec<&ChatSummary> = self
            .chats
            .iter()
            .filter(|c| c.is_bot_dm && c.unread_count == 0 && matches_query(c))
            .collect();
        read_bots.sort_by_key(|a| std::cmp::Reverse(a.last_message_at));

        let mut list = div()
            .id("sidebar-chat-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py(px(6.0))
            .gap(px(2.0));

        // 1. Collapsible Unread Groups block at the very top
        if !unread_groups.is_empty() {
            let total_group_unread: i64 = unread_groups.iter().map(|c| c.unread_count).sum();
            let collapsed = self.collapse_unread_groups;
            list = list.child(render_section_header(
                "sec-unread-groups",
                self.i18n.t(62),
                collapsed,
                Some((total_group_unread, pal.accent)),
                pal,
                cx.listener(|this, _, _, cx| {
                    this.collapse_unread_groups = !this.collapse_unread_groups;
                    cx.notify();
                }),
            ));
            if !collapsed {
                for chat in &unread_groups {
                    list = list.child(self.render_chat_row(chat, pal, cx));
                }
            }
            list = list.child(div().mx(px(12.0)).my(px(4.0)).h(px(1.0)).bg(pal.divider));
        }

        // 2. Unread DMs: People sub-block, horizontal divider line, Bots sub-block
        if !unread_people.is_empty() || !unread_bots.is_empty() {
            list = list.child(
                div()
                    .px(px(14.0))
                    .pt(px(6.0))
                    .pb(px(4.0))
                    .text_xs()
                    .text_color(pal.muted)
                    .child(self.i18n.t(63).to_string()),
            );

            for chat in &unread_people {
                list = list.child(self.render_chat_row(chat, pal, cx));
            }

            if !unread_bots.is_empty() {
                list = list.child(div().mx(px(14.0)).my(px(5.0)).h(px(1.0)).bg(pal.divider));
                for chat in &unread_bots {
                    list = list.child(self.render_chat_row(chat, pal, cx));
                }
            }

            list = list.child(div().mx(px(12.0)).my(px(6.0)).h(px(1.0)).bg(pal.divider));
        }

        // 3. Collapsible Groups section
        {
            let collapsed = self.collapse_groups;
            list = list.child(render_section_header(
                "sec-groups",
                self.i18n.t(64),
                collapsed,
                None,
                pal,
                cx.listener(|this, _, _, cx| {
                    this.collapse_groups = !this.collapse_groups;
                    cx.notify();
                }),
            ));
            if !collapsed {
                for chat in &read_groups {
                    list = list.child(self.render_chat_row(chat, pal, cx));
                }
            }
        }

        // 4. Collapsible People section
        {
            let collapsed = self.collapse_people;
            list = list.child(render_section_header(
                "sec-people",
                self.i18n.t(65),
                collapsed,
                None,
                pal,
                cx.listener(|this, _, _, cx| {
                    this.collapse_people = !this.collapse_people;
                    cx.notify();
                }),
            ));
            if !collapsed {
                for chat in &read_people {
                    list = list.child(self.render_chat_row(chat, pal, cx));
                }
            }
        }

        // 5. Collapsible Bots section
        {
            let collapsed = self.collapse_bots;
            list = list.child(render_section_header(
                "sec-bots",
                self.i18n.t(17),
                collapsed,
                None,
                pal,
                cx.listener(|this, _, _, cx| {
                    this.collapse_bots = !this.collapse_bots;
                    cx.notify();
                }),
            ));
            if !collapsed {
                for chat in &read_bots {
                    list = list.child(self.render_chat_row(chat, pal, cx));
                }
            }
        }

        div()
            .w(px(312.0))
            .h_full()
            .bg(pal.sidebar)
            .border_r_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .child(top_bar)
            .child(search_bar)
            .child(list)
    }

    fn render_chat_row(
        &self,
        chat: &ChatSummary,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let chat_id = chat.id;
        let selected = self.selected_chat_id == Some(chat_id);
        let title = self.chat_display_title(chat);
        let online = self.chat_is_peer_online(chat);
        let is_bot = chat.is_bot_dm;
        let preview = chat
            .last_message_preview
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(if chat.kind == "group" {
                if chat.governance_mode == "communist" {
                    "Communist group"
                } else {
                    "Group"
                }
            } else if is_bot {
                "Bot"
            } else {
                ""
            })
            .to_string();
        let time_str = chat.last_message_at.map(format_hhmm).unwrap_or_default();
        let unread = chat.unread_count;
        let has_call = chat.active_call_id.is_some();

        let title_color = if selected { pal.accent_text } else { pal.text };
        let sub_color = if selected { pal.accent_text } else { pal.muted };

        let mut top_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(title_color)
                            .truncate()
                            .child(title.clone()),
                    )
                    .when(is_bot, |el| {
                        el.child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(pal.bot_badge)
                                .text_color(pal.accent_text)
                                .text_xs()
                                .child("BOT"),
                        )
                    }),
            );

        if has_call {
            top_row = top_row.child(div().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(pal.success));
        }
        if !time_str.is_empty() {
            top_row = top_row.child(div().text_xs().text_color(sub_color).child(time_str));
        }

        let mut bottom_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .min_w_0()
            .child(
                div()
                    .text_xs()
                    .text_color(sub_color)
                    .truncate()
                    .flex_1()
                    .child(if preview.is_empty() {
                        SharedString::from(" ")
                    } else {
                        SharedString::from(preview)
                    }),
            );

        if unread > 0 {
            let badge_color = if selected {
                pal.surface
            } else if is_bot {
                pal.bot_badge
            } else {
                pal.accent
            };
            let badge_text = if selected {
                pal.accent
            } else {
                pal.accent_text
            };
            bottom_row = bottom_row.child(
                div()
                    .min_w(px(20.0))
                    .h(px(20.0))
                    .px(px(6.0))
                    .rounded(px(10.0))
                    .bg(badge_color)
                    .text_color(badge_text)
                    .text_xs()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(format!("{unread}")),
            );
        }

        div()
            .id(SharedString::from(format!("chat-row-{chat_id}")))
            .mx(px(6.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .bg(if selected {
                pal.item_active
            } else {
                pal.sidebar
            })
            .hover(move |s| if selected { s } else { s.bg(pal.item_hover) })
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(10.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_chat(chat_id);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            }))
            .child(render_avatar_circle(&title, 42.0, online, is_bot, pal))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(top_row)
                    .child(bottom_row),
            )
    }

    fn render_main_pane(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut container = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(pal.chat_bg)
            .flex()
            .flex_col();

        // Incoming call banner
        if let Some(alert) = &self.incoming_call {
            let ring_chat_id = alert.chat_id;
            container = container.child(
                div()
                    .px(px(16.0))
                    .py(px(10.0))
                    .bg(pal.success)
                    .text_color(pal.accent_text)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(div().text_sm().child(format!(
                        "{}: {}",
                        self.i18n.t(73),
                        alert.caller_name
                    )))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("btn-accept-ring")
                                    .px(px(14.0))
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(pal.surface)
                                    .text_color(pal.text)
                                    .text_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.incoming_call = None;
                                        this.select_chat(ring_chat_id);
                                        this.start_or_join_call();
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(20).to_string()),
                            )
                            .child(
                                div()
                                    .id("btn-dismiss-ring")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .bg(pal.danger)
                                    .text_color(pal.accent_text)
                                    .text_sm()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.incoming_call = None;
                                        cx.notify();
                                    }))
                                    .child("✕"),
                            ),
                    ),
            );
        }

        // Compact active call bar when viewing a different chat
        if let Some(call) = &self.active_call
            && self.selected_chat_id != Some(call.chat_id)
        {
            let call_chat_id = call.chat_id;
            container = container.child(
                div()
                    .px(px(16.0))
                    .py(px(8.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("btn-return-call")
                            .cursor_pointer()
                            .text_sm()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_chat(call_chat_id);
                                cx.notify();
                            }))
                            .child(format!(
                                "● {} ({})",
                                self.call_snapshot.room_name, self.call_snapshot.status_text
                            )),
                    )
                    .child(
                        div()
                            .id("btn-bar-hangup")
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(6.0))
                            .bg(pal.danger)
                            .text_color(pal.accent_text)
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.leave_active_call();
                                cx.notify();
                            }))
                            .child(self.i18n.t(21).to_string()),
                    ),
            );
        }

        if let Some(err) = &self.error_banner {
            container = container.child(
                div()
                    .mx(px(16.0))
                    .mt(px(8.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.danger)
                    .text_color(pal.danger)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(err.clone())
                    .child(
                        div()
                            .id("btn-close-err")
                            .cursor_pointer()
                            .px(px(6.0))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error_banner = None;
                                cx.notify();
                            }))
                            .child("✕"),
                    ),
            );
        }

        let selected_chat = self
            .selected_chat_id
            .and_then(|id| self.chats.iter().find(|c| c.id == id));

        let Some(chat) = selected_chat else {
            return container.child(
                div().flex_1().flex().items_center().justify_center().child(
                    div()
                        .px(px(20.0))
                        .py(px(10.0))
                        .rounded(px(18.0))
                        .bg(pal.surface)
                        .text_color(pal.muted)
                        .text_sm()
                        .child(self.i18n.t(66).to_string()),
                ),
            );
        };

        let title = self.chat_display_title(chat);
        let online = self.chat_is_peer_online(chat);
        let subtitle = if chat.kind == "group" {
            let mode = if chat.governance_mode == "communist" {
                self.i18n.t(16)
            } else {
                self.i18n.t(15)
            };
            format!("{} {} · {mode}", chat.members.len(), self.i18n.t(76))
        } else if chat.is_bot_dm {
            "BOT".to_string()
        } else if online {
            "online".to_string()
        } else {
            "offline".to_string()
        };

        let in_this_call = self
            .active_call
            .as_ref()
            .map(|c| c.chat_id == chat.id)
            .unwrap_or(false);

        let mut header_actions = div().flex().items_center().gap(px(8.0));
        if !chat.is_bot_dm {
            header_actions = header_actions.child(
                div()
                    .id("btn-header-call")
                    .px(px(14.0))
                    .h(px(36.0))
                    .rounded(px(8.0))
                    .bg(if in_this_call {
                        pal.danger
                    } else if chat.active_call_id.is_some() {
                        pal.success
                    } else {
                        pal.accent
                    })
                    .text_color(pal.accent_text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if in_this_call {
                            this.leave_active_call();
                        } else {
                            this.start_or_join_call();
                        }
                        cx.notify();
                    }))
                    .child(if in_this_call {
                        self.i18n.t(21).to_string()
                    } else if chat.active_call_id.is_some() {
                        self.i18n.t(20).to_string()
                    } else {
                        self.i18n.t(19).to_string()
                    }),
            );
        }
        if chat.kind == "group" {
            header_actions = header_actions.child(
                div()
                    .id("btn-group-info")
                    .px(px(12.0))
                    .h(px(36.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .text_color(pal.text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_modal = Some(ActiveModal::GroupInfo);
                        cx.notify();
                    }))
                    .child(self.i18n.t(67).to_string()),
            );
        }

        let chat_header = div()
            .h(px(58.0))
            .px(px(16.0))
            .bg(pal.surface)
            .border_b_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .child(render_avatar_circle(
                        &title,
                        38.0,
                        online,
                        chat.is_bot_dm,
                        pal,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_base()
                                    .text_color(pal.text)
                                    .truncate()
                                    .child(title),
                            )
                            .child(div().text_xs().text_color(pal.muted).child(subtitle)),
                    ),
            )
            .child(header_actions);

        container = container.child(chat_header);

        // Call stage when in call in this chat
        if in_this_call {
            container = container.child(self.render_call_stage(pal, cx));
        }

        // Messages feed + composer (hidden only when call stage is expanded fullscreen)
        if !(in_this_call && self.call_fullscreen) {
            container = container
                .child(self.render_messages_feed(chat, pal, cx))
                .child(self.render_composer(pal, cx));
        }

        container
    }

    fn render_call_stage(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tiles: Vec<&RenderedVideoTile> = self.video_tiles.values().collect();
        tiles.sort_by(|a, b| b.is_screen.cmp(&a.is_screen).then(a.id.cmp(&b.id)));

        let stage_top = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xf5f5f5))
                            .child(self.call_snapshot.status_text.clone()),
                    )
                    .when(self.call_snapshot.e2ee_active, |el| {
                        el.child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(pal.success)
                                .text_color(pal.accent_text)
                                .text_xs()
                                .child("E2EE"),
                        )
                    }),
            )
            .child(
                div()
                    .id("btn-call-fullscreen")
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(rgb(0x243140))
                    .text_color(rgb(0xf5f5f5))
                    .text_xs()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.call_fullscreen = !this.call_fullscreen;
                        cx.notify();
                    }))
                    .child(if self.call_fullscreen {
                        self.i18n.t(75).to_string()
                    } else {
                        self.i18n.t(74).to_string()
                    }),
            );

        let mut video_area = div()
            .flex_1()
            .min_h(px(if self.call_fullscreen { 360.0 } else { 220.0 }))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(10.0));

        if tiles.is_empty() {
            if self.call_snapshot.participants.is_empty() {
                video_area = video_area.child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x8fa3b8))
                        .child("Audio connected — toggle Webcam or Screen to stream"),
                );
            } else {
                for p in &self.call_snapshot.participants {
                    video_area = video_area.child(
                        div()
                            .w(px(130.0))
                            .h(px(110.0))
                            .rounded(px(12.0))
                            .bg(rgb(0x17212b))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(8.0))
                            .child(render_avatar_circle(&p.name, 46.0, false, false, pal))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0xe8eef8))
                                    .truncate()
                                    .child(p.name.clone()),
                            ),
                    );
                }
            }
        } else {
            for tile in tiles {
                let tile_w = if tile.is_screen {
                    if self.call_fullscreen { 840.0 } else { 540.0 }
                } else {
                    240.0
                };
                let tile_h = if tile.is_screen {
                    if self.call_fullscreen { 480.0 } else { 300.0 }
                } else {
                    150.0
                };
                video_area = video_area.child(
                    div()
                        .w(px(tile_w))
                        .h(px(tile_h))
                        .rounded(px(10.0))
                        .bg(rgb(0x000000))
                        .border_1()
                        .border_color(if tile.is_screen {
                            pal.accent
                        } else {
                            rgb(0x2b3a4a)
                        })
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            img(tile.image.clone())
                                .flex_1()
                                .w_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(4.0))
                                .bg(rgb(0x111922))
                                .text_xs()
                                .text_color(rgb(0xe8eef8))
                                .child(tile.label.clone()),
                        ),
                );
            }
        }

        let mut presets_row = div().flex().items_center().gap(px(4.0));
        for (preset, label) in [
            (ScreenQualityPreset::Low, "720p"),
            (ScreenQualityPreset::Medium, "1080p"),
            (ScreenQualityPreset::High, "1440p"),
            (ScreenQualityPreset::Original, "Orig"),
        ] {
            let active = self.screen_preset == preset;
            presets_row = presets_row.child(
                div()
                    .id(SharedString::from(format!("stage-preset-{}", preset.id())))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(if active { pal.accent } else { rgb(0x202c3a) })
                    .text_color(rgb(0xffffff))
                    .text_xs()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_screen_preset(preset);
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let controls = div()
            .flex()
            .items_center()
            .justify_center()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                div()
                    .id("stage-btn-mic")
                    .px(px(14.0))
                    .h(px(36.0))
                    .rounded(px(18.0))
                    .bg(if self.call_snapshot.mic_enabled {
                        rgb(0x243447)
                    } else {
                        pal.danger
                    })
                    .text_color(rgb(0xffffff))
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_mic();
                        cx.notify();
                    }))
                    .child(if self.call_snapshot.mic_enabled {
                        format!("{} On", self.i18n.t(25))
                    } else {
                        format!("{} Off", self.i18n.t(25))
                    }),
            )
            .child(
                div()
                    .id("stage-btn-cam")
                    .px(px(14.0))
                    .h(px(36.0))
                    .rounded(px(18.0))
                    .bg(if self.call_snapshot.cam_enabled {
                        pal.accent
                    } else {
                        rgb(0x243447)
                    })
                    .text_color(rgb(0xffffff))
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_cam();
                        cx.notify();
                    }))
                    .child(self.i18n.t(24).to_string()),
            )
            .child(
                div()
                    .id("stage-btn-screen")
                    .px(px(14.0))
                    .h(px(36.0))
                    .rounded(px(18.0))
                    .bg(if self.call_snapshot.screen_sharing {
                        pal.success
                    } else {
                        rgb(0x243447)
                    })
                    .text_color(rgb(0xffffff))
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_screen_share();
                        cx.notify();
                    }))
                    .child(if self.call_snapshot.screen_sharing {
                        self.i18n.t(23).to_string()
                    } else {
                        self.i18n.t(22).to_string()
                    }),
            )
            .child(presets_row)
            .child(
                div()
                    .id("stage-btn-hangup")
                    .px(px(16.0))
                    .h(px(36.0))
                    .rounded(px(18.0))
                    .bg(pal.danger)
                    .text_color(rgb(0xffffff))
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.leave_active_call();
                        cx.notify();
                    }))
                    .child(self.i18n.t(21).to_string()),
            );

        let mut wrapper = div()
            .bg(rgb(0x0b1017))
            .border_b_1()
            .border_color(pal.border)
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(stage_top)
            .child(video_area)
            .child(controls);

        if self.call_fullscreen {
            wrapper = wrapper.flex_1();
        }
        wrapper
    }

    fn render_messages_feed(
        &self,
        chat: &ChatSummary,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let my_id = self.session.as_ref().map(|s| s.user.id);
        let is_group = chat.kind == "group";

        let mut feed = div()
            .id("messages-scroll-feed")
            .track_scroll(&self.messages_scroll_handle)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.0))
            .py(px(14.0))
            .flex()
            .flex_col()
            .gap(px(8.0));

        if self.messages.is_empty() {
            feed = feed.child(
                div().flex_1().flex().items_center().justify_center().child(
                    div()
                        .px(px(16.0))
                        .py(px(8.0))
                        .rounded(px(16.0))
                        .bg(pal.surface)
                        .text_color(pal.muted)
                        .text_sm()
                        .child(self.i18n.t(68).to_string()),
                ),
            );
            return feed;
        }

        for msg in &self.messages {
            let is_mine = msg.sender_user_id.is_some() && msg.sender_user_id == my_id;
            let is_bot = msg.sender_bot_id.is_some();
            let sender = msg.sender_name.clone().unwrap_or_else(|| {
                if is_bot {
                    "Bot".to_string()
                } else {
                    "User".to_string()
                }
            });
            let time_str = format_hhmm(msg.created_at);

            let mut bubble = div()
                .max_w(px(560.0))
                .px(px(14.0))
                .py(px(9.0))
                .rounded(px(14.0))
                .bg(if is_mine {
                    pal.bubble_out
                } else {
                    pal.bubble_in
                })
                .flex()
                .flex_col()
                .gap(px(4.0));

            if !is_mine && (is_group || is_bot) {
                let mut author_row = div().flex().items_center().gap(px(6.0)).child(
                    div()
                        .text_xs()
                        .text_color(avatar_color_for(&sender))
                        .child(sender.clone()),
                );
                if is_bot {
                    author_row = author_row.child(
                        div()
                            .px(px(4.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(pal.bot_badge)
                            .text_color(pal.accent_text)
                            .text_xs()
                            .child("BOT"),
                    );
                }
                bubble = bubble.child(author_row);
            }

            if !msg.content.trim().is_empty() {
                bubble = bubble.child(
                    div()
                        .text_sm()
                        .text_color(pal.text)
                        .child(msg.content.clone()),
                );
            }

            for att in &msg.attachments {
                bubble = bubble.child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(pal.surface_alt)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text)
                                .child(format!("📎 {}", att.filename)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.muted)
                                .child(format_bytes(att.size_bytes)),
                        ),
                );
            }

            if !msg.buttons.is_empty() {
                let mut btn_row = div().flex().flex_wrap().gap(px(6.0)).pt(px(4.0));
                for b in &msg.buttons {
                    let msg_id = msg.id;
                    let act_id = b.id.clone();
                    let bg = match b.style.as_str() {
                        "primary" => pal.accent,
                        "danger" => pal.danger,
                        _ => pal.surface_alt,
                    };
                    let fg = match b.style.as_str() {
                        "primary" | "danger" => pal.accent_text,
                        _ => pal.text,
                    };
                    btn_row = btn_row.child(
                        div()
                            .id(SharedString::from(format!("bot-btn-{}-{}", msg.id, b.id)))
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(bg)
                            .text_color(fg)
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.click_bot_button(msg_id, &act_id);
                                cx.notify();
                            }))
                            .child(b.label.clone()),
                    );
                }
                bubble = bubble.child(btn_row);
            }

            bubble = bubble.child(
                div()
                    .flex()
                    .justify_end()
                    .child(div().text_xs().text_color(pal.muted).child(time_str)),
            );

            let row = if is_mine {
                div().w_full().flex().justify_end().child(bubble)
            } else {
                let mut left = div().w_full().flex().items_end().gap(px(8.0));
                if is_group || is_bot {
                    left = left.child(render_avatar_circle(&sender, 30.0, false, is_bot, pal));
                }
                left.child(bubble)
            };

            feed = feed.child(row);
        }

        feed
    }

    fn render_composer(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(14.0))
            .py(px(10.0))
            .bg(pal.surface)
            .border_t_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id("btn-composer-attach")
                    .w(px(42.0))
                    .h(px(42.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_alt)
                    .text_color(pal.text)
                    .text_base()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.item_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.attach_and_send_file();
                        cx.notify();
                    }))
                    .child("📎"),
            )
            .child(div().flex_1().min_w_0().child(self.render_compact_input(
                "input-message-draft",
                self.i18n.t(31),
                &self.message_draft,
                false,
                ActiveField::MessageDraft,
                pal,
                cx,
            )))
            .child(
                div()
                    .id("btn-composer-send")
                    .w(px(42.0))
                    .h(px(42.0))
                    .rounded(px(10.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_base()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.send_current_message();
                        cx.notify();
                    }))
                    .child("➤"),
            )
    }

    fn render_modal_overlay(
        &self,
        modal: ActiveModal,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let title = match modal {
            ActiveModal::NewDm => self.i18n.t(13).to_string(),
            ActiveModal::NewGroup => self.i18n.t(14).to_string(),
            ActiveModal::GroupInfo => self.i18n.t(67).to_string(),
            ActiveModal::Bots => self.i18n.t(17).to_string(),
            ActiveModal::Settings => self.i18n.t(18).to_string(),
        };

        let body = match modal {
            ActiveModal::NewDm => self.render_modal_new_dm(pal, cx).into_any_element(),
            ActiveModal::NewGroup => self.render_modal_new_group(pal, cx).into_any_element(),
            ActiveModal::GroupInfo => self.render_modal_group_info(pal, cx).into_any_element(),
            ActiveModal::Bots => self.render_modal_bots(pal, cx).into_any_element(),
            ActiveModal::Settings => self.render_modal_settings(pal, cx).into_any_element(),
        };

        let card = div()
            .id("modal-card")
            .w(px(520.0))
            .max_h(px(640.0))
            .rounded(px(14.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.divider)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .px(px(20.0))
                    .py(px(14.0))
                    .border_b_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_lg().text_color(pal.text).child(title))
                    .child(
                        div()
                            .id("btn-modal-close")
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded(px(8.0))
                            .bg(pal.surface_alt)
                            .text_color(pal.text)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                this.show_owner_leave_prompt = false;
                                cx.notify();
                            }))
                            .child("✕"),
                    ),
            )
            .child(
                div()
                    .id("modal-scroll-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(20.0))
                    .child(body),
            );

        div()
            .id("modal-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_backdrop)
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }

    fn render_modal_new_dm(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let my_id = self.session.as_ref().map(|s| s.user.id);
        let mut col = div().flex().flex_col().gap(px(6.0));
        for u in &self.users {
            if Some(u.id) == my_id {
                continue;
            }
            let uid = u.id;
            col = col.child(
                div()
                    .id(SharedString::from(format!("dm-pick-{uid}")))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_alt)
                    .hover(|s| s.bg(pal.item_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_or_create_dm(uid);
                        cx.notify();
                    }))
                    .child(render_avatar_circle(
                        &u.display_name,
                        38.0,
                        u.online,
                        false,
                        pal,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(pal.text)
                                    .child(u.display_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child(format!("@{}", u.username)),
                            ),
                    ),
            );
        }
        col
    }

    fn render_modal_new_group(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_owner = self.new_group_mode == "owner";
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_input_box(
                "modal-input-group-name",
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
                            .id("modal-group-owner")
                            .flex_1()
                            .h(px(40.0))
                            .rounded(px(8.0))
                            .bg(if is_owner {
                                pal.accent
                            } else {
                                pal.surface_alt
                            })
                            .text_color(if is_owner { pal.accent_text } else { pal.text })
                            .text_xs()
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
                            .id("modal-group-comm")
                            .flex_1()
                            .h(px(40.0))
                            .rounded(px(8.0))
                            .bg(if !is_owner {
                                pal.accent
                            } else {
                                pal.surface_alt
                            })
                            .text_color(if !is_owner { pal.accent_text } else { pal.text })
                            .text_xs()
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
                    .id("modal-btn-create-group")
                    .w_full()
                    .h(px(44.0))
                    .rounded(px(8.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_new_group();
                        cx.notify();
                    }))
                    .child(self.i18n.t(14).to_string()),
            )
    }

    fn render_modal_group_info(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(chat) = self
            .selected_chat_id
            .and_then(|id| self.chats.iter().find(|c| c.id == id))
        else {
            return div().child(self.i18n.t(66).to_string());
        };

        let my_id = self.session.as_ref().map(|s| s.user.id);
        let is_owner = chat.governance_mode == "owner" && chat.owner_id == my_id;
        let is_communist = chat.governance_mode == "communist";

        let mut col = div().flex().flex_col().gap(px(14.0));

        // Members list
        let mut members_box = div().flex().flex_col().gap(px(6.0)).child(
            div().text_xs().text_color(pal.muted).child(format!(
                "{} ({})",
                self.i18n.t(76),
                chat.members.len()
            )),
        );

        for m in &chat.members {
            members_box = members_box.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(render_avatar_circle(
                        &m.display_name,
                        30.0,
                        m.online,
                        false,
                        pal,
                    ))
                    .child(
                        div()
                            .text_sm()
                            .text_color(pal.text)
                            .child(format!("{} (@{})", m.display_name, m.username)),
                    ),
            );
        }
        col = col.child(members_box);

        // Quick add user / bot (for owner mode)
        if is_owner {
            let candidates: Vec<_> = self
                .users
                .iter()
                .filter(|u| !chat.members.iter().any(|m| m.user_id == u.id))
                .collect();
            if !candidates.is_empty() {
                let mut add_row = div().flex().flex_wrap().gap(px(6.0));
                for u in candidates {
                    let uid = u.id;
                    add_row = add_row.child(
                        div()
                            .id(SharedString::from(format!("add-mem-{uid}")))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(pal.badge_bg)
                            .text_color(pal.text)
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.add_member_to_selected_group(uid);
                                cx.notify();
                            }))
                            .child(format!("+ {}", u.display_name)),
                    );
                }
                col = col.child(add_row);
            }

            let bot_candidates: Vec<_> = self
                .bots
                .iter()
                .filter(|b| !chat.bots.iter().any(|cb| cb.bot_id == b.id))
                .collect();
            if !bot_candidates.is_empty() {
                let mut add_bots = div().flex().flex_wrap().gap(px(6.0));
                for b in bot_candidates {
                    let bid = b.id;
                    add_bots = add_bots.child(
                        div()
                            .id(SharedString::from(format!("add-bot-{bid}")))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(pal.bot_badge)
                            .text_color(pal.accent_text)
                            .text_xs()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.add_bot_to_selected_group(bid);
                                cx.notify();
                            }))
                            .child(format!("+ BOT {}", b.name)),
                    );
                }
                col = col.child(add_bots);
            }
        }

        // Communist votes section
        if is_communist {
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child(self.i18n.t(34).to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(div().flex_1().child(self.render_compact_input(
                                "modal-vote-name",
                                self.i18n.t(35),
                                &self.vote_name_draft,
                                false,
                                ActiveField::VoteNameDraft,
                                pal,
                                cx,
                            )))
                            .child(
                                div()
                                    .id("modal-btn-propose-name")
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .bg(pal.accent)
                                    .text_color(pal.accent_text)
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.propose_group_name_vote();
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(35).to_string()),
                            ),
                    ),
            );

            for v in self.votes.iter().filter(|v| v.status == "open") {
                col = col.child(self.render_vote_card(v, pal, cx));
            }
        }

        // Leave group / Owner handoff
        if is_owner && self.show_owner_leave_prompt {
            let mut handoff = div()
                .p(px(12.0))
                .rounded(px(10.0))
                .bg(pal.surface_alt)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(self.i18n.t(41).to_string()),
                );
            for m in chat
                .members
                .iter()
                .filter(|m| Some(m.user_id) != my_id && m.eligible_owner_successor)
            {
                let sid = m.user_id;
                handoff = handoff.child(
                    div()
                        .id(SharedString::from(format!("handoff-{sid}")))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(pal.accent)
                        .text_color(pal.accent_text)
                        .text_xs()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger_leave_group(Some("transfer"), Some(sid));
                            cx.notify();
                        }))
                        .child(format!("→ {}", m.display_name)),
                );
            }
            handoff = handoff.child(
                div()
                    .id("handoff-communist")
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(pal.badge_bg)
                    .text_color(pal.text)
                    .text_xs()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.trigger_leave_group(Some("convert_communist"), None);
                        cx.notify();
                    }))
                    .child(self.i18n.t(42).to_string()),
            );
            col = col.child(handoff);
        } else {
            col = col.child(
                div()
                    .id("modal-btn-leave-group")
                    .w_full()
                    .h(px(42.0))
                    .rounded(px(8.0))
                    .bg(pal.danger)
                    .text_color(pal.accent_text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_owner {
                            this.show_owner_leave_prompt = true;
                        } else {
                            this.trigger_leave_group(None, None);
                        }
                        cx.notify();
                    }))
                    .child(self.i18n.t(40).to_string()),
            );
        }

        col
    }

    fn render_vote_card(
        &self,
        vote: &GroupVote,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vid = vote.id;
        let mut card = div()
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(pal.surface_alt)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().text_xs().text_color(pal.text).child(format!(
                "{} · {}/{} (need {})",
                vote.kind, vote.yes_votes, vote.total_members, vote.required_yes
            )));

        if vote.options.is_empty() {
            card = card.child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("vote-yes-{vid}")))
                            .flex_1()
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(pal.success)
                            .text_color(pal.accent_text)
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cast_vote_binary(vid, true);
                                cx.notify();
                            }))
                            .child(self.i18n.t(38).to_string()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("vote-no-{vid}")))
                            .flex_1()
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(pal.danger)
                            .text_color(pal.accent_text)
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cast_vote_binary(vid, false);
                                cx.notify();
                            }))
                            .child(self.i18n.t(39).to_string()),
                    ),
            );
        } else {
            for opt in &vote.options {
                let oid = opt.id;
                card = card.child(
                    div()
                        .id(SharedString::from(format!("vote-opt-{oid}")))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(pal.badge_bg)
                        .text_color(pal.text)
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cast_vote_option(vid, oid);
                            cx.notify();
                        }))
                        .child(format!("{} ({})", opt.label, opt.votes)),
                );
            }
        }
        card
    }

    fn render_modal_bots(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.render_input_box(
                "modal-bot-name",
                self.i18n.t(71).to_string(),
                &self.new_bot_name,
                false,
                ActiveField::BotName,
                pal,
                cx,
            ))
            .child(self.render_input_box(
                "modal-bot-webhook",
                self.i18n.t(70).to_string(),
                &self.new_bot_webhook,
                false,
                ActiveField::BotWebhookUrl,
                pal,
                cx,
            ))
            .child(
                div()
                    .id("modal-btn-create-bot")
                    .w_full()
                    .h(px(42.0))
                    .rounded(px(8.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_new_bot();
                        cx.notify();
                    }))
                    .child(self.i18n.t(43).to_string()),
            );

        if let Some(notice) = &self.last_bot_secret_notice {
            let copy_str = notice.clone();
            col = col.child(
                div()
                    .id("modal-bot-secret-copy")
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(pal.badge_bg)
                    .text_color(pal.text)
                    .text_xs()
                    .cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_str.clone()));
                    }))
                    .child(notice.clone()),
            );
        }

        for b in &self.bots {
            let bid = b.id;
            let hook = format!("{}{}", self.config.server_url, b.webhook_path);
            let hook_copy = hook.clone();
            col = col.child(
                div()
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_alt)
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_sm().text_color(pal.text).child(b.name.clone()))
                            .child(
                                div()
                                    .id(SharedString::from(format!("modal-reroll-{bid}")))
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(pal.badge_bg)
                                    .text_color(pal.text)
                                    .text_xs()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.reroll_bot_token(bid);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(44).to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("modal-hook-copy-{bid}")))
                            .text_xs()
                            .text_color(pal.muted)
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(hook_copy.clone()));
                            }))
                            .child(hook),
                    ),
            );
        }

        col
    }

    fn render_modal_settings(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut lang_row = div().flex().gap(px(6.0));
        for (pref, id, label) in [
            (LanguagePref::Auto, "set-lang-auto", self.i18n.t(48)),
            (LanguagePref::En, "set-lang-en", "English"),
            (LanguagePref::Ru, "set-lang-ru", "Русский"),
        ] {
            let active = self.config.language == pref;
            lang_row = lang_row.child(
                div()
                    .id(id)
                    .flex_1()
                    .h(px(36.0))
                    .rounded(px(8.0))
                    .bg(if active { pal.accent } else { pal.surface_alt })
                    .text_color(if active { pal.accent_text } else { pal.text })
                    .text_xs()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_language(pref);
                        cx.notify();
                    }))
                    .child(label.to_string()),
            );
        }

        let mut theme_row = div().flex().gap(px(6.0));
        for (pref, id, label) in [
            (ThemePref::System, "set-theme-sys", self.i18n.t(48)),
            (ThemePref::Light, "set-theme-light", self.i18n.t(49)),
            (ThemePref::Dark, "set-theme-dark", self.i18n.t(50)),
        ] {
            let active = self.config.theme == pref;
            theme_row = theme_row.child(
                div()
                    .id(id)
                    .flex_1()
                    .h(px(36.0))
                    .rounded(px(8.0))
                    .bg(if active { pal.accent } else { pal.surface_alt })
                    .text_color(if active { pal.accent_text } else { pal.text })
                    .text_xs()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_theme(pref);
                        cx.notify();
                    }))
                    .child(label.to_string()),
            );
        }

        let mut preset_row = div().flex().flex_wrap().gap(px(6.0));
        for (preset, key_id) in [
            (ScreenQualityPreset::Low, 27u32),
            (ScreenQualityPreset::Medium, 28),
            (ScreenQualityPreset::High, 29),
            (ScreenQualityPreset::Original, 30),
        ] {
            let active = self.screen_preset == preset;
            preset_row = preset_row.child(
                div()
                    .id(SharedString::from(format!("set-preset-{}", preset.id())))
                    .px(px(10.0))
                    .h(px(34.0))
                    .rounded(px(8.0))
                    .bg(if active { pal.accent } else { pal.surface_alt })
                    .text_color(if active { pal.accent_text } else { pal.text })
                    .text_xs()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_screen_preset(preset);
                        cx.notify();
                    }))
                    .child(self.i18n.t(key_id).to_string()),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .id("set-btn-avatar")
                    .w_full()
                    .h(px(40.0))
                    .rounded(px(8.0))
                    .bg(pal.surface_alt)
                    .text_color(pal.text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.upload_user_avatar();
                        cx.notify();
                    }))
                    .child(self.i18n.t(77).to_string()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child(self.i18n.t(46).to_string()),
                    )
                    .child(lang_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child(self.i18n.t(47).to_string()),
                    )
                    .child(theme_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child(self.i18n.t(26).to_string()),
                    )
                    .child(preset_row),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("set-toggle-opus")
                            .flex_1()
                            .h(px(36.0))
                            .rounded(px(8.0))
                            .bg(if self.config.studio_audio {
                                pal.accent
                            } else {
                                pal.surface_alt
                            })
                            .text_color(if self.config.studio_audio {
                                pal.accent_text
                            } else {
                                pal.text
                            })
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.config.studio_audio = !this.config.studio_audio;
                                this.audio.bitrate_kbps =
                                    if this.config.studio_audio { 510 } else { 128 };
                                let _ = this.config.save();
                                cx.notify();
                            }))
                            .child(self.i18n.t(57).to_string()),
                    )
                    .child(
                        div()
                            .id("set-toggle-ns")
                            .flex_1()
                            .h(px(36.0))
                            .rounded(px(8.0))
                            .bg(if self.config.noise_suppression {
                                pal.accent
                            } else {
                                pal.surface_alt
                            })
                            .text_color(if self.config.noise_suppression {
                                pal.accent_text
                            } else {
                                pal.text
                            })
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.config.noise_suppression = !this.config.noise_suppression;
                                this.audio.noise_suppression = this.config.noise_suppression;
                                let _ = this.config.save();
                                cx.notify();
                            }))
                            .child(self.i18n.t(56).to_string()),
                    ),
            )
            .child(div().text_xs().text_color(pal.muted).child(format!(
                "{}: {:?} | {:?} | {}",
                self.i18n.t(52),
                self.media.display,
                self.media.gpu_vendor,
                self.media.preferred_encoder.label()
            )))
            .child(
                div()
                    .id("set-btn-signout")
                    .w_full()
                    .h(px(42.0))
                    .rounded(px(8.0))
                    .bg(pal.danger)
                    .text_color(pal.accent_text)
                    .text_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sign_out();
                        cx.notify();
                    }))
                    .child(self.i18n.t(51).to_string()),
            )
    }
}

fn icon_action_btn(
    id: &'static str,
    label: &'static str,
    pal: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(30.0))
        .h(px(30.0))
        .rounded(px(8.0))
        .bg(pal.surface_alt)
        .hover(|s| s.bg(pal.item_hover))
        .text_color(pal.text)
        .text_xs()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .on_click(on_click)
        .child(label)
}

fn render_section_header(
    id: &'static str,
    label: &str,
    collapsed: bool,
    badge: Option<(i64, gpui::Rgba)>,
    pal: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let arrow = if collapsed { "▸" } else { "▾" };
    let mut row = div()
        .id(id)
        .mx(px(6.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .hover(|s| s.bg(pal.item_hover))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .on_click(on_click)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_xs()
                .text_color(pal.muted)
                .child(arrow)
                .child(label.to_string()),
        );

    if let Some((count, color)) = badge
        && count > 0
    {
        row = row.child(
            div()
                .min_w(px(20.0))
                .h(px(18.0))
                .px(px(6.0))
                .rounded(px(9.0))
                .bg(color)
                .text_color(pal.accent_text)
                .text_xs()
                .flex()
                .items_center()
                .justify_center()
                .child(format!("{count}")),
        );
    }
    row
}

fn render_avatar_circle(
    name: &str,
    diameter: f32,
    online: bool,
    is_bot: bool,
    pal: Palette,
) -> impl IntoElement {
    let initials: String = name
        .split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(|c| c.to_uppercase())
        .collect();
    let initials = if initials.is_empty() {
        "?".to_string()
    } else {
        initials
    };
    let bg = if is_bot {
        pal.bot_badge
    } else {
        avatar_color_for(name)
    };

    let mut avatar = div()
        .relative()
        .w(px(diameter))
        .h(px(diameter))
        .rounded(px(diameter * 0.5))
        .bg(bg)
        .text_color(rgb(0xffffff))
        .text_xs()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(initials);

    if online {
        avatar = avatar.child(
            div()
                .absolute()
                .bottom(px(0.0))
                .right(px(0.0))
                .w(px(10.0))
                .h(px(10.0))
                .rounded(px(5.0))
                .bg(pal.success)
                .border_2()
                .border_color(pal.sidebar),
        );
    }
    avatar
}

fn format_hhmm(dt: DateTime<Utc>) -> String {
    dt.with_timezone(&Local).format("%H:%M").to_string()
}

fn format_bytes(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b >= 1_048_576.0 {
        format!("{:.1} MB", b / 1_048_576.0)
    } else if b >= 1024.0 {
        format!("{:.0} KB", b / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
